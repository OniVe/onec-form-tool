"use strict";

const crypto = require("node:crypto");
const fs = require("node:fs");
const fsp = require("node:fs/promises");
const os = require("node:os");
const path = require("node:path");

const PACKAGE = require("../package.json");

/** GitHub repo that hosts the release assets. */
const REPO = "OniVe/onec-form-tool";

const DOWNLOAD_TIMEOUT_MS = 120_000;
const CHECKSUM_TIMEOUT_MS = 30_000;
const ATTEMPTS = 3;
const MAX_DOWNLOAD_BYTES = 256 * 1024 * 1024;
const RENAME_CONFLICT_CODES = new Set(["EPERM", "EACCES", "EBUSY", "EEXIST"]);

const SUPPORTED = "Windows x64/arm64, Linux x64 (gnu/musl), Linux arm64, macOS arm64/x64";

/** Linux x64 поставляется в двух вариантах libc; остальные — по platform-arch. */
function detectLibc(report) {
  let value = report;
  if (value === undefined) {
    value = process.report && typeof process.report.getReport === "function"
      ? process.report.getReport()
      : null;
  }
  const header = value && value.header ? value.header : {};
  return header.glibcVersionRuntime ? "gnu" : "musl";
}

/**
 * Цель загрузки для платформы: `{ key, asset(version), binary }`
 * или `null` для неподдерживаемой платформы.
 */
function resolveTarget({ platform = process.platform, arch = process.arch, libc } = {}) {
  const key = `${platform}-${arch}`;
  switch (key) {
    case "win32-x64":
      return {
        key: "win-x64",
        asset: (version) => `onec-form-tool-${version}-win-x64.exe`,
        binary: "onec-form-tool.exe",
      };
    case "win32-arm64":
      return {
        key: "win-arm64",
        asset: (version) => `onec-form-tool-${version}-win-arm64.exe`,
        binary: "onec-form-tool.exe",
      };
    case "linux-x64": {
      const flavor = libc === undefined ? detectLibc() : libc;
      return flavor === "musl"
        ? {
            key: "linux-musl-x64",
            asset: (version) => `onec-form-tool-${version}-linux-musl-x64`,
            binary: "onec-form-tool",
          }
        : {
            key: "linux-x64",
            asset: (version) => `onec-form-tool-${version}-linux-x64`,
            binary: "onec-form-tool",
          };
    }
    case "linux-arm64":
      return {
        key,
        asset: (version) => `onec-form-tool-${version}-linux-arm64`,
        binary: "onec-form-tool",
      };
    case "darwin-arm64":
      return {
        key: "osx-arm64",
        asset: (version) => `onec-form-tool-${version}-osx-arm64`,
        binary: "onec-form-tool",
      };
    case "darwin-x64":
      return {
        key: "osx-x64",
        asset: (version) => `onec-form-tool-${version}-osx-x64`,
        binary: "onec-form-tool",
      };
    default:
      return null;
  }
}

function releaseTag() {
  return `v${PACKAGE.version}`;
}

function downloadBaseUrl() {
  const override = process.env.ONEC_FORM_TOOL_DOWNLOAD_BASE;
  if (override) {
    return override.replace(/\/+$/, "");
  }
  return `https://github.com/${REPO}/releases/download/${releaseTag()}`;
}

/**
 * Предупреждение для http-зеркала на нелокальный хост: sha256 идёт по тому же
 * незащищённому каналу. Локальный http (127.0.0.1/localhost/::1) — без предупреждения.
 */
function insecureMirrorWarning(baseUrl) {
  let parsed;
  try {
    parsed = new URL(baseUrl);
  } catch {
    return null;
  }
  if (parsed.protocol !== "http:") {
    return null;
  }
  const host = parsed.hostname.toLowerCase();
  if (host === "localhost" || host === "127.0.0.1" || host === "::1" || host === "[::1]") {
    return null;
  }
  return (
    `предупреждение: ONEC_FORM_TOOL_DOWNLOAD_BASE использует http:// (${baseUrl}) — ` +
    "sha256 идёт по тому же незащищённому каналу; используйте https или доверенное зеркало"
  );
}

function packageRoot() {
  return path.resolve(__dirname, "..");
}

async function isFile(file) {
  try {
    return (await fsp.stat(file)).isFile();
  } catch {
    return false;
  }
}

/** Локальный бинарник доверяем только при совпадении с сайдкар-хэшем рядом. */
async function isVerifiedFile(candidate) {
  if (!(await isFile(candidate))) {
    return false;
  }
  try {
    const expected = parseChecksum(await fsp.readFile(`${candidate}.sha256`, "utf8"));
    return sha256(await fsp.readFile(candidate)) === expected;
  } catch {
    return false;
  }
}

async function fetchChecked(url, timeout, options = {}) {
  const maxBytes = options.maxBytes === undefined ? MAX_DOWNLOAD_BYTES : options.maxBytes;
  let lastError;
  for (let attempt = 1; attempt <= ATTEMPTS; attempt += 1) {
    try {
      // node >=18: global fetch; follows redirects, honours NODE_USE_ENV_PROXY when set.
      const response = await fetch(url, { signal: AbortSignal.timeout(timeout) });
      if (!response.ok) {
        const error = new Error(`HTTP ${response.status} (${url})`);
        // 4xx — окончательная ошибка (нет смысла повторять 404/403), кроме 429 (rate limit).
        error.nonRetryable =
          response.status >= 400 && response.status < 500 && response.status !== 429;
        throw error;
      }
      const declared = response.headers.get("content-length");
      if (declared !== null) {
        const declaredLength = Number(declared);
        if (Number.isFinite(declaredLength) && declaredLength > maxBytes) {
          if (response.body && typeof response.body.cancel === "function") {
            await response.body.cancel().catch(() => {});
          }
          const error = new Error(
            `ответ ${url} слишком большой: Content-Length ${declaredLength} > лимита ${maxBytes} байт`,
          );
          error.nonRetryable = true;
          throw error;
        }
      }
      const payload = Buffer.from(await response.arrayBuffer());
      if (payload.length > maxBytes) {
        const error = new Error(
          `ответ ${url} слишком большой: ${payload.length} > лимита ${maxBytes} байт`,
        );
        error.nonRetryable = true;
        throw error;
      }
      return payload;
    } catch (error) {
      lastError = error;
      if (error && error.nonRetryable) {
        break;
      }
      if (attempt < ATTEMPTS) {
        await new Promise((resolve) => setTimeout(resolve, 300 * attempt));
      }
    }
  }
  throw new Error(`не удалось скачать ${url}: ${lastError && lastError.message ? lastError.message : lastError}`);
}

function parseChecksum(text) {
  const match = String(text).match(/\b([0-9a-fA-F]{64})\b/);
  if (!match) {
    throw new Error("некорректный файл контрольной суммы (.sha256)");
  }
  return match[1].toLowerCase();
}

function sha256(buffer) {
  return crypto.createHash("sha256").update(buffer).digest("hex");
}

async function fileSha256(file) {
  try {
    return sha256(await fsp.readFile(file));
  } catch {
    return null;
  }
}

/** Сайдкар .sha256 пишется атомарно (temp + rename). */
async function writeSidecar(destination, checksum) {
  const sidecar = `${destination}.sha256`;
  const temp = `${sidecar}.tmp-${process.pid}`;
  try {
    await fsp.writeFile(temp, `${checksum}  ${path.basename(destination)}\n`);
    await fsp.rename(temp, sidecar);
  } finally {
    await fsp.rm(temp, { force: true }).catch(() => {});
  }
}

/**
 * Кладёт проверенный payload в destination и пишет сайдкар .sha256.
 * На Windows rename может упасть EPERM/EACCES/EBUSY/EEXIST, если destination
 * занят запущенным процессом или конкурирующим установщиком:
 * - destination уже совпадает по sha256 с payload — возвращаем его (temp удаляется);
 * - иначе кладём рядом уникальную копию `<binary>.<pid>.<rand>.<ext>` с сайдкаром.
 * `rename`/`platform` параметризованы для тестов (симуляция занятости destination).
 */
async function placeBinary({
  destination,
  payload,
  checksum,
  platform = process.platform,
  rename = fsp.rename,
}) {
  await fsp.mkdir(path.dirname(destination), { recursive: true });
  const temp = `${destination}.tmp-${process.pid}`;
  let finalPath = destination;
  try {
    await fsp.writeFile(temp, payload, { mode: 0o755 });
    try {
      await rename(temp, destination);
    } catch (error) {
      const code = error && error.code;
      if (platform !== "win32" || !RENAME_CONFLICT_CODES.has(code)) {
        throw error;
      }
      if ((await fileSha256(destination)) === checksum) {
        // Валидная копия уже на месте: temp удалит finally, возвращаем destination.
        finalPath = destination;
      } else {
        const ext = path.extname(destination);
        const stem = path.basename(destination, ext);
        const suffix = crypto.randomBytes(4).toString("hex");
        const unique = path.join(
          path.dirname(destination),
          `${stem}.${process.pid}.${suffix}${ext}`,
        );
        await rename(temp, unique);
        finalPath = unique;
      }
    }
  } finally {
    // rename перенёс файл — rm тихо ничего не сделает; при сбое подчистим temp.
    await fsp.rm(temp, { force: true }).catch(() => {});
  }
  await writeSidecar(finalPath, checksum);
  if (platform !== "win32") {
    await fsp.chmod(finalPath, 0o755);
  }
  return finalPath;
}

async function downloadBinary(target, destination, log) {
  const baseUrl = downloadBaseUrl();
  const warning = insecureMirrorWarning(baseUrl);
  if (warning) {
    log(warning);
  }
  const assetName = target.asset(PACKAGE.version);
  const assetUrl = `${baseUrl}/${assetName}`;
  log(`скачиваю ${assetUrl}`);
  const checksum = parseChecksum(
    (await fetchChecked(`${assetUrl}.sha256`, CHECKSUM_TIMEOUT_MS)).toString("utf8"),
  );
  const payload = await fetchChecked(assetUrl, DOWNLOAD_TIMEOUT_MS);
  const actual = sha256(payload);
  if (actual !== checksum) {
    throw new Error(
      `sha256 не совпал для ${assetName}: ожидался ${checksum}, получен ${actual}`,
    );
  }
  return placeBinary({ destination, payload, checksum });
}

async function writableDestination(vendor, cache) {
  try {
    await fsp.mkdir(path.dirname(vendor), { recursive: true });
    await fsp.access(path.dirname(vendor), fs.constants.W_OK);
    return vendor;
  } catch {
    await fsp.mkdir(path.dirname(cache), { recursive: true });
    return cache;
  }
}

/**
 * Resolves the native onec-form-tool binary for the current platform.
 *
 * Order: `ONEC_FORM_TOOL_BINARY` override -> `vendor/` inside the package ->
 * `~/.onec-form-tool/<version>/<key>/` cache; downloads with sha256 verification on first use.
 * Тесты могут подменить платформу (`platform`/`arch`/`libc`) без изменения окружения.
 */
async function ensureBinary({ log = () => {}, platform, arch, libc } = {}) {
  const override = process.env.ONEC_FORM_TOOL_BINARY;
  if (override) {
    return override;
  }
  const target = resolveTarget({ platform, arch, libc });
  if (!target) {
    const shownPlatform = platform ?? process.platform;
    const shownArch = arch ?? process.arch;
    throw new Error(
      `платформа ${shownPlatform}-${shownArch} не поддерживается (доступны: ${SUPPORTED}); ` +
        "задайте ONEC_FORM_TOOL_BINARY, чтобы использовать свой бинарник",
    );
  }
  const vendor = path.join(packageRoot(), "vendor", target.key, target.binary);
  const cache = path.join(os.homedir(), ".onec-form-tool", PACKAGE.version, target.key, target.binary);
  for (const candidate of [vendor, cache]) {
    if (await isVerifiedFile(candidate)) {
      return candidate;
    }
  }
  const destination = await writableDestination(vendor, cache);
  return downloadBinary(target, destination, log);
}

module.exports = {
  ensureBinary,
  resolveTarget,
  detectLibc,
  parseChecksum,
  releaseTag,
  downloadBaseUrl,
  writableDestination,
  placeBinary,
  fetchChecked,
  insecureMirrorWarning,
  MAX_DOWNLOAD_BYTES,
};
