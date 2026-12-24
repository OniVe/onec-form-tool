## [0.1.0](https://github.com/OniVe/onec-form-tool/releases/tag/v0.1.0)

Первый публичный релиз: автономный CLI и MCP-сервер для сборки внешних обработок
(`.epf`) и внешних отчётов (`.erf`) 1С:Предприятие 8 из исходников Designer XML —
без установленной платформы 1С при сборке, Python, сервера и телеметрии.

**Что нового**

- **CLI `build`**: сборка `.epf`/`.erf` из XML-исходников; авто-режим `--target <версия>`
  выбирает единственный подходящий бандл по `platform_range` из `bundles.json`,
  проверяет sha256 и размер, кэширует манифест и бандл, поддерживает `--bundle-url`,
  `--offline`, `--refresh` и `--cache-dir`.
- **Ручной режим**: `--platform` / `--bundle` и переменные окружения — полностью
  офлайн, без сети и кэша.
- **MCP-сервер (stdio)**: `onec-form-tool mcp` с инструментами `build`, `platforms`,
  `inspect_bundle`.
- **Платформы**: 1С:Предприятие 8.3.20–8.3.27 (профили 4/49 и 4/50, XML 2.13–2.20)
  и 8.5.4 (профиль 4/59, XML 2.22); форматы управляемых форм 4/49, 4/50, 4/59.
- **Без телеметрии**; Windows и Unix.

**Установка**

Скачайте архив или сырой бинарник под вашу платформу из ассетов ниже; рядом с каждым
файлом — `.sha256`. Для авто-режима `--bundle-url` по умолчанию указывает на
`https://github.com/OniVe/onec-form-tool/releases/latest/download`, поэтому в релиз
также входят данные: `bundles.json` и профили `platform-range-8.3.20-8.3.27.v8fb`,
`platform-8.5.4.v8fb` (с `.sha256`).

- Контрольные суммы: `certutil -hashfile <файл> SHA256` (Windows),
  `sha256sum -c <файл>.sha256` (Linux) или `shasum -a 256 -c <файл>.sha256` (macOS)
- Аттестации: `gh attestation verify <файл> -R OniVe/onec-form-tool`

Ниже — SHA256-суммы всех ассетов (секция добавляется автоматически).

Подробности — в [README.md](https://github.com/OniVe/onec-form-tool/blob/master/README.md).
