import { afterEach, beforeEach, test } from "node:test";
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import crypto from "node:crypto";
import fsp from "node:fs/promises";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { createRequire } from "node:module";
import { promisify } from "node:util";
import { fileURLToPath } from "node:url";

const run = promisify(execFile);
const here = path.dirname(fileURLToPath(import.meta.url));
const npmDir = path.resolve(here, "..");
const installScript = path.join(npmDir, "scripts", "install.js");
const binary = createRequire(import.meta.url)("../lib/binary.js");
const pkg = JSON.parse(await fsp.readFile(path.join(npmDir, "package.json"), "utf8"));
const version = pkg.version;

const ENV_KEYS = [
  "ONEC_FORM_TOOL_SKIP_DOWNLOAD",
  "ONEC_FORM_TOOL_BINARY",
  "ONEC_FORM_TOOL_DOWNLOAD_BASE",
  "ONEC_FORM_TOOL_VENDOR_ROOT",
  "HOME",
  "USERPROFILE",
];
let savedEnv;
let fakeHome;
let fakeVendorRoot;

beforeEach(async () => {
  savedEnv = {};
  for (const key of ENV_KEYS) {
    savedEnv[key] = process.env[key];
  }
  fakeHome = await fsp.mkdtemp(path.join(os.tmpdir(), "onec-form-tool-install-home-"));
  fakeVendorRoot = await fsp.mkdtemp(path.join(os.tmpdir(), "onec-form-tool-install-vendor-"));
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
    await fsp.rm(fakeHome, { recursive: true, force: true, maxRetries: 8, retryDelay: 50 });
  }
  if (fakeVendorRoot) {
    await fsp.rm(fakeVendorRoot, { recursive: true, force: true, maxRetries: 8, retryDelay: 50 });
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
  for (const key of [
    "ONEC_FORM_TOOL_SKIP_DOWNLOAD",
    "ONEC_FORM_TOOL_BINARY",
    "ONEC_FORM_TOOL_DOWNLOAD_BASE",
    "ONEC_FORM_TOOL_VENDOR_ROOT",
  ]) {
    delete env[key];
  }
  env.ONEC_FORM_TOOL_VENDOR_ROOT = fakeVendorRoot;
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

async function assertNoLocalInstallArtifacts() {
  assert.deepEqual(
    await fsp.readdir(fakeVendorRoot),
    [],
    "temp vendor не должен содержать пустых каталогов после ошибки/пропуска",
  );
  await assert.rejects(fsp.stat(path.join(fakeHome, ".onec-form-tool")), /ENOENT/);
}

test("install skips the download when ONEC_FORM_TOOL_SKIP_DOWNLOAD=1", async () => {
  const result = await runInstall({
    ONEC_FORM_TOOL_SKIP_DOWNLOAD: "1",
    ONEC_FORM_TOOL_DOWNLOAD_BASE: await unreachableBaseUrl(),
  });
  assert.equal(result.code, 0);
  assert.match(result.stderr, /скачивание бинарника пропущено/);
  assert.equal(result.stdout, "");
  await assertNoLocalInstallArtifacts();
});

test("install skips the download when ONEC_FORM_TOOL_BINARY is set", async () => {
  const result = await runInstall({
    ONEC_FORM_TOOL_BINARY: path.join(fakeHome, "custom-binary"),
    ONEC_FORM_TOOL_DOWNLOAD_BASE: await unreachableBaseUrl(),
  });
  assert.equal(result.code, 0);
  assert.match(result.stderr, /скачивание бинарника пропущено/);
  await assertNoLocalInstallArtifacts();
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
    await assertNoLocalInstallArtifacts();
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
  await assertNoLocalInstallArtifacts();
});

test("install downloads into ONEC_FORM_TOOL_VENDOR_ROOT (isolated temp vendor)", async () => {
  const target = binary.resolveTarget();
  assert.ok(target, "тестовое окружение должно быть одной из поддерживаемых платформ");
  const assetName = target.asset(version);
  const payload = crypto.randomBytes(1024);
  const checksum = crypto.createHash("sha256").update(payload).digest("hex");
  let requests = 0;
  const server = http.createServer((request, response) => {
    requests += 1;
    if (request.url === `/${assetName}`) {
      response.writeHead(200, { "content-type": "application/octet-stream" });
      response.end(payload);
      return;
    }
    if (request.url === `/${assetName}.sha256`) {
      response.writeHead(200, { "content-type": "text/plain" });
      response.end(`${checksum}  ${assetName}\n`);
      return;
    }
    response.writeHead(404, { "content-type": "text/plain" });
    response.end("not found");
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const { port } = server.address();
  try {
    const result = await runInstall({
      ONEC_FORM_TOOL_DOWNLOAD_BASE: `http://127.0.0.1:${port}`,
    });
    assert.equal(result.code, 0);
    const expected = path.join(fakeVendorRoot, target.key, target.binary);
    assert.match(result.stderr, /бинарник готов:/);
    assert.ok(
      result.stderr.includes(expected),
      `install должен писать в temp vendor ${expected}, stderr: ${result.stderr}`,
    );
    assert.deepEqual(await fsp.readFile(expected), payload);
    assert.equal(binary.parseChecksum(await fsp.readFile(`${expected}.sha256`, "utf8")), checksum);
    assert.ok(requests >= 2, "install должен скачать .sha256 и бинарник");
  } finally {
    await new Promise((resolve) => server.close(resolve));
  }
});
