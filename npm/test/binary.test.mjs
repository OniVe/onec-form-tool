import { afterEach, beforeEach, test } from "node:test";
import assert from "node:assert/strict";
import crypto from "node:crypto";
import fsp from "node:fs/promises";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const binary = (
  await import(pathToFileURL(path.join(here, "..", "lib", "binary.js")))
).default;
const pkg = JSON.parse(await fsp.readFile(path.join(here, "..", "package.json"), "utf8"));
const vendorDir = path.resolve(here, "..", "vendor");
const version = binary.releaseTag().slice(1);

const ENV_KEYS = [
  "ONEC_FORM_TOOL_BINARY",
  "ONEC_FORM_TOOL_DOWNLOAD_BASE",
  "HOME",
  "USERPROFILE",
];
let savedEnv;
let fakeHome;

function startServer(routes) {
  let requests = 0;
  const server = http.createServer((request, response) => {
    requests += 1;
    const handler = routes[request.url];
    if (!handler) {
      response.writeHead(404, { "content-type": "text/plain" });
      response.end("not found");
      return;
    }
    if (typeof handler === "function") {
      handler(request, response);
      return;
    }
    const { body, status = 200 } = handler;
    response.writeHead(status, { "content-type": "application/octet-stream" });
    response.end(body);
  });
  return new Promise((resolve) => {
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      resolve({
        url: `http://127.0.0.1:${port}`,
        requests: () => requests,
        close: () => new Promise((done) => server.close(done)),
      });
    });
  });
}

beforeEach(async () => {
  savedEnv = {};
  for (const key of ENV_KEYS) {
    savedEnv[key] = process.env[key];
  }
  delete process.env.ONEC_FORM_TOOL_BINARY;
  delete process.env.ONEC_FORM_TOOL_DOWNLOAD_BASE;
  // Изолируем кэш ~/.onec-form-tool от реального домашнего каталога.
  fakeHome = await fsp.mkdtemp(path.join(os.tmpdir(), "onec-form-tool-home-"));
  process.env.HOME = fakeHome;
  process.env.USERPROFILE = fakeHome;
  await fsp.rm(vendorDir, { recursive: true, force: true });
});

afterEach(async () => {
  for (const key of ENV_KEYS) {
    if (savedEnv[key] === undefined) {
      delete process.env[key];
    } else {
      process.env[key] = savedEnv[key];
    }
  }
  await fsp.rm(vendorDir, { recursive: true, force: true });
  if (fakeHome) {
    await fsp.rm(fakeHome, { recursive: true, force: true });
  }
});

test("resolves supported platforms and asset names", () => {
  assert.equal(version, pkg.version);
  assert.equal(binary.releaseTag(), `v${pkg.version}`);
  assert.equal(
    binary.resolveTarget({ platform: "win32", arch: "x64" }).asset(version),
    `onec-form-tool-${version}-win-x64.exe`,
  );
  assert.equal(binary.resolveTarget({ platform: "win32", arch: "x64" }).binary, "onec-form-tool.exe");
  assert.equal(binary.resolveTarget({ platform: "win32", arch: "x64" }).key, "win-x64");
  assert.equal(
    binary.resolveTarget({ platform: "win32", arch: "arm64" }).asset(version),
    `onec-form-tool-${version}-win-arm64.exe`,
  );
  assert.equal(
    binary.resolveTarget({ platform: "win32", arch: "arm64" }).binary,
    "onec-form-tool.exe",
  );
  assert.equal(binary.resolveTarget({ platform: "win32", arch: "arm64" }).key, "win-arm64");
  assert.equal(
    binary.resolveTarget({ platform: "linux", arch: "x64", libc: "gnu" }).asset(version),
    `onec-form-tool-${version}-linux-x64`,
  );
  assert.equal(binary.resolveTarget({ platform: "linux", arch: "x64", libc: "gnu" }).key, "linux-x64");
  assert.equal(
    binary.resolveTarget({ platform: "linux", arch: "x64", libc: "gnu" }).binary,
    "onec-form-tool",
  );
  assert.equal(
    binary.resolveTarget({ platform: "linux", arch: "x64", libc: "musl" }).asset(version),
    `onec-form-tool-${version}-linux-musl-x64`,
  );
  assert.equal(
    binary.resolveTarget({ platform: "linux", arch: "x64", libc: "musl" }).key,
    "linux-musl-x64",
  );
  assert.equal(
    binary.resolveTarget({ platform: "linux", arch: "arm64", libc: "gnu" }).asset(version),
    `onec-form-tool-${version}-linux-arm64`,
  );
  assert.equal(binary.resolveTarget({ platform: "linux", arch: "arm64" }).key, "linux-arm64");
  assert.equal(
    binary.resolveTarget({ platform: "darwin", arch: "arm64" }).asset(version),
    `onec-form-tool-${version}-osx-arm64`,
  );
  assert.equal(binary.resolveTarget({ platform: "darwin", arch: "arm64" }).key, "osx-arm64");
  assert.equal(
    binary.resolveTarget({ platform: "darwin", arch: "arm64" }).binary,
    "onec-form-tool",
  );
  assert.equal(
    binary.resolveTarget({ platform: "darwin", arch: "x64" }).asset(version),
    `onec-form-tool-${version}-osx-x64`,
  );
  assert.equal(binary.resolveTarget({ platform: "darwin", arch: "x64" }).key, "osx-x64");
  assert.equal(binary.resolveTarget({ platform: "freebsd", arch: "x64" }), null);
  assert.equal(binary.resolveTarget({ platform: "linux", arch: "ia32" }), null);
});

test("detects the libc flavor", () => {
  assert.equal(binary.detectLibc({ header: { glibcVersionRuntime: "2.39" } }), "gnu");
  assert.equal(binary.detectLibc({ header: {} }), "musl");
  assert.equal(binary.detectLibc(null), "musl");
});

test("parses sha256 files", () => {
  const hash = "a".repeat(64);
  assert.equal(binary.parseChecksum(`${hash}  onec-form-tool-${version}-linux-x64\n`), hash);
  assert.equal(binary.parseChecksum(`${hash.toUpperCase()} *file`), hash);
  assert.throws(() => binary.parseChecksum("no hash here"), /контрольной суммы/);
  assert.throws(() => binary.parseChecksum("a".repeat(63)), /контрольной суммы/);
});

test("builds release URLs and honours the download mirror", () => {
  assert.equal(
    binary.downloadBaseUrl(),
    `https://github.com/OniVe/onec-form-tool/releases/download/v${pkg.version}`,
  );
  process.env.ONEC_FORM_TOOL_DOWNLOAD_BASE = "http://127.0.0.1:9999/mirror///";
  assert.equal(binary.downloadBaseUrl(), "http://127.0.0.1:9999/mirror");
});

test("downloads and verifies the binary for the current platform", async () => {
  const target = binary.resolveTarget();
  assert.ok(target, "тестовое окружение должно быть одной из поддерживаемых платформ");
  const assetName = target.asset(version);
  const payload = crypto.randomBytes(2048);
  const checksum = crypto.createHash("sha256").update(payload).digest("hex");
  const server = await startServer({
    [`/${assetName}`]: { body: payload },
    [`/${assetName}.sha256`]: { body: `${checksum}  ${assetName}\n` },
  });
  process.env.ONEC_FORM_TOOL_DOWNLOAD_BASE = server.url;
  try {
    const location = await binary.ensureBinary();
    assert.equal(location, path.join(vendorDir, target.key, target.binary));
    assert.deepEqual(await fsp.readFile(location), payload);
    assert.equal(
      binary.parseChecksum(await fsp.readFile(`${location}.sha256`, "utf8")),
      checksum,
    );
    assert.deepEqual(
      (await fsp.readdir(path.dirname(location))).sort(),
      [target.binary, `${target.binary}.sha256`].sort(),
    );
    if (process.platform !== "win32") {
      assert.notEqual((await fsp.stat(location)).mode & 0o111, 0, "бинарник должен быть исполняемым");
    }
  } finally {
    delete process.env.ONEC_FORM_TOOL_DOWNLOAD_BASE;
    await server.close();
  }
});

test("trusts a verified local copy and heals a corrupted one", async () => {
  const target = binary.resolveTarget();
  assert.ok(target, "тестовое окружение должно быть одной из поддерживаемых платформ");
  const assetName = target.asset(version);
  const payload = crypto.randomBytes(2048);
  const checksum = crypto.createHash("sha256").update(payload).digest("hex");
  const server = await startServer({
    [`/${assetName}`]: { body: payload },
    [`/${assetName}.sha256`]: { body: `${checksum}  ${assetName}\n` },
  });
  process.env.ONEC_FORM_TOOL_DOWNLOAD_BASE = server.url;
  try {
    const first = await binary.ensureBinary();
    const afterFirst = server.requests();
    const second = await binary.ensureBinary();
    assert.equal(second, first, "повторный запуск использует тот же файл");
    assert.equal(server.requests(), afterFirst, "валидный кэш не перекачивается");

    await fsp.writeFile(first, "corrupted");
    const healed = await binary.ensureBinary();
    assert.equal(healed, first);
    assert.deepEqual(await fsp.readFile(healed), payload, "битый файл перекачивается");
    assert.ok(server.requests() > afterFirst, "self-heal ходит в сеть");

    const afterHeal = server.requests();
    await fsp.writeFile(`${first}.sha256`, "not a checksum\n");
    const healedSidecar = await binary.ensureBinary();
    assert.equal(healedSidecar, first);
    assert.deepEqual(await fsp.readFile(healedSidecar), payload, "битый сайдкар перекачивает файл");
    assert.ok(server.requests() > afterHeal, "self-heal по сайдкар-хэшу ходит в сеть");
  } finally {
    delete process.env.ONEC_FORM_TOOL_DOWNLOAD_BASE;
    await server.close();
  }
});

test("uses a verified cache copy without downloading", async () => {
  const target = binary.resolveTarget();
  assert.ok(target, "тестовое окружение должно быть одной из поддерживаемых платформ");
  const payload = crypto.randomBytes(1024);
  const checksum = crypto.createHash("sha256").update(payload).digest("hex");
  const cached = path.join(
    fakeHome,
    ".onec-form-tool",
    version,
    target.key,
    target.binary,
  );
  await fsp.mkdir(path.dirname(cached), { recursive: true });
  await fsp.writeFile(cached, payload);
  await fsp.writeFile(`${cached}.sha256`, `${checksum}  ${target.binary}\n`);

  const server = await startServer({});
  process.env.ONEC_FORM_TOOL_DOWNLOAD_BASE = server.url;
  try {
    const location = await binary.ensureBinary();
    assert.equal(location, cached);
    assert.equal(server.requests(), 0, "валидный кэш не должен ходить в сеть");
  } finally {
    delete process.env.ONEC_FORM_TOOL_DOWNLOAD_BASE;
    await server.close();
  }
});

test("honours the ONEC_FORM_TOOL_BINARY override without downloading", async () => {
  const custom = path.join(fakeHome, "my-onec-form-tool");
  process.env.ONEC_FORM_TOOL_BINARY = custom;
  const server = await startServer({});
  process.env.ONEC_FORM_TOOL_DOWNLOAD_BASE = server.url;
  try {
    assert.equal(await binary.ensureBinary(), custom);
    assert.equal(server.requests(), 0, "override не должен скачивать бинарник");
  } finally {
    delete process.env.ONEC_FORM_TOOL_DOWNLOAD_BASE;
    await server.close();
  }
});

test("fails closed on checksum mismatch", async () => {
  const target = binary.resolveTarget();
  assert.ok(target, "тестовое окружение должно быть одной из поддерживаемых платформ");
  const assetName = target.asset(version);
  const payload = crypto.randomBytes(256);
  const wrong = crypto.randomBytes(256);
  const server = await startServer({
    [`/${assetName}`]: { body: payload },
    [`/${assetName}.sha256`]: {
      body: `${crypto.createHash("sha256").update(wrong).digest("hex")}  ${assetName}\n`,
    },
  });
  process.env.ONEC_FORM_TOOL_DOWNLOAD_BASE = server.url;
  try {
    await assert.rejects(binary.ensureBinary(), /sha256 не совпал/);
    await assert.rejects(
      fsp.stat(path.join(vendorDir, target.key, target.binary)),
      /ENOENT/,
      "бинарник с неверным sha256 не должен записываться",
    );
  } finally {
    delete process.env.ONEC_FORM_TOOL_DOWNLOAD_BASE;
    await server.close();
  }
});

test("reports missing release assets", async () => {
  const server = await startServer({});
  process.env.ONEC_FORM_TOOL_DOWNLOAD_BASE = server.url;
  try {
    await assert.rejects(binary.ensureBinary(), /HTTP 404/);
  } finally {
    delete process.env.ONEC_FORM_TOOL_DOWNLOAD_BASE;
    await server.close();
  }
});

test("reports unsupported platforms", async () => {
  const error = await binary
    .ensureBinary({ platform: "freebsd", arch: "x64" })
    .then(() => null, (problem) => problem);
  assert.ok(error, "ожидалась ошибка для неподдерживаемой платформы");
  assert.match(error.message, /не поддерживается/);
  assert.match(error.message, /Windows x64\/arm64/);
  assert.match(error.message, /ONEC_FORM_TOOL_BINARY/);
});

test("matches .github/platforms.json platform keys and release asset names", async () => {
  const platformsFile = path.resolve(here, "..", "..", ".github", "platforms.json");
  const platforms = JSON.parse(await fsp.readFile(platformsFile, "utf8"));
  assert.equal(platforms.length, 7, "ожидается 7 платформ в .github/platforms.json");
  const inputs = {
    "win-x64": { platform: "win32", arch: "x64" },
    "win-arm64": { platform: "win32", arch: "arm64" },
    "linux-x64": { platform: "linux", arch: "x64", libc: "gnu" },
    "linux-musl-x64": { platform: "linux", arch: "x64", libc: "musl" },
    "linux-arm64": { platform: "linux", arch: "arm64" },
    "osx-arm64": { platform: "darwin", arch: "arm64" },
    "osx-x64": { platform: "darwin", arch: "x64" },
  };
  const seen = new Set();
  for (const entry of platforms) {
    const input = inputs[entry.key];
    assert.ok(input, `нет resolveTarget-входа для платформы ${entry.key}`);
    const target = binary.resolveTarget(input);
    assert.ok(target, `resolveTarget вернул null для ${entry.key}`);
    assert.equal(target.key, entry.key);
    const raw = entry.raw || "";
    assert.equal(target.asset(version), `onec-form-tool-${version}-${entry.key}${raw}`);
    assert.equal(target.binary.endsWith(".exe"), raw === ".exe");
    seen.add(entry.key);
  }
  assert.deepEqual([...seen].sort(), Object.keys(inputs).sort());
});

test("writableDestination prefers vendor and falls back to cache", async () => {
  const temp = await fsp.mkdtemp(path.join(os.tmpdir(), "onec-form-tool-dest-"));
  try {
    const vendor = path.join(temp, "pkg", "vendor", "key", "bin");
    const cache = path.join(temp, "home", ".onec-form-tool", version, "key", "bin");
    assert.equal(await binary.writableDestination(vendor, cache), vendor);
    assert.ok((await fsp.stat(path.dirname(vendor))).isDirectory());

    const blocker = path.join(temp, "blocked");
    await fsp.writeFile(blocker, "not a directory");
    const blockedVendor = path.join(blocker, "vendor", "key", "bin");
    const fallbackCache = path.join(temp, "home2", ".onec-form-tool", version, "key", "bin");
    assert.equal(await binary.writableDestination(blockedVendor, fallbackCache), fallbackCache);
    assert.ok((await fsp.stat(path.dirname(fallbackCache))).isDirectory());
  } finally {
    await fsp.rm(temp, { recursive: true, force: true });
  }
});

test("falls back to the user cache when the vendor path is unavailable", async () => {
  const target = binary.resolveTarget();
  assert.ok(target, "тестовое окружение должно быть одной из поддерживаемых платформ");
  const assetName = target.asset(version);
  const payload = crypto.randomBytes(512);
  const checksum = crypto.createHash("sha256").update(payload).digest("hex");
  const server = await startServer({
    [`/${assetName}`]: { body: payload },
    [`/${assetName}.sha256`]: { body: `${checksum}  ${assetName}\n` },
  });
  process.env.ONEC_FORM_TOOL_DOWNLOAD_BASE = server.url;
  try {
    // vendor как файл: каталог vendor/<key>/ создать нельзя → должен выбраться кэш.
    await fsp.writeFile(vendorDir, "not a directory");
    const location = await binary.ensureBinary();
    const expected = path.join(fakeHome, ".onec-form-tool", version, target.key, target.binary);
    assert.equal(location, expected);
    assert.deepEqual(await fsp.readFile(location), payload);
    assert.equal(binary.parseChecksum(await fsp.readFile(`${location}.sha256`, "utf8")), checksum);
  } finally {
    delete process.env.ONEC_FORM_TOOL_DOWNLOAD_BASE;
    await server.close();
    await fsp.rm(vendorDir, { recursive: true, force: true });
  }
});

test("treats HTTP 429 as retryable and keeps other 4xx non-retryable", async () => {
  const server = await startServer({
    "/retry": (request, response) => {
      if (requestsFor(server) === 1) {
        response.writeHead(429, { "content-type": "text/plain" });
        response.end("slow down");
      } else {
        response.writeHead(200, { "content-type": "application/octet-stream" });
        response.end("ok");
      }
    },
  });
  function requestsFor(srv) {
    return srv.requests();
  }
  try {
    const payload = await binary.fetchChecked(`${server.url}/retry`, 5000);
    assert.equal(payload.toString(), "ok");
    assert.equal(server.requests(), 2, "429 должен повторяться до успеха");
    await assert.rejects(binary.fetchChecked(`${server.url}/missing`, 5000), /HTTP 404/);
    assert.equal(server.requests(), 3, "404 не должен повторяться");
  } finally {
    await server.close();
  }
});

test("fails closed when the download exceeds the size limit", async () => {
  assert.equal(binary.MAX_DOWNLOAD_BYTES, 256 * 1024 * 1024);
  const body = Buffer.alloc(64, 7);
  const server = await startServer({
    "/declared": (request, response) => {
      response.writeHead(200, { "content-length": body.length });
      response.end(body);
    },
    "/chunked": (request, response) => {
      response.writeHead(200, { "transfer-encoding": "chunked" });
      response.write(body.subarray(0, 32));
      response.end(body.subarray(32));
    },
  });
  try {
    await assert.rejects(
      binary.fetchChecked(`${server.url}/declared`, 5000, { maxBytes: 16 }),
      /слишком большой/,
    );
    await assert.rejects(
      binary.fetchChecked(`${server.url}/chunked`, 5000, { maxBytes: 16 }),
      /слишком большой/,
    );
    assert.equal(server.requests(), 2, "превышение лимита не должно повторяться");
  } finally {
    await server.close();
  }
});

test("warns about insecure non-local http mirrors", () => {
  assert.match(
    binary.insecureMirrorWarning("http://mirror.example.com/base"),
    /незащищённому каналу/,
  );
  assert.equal(binary.insecureMirrorWarning("https://mirror.example.com/base"), null);
  assert.equal(binary.insecureMirrorWarning("http://127.0.0.1:8080/mirror"), null);
  assert.equal(binary.insecureMirrorWarning("http://localhost:8080"), null);
  assert.equal(binary.insecureMirrorWarning("http://[::1]:8080"), null);
});

test("Windows rename conflict returns the valid destination", async () => {
  const temp = await fsp.mkdtemp(path.join(os.tmpdir(), "onec-form-tool-place-"));
  try {
    const destination = path.join(temp, "vendor", "key", "onec-form-tool.exe");
    const payload = Buffer.from("valid binary payload");
    const checksum = crypto.createHash("sha256").update(payload).digest("hex");
    await fsp.mkdir(path.dirname(destination), { recursive: true });
    await fsp.writeFile(destination, payload);
    await fsp.writeFile(`${destination}.sha256`, "stale sidecar\n");

    const conflict = async (from, to) => {
      if (to === destination) {
        const error = new Error("busy");
        error.code = "EPERM";
        throw error;
      }
      await fsp.rename(from, to);
    };
    const result = await binary.placeBinary({
      destination,
      payload,
      checksum,
      platform: "win32",
      rename: conflict,
    });
    assert.equal(result, destination);
    assert.deepEqual(await fsp.readFile(destination), payload);
    assert.equal(binary.parseChecksum(await fsp.readFile(`${destination}.sha256`, "utf8")), checksum);
    assert.deepEqual(
      (await fsp.readdir(path.dirname(destination))).sort(),
      ["onec-form-tool.exe", "onec-form-tool.exe.sha256"].sort(),
      "временный файл должен быть удалён",
    );
  } finally {
    await fsp.rm(temp, { recursive: true, force: true });
  }
});

test("Windows rename conflict picks a unique sibling when destination differs", async () => {
  const temp = await fsp.mkdtemp(path.join(os.tmpdir(), "onec-form-tool-place-"));
  try {
    const directory = path.join(temp, "vendor", "key");
    const destination = path.join(directory, "onec-form-tool.exe");
    const payload = Buffer.from("fresh binary payload");
    const checksum = crypto.createHash("sha256").update(payload).digest("hex");
    await fsp.mkdir(directory, { recursive: true });
    await fsp.writeFile(destination, "other bytes");

    const conflict = async (from, to) => {
      if (to === destination) {
        const error = new Error("busy");
        error.code = "EBUSY";
        throw error;
      }
      await fsp.rename(from, to);
    };
    const result = await binary.placeBinary({
      destination,
      payload,
      checksum,
      platform: "win32",
      rename: conflict,
    });
    assert.notEqual(result, destination);
    assert.equal(path.dirname(result), directory);
    assert.match(path.basename(result), /^onec-form-tool\.\d+\.[0-9a-f]{8}\.exe$/);
    assert.deepEqual(await fsp.readFile(result), payload);
    assert.equal(binary.parseChecksum(await fsp.readFile(`${result}.sha256`, "utf8")), checksum);
    assert.equal(await fsp.readFile(destination, "utf8"), "other bytes");
    assert.deepEqual(
      (await fsp.readdir(directory)).sort(),
      [
        "onec-form-tool.exe",
        path.basename(result),
        `${path.basename(result)}.sha256`,
      ].sort(),
    );
  } finally {
    await fsp.rm(temp, { recursive: true, force: true });
  }
});

test("placeBinary rejects conflicts outside Windows and non-conflict errors", async () => {
  const temp = await fsp.mkdtemp(path.join(os.tmpdir(), "onec-form-tool-place-"));
  try {
    const directory = path.join(temp, "vendor", "key");
    const destination = path.join(directory, "onec-form-tool");
    const payload = Buffer.from("normal payload");
    const checksum = crypto.createHash("sha256").update(payload).digest("hex");

    assert.equal(await binary.placeBinary({ destination, payload, checksum }), destination);
    assert.deepEqual(await fsp.readFile(destination), payload);
    assert.equal(binary.parseChecksum(await fsp.readFile(`${destination}.sha256`, "utf8")), checksum);
    if (process.platform !== "win32") {
      assert.notEqual((await fsp.stat(destination)).mode & 0o111, 0);
    }

    await fsp.writeFile(destination, "old");
    const conflict = async () => {
      const error = new Error("busy");
      error.code = "EPERM";
      throw error;
    };
    await assert.rejects(
      binary.placeBinary({ destination, payload, checksum, platform: "linux", rename: conflict }),
      /busy/,
    );
    assert.equal(await fsp.readFile(destination, "utf8"), "old");

    const broken = async () => {
      const error = new Error("cross-device");
      error.code = "EXDEV";
      throw error;
    };
    await assert.rejects(
      binary.placeBinary({ destination, payload, checksum, platform: "win32", rename: broken }),
      /cross-device/,
    );
    const leftovers = (await fsp.readdir(directory)).filter((name) => name.includes(".tmp-"));
    assert.deepEqual(leftovers, []);
  } finally {
    await fsp.rm(temp, { recursive: true, force: true });
  }
});
