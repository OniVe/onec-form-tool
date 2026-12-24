import { test } from "node:test";
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import fsp from "node:fs/promises";
import path from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

const run = promisify(execFile);
const here = path.dirname(fileURLToPath(import.meta.url));
const npmDir = path.resolve(here, "..");
const validator = createRequire(import.meta.url)("../scripts/validate-server.js");
const project = await validator.loadProject();

function errorsFor(mutate) {
  const copy = structuredClone(project);
  mutate(copy.server, copy.npmPackage, copy);
  return validator.validateServer(copy);
}

function assertNoError(errors) {
  assert.deepEqual(errors, [], `ожидался валидный server.json, получены ошибки: ${errors.join("; ")}`);
}

test("server.json passes the offline contract and the CLI reports OK", async () => {
  assertNoError(validator.validateServer(project));
  const { stdout, stderr } = await run(process.execPath, ["scripts/validate-server.js"], {
    cwd: npmDir,
    windowsHide: true,
  });
  assert.match(stdout, /server\.json: OK/);
  assert.match(stdout, /io\.github\.OniVe\/onec-form-tool@/);
  assert.equal(stderr, "");
});

test("rejects a description longer than 100 characters, accepts exactly 100", () => {
  const tooLong = errorsFor((server) => {
    server.description = "x".repeat(101);
  });
  assert.ok(
    tooLong.some((error) => /description/.test(error) && /100/.test(error)),
    `ошибка про description>100 не найдена: ${tooLong.join("; ")}`,
  );

  assertNoError(
    errorsFor((server) => {
      server.description = "x".repeat(100);
    }),
  );

  const empty = errorsFor((server) => {
    server.description = "   ";
  });
  assert.ok(empty.some((error) => /description/.test(error)));
});

test("catches name/identifier/version mismatches", () => {
  const nameMismatch = errorsFor((server, pkg) => {
    server.name = "io.github.Other/repo";
    pkg.mcpName = "io.github.Other/repo";
  });
  assert.ok(nameMismatch.some((error) => /name/.test(error)), nameMismatch.join("; "));

  const mcpNameMismatch = errorsFor((server, pkg) => {
    pkg.mcpName = "io.github.Other/onec-form-tool";
  });
  assert.ok(mcpNameMismatch.some((error) => /mcpName/.test(error)), mcpNameMismatch.join("; "));

  const badFormat = errorsFor((server) => {
    server.name = "onec-form-tool";
  });
  assert.ok(badFormat.some((error) => /name/.test(error)), badFormat.join("; "));

  const identifierMismatch = errorsFor((server, pkg) => {
    server.packages[0].identifier = "other-package";
    pkg.name = "other-package";
  });
  assert.ok(
    identifierMismatch.some((error) => /identifier/.test(error)),
    identifierMismatch.join("; "),
  );

  const npmNameMismatch = errorsFor((server, pkg) => {
    pkg.name = "rename";
  });
  assert.ok(
    npmNameMismatch.some((error) => /name|identifier/.test(error)),
    npmNameMismatch.join("; "),
  );

  const serverVersionMismatch = errorsFor((server) => {
    server.version = "9.9.9";
  });
  assert.ok(
    serverVersionMismatch.some((error) => /version/.test(error)),
    serverVersionMismatch.join("; "),
  );

  const packageVersionMismatch = errorsFor((server, pkg) => {
    server.packages[0].version = "9.9.9";
  });
  assert.ok(
    packageVersionMismatch.some((error) => /version/.test(error)),
    packageVersionMismatch.join("; "),
  );

  const npmVersionMismatch = errorsFor((server, pkg) => {
    pkg.version = "9.9.9";
  });
  assert.ok(
    npmVersionMismatch.some((error) => /version/.test(error)),
    npmVersionMismatch.join("; "),
  );

  const cargoVersionMismatch = errorsFor((server, pkg, all) => {
    all.cargoVersion = "9.9.9";
  });
  assert.ok(
    cargoVersionMismatch.some((error) => /Cargo/.test(error)),
    cargoVersionMismatch.join("; "),
  );
});

test("validates the package contract and environment variable list", () => {
  const cases = [
    ["schema", (server) => { server.$schema = "https://example.com/schema.json"; }, /\$schema/],
    ["repository.url", (server) => { server.repository.url = "https://github.com/Other/repo"; }, /repository\.url/],
    ["repository.source", (server) => { server.repository.source = "gitlab"; }, /repository\.source/],
    ["registryType", (server) => { server.packages[0].registryType = "pypi"; }, /registryType/],
    ["transport", (server) => { server.packages[0].transport.type = "sse"; }, /transport/],
    [
      "duplicate env",
      (server) => {
        server.packages[0].environmentVariables[1].name = "ONEC_FORM_BUNDLE";
      },
      /дублирующееся имя/,
    ],
    [
      "unknown env",
      (server) => {
        server.packages[0].environmentVariables[1].name = "UNKNOWN_VAR";
      },
      /неизвестная переменная/,
    ],
    [
      "empty env description",
      (server) => {
        server.packages[0].environmentVariables[0].description = "";
      },
      /description/,
    ],
    [
      "non-boolean isRequired",
      (server) => {
        server.packages[0].environmentVariables[0].isRequired = "no";
      },
      /isRequired/,
    ],
    [
      "missing known env",
      (server) => {
        server.packages[0].environmentVariables = server.packages[0].environmentVariables.slice(0, 1);
      },
      /EPF_TOOL_BUNDLE/,
    ],
    ["empty packages", (server) => { server.packages = []; }, /packages/],
  ];
  for (const [name, mutate, pattern] of cases) {
    const errors = errorsFor((server, pkg) => mutate(server, pkg));
    assert.ok(
      errors.some((error) => pattern.test(error)),
      `${name}: ожидалась ошибка ${pattern}, получено: ${errors.join("; ")}`,
    );
  }
});

test("parseCargoVersion reads only the [package] section", () => {
  assert.equal(validator.parseCargoVersion(project.cargoVersion ? "[package]\nversion = \"1.2.3\"\n" : ""), "1.2.3");
  assert.equal(
    validator.parseCargoVersion(
      ["[workspace]", 'members = ["a"]', "[dependencies]", 'x = { version = "9.9.9" }', "[package]", 'version = "0.4.0"'].join("\n"),
    ),
    "0.4.0",
  );
  assert.equal(validator.parseCargoVersion("[dependencies]\nversion = \"9.9.9\"\n"), null);
});
