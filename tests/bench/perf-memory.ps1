# tests/bench/perf-memory.ps1 — пиковая память процесса (PeakWorkingSet64) на репрезентативных кейсах.
# Методика: .NET System.Diagnostics.Process.Start -> опрос Refresh()/PeakWorkingSet64 в тесном
# цикле, пока процесс жив (HasExited=$false) -> WaitForExit -> ExitCode. PeakWorkingSet64
# после выхода процесса в .NET/PowerShell 7 недоступен (пустое значение), поэтому пик
# снимается опросом во время жизни процесса; число успешных замеров фиксируется.
# 1 прогрев + N замеров на кейс; rc=0 и непустой выход проверяются на каждом прогоне.
# Таймаут: -TimeoutMs (дефолт 120000 мс) — по дедлайну дочерний процесс (и дерево) убивается,
# скрипт падает с понятным сообщением (rc=1); stdout/stderr вычитываются асинхронно
# (ReadToEndAsync), чтобы переполнение pipe-буфера не блокировало дочерний процесс;
# процесс и tmp-каталог чистятся в finally.
# Выход: -Out (по умолчанию <temp>/onec-form-tool-perf/memory-results.json; относительный
# путь отсчитывается от корня репозитория, абсолютный — как есть). Временный каталог
# выходов — уникальный каталог в temp, удаляется в finally.
param(
  [string]$Out = (Join-Path (Join-Path ([System.IO.Path]::GetTempPath()) "onec-form-tool-perf") "memory-results.json"),
  [int]$Runs = 5,
  [int]$TimeoutMs = 120000
)
$ErrorActionPreference = "Stop"
if ($Runs -lt 1) { throw "неверный -Runs: $Runs (ожидается целое >= 1)" }
if ($TimeoutMs -lt 1) { throw "неверный -TimeoutMs: $TimeoutMs (ожидается целое >= 1)" }
$Root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$Bin = Join-Path $Root "target/release/onec-form-tool.exe"
$Range = "profiles/platform-range-8.3.20-8.3.27.v8fb"
$B854 = "profiles/platform-8.5.4.v8fb"
$B851 = "profiles/platform-8.5.1.v8fb"
$Cases = @(
  @{ id = "Oracle449DynamicList@8.3.20"; args = @("build", "tests/fixtures/Oracle449DynamicList.xml", "--bundle", $Range, "--platform", "8.3.20", "--config", "tests/fixtures/cf") },
  @{ id = "Oracle450Features@8.3.23"; args = @("build", "tests/fixtures/Oracle450Features.xml", "--bundle", $Range, "--platform", "8.3.23") },
  @{ id = "Oracle459Types@8.5.4"; args = @("build", "tests/fixtures/Oracle459Types.xml", "--bundle", $B854, "--platform", "8.5.4") },
  @{ id = "Oracle851Features@8.5.1"; args = @("build", "tests/fixtures/Oracle851Features.xml", "--bundle", $B851, "--platform", "8.5.1") }
)
$Tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("onec-form-tool-perf-mem-" + [System.Guid]::NewGuid().ToString("N"))
$OutAbs = if ([System.IO.Path]::IsPathRooted($Out)) { $Out } else { Join-Path $Root $Out }

function Quote-Arg([string]$a) {
  if ($a -match '[\s"]') { return '"' + ($a -replace '"', '\"') + '"' }
  return $a
}

function Stop-ProcessTree([System.Diagnostics.Process]$proc) {
  if ($proc.HasExited) { return }
  try {
    $proc.Kill($true)
  } catch {
    if (-not $proc.HasExited) { throw }
  }
  [void]$proc.WaitForExit(5000)
}

function Invoke-MeasuredProcess {
  param(
    [string]$FileName,
    [string]$Arguments,
    [string]$WorkingDirectory,
    [int]$TimeoutMs
  )
  $psi = [System.Diagnostics.ProcessStartInfo]::new()
  $psi.FileName = $FileName
  $psi.Arguments = $Arguments
  $psi.WorkingDirectory = $WorkingDirectory
  $psi.UseShellExecute = $false
  $psi.RedirectStandardOutput = $true
  $psi.RedirectStandardError = $true
  $p = [System.Diagnostics.Process]::new()
  $p.StartInfo = $psi
  $sw = [System.Diagnostics.Stopwatch]::StartNew()
  $stdoutTask = $null
  $stderrTask = $null
  $peak = [int64]0
  $polls = 0
  try {
    [void]$p.Start()
    # Асинхронное чтение: без вычитывания pipe-буфер переполняется и дочерний процесс встаёт на записи (дедлок).
    $stdoutTask = $p.StandardOutput.ReadToEndAsync()
    $stderrTask = $p.StandardError.ReadToEndAsync()
    # Тесный опрос — это сам метод замера пика (PeakWorkingSet64 после выхода недоступен).
    while (-not $p.HasExited) {
      try {
        $p.Refresh()
        $v = $p.PeakWorkingSet64
        if ($v -gt $peak) { $peak = $v }
        $polls++
      } catch {
        # процесс мог выйти между HasExited и Refresh/PeakWorkingSet64; прочие ошибки не глотаем
        if ($p.HasExited) { break }
        throw
      }
      if (-not $p.HasExited -and $sw.ElapsedMilliseconds -ge $TimeoutMs) {
        Stop-ProcessTree $p
        [void]$p.WaitForExit(5000)
        $errTail = ""
        if ($stderrTask -and $stderrTask.Wait(2000)) { $errTail = $stderrTask.Result }
        if ($errTail.Length -gt 300) { $errTail = $errTail.Substring(0, 300) }
        throw "timeout: $FileName не завершился за $TimeoutMs мс (args: $Arguments); процесс убит; stderr: $errTail"
      }
    }
    $p.WaitForExit()
    $sw.Stop()
    $exitCode = $p.ExitCode
    $wallMs = [math]::Round($sw.Elapsed.TotalMilliseconds, 4)
    $stdout = ""; $stderr = ""
    if ($stdoutTask.Wait(5000)) { $stdout = $stdoutTask.Result }
    if ($stderrTask.Wait(5000)) { $stderr = $stderrTask.Result }
    return [pscustomobject]@{
      exitCode = $exitCode
      wallMs = $wallMs
      peakWorkingSetBytes = $peak
      polls = $polls
      stdout = $stdout
      stderr = $stderr
    }
  } finally {
    if (-not $p.HasExited) { Stop-ProcessTree $p }
    $p.Dispose()
  }
}

$results = @()
try {
  New-Item -ItemType Directory -Force -Path $Tmp | Out-Null
  New-Item -ItemType Directory -Force -Path (Split-Path -Parent $OutAbs) | Out-Null
  foreach ($c in $Cases) {
    $outFile = Join-Path $Tmp ($c.id.Replace("@", "-") + ".out")
    $allArgs = $c.args + @("-o", $outFile)
    $argLine = ($allArgs | ForEach-Object { Quote-Arg $_ }) -join " "
    $samples = @()
    for ($i = -1; $i -lt $Runs; $i++) {
      if (Test-Path $outFile) { Remove-Item $outFile -Force }
      $m = Invoke-MeasuredProcess -FileName $Bin -Arguments $argLine -WorkingDirectory $Root -TimeoutMs $TimeoutMs
      if ($m.exitCode -ne 0) {
        $errText = if ($m.stderr.Length -gt 500) { $m.stderr.Substring(0, 500) } else { $m.stderr }
        throw "run failed: $($c.id) warmupOrRun=$i rc=$($m.exitCode) stderr=$errText"
      }
      if (-not (Test-Path $outFile)) { throw "no output: $($c.id) run=$i" }
      $size = (Get-Item $outFile).Length
      if ($size -le 0) { throw "empty output: $($c.id) run=$i" }
      if ($m.peakWorkingSetBytes -le 0 -or $m.polls -le 0) { throw "peak not captured: $($c.id) run=$i polls=$($m.polls) peak=$($m.peakWorkingSetBytes)" }
      if ($i -ge 0) {
        $samples += [pscustomobject]@{ run = $i; wallMs = $m.wallMs; peakWorkingSetBytes = $m.peakWorkingSetBytes; polls = $m.polls; exitCode = $m.exitCode; outputBytes = $size }
      }
    }
    $peaks = @($samples | ForEach-Object { $_.peakWorkingSetBytes })
    $times = @($samples | ForEach-Object { $_.wallMs })
    $sortedPeaks = @($peaks | Sort-Object)
    $sortedTimes = @($times | Sort-Object)
    $mid = [int][math]::Floor($sortedPeaks.Count / 2)
    $median = if ($sortedPeaks.Count % 2 -eq 1) { $sortedPeaks[$mid] } else { [math]::Round(($sortedPeaks[$mid - 1] + $sortedPeaks[$mid]) / 2, 0) }
    $results += [pscustomobject]@{
      id = $c.id
      args = @($c.args + @("-o", "<out>"))
      runs = $samples
      peakWorkingSetBytes = [pscustomobject]@{
        n = $peaks.Count
        min = $sortedPeaks[0]
        median = $median
        max = $sortedPeaks[$sortedPeaks.Count - 1]
        mean = [math]::Round(($peaks | Measure-Object -Average).Average, 0)
      }
      wallMs = [pscustomobject]@{ min = $sortedTimes[0]; max = $sortedTimes[$sortedTimes.Count - 1] }
    }
    Write-Host "$($c.id): peak median=$median B ($([math]::Round($median / 1MB, 2)) MiB), min=$($sortedPeaks[0]) B, max=$($sortedPeaks[$sortedPeaks.Count - 1]) B"
  }
  $doc = [pscustomobject]@{
    schema = "onec-form-tool/perf-memory/v1"
    generatedAt = (Get-Date).ToUniversalTime().ToString("o")
    binary = [pscustomobject]@{ path = "target/release/onec-form-tool.exe"; size = (Get-Item $Bin).Length; sha256 = (Get-FileHash $Bin -Algorithm SHA256).Hash.ToLower() }
    methodology = "PowerShell/.NET System.Diagnostics.Process: Start -> опрос Refresh()/PeakWorkingSet64 в цикле пока HasExited=false -> WaitForExit; после выхода PeakWorkingSet64 в .NET/PowerShell 7 пуст, поэтому пик снимается опросом во время жизни процесса; 1 прогрев + $Runs замеров на кейс; rc=0, непустой выход и peak>0 проверяются на каждом прогоне; ожидание с дедлайном -TimeoutMs=$TimeoutMs (по таймауту процесс и дерево убиваются, rc=1); stdout/stderr читаются асинхронно (ReadToEndAsync)"
    runsPerCase = $Runs
    timeoutMs = $TimeoutMs
    cases = $results
  }
  $doc | ConvertTo-Json -Depth 12 | Set-Content -Path $OutAbs -Encoding UTF8
  Write-Host "written $Out"
} finally {
  Remove-Item $Tmp -Recurse -Force -ErrorAction SilentlyContinue
}
