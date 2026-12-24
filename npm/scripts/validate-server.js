#!/usr/bin/env node
"use strict";

/**
 * Офлайн-валидация server.json (MCP Registry) по контракту репозитория:
 * схема MCP Registry, identity io.github.<owner>/<repo> == npm/package.json.mcpName,
 * версии server.json == npm/package.json == Cargo.toml, npm-пакет и переменные окружения.
 * Без внешних зависимостей; запуск: node npm/scripts/validate-server.js (cwd любой).
 */

const fsp = require("node:fs/promises");
const path = require("node:path");

const ROOT = path.resolve(__dirname, "..", "..");

const EXPECTED_REPOSITORY_URL = "https://github.com/OniVe/onec-form-tool";
const EXPECTED_SOURCE = "github";
const EXPECTED_REGISTRY_TYPE = "npm";
const EXPECTED_TRANSPORT = "stdio";
const EXPECTED_IDENTIFIER = "onec-form-tool";
const KNOWN_ENVIRONMENT_VARIABLES = ["ONEC_FORM_BUNDLE", "EPF_TOOL_BUNDLE"];
const MAX_DESCRIPTION_LENGTH = 100;

const SERVER_NAME_RE = /^io\.github\.[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/;
const SCHEMA_RE = /^https:\/\/static\.modelcontextprotocol\.io\/schemas\/\d{4}-\d{2}-\d{2}\/server\.schema\.json$/;
const SEMVER_RE = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$/;

function isNonEmptyString(value) {
  return typeof value === "string" && value.trim().length > 0;
}

function isPlainObject(value) {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function expectedServerName() {
  const url = new URL(EXPECTED_REPOSITORY_URL);
  const [owner, repo] = url.pathname.replace(/^\/+/, "").split("/");
  return `io.github.${owner}/${repo}`;
}

/** Версия из секции [package] Cargo.toml (без внешнего парсера TOML). */
function parseCargoVersion(toml) {
  let inPackage = false;
  for (const rawLine of String(toml).split(/\r?\n/)) {
    const line = rawLine.trim();
    const section = line.match(/^\[([^\]]+)\]$/);
    if (section) {
      inPackage = section[1].trim() === "package";
      continue;
    }
    if (!inPackage) {
      continue;
    }
    const match = line.match(/^version\s*=\s*"([^"]+)"/);
    if (match) {
      return match[1];
    }
  }
  return null;
}

function validateEnvironmentVariables(variables, where, fail) {
  if (!Array.isArray(variables)) {
    fail(`${where}: должен быть массивом`);
    return;
  }
  const seen = new Set();
  for (let index = 0; index < variables.length; index += 1) {
    const entry = variables[index];
    const at = `${where}[${index}]`;
    if (!isPlainObject(entry)) {
      fail(`${at}: должен быть объектом`);
      continue;
    }
    if (!isNonEmptyString(entry.name)) {
      fail(`${at}.name: должен быть непустой строкой`);
    } else {
      if (seen.has(entry.name)) {
        fail(`${at}.name: дублирующееся имя ${JSON.stringify(entry.name)}`);
      }
      seen.add(entry.name);
      if (!KNOWN_ENVIRONMENT_VARIABLES.includes(entry.name)) {
        fail(
          `${at}.name: неизвестная переменная ${JSON.stringify(entry.name)} ` +
            `(известны: ${KNOWN_ENVIRONMENT_VARIABLES.join(", ")})`,
        );
      }
    }
    if (!isNonEmptyString(entry.description)) {
      fail(`${at}.description: должен быть непустой строкой`);
    }
    if (typeof entry.isRequired !== "boolean") {
      fail(`${at}.isRequired: должен быть boolean`);
    }
    if (typeof entry.isSecret !== "boolean") {
      fail(`${at}.isSecret: должен быть boolean`);
    }
  }
  for (const known of KNOWN_ENVIRONMENT_VARIABLES) {
    if (!seen.has(known)) {
      fail(`${where}: отсутствует описание известной переменной ${known}`);
    }
  }
}

/** Проверки server.json по схеме/контракту; возвращает список ошибок (пусто — валиден). */
function validateServer({ server, npmPackage, cargoVersion }) {
  const errors = [];
  const fail = (message) => errors.push(message);

  if (!isPlainObject(server)) {
    return ["корень server.json должен быть объектом"];
  }
  if (!isPlainObject(npmPackage)) {
    return ["корень npm/package.json должен быть объектом"];
  }

  if (!isNonEmptyString(server.$schema) || !SCHEMA_RE.test(server.$schema)) {
    fail(
      `$schema: ожидается URL схемы .../schemas/<дата>/server.schema.json, ` +
        `получено ${JSON.stringify(server.$schema)}`,
    );
  }

  if (!isNonEmptyString(server.name) || !SERVER_NAME_RE.test(server.name)) {
    fail(
      `name: ожидается формат io.github.<owner>/<repo>, получено ${JSON.stringify(server.name)}`,
    );
  } else if (server.name !== expectedServerName()) {
    fail(
      `name: ${JSON.stringify(server.name)} не совпадает с ожидаемым ` +
        `${JSON.stringify(expectedServerName())} (из repository.url)`,
    );
  }
  if (!isNonEmptyString(npmPackage.mcpName)) {
    fail("npm/package.json.mcpName: должен быть непустой строкой");
  } else if (server.name !== npmPackage.mcpName) {
    fail(
      `name: ${JSON.stringify(server.name)} не совпадает с npm/package.json.mcpName ` +
        `${JSON.stringify(npmPackage.mcpName)}`,
    );
  }

  if (!isNonEmptyString(server.title)) {
    fail("title: должен быть непустой строкой");
  }

  if (!isNonEmptyString(server.description)) {
    fail("description: должен быть непустой строкой");
  } else {
    const length = Array.from(server.description).length;
    if (length > MAX_DESCRIPTION_LENGTH) {
      fail(
        `description: длина ${length} превышает максимум ${MAX_DESCRIPTION_LENGTH} символов`,
      );
    }
  }

  if (!isPlainObject(server.repository)) {
    fail("repository: должен быть объектом");
  } else {
    if (server.repository.url !== EXPECTED_REPOSITORY_URL) {
      fail(
        `repository.url: ожидается ${EXPECTED_REPOSITORY_URL}, получено ` +
          `${JSON.stringify(server.repository.url)}`,
      );
    }
    if (server.repository.source !== EXPECTED_SOURCE) {
      fail(
        `repository.source: ожидается ${EXPECTED_SOURCE}, получено ` +
          `${JSON.stringify(server.repository.source)}`,
      );
    }
  }

  if (!isNonEmptyString(server.version) || !SEMVER_RE.test(server.version)) {
    fail(`version: ожидается semver, получено ${JSON.stringify(server.version)}`);
  }
  if (!isNonEmptyString(npmPackage.version) || !SEMVER_RE.test(npmPackage.version)) {
    fail(`npm/package.json.version: ожидается semver, получено ${JSON.stringify(npmPackage.version)}`);
  }
  if (!isNonEmptyString(cargoVersion)) {
    fail("Cargo.toml: не удалось прочитать версию из секции [package]");
  } else {
    if (server.version !== cargoVersion) {
      fail(
        `version: ${JSON.stringify(server.version)} не совпадает с Cargo.toml ` +
          `${JSON.stringify(cargoVersion)}`,
      );
    }
    if (npmPackage.version !== cargoVersion) {
      fail(
        `npm/package.json.version: ${JSON.stringify(npmPackage.version)} не совпадает с Cargo.toml ` +
          `${JSON.stringify(cargoVersion)}`,
      );
    }
  }
  if (server.version !== npmPackage.version) {
    fail(
      `version: ${JSON.stringify(server.version)} не совпадает с npm/package.json.version ` +
        `${JSON.stringify(npmPackage.version)}`,
    );
  }

  if (npmPackage.name !== EXPECTED_IDENTIFIER) {
    fail(
      `npm/package.json.name: ожидается ${EXPECTED_IDENTIFIER}, получено ` +
        `${JSON.stringify(npmPackage.name)}`,
    );
  }

  if (!Array.isArray(server.packages) || server.packages.length === 0) {
    fail("packages: должен быть непустым массивом");
  } else {
    server.packages.forEach((pkg, index) => {
      const where = `packages[${index}]`;
      if (!isPlainObject(pkg)) {
        fail(`${where}: должен быть объектом`);
        return;
      }
      if (pkg.registryType !== EXPECTED_REGISTRY_TYPE) {
        fail(
          `${where}.registryType: ожидается ${EXPECTED_REGISTRY_TYPE}, получено ` +
            `${JSON.stringify(pkg.registryType)}`,
        );
      }
      if (pkg.identifier !== EXPECTED_IDENTIFIER) {
        fail(
          `${where}.identifier: ожидается ${EXPECTED_IDENTIFIER}, получено ` +
            `${JSON.stringify(pkg.identifier)}`,
        );
      }
      if (pkg.identifier !== npmPackage.name) {
        fail(
          `${where}.identifier: ${JSON.stringify(pkg.identifier)} не совпадает с ` +
            `npm/package.json.name ${JSON.stringify(npmPackage.name)}`,
        );
      }
      if (!isNonEmptyString(pkg.version) || !SEMVER_RE.test(pkg.version)) {
        fail(`${where}.version: ожидается semver, получено ${JSON.stringify(pkg.version)}`);
      }
      if (pkg.version !== server.version) {
        fail(
          `${where}.version: ${JSON.stringify(pkg.version)} не совпадает с version ` +
            `${JSON.stringify(server.version)}`,
        );
      }
      if (!isPlainObject(pkg.transport)) {
        fail(`${where}.transport: должен быть объектом`);
      } else if (pkg.transport.type !== EXPECTED_TRANSPORT) {
        fail(
          `${where}.transport.type: ожидается ${EXPECTED_TRANSPORT}, получено ` +
            `${JSON.stringify(pkg.transport.type)}`,
        );
      }
      validateEnvironmentVariables(pkg.environmentVariables, `${where}.environmentVariables`, fail);
    });
  }

  return errors;
}

async function loadProject(root = ROOT) {
  const [serverText, packageText, cargoText] = await Promise.all([
    fsp.readFile(path.join(root, "server.json"), "utf8"),
    fsp.readFile(path.join(root, "npm", "package.json"), "utf8"),
    fsp.readFile(path.join(root, "Cargo.toml"), "utf8"),
  ]);
  return {
    server: JSON.parse(serverText),
    npmPackage: JSON.parse(packageText),
    cargoVersion: parseCargoVersion(cargoText),
  };
}

async function main() {
  let project;
  try {
    project = await loadProject();
  } catch (error) {
    console.error(`server.json: не удалось прочитать входные файлы: ${error.message}`);
    process.exitCode = 1;
    return;
  }
  const errors = validateServer(project);
  if (errors.length > 0) {
    for (const error of errors) {
      console.error(`server.json: ${error}`);
    }
    console.error(`server.json: FAILED (${errors.length})`);
    process.exitCode = 1;
    return;
  }
  const { server } = project;
  console.log(
    `server.json: OK — ${server.name}@${server.version} ` +
      `(description ${Array.from(server.description).length}/${MAX_DESCRIPTION_LENGTH})`,
  );
}

if (require.main === module) {
  main();
}

module.exports = {
  validateServer,
  validateEnvironmentVariables,
  parseCargoVersion,
  loadProject,
  expectedServerName,
  EXPECTED_IDENTIFIER,
  EXPECTED_REPOSITORY_URL,
  KNOWN_ENVIRONMENT_VARIABLES,
  MAX_DESCRIPTION_LENGTH,
};
