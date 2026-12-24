import { test } from "node:test";
import assert from "node:assert/strict";
import { execFile, spawn } from "node:child_process";
import fsp from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { promisify } from "node:util";
import { fileURLToPath, pathToFileURL } from "node:url";

const run = promisify(execFile);
const launcher = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
  "bin",
  "onec-form-tool.js",
);
const launcherModule = await import(pathToFileURL(launcher));
const launcherExports = launcherModule.buildArgs
  ? launcherModule
  : launcherModule.default;
const { buildArgs, mapExitCode, shouldForwardSignal } = launcherExports;

function invoke(args, env, options = {}) {
  return run(process.execPath, [launcher, ...args], {
    env: { ...process.env, ONEC_FORM_TOOL_BINARY: process.execPath, ...env },
    windowsHide: true,
    ...options,
  });
}

test("buildArgs adds mcp only when there are no arguments", () => {
  assert.deepEqual(buildArgs([]), ["mcp"]);
  assert.deepEqual(buildArgs(["mcp"]), ["mcp"]);
  assert.deepEqual(buildArgs(["--help"]), ["--help"]);
  assert.deepEqual(buildArgs(["build", "src/epf/Demo.xml", "--target", "8.3.23"]), [
    "build",
    "src/epf/Demo.xml",
    "--target",
    "8.3.23",
  ]);
  const input = ["--help"];
  const result = buildArgs(input);
  assert.notEqual(result, input, "buildArgs не должен возвращать исходный массив");
  assert.deepEqual(input, ["--help"], "buildArgs не должен мутировать аргументы");
});

test("passes through the child exit code", async () => {
  const result = await invoke(["-e", "process.exit(7)"]).then(
    () => ({ code: 0 }),
    (error) => ({ code: error.code }),
  );
  assert.equal(result.code, 7);
});

test("mapExitCode keeps Windows exit codes as-is and maps POSIX signals", () => {
  assert.equal(mapExitCode(0, null, "win32"), 0);
  assert.equal(mapExitCode(7, null, "win32"), 7);
  assert.equal(mapExitCode(1, null, "win32"), 1, "win32 не должен мапить code 1 в 128+N");
  assert.equal(mapExitCode(null, "SIGTERM", "win32"), 1);
  assert.equal(mapExitCode(null, "SIGUNKNOWN", "linux"), 1);
  assert.equal(mapExitCode(null, null, "linux"), 1);
  assert.equal(mapExitCode(42, null, "linux"), 42);
  if (process.platform !== "win32") {
    assert.equal(mapExitCode(null, "SIGTERM", "linux"), 143);
    assert.equal(mapExitCode(null, "SIGINT", "linux"), 130);
  }
});

test("shouldForwardSignal skips POSIX SIGINT on TTY and always forwards SIGTERM", () => {
  assert.equal(shouldForwardSignal("SIGINT", { platform: "linux", stdinIsTTY: true }), false);
  assert.equal(shouldForwardSignal("SIGINT", { platform: "linux", stdinIsTTY: false }), true);
  assert.equal(shouldForwardSignal("SIGTERM", { platform: "linux", stdinIsTTY: true }), true);
  assert.equal(shouldForwardSignal("SIGTERM", { platform: "linux", stdinIsTTY: false }), true);
  assert.equal(shouldForwardSignal("SIGINT", { platform: "win32", stdinIsTTY: false }), false);
  assert.equal(shouldForwardSignal("SIGTERM", { platform: "win32", stdinIsTTY: false }), false);
});

test("keeps stdout clean for MCP", async () => {
  const { stdout, stderr } = await invoke(["-e", "process.stdout.write('payload')"]);
  assert.equal(stdout, "payload");
  assert.equal(stderr, "");
});

test("starts mcp with no arguments and forwards explicit arguments as-is", async () => {
  const tempDir = await fsp.mkdtemp(path.join(os.tmpdir(), "onec-form-tool-launcher-"));
  try {
    // process.execPath как fake-бинарник: preload перехватывает запуск дочернего node,
    // печатает его аргументы и выходит; в самом launcher-процессе (argv[1] — этот же
    // файл) preload ничего не делает.
    await fsp.writeFile(
      path.join(tempDir, "preload.cjs"),
      [
        '"use strict";',
        'const path = require("node:path");',
        'if (path.basename(process.argv[1] || "") !== "onec-form-tool.js") {',
        "  process.stdout.write(JSON.stringify(process.argv.slice(1)));",
        "  process.exit(0);",
        "}",
        "",
      ].join("\n"),
    );
    const env = { NODE_OPTIONS: "--require ./preload.cjs" };

    const bare = await invoke([], env, { cwd: tempDir });
    assert.equal(bare.stderr, "");
    assert.deepEqual(JSON.parse(bare.stdout), [path.resolve(tempDir, "mcp")]);

    const explicit = await invoke(
      ["build", "src/epf/Demo.xml", "--target", "8.3.23"],
      env,
      { cwd: tempDir },
    );
    assert.equal(explicit.stderr, "");
    assert.deepEqual(JSON.parse(explicit.stdout), [
      path.resolve(tempDir, "build"),
      "src/epf/Demo.xml",
      "--target",
      "8.3.23",
    ]);
  } finally {
    await fsp.rm(tempDir, { recursive: true, force: true, maxRetries: 8, retryDelay: 50 });
  }
});

test("reports a missing binary clearly", async () => {
  const error = await run(process.execPath, [launcher], {
    env: {
      ...process.env,
      ONEC_FORM_TOOL_BINARY: path.join(os.tmpdir(), "definitely-missing-onec-form-tool-binary"),
    },
  }).then(
    () => null,
    (problem) => problem,
  );
  assert.ok(error, "ожидался ненулевой код возврата");
  assert.equal(error.code, 1);
  assert.match(error.stderr, /onec-form-tool: не удалось запустить/);
});

test(
  "maps child signals to POSIX exit codes",
  { skip: process.platform === "win32" ? "POSIX only (Node не передаёт signal на Windows)" : false },
  async () => {
    for (const [signal, expected] of [
      ["SIGINT", 130],
      ["SIGTERM", 143],
      ["SIGHUP", 129],
      ["SIGQUIT", 131],
      ["SIGABRT", 134],
      ["SIGKILL", 137],
    ]) {
      const child = spawn(
        process.execPath,
        [launcher, "-e", `setTimeout(() => process.kill(process.pid, "${signal}"), 50)`],
        {
          env: { ...process.env, ONEC_FORM_TOOL_BINARY: process.execPath },
          stdio: "ignore",
        },
      );
      const code = await new Promise((resolve) => child.on("exit", (code) => resolve(code)));
      assert.equal(code, expected, `${signal} должен давать ${expected}, получено ${code}`);
    }
  },
);

test(
  "forwards repeated signals while the child is still alive",
  {
    skip: process.platform === "win32" ? "POSIX only (Node не передаёт signal на Windows)" : false,
    timeout: 15000,
  },
  async () => {
    // Ребёнок ловит первый SIGTERM, ждёт второй и выходит с кодом 42:
    // launcher обязан переслать оба сигнала (не глушить повтор по child.killed).
    const script = [
      '"use strict";',
      "let count = 0;",
      'process.on("SIGTERM", () => {',
      "  count += 1;",
      '  if (count === 1) { process.stdout.write("first\\n"); return; }',
      "  process.exit(42);",
      "});",
      "setTimeout(() => process.exit(99), 8000);",
      'process.stdout.write("ready\\n");',
    ].join("\n");
    const child = spawn(process.execPath, [launcher, "-e", script], {
      env: { ...process.env, ONEC_FORM_TOOL_BINARY: process.execPath },
      stdio: ["ignore", "pipe", "pipe"],
    });
    let output = "";
    child.stdout.setEncoding("utf8");
    child.stdout.on("data", (chunk) => {
      output += chunk;
    });
    const waitFor = (marker) =>
      new Promise((resolve, reject) => {
        const started = Date.now();
        const timer = setInterval(() => {
          if (output.includes(marker)) {
            clearInterval(timer);
            resolve();
          } else if (Date.now() - started > 5000) {
            clearInterval(timer);
            reject(new Error(`не дождались "${marker}" (вывод: ${JSON.stringify(output)})`));
          }
        }, 10);
      });
    const exit = new Promise((resolve) => child.on("exit", (code) => resolve(code)));
    try {
      await waitFor("ready");
      child.kill("SIGTERM");
      await waitFor("first");
      child.kill("SIGTERM");
      assert.equal(await exit, 42, "оба сигнала должны дойти до дочернего процесса");
    } finally {
      child.kill("SIGKILL");
    }
  },
);
