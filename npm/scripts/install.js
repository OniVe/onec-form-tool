"use strict";

const { ensureBinary } = require("../lib/binary.js");

// Пропуск только явный: ONEC_FORM_TOOL_SKIP_DOWNLOAD=1 (не любое непустое значение).
const skipDownload = process.env.ONEC_FORM_TOOL_SKIP_DOWNLOAD === "1";
if (skipDownload || process.env.ONEC_FORM_TOOL_BINARY) {
  console.error(
    "onec-form-tool: скачивание бинарника пропущено (ONEC_FORM_TOOL_SKIP_DOWNLOAD=1 / ONEC_FORM_TOOL_BINARY)",
  );
  process.exit(0);
}

// vendorRoot попадает из внутреннего env ONEC_FORM_TOOL_VENDOR_ROOT (тесты);
// в обычной установке это vendor/ внутри пакета с fallback в кэш.
ensureBinary({ log: (line) => console.error(`onec-form-tool: ${line}`) })
  .then((location) => {
    console.error(`onec-form-tool: бинарник готов: ${location}`);
  })
  .catch((error) => {
    // Установку не валим: launcher повторит попытку при первом запуске.
    console.error(`onec-form-tool: не удалось скачать бинарник при установке (${error.message}).`);
    console.error(
      "onec-form-tool: повторю при первом запуске; зеркало — ONEC_FORM_TOOL_DOWNLOAD_BASE, свой бинарник — ONEC_FORM_TOOL_BINARY.",
    );
  });
