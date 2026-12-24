#!/usr/bin/env node
"use strict";

const { spawn } = require("node:child_process");
const os = require("node:os");
const { ensureBinary } = require("../lib/binary.js");

/** Номер сигнала из os.constants.signals (128+N на всех POSIX-сигналах). */
function signalNumber(signal) {
  const signals = os.constants && os.constants.signals;
  if (signal && signals && typeof signals[signal] === "number") {
    return signals[signal];
  }
  return undefined;
}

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

  let forwarded = null;
  const forward = (signal) => {
    // child.killed после первого kill остаётся true, поэтому ориентируемся на
    // фактическое состояние процесса и пересылаем сигнал повторно.
    if (child.exitCode === null && child.signalCode === null) {
      forwarded = signal;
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
    if (code === null && signal) {
      const number = signalNumber(signal);
      process.exit(number === undefined ? 1 : 128 + number);
    }
    // Windows best-effort: TerminateProcess по пересланному сигналу не отдаёт
    // signal в exit, а код 1 неотличим от обычной ошибки; мапим его в 128+N,
    // только если сигнал был переслан. Без пересланного сигнала — passthrough.
    if (process.platform === "win32" && forwarded !== null && code === 1) {
      const number = signalNumber(forwarded);
      if (number !== undefined) {
        process.exit(128 + number);
      }
    }
    process.exit(code === null ? 1 : code);
  });
}

if (require.main === module) {
  main();
}

module.exports = { buildArgs, signalNumber };
