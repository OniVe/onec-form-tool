## [0.1.1](https://github.com/OniVe/onec-form-tool/releases/tag/v0.1.1)

Релиз npm-обёртки `onec-form-tool`: пакет публикуется в npm и MCP Registry
(`io.github.OniVe/onec-form-tool`, npm identifier `onec-form-tool`). Ядро CLI/MCP
и поддерживаемые форматы/платформы соответствуют 0.1.0.

**Что нового**

- **npm-обёртка `onec-form-tool`**: `npx -y onec-form-tool` или
  `npm i -g onec-form-tool`; без аргументов запускается stdio MCP-сервер (`mcp`),
  явные аргументы (`--help`, `build …`) передаются нативному бинарнику.
- **Автоскачивание бинарника**: обёртка скачивает платформенный бинарник из
  ассетов этого релиза (Windows x64/arm64, Linux x64 gnu/musl, Linux arm64,
  macOS arm64/x64) и сверяет sha256 по файлу `.sha256` (fail-closed);
  `vendor/` внутри пакета или кэш `~/.onec-form-tool/<версия>/<платформа>/`.
- **MCP Registry**: запись `io.github.OniVe/onec-form-tool` с npm-пакетом
  `onec-form-tool` (stdio).
- **CLI/MCP-ядро и форматы** — без изменений относительно 0.1.0: платформы
  1С:Предприятие 8.3.20–8.3.27 (профили 4/49, 4/50, XML 2.13–2.20) и 8.5.4
  (4/59, XML 2.22); инструменты MCP `build`, `platforms`, `inspect_bundle`.
- **Без телеметрии**; Windows и Unix.

**Установка**

Как и раньше, доступны архив и сырой бинарник под вашу платформу из ассетов
ниже; рядом с каждым файлом — `.sha256`. Для авто-режима `--bundle-url` по
умолчанию указывает на
`https://github.com/OniVe/onec-form-tool/releases/latest/download`, поэтому в
релиз также входят данные: `bundles.json` и профили
`platform-range-8.3.20-8.3.27.v8fb`, `platform-8.5.4.v8fb` (с `.sha256`).

- Контрольные суммы: `certutil -hashfile <файл> SHA256` (Windows),
  `sha256sum -c <файл>.sha256` (Linux) или `shasum -a 256 -c <файл>.sha256` (macOS)
- Аттестации: `gh attestation verify <файл> -R OniVe/onec-form-tool`

Ниже — SHA256-суммы всех ассетов (секция добавляется автоматически).

Подробности — в [README.md](https://github.com/OniVe/onec-form-tool/blob/master/README.md).
