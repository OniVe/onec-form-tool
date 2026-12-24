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
 * Код выхода launcher по результату дочернего процесса.
 * POSIX: смерть от сигнала -> 128+N (N из os.constants.signals, fallback 1).
 * Windows: signal в exit не приходит, код пробрасывается как есть (без эвристик).
 */
function mapExitCode(code, signal, platform = process.platform) {
  if (code === null && signal && platform !== "win32") {
    const number = signalNumber(signal);
    return number === undefined ? 1 : 128 + number;
  }
  return code === null ? 1 : code;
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

  // POSIX: пересылаем SIGINT/SIGTERM ребёнку, пока он жив; child.killed после
  // первого kill остаётся true, поэтому ориентируемся на фактическое состояние
  // процесса и пересылаем сигнал повторно.
  // Windows: консольная группа сама доставляет Ctrl+C ребёнку, а child.kill()
  // означает жёсткий TerminateProcess — не форвардим и не вешаем обработчики;
  // ограничение: при Ctrl+C launcher завершается штатно средствами ОС.
  if (process.platform !== "win32") {
    const forward = (signal) => {
      if (child.exitCode === null && child.signalCode === null) {
        child.kill(signal);
      }
    };
    process.on("SIGINT", () => forward("SIGINT"));
    process.on("SIGTERM", () => forward("SIGTERM"));
  }

  child.on("error", (error) => {
    console.error(`onec-form-tool: не удалось запустить ${binary}: ${error.message}`);
    process.exitCode = 1;
  });
  child.on("exit", (code, signal) => {
    process.exit(mapExitCode(code, signal));
  });
}

if (require.main === module) {
  main();
}

module.exports = { buildArgs, signalNumber, mapExitCode };
