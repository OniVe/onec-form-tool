#!/usr/bin/env bun
/**
 * tests/bench/perf-tool.ts — воспроизводимый бенчмарк onec-form-tool (release).
 *
 * Матрица: 23 корневых фикстуры tests/fixtures/Oracle*.xml на применимых профилях:
 *   Oracle449*          -> 8.3.20 (bundle platform-range-8.3.20-8.3.27.v8fb)
 *   Oracle8321Features  -> 8.3.21 (range bundle)
 *   Oracle8322Features  -> 8.3.22 (range bundle)
 *   Oracle450*          -> 8.3.23 и 8.3.27 (range bundle); Oracle450Overlay — только 8.3.27
 *                          (на 8.3.20/8.3.23 свойство ViewStatusLocation не поддержано, см. tests/profile_450.rs)
 *   Oracle851Features   -> 8.5.1 (bundle platform-8.5.1.v8fb)
 *   Oracle459*          -> 8.5.4 (bundle platform-8.5.4.v8fb)
 * --config обязателен для фикстур со ссылками/DynamicList (определено тестами src/epf.rs):
 *   Oracle449DynamicList, Oracle449Features, Oracle449Form, Oracle449FormKinds -> tests/fixtures/cf
 *   Oracle449FormKindsReg -> tests/fixtures/cf_reg
 *
 * Методика: 1 прогрев (не учитывается) + N замеров; N=10, если сборка <= 2 c,
 * иначе N=5 (решение по времени прогрева). Wall-clock: performance.now() вокруг
 * spawnSync (включает запуск процесса и запись файла). Каждый прогон проверяет
 * rc=0 и существование непустого выходного файла; любое нарушение — ошибка стенда.
 * spawnSync ограничен timeout (--timeout-ms, дефолт 120000 мс; больше slow-threshold-ms):
 * по таймауту дочерний процесс убивается, стенд падает с понятной ошибкой (rc=1).
 * Отдельно baseline startup: 20 прогонов `--help`.
 *
 * Надёжность стенда:
 *   - аргументы валидируются строго: числовые флаги — целое >= min, отсутствие значения
 *     у флага — ошибка (дефолт молча не подставляется);
 *   - временный каталог выходов — уникальный mkdtemp в os.tmpdir(), удаляется в finally;
 *     параллельные запуски независимы;
 *   - каталоги всех отчётов создаются до старта замеров; отчёты пишутся атомарно
 *     (временный файл + rename) и только после успешного завершения всех замеров;
 *   - метаданные входов (sha256 бинарника/бандлов/фикстур, git) снимаются ДО замеров
 *     и фиксируются в meta; после замеров входы перепроверяются, изменение — пометка
 *     в meta.inputsVerification и предупреждение в stderr.
 *
 * Запуск:
 *   bun tests/bench/perf-tool.ts [--out <файл>] [--summary <файл>] [--md <файл>]
 *                                [--runs 10] [--slow-runs 5] [--slow-threshold-ms 2000]
 *                                [--startup-runs 20] [--timeout-ms 120000] [--label run1]
 * По умолчанию отчёты пишутся в os.tmpdir()/onec-form-tool-perf/
 * (tool-results.json, tool-summary.json, tool-summary.md); относительные пути
 * --out/--summary/--md отсчитываются от корня репозитория, абсолютные — как есть.
 */
import { spawnSync } from "bun";
import { createHash } from "node:crypto";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  renameSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { cpus, hostname, platform, release, tmpdir, totalmem } from "node:os";

const ROOT = resolve(import.meta.dir, "../..");
const DEFAULT_OUT_DIR = join(tmpdir(), "onec-form-tool-perf");
const BIN = "target/release/onec-form-tool.exe";
const FIXTURES_DIR = "tests/fixtures";
const RANGE_BUNDLE = "profiles/platform-range-8.3.20-8.3.27.v8fb";
const BUNDLE_854 = "profiles/platform-8.5.4.v8fb";
const BUNDLE_851 = "profiles/platform-8.5.1.v8fb";
const DEFAULT_TIMEOUT_MS = 120000;

function arg(name: string, fallback: string): string {
  const flag = `--${name}`;
  const i = process.argv.indexOf(flag);
  if (i < 0) return fallback;
  const v = process.argv[i + 1];
  if (v === undefined || v === "" || v.startsWith("--")) {
    throw new Error(`не задано значение аргумента ${flag}`);
  }
  return v;
}

function intArg(name: string, fallback: number, min: number): number {
  const raw = arg(name, String(fallback));
  if (!/^[0-9]+$/.test(raw)) {
    throw new Error(`аргумент --${name} должен быть целым числом >= ${min}, получено: "${raw}"`);
  }
  const n = Number(raw);
  if (!Number.isSafeInteger(n) || n < min) {
    throw new Error(`аргумент --${name} должен быть целым числом >= ${min}, получено: "${raw}"`);
  }
  return n;
}

interface Options {
  outPath: string;
  summaryPath: string;
  mdPath: string;
  fullRuns: number;
  slowRuns: number;
  slowThresholdMs: number;
  startupRuns: number;
  label: string;
  timeoutMs: number;
}

function parseOptions(): Options {
  const outPath = resolve(ROOT, arg("out", join(DEFAULT_OUT_DIR, "tool-results.json")));
  const summaryPath = resolve(ROOT, arg("summary", join(DEFAULT_OUT_DIR, "tool-summary.json")));
  const mdPath = resolve(ROOT, arg("md", join(DEFAULT_OUT_DIR, "tool-summary.md")));
  const fullRuns = intArg("runs", 10, 1);
  const slowRuns = intArg("slow-runs", 5, 1);
  const slowThresholdMs = intArg("slow-threshold-ms", 2000, 0);
  const startupRuns = intArg("startup-runs", 20, 1);
  const label = arg("label", "run");
  const timeoutMs = intArg("timeout-ms", DEFAULT_TIMEOUT_MS, 1);
  if (timeoutMs <= slowThresholdMs) {
    throw new Error(
      `--timeout-ms (${timeoutMs}) должен превышать --slow-threshold-ms (${slowThresholdMs})`,
    );
  }
  return { outPath, summaryPath, mdPath, fullRuns, slowRuns, slowThresholdMs, startupRuns, label, timeoutMs };
}

const CONFIG_BY_FIXTURE: Record<string, string> = {
  Oracle449DynamicList: "tests/fixtures/cf",
  Oracle449Features: "tests/fixtures/cf",
  Oracle449Form: "tests/fixtures/cf",
  Oracle449FormKinds: "tests/fixtures/cf",
  Oracle449FormKindsReg: "tests/fixtures/cf_reg",
};

function profilesFor(name: string): Array<[string, string]> {
  if (name.startsWith("Oracle449")) return [["8.3.20", RANGE_BUNDLE]];
  if (name.startsWith("Oracle8321")) return [["8.3.21", RANGE_BUNDLE]];
  if (name.startsWith("Oracle8322")) return [["8.3.22", RANGE_BUNDLE]];
  if (name.startsWith("Oracle851")) return [["8.5.1", BUNDLE_851]];
  if (name.startsWith("Oracle450")) {
    if (name === "Oracle450Overlay") return [["8.3.27", RANGE_BUNDLE]];
    return [
      ["8.3.23", RANGE_BUNDLE],
      ["8.3.27", RANGE_BUNDLE],
    ];
  }
  if (name.startsWith("Oracle459")) return [["8.5.4", BUNDLE_854]];
  throw new Error(`нет профиля для фикстуры ${name}`);
}

function sha256File(rel: string): { sha256: string; size: number } {
  const abs = resolve(ROOT, rel);
  const buf = readFileSync(abs);
  return {
    sha256: createHash("sha256").update(buf).digest("hex"),
    size: statSync(abs).size,
  };
}

function git(args: string[]): string {
  const r = spawnSync(["git", ...args], { cwd: ROOT, stdout: "pipe", stderr: "pipe" });
  return r.exitCode === 0 ? r.stdout.toString().trim() : `git-error:${r.exitCode}`;
}

function median(sorted: number[]): number {
  const n = sorted.length;
  if (n === 0) return NaN;
  const mid = Math.floor(n / 2);
  return n % 2 === 1 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2;
}

function stats(times: number[]) {
  const sorted = [...times].sort((a, b) => a - b);
  const sum = times.reduce((a, b) => a + b, 0);
  const mean = sum / times.length;
  const variance = times.length > 1 ? times.reduce((a, b) => a + (b - mean) ** 2, 0) / (times.length - 1) : 0;
  return {
    n: times.length,
    min: Number(sorted[0].toFixed(4)),
    median: Number(median(sorted).toFixed(4)),
    mean: Number(mean.toFixed(4)),
    max: Number(sorted[sorted.length - 1].toFixed(4)),
    stdev: Number(Math.sqrt(variance).toFixed(4)),
    p95: Number(sorted[Math.min(sorted.length - 1, Math.ceil(0.95 * times.length) - 1)].toFixed(4)),
    sum: Number(sum.toFixed(4)),
  };
}

function validateFile(rel: string): void {
  if (!existsSync(resolve(ROOT, rel))) throw new Error(`файл не найден: ${rel}`);
  if (statSync(resolve(ROOT, rel)).size === 0) throw new Error(`пустой файл: ${rel}`);
}

function captureInputs(fixtures: string[]) {
  return {
    binary: { path: BIN, ...sha256File(BIN) },
    bundles: [RANGE_BUNDLE, BUNDLE_854, BUNDLE_851].map((b) => ({ path: b, ...sha256File(b) })),
    fixtures: fixtures.map((f) => ({ path: `${FIXTURES_DIR}/${f}`, ...sha256File(`${FIXTURES_DIR}/${f}`) })),
  };
}

function diffInputs(before: ReturnType<typeof captureInputs>, after: ReturnType<typeof captureInputs>): string[] {
  const changed: string[] = [];
  const check = (
    path: string,
    b: { sha256: string; size: number },
    a: { sha256: string; size: number } | undefined,
  ): void => {
    if (!a || a.sha256 !== b.sha256 || a.size !== b.size) changed.push(path);
  };
  check(before.binary.path, before.binary, after.binary);
  for (const b of before.bundles) check(b.path, b, after.bundles.find((x) => x.path === b.path));
  for (const f of before.fixtures) check(f.path, f, after.fixtures.find((x) => x.path === f.path));
  return changed;
}

interface RunMeasurement {
  exitCode: number | null;
  signalCode: string | null;
  wallMs: number;
  stdout: Buffer;
  stderr: Buffer;
}

/** Запуск бинарника с жёстким таймаутом (spawnSync timeout) — зависший процесс не блокирует стенд. */
function runBin(args: string[], timeoutMs: number): RunMeasurement {
  const t0 = performance.now();
  const r = spawnSync([BIN, ...args], {
    cwd: ROOT,
    stdout: "pipe",
    stderr: "pipe",
    timeout: timeoutMs,
  });
  const wallMs = performance.now() - t0;
  if (r.error) throw new Error(`ошибка запуска ${BIN}: ${r.error.message}`);
  return {
    exitCode: r.exitCode,
    signalCode: r.signalCode ?? null,
    wallMs,
    stdout: r.stdout ?? Buffer.alloc(0),
    stderr: r.stderr ?? Buffer.alloc(0),
  };
}

function runChecked(args: string[], what: string, timeoutMs: number): RunMeasurement {
  const r = runBin(args, timeoutMs);
  if (r.exitCode !== 0 || r.signalCode !== null) {
    const stderrTail = r.stderr.toString().slice(0, 500);
    const timedOut = r.signalCode !== null || r.wallMs >= timeoutMs;
    if (timedOut) {
      throw new Error(
        `${what}: превышен таймаут ${timeoutMs} мс — процесс убит (rc=${r.exitCode}, signal=${r.signalCode}); stderr: ${stderrTail}`,
      );
    }
    throw new Error(`${what}: rc=${r.exitCode}: ${stderrTail}`);
  }
  return r;
}

/** Атомарная запись: сначала все временные файлы, затем rename; при сбое временные удаляются. */
function writeFilesAtomically(files: Array<{ path: string; content: string }>): void {
  const staged: Array<{ tmp: string; path: string }> = [];
  try {
    for (const f of files) {
      const tmp = `${f.path}.tmp-${process.pid}-${Date.now()}-${Math.random().toString(16).slice(2, 8)}`;
      writeFileSync(tmp, f.content);
      staged.push({ tmp, path: f.path });
    }
    for (const s of staged) {
      renameSync(s.tmp, s.path);
    }
  } catch (e) {
    for (const s of staged) {
      if (existsSync(s.tmp)) rmSync(s.tmp, { force: true });
    }
    throw e;
  }
}

function main() {
  const opts = parseOptions();
  validateFile(BIN);
  validateFile(RANGE_BUNDLE);
  validateFile(BUNDLE_854);
  validateFile(BUNDLE_851);

  const fixtures = readdirSync(resolve(ROOT, FIXTURES_DIR))
    .filter((f) => /^Oracle.*\.xml$/.test(f))
    .sort();
  if (fixtures.length !== 23) {
    throw new Error(`ожидалось 23 корневых Oracle*.xml, найдено ${fixtures.length}`);
  }

  const startedAt = new Date().toISOString();
  // Метаданные входов снимаются ДО замеров: meta описывает именно те входы, что измерялись.
  const inputsBefore = captureInputs(fixtures);
  const gitMeta = {
    commit: git(["rev-parse", "HEAD"]),
    describe: git(["describe", "--tags", "--always", "--dirty"]),
    statusPorcelain: git(["status", "--porcelain"]),
  };

  // Все выходные каталоги создаются до старта замеров (никаких частичных отчётов из-за ENOENT).
  mkdirSync(dirname(opts.outPath), { recursive: true });
  mkdirSync(dirname(opts.summaryPath), { recursive: true });
  mkdirSync(dirname(opts.mdPath), { recursive: true });

  // Уникальный временный каталог в os.tmpdir(): параллельные запуски не делят файлы.
  const tmpOutDir = mkdtempSync(join(tmpdir(), "onec-form-tool-perf-"));

  const meta = {
    label: opts.label,
    startedAt,
    finishedAt: "",
    repo: ROOT,
    binary: inputsBefore.binary,
    git: gitMeta,
    bundles: inputsBefore.bundles,
    fixtures: inputsBefore.fixtures,
    configs: ["tests/fixtures/cf", "tests/fixtures/cf_reg"].map((p) => ({ path: p })),
    host: {
      platform: platform(),
      release: release(),
      hostname: hostname(),
      cpus: cpus().map((c) => c.model),
      cpuCount: cpus().length,
      totalmemBytes: totalmem(),
      bun: Bun.version,
      node: process.version,
    },
    inputsVerification: {
      capturedAt: startedAt,
      checkedAt: "",
      stable: true,
      changedAfterMeasurement: [] as string[],
    },
    methodology: {
      warmupRuns: 1,
      runsDefault: opts.fullRuns,
      runsSlow: opts.slowRuns,
      slowThresholdMs: opts.slowThresholdMs,
      startupRuns: opts.startupRuns,
      timeoutMs: opts.timeoutMs,
      timing: `performance.now() вокруг spawnSync (wall-clock, включая запуск процесса и запись файла); spawnSync ограничен timeout=${opts.timeoutMs} мс (по таймауту процесс убивается, стенд падает rc=1)`,
      outputCheck: "перед каждым прогоном выход удаляется; после каждого проверяются rc=0, существование и размер > 0; размер выхода записан",
      outputDir: "уникальный mkdtemp(os.tmpdir()/onec-form-tool-perf-XXXXXX), удаляется в finally",
      reportWrites: "каталоги отчётов создаются до старта; отчёты пишутся атомарно (temp+rename) только после успеха всех замеров",
    },
  };

  let cases: any[] = [];
  let startupRaw: any[] = [];
  let startupTimes: number[] = [];
  try {
    cases = [];
    for (const file of fixtures) {
      const name = file.replace(/\.xml$/, "");
      for (const [plat, bundle] of profilesFor(name)) {
        const config = CONFIG_BY_FIXTURE[name] ?? null;
        const args = ["build", `${FIXTURES_DIR}/${file}`, "--bundle", bundle, "--platform", plat];
        if (config) args.push("--config", config);
        const outAbs = join(tmpOutDir, `${name}-${plat}.out`);
        args.push("-o", outAbs);

        // Прогрев.
        rmSync(outAbs, { force: true });
        const warm = runChecked(args, `прогрев ${name} @ ${plat}`, opts.timeoutMs);
        const warmupMs = warm.wallMs;
        if (!existsSync(outAbs) || statSync(outAbs).size === 0) {
          throw new Error(`прогрев не создал выход: ${name} @ ${plat}`);
        }
        rmSync(outAbs, { force: true });

        const n = warmupMs > opts.slowThresholdMs ? opts.slowRuns : opts.fullRuns;
        const raw = [];
        for (let i = 0; i < n; i++) {
          rmSync(outAbs, { force: true });
          const r = runChecked(args, `прогон ${name} @ ${plat} run=${i}`, opts.timeoutMs);
          const wallMs = r.wallMs;
          if (!existsSync(outAbs)) throw new Error(`нет выхода: ${name} @ ${plat} run=${i}`);
          const outSize = statSync(outAbs).size;
          if (outSize === 0) throw new Error(`пустой выход: ${name} @ ${plat} run=${i}`);
          raw.push({
            run: i,
            wallMs: Number(wallMs.toFixed(4)),
            rc: r.exitCode,
            outputBytes: outSize,
            stdoutBytes: r.stdout.length,
            stderrText: r.stderr.toString().slice(0, 200),
          });
          rmSync(outAbs, { force: true });
        }
        const times = raw.map((r) => r.wallMs);
        const sizes = [...new Set(raw.map((r) => r.outputBytes))];
        if (sizes.length !== 1) throw new Error(`нестабильный размер выхода: ${name} @ ${plat}: ${sizes.join(",")}`);

        cases.push({
          id: `${name}@${plat}`,
          fixture: `Oracle${name.replace(/^Oracle/, "")}.xml`,
          fixturePath: `${FIXTURES_DIR}/${file}`,
          platform: plat,
          bundle,
          config,
          args: ["build", `${FIXTURES_DIR}/${file}`, "--bundle", bundle, "--platform", plat, ...(config ? ["--config", config] : []), "-o", "<out>"],
          warmupMs: Number(warmupMs.toFixed(4)),
          runsRequested: n,
          slowMode: n === opts.slowRuns && warmupMs > opts.slowThresholdMs,
          outputBytes: sizes[0],
          statsMs: stats(times),
          runs: raw,
        });
        process.stderr.write(
          `${name} @ ${plat}: n=${n} median=${stats(times).median.toFixed(2)}ms min=${stats(times).min.toFixed(2)} max=${stats(times).max.toFixed(2)} out=${sizes[0]}B\n`,
        );
      }
    }

    // Baseline startup: N прогонов --help.
    startupRaw = [];
    for (let i = 0; i < opts.startupRuns; i++) {
      const r = runChecked(["--help"], `startup --help run=${i}`, opts.timeoutMs);
      if (r.stdout.length + r.stderr.length === 0) throw new Error("--help не вывел текст ни в stdout, ни в stderr");
      startupRaw.push({
        run: i,
        wallMs: Number(r.wallMs.toFixed(4)),
        rc: r.exitCode,
        stdoutBytes: r.stdout.length,
        stderrBytes: r.stderr.length,
      });
    }
    startupTimes = startupRaw.map((r) => r.wallMs);
  } finally {
    rmSync(tmpOutDir, { recursive: true, force: true });
  }

  // Пост-проверка входов: meta соответствует состоянию ДО замеров; изменение — явная пометка.
  const finishedAt = new Date().toISOString();
  const inputsAfter = captureInputs(fixtures);
  const changedInputs = diffInputs(inputsBefore, inputsAfter);
  meta.finishedAt = finishedAt;
  meta.inputsVerification.checkedAt = finishedAt;
  meta.inputsVerification.stable = changedInputs.length === 0;
  meta.inputsVerification.changedAfterMeasurement = changedInputs;
  if (changedInputs.length > 0) {
    process.stderr.write(
      `WARN: входы изменились во время замера: ${changedInputs.join(", ")} (meta фиксирует состояние ДО замера)\n`,
    );
  }

  const results = {
    schema: "onec-form-tool/perf-tool/v1",
    meta,
    startupBaseline: {
      command: [BIN, "--help"],
      runs: startupRaw,
      statsMs: stats(startupTimes),
    },
    cases,
    summary: {
      caseCount: cases.length,
      fixtureCount: fixtures.length,
      allRcZero: cases.every((c) => c.runs.every((r: any) => r.rc === 0)),
      allOutputsNonEmpty: cases.every((c) => c.runs.every((r: any) => r.outputBytes > 0)),
      totalMeasuredRuns: cases.reduce((a, c) => a + c.runs.length, 0) + startupRaw.length,
    },
  };

  const summary = {
    schema: "onec-form-tool/perf-tool-summary/v1",
    label: opts.label,
    generatedAt: meta.finishedAt,
    binary: meta.binary,
    gitCommit: meta.git.commit,
    inputsStable: meta.inputsVerification.stable,
    methodology: meta.methodology,
    startupBaseline: {
      command: results.startupBaseline.command.join(" "),
      statsMs: results.startupBaseline.statsMs,
    },
    cases: cases.map((c) => ({
      id: c.id,
      fixture: c.fixture,
      platform: c.platform,
      config: c.config,
      runsRequested: c.runsRequested,
      warmupMs: c.warmupMs,
      outputBytes: c.outputBytes,
      minMs: c.statsMs.min,
      medianMs: c.statsMs.median,
      meanMs: c.statsMs.mean,
      maxMs: c.statsMs.max,
      stdevMs: c.statsMs.stdev,
    })),
    rawPath: relative(ROOT, opts.outPath),
  };

  const md: string[] = [];
  md.push(`# onec-form-tool perf-tool — ${opts.label}`);
  md.push("");
  md.push(`- Бинарник: \`${BIN}\` (sha256 \`${results.meta.binary.sha256}\`, ${results.meta.binary.size} B)`);
  md.push(`- Git: \`${results.meta.git.commit}\` (${results.meta.git.describe})`);
  md.push(`- Время: ${results.meta.startedAt} — ${results.meta.finishedAt}`);
  md.push(`- Метаданные входов сняты до замеров (${meta.inputsVerification.capturedAt}); после замеров входы ${meta.inputsVerification.stable ? "не изменились" : `изменились: ${meta.inputsVerification.changedAfterMeasurement.join(", ")} (результат помечен)`}`);
  md.push(`- Методика: 1 прогрев + N замеров (N=${opts.fullRuns}; N=${opts.slowRuns} при прогреве > ${opts.slowThresholdMs} мс), wall-clock \`performance.now()\` вокруг \`spawnSync\`, timeout=${opts.timeoutMs} мс, rc=0 и непустой выход проверяются на каждом прогоне.`);
  md.push("");
  md.push(`## Startup baseline (\`--help\`, n=${opts.startupRuns})`);
  md.push("");
  const ss = results.startupBaseline.statsMs;
  md.push(`median **${ss.median} ms**, min ${ss.min} ms, mean ${ss.mean} ms, max ${ss.max} ms, stdev ${ss.stdev} ms`);
  md.push("");
  md.push("## Матрица (мс)");
  md.push("");
  md.push("| Кейс | Профиль | Конфиг | N | median | min | mean | max | stdev | Выход, B |");
  md.push("|---|---|---|---:|---:|---:|---:|---:|---:|---:|");
  for (const c of summary.cases) {
    md.push(
      `| ${c.fixture} | ${c.platform} | ${c.config ? c.config.replace("tests/fixtures/", "") : "—"} | ${c.runsRequested} | ${c.medianMs.toFixed(2)} | ${c.minMs.toFixed(2)} | ${c.meanMs.toFixed(2)} | ${c.maxMs.toFixed(2)} | ${c.stdevMs.toFixed(2)} | ${c.outputBytes} |`,
    );
  }
  md.push("");
  md.push(`Сырые прогоны: \`${relative(ROOT, opts.outPath)}\`; сводка JSON: \`${relative(ROOT, opts.summaryPath)}\`; все кейсы rc=0: ${results.summary.allRcZero}; выходы непустые: ${results.summary.allOutputsNonEmpty}.`);

  // Отчёты пишутся только после успешного завершения всех замеров и атомарно.
  writeFilesAtomically([
    { path: opts.outPath, content: JSON.stringify(results, null, 2) + "\n" },
    { path: opts.summaryPath, content: JSON.stringify(summary, null, 2) + "\n" },
    { path: opts.mdPath, content: md.join("\n") + "\n" },
  ]);

  console.log(
    JSON.stringify({
      ok: true,
      label: opts.label,
      cases: cases.length,
      fixtures: fixtures.length,
      startupMedianMs: ss.median,
      inputsStable: meta.inputsVerification.stable,
      out: relative(ROOT, opts.outPath),
      summary: relative(ROOT, opts.summaryPath),
      md: relative(ROOT, opts.mdPath),
    }),
  );
}

try {
  main();
} catch (e) {
  console.error(`BENCH FAILED: ${(e as Error).message}`);
  process.exit(1);
}
