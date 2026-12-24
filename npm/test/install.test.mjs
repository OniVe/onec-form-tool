import { afterEach, beforeEach, test } from "node:test";
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import fsp from "node:fs/promises";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { promisify } from "node:util";
import { fileURLToPath } from "node:url";

const run = promisify(execFile);
const here = path.dirname(fileURLToPath(import.meta.url));
const npmDir = path.resolve(here, "..");
const installScript = path.join(npmDir, "scripts", "install.js");

const ENV_KEYS = [
  "ONEC_FORM_TOOL_SKIP_DOWNLOAD",
  "ONEC_FORM_TOOL_BINARY",
  "ONEC_FORM_TOOL_DOWNLOAD_BASE",
  "HOME",
  "USERPROFILE",
];
let savedEnv;
let fakeHome;

beforeEach(async () => {
  savedEnv = {};
  for (const key of ENV_KEYS) {
    savedEnv[key] = process.env[key];
  }
  fakeHome = await fsp.mkdtemp(path.join(os.tmpdir(), "onec-form-tool-install-"));
});

afterEach(async () => {
  for (const key of ENV_KEYS) {
    if (savedEnv[key] === undefined) {
      delete process.env[key];
    } else {
      process.env[key] = savedEnv[key];
    }
  }
  if (fakeHome) {
    await fsp.rm(fakeHome, { recursive: true, force: true });
  }
});

async function unreachableBaseUrl() {
  const server = http.createServer();
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const { port } = server.address();
  await new Promise((resolve) => server.close(resolve));
  return `http://127.0.0.1:${port}`;
}

async function runInstall(extraEnv) {
  const env = { ...process.env, HOME: fakeHome, USERPROFILE: fakeHome };
  for (const key of ["ONEC_FORM_TOOL_SKIP_DOWNLOAD", "ONEC_FORM_TOOL_BINARY", "ONEC_FORM_TOOL_DOWNLOAD_BASE"]) {
    delete env[key];
  }
  Object.assign(env, extraEnv);
  try {
    const { stdout, stderr } = await run(process.execPath, [installScript], {
      cwd: npmDir,
      env,
      windowsHide: true,
    });
    return { code: 0, stdout, stderr };
  } catch (error) {
    return { code: error.code, stdout: error.stdout ?? "", stderr: error.stderr ?? "" };
  }
}

test("install skips the download when ONEC_FORM_TOOL_SKIP_DOWNLOAD=1", async () => {
  const result = await runInstall({
    ONEC_FORM_TOOL_SKIP_DOWNLOAD: "1",
    ONEC_FORM_TOOL_DOWNLOAD_BASE: await unreachableBaseUrl(),
  });
  assert.equal(result.code, 0);
  assert.match(result.stderr, /скачивание бинарника пропущено/);
  assert.equal(result.stdout, "");
  await assert.rejects(fsp.stat(path.join(fakeHome, ".onec-form-tool")), /ENOENT/);
});

test("install skips the download when ONEC_FORM_TOOL_BINARY is set", async () => {
  const result = await runInstall({
    ONEC_FORM_TOOL_BINARY: path.join(fakeHome, "custom-binary"),
    ONEC_FORM_TOOL_DOWNLOAD_BASE: await unreachableBaseUrl(),
  });
  assert.equal(result.code, 0);
  assert.match(result.stderr, /скачивание бинарника пропущено/);
  await assert.rejects(fsp.stat(path.join(fakeHome, ".onec-form-tool")), /ENOENT/);
});

test("only ONEC_FORM_TOOL_SKIP_DOWNLOAD=1 skips: 0 and false attempt the download", async () => {
  const base = await unreachableBaseUrl();
  for (const value of ["0", "false"]) {
    const result = await runInstall({
      ONEC_FORM_TOOL_SKIP_DOWNLOAD: value,
      ONEC_FORM_TOOL_DOWNLOAD_BASE: base,
    });
    assert.equal(result.code, 0, `rc должен остаться 0 при SKIP_DOWNLOAD=${value}`);
    assert.doesNotMatch(
      result.stderr,
      /скачивание бинарника пропущено/,
      `SKIP_DOWNLOAD=${value} не должен считаться пропуском`,
    );
    assert.match(result.stderr, /не удалось скачать бинарник при установке/);
  }
});

test("install failure with an unreachable mirror is non-fatal", async () => {
  const result = await runInstall({
    ONEC_FORM_TOOL_DOWNLOAD_BASE: await unreachableBaseUrl(),
  });
  assert.equal(result.code, 0, "недоступное зеркало не должно валить установку");
  assert.equal(result.stdout, "");
  assert.match(result.stderr, /не удалось скачать бинарник при установке/);
  assert.match(result.stderr, /повторю при первом запуске/);
  assert.match(result.stderr, /ONEC_FORM_TOOL_BINARY/);
  await assert.rejects(fsp.stat(path.join(fakeHome, ".onec-form-tool")), /ENOENT/);
});
