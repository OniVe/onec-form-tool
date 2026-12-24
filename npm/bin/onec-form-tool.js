#!/usr/bin/env node
"use strict";

const { spawn } = require("node:child_process");
const { ensureBinary } = require("../lib/binary.js");

/** POSIX-номера сигналов для конвенции 128+N (на Windows Node не передаёт signal). */
const SIGNAL_CODES = { SIGHUP: 1, SIGINT: 2, SIGQUIT: 3, SIGTERM: 15 };

/**
 * Аргументы бинарника: без аргументов запускается stdio MCP-сервер (`mcp`),
 * явные аргументы (`mcp`, `build ...`, `--help`, ...) передаются как есть.
 */
function buildArgs(argv) {
  return argv.length === 0 ? ["mcp"] : Array.from(argv);
}

async function main() {
  let binary;
  try {
    binary = await ensureBinary({ log: (line) => console.error(`onec-form-tool: ${line}`) });
  } catch (error) {
    console.error(`onec-form-tool: ${error.message}`);
    // Не рвём процесс мгновенно: даём stderr догрузиться, код выхода — 1.
    process.exitCode = 1;
    return;
  }

  const child = spawn(binary, buildArgs(process.argv.slice(2)), {
    stdio: "inherit",
    windowsHide: true,
  });

  const forward = (signal) => {
    if (!child.killed) {
      child.kill(signal);
    }
  };
  process.on("SIGINT", () => forward("SIGINT"));
  process.on("SIGTERM", () => forward("SIGTERM"));

  child.on("error", (error) => {
    console.error(`onec-form-tool: не удалось запустить ${binary}: ${error.message}`);
    process.exitCode = 1;
  });
  child.on("exit", (code, signal) => {
    if (code === null && signal && Object.hasOwn(SIGNAL_CODES, signal)) {
      process.exit(128 + SIGNAL_CODES[signal]);
    }
    process.exit(code === null ? 1 : code);
  });
}

if (require.main === module) {
  main();
}

module.exports = { buildArgs };
