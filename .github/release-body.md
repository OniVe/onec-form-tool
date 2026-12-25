## [0.1.2](https://github.com/OniVe/onec-form-tool/releases/tag/v0.1.2)

Исправления и укрепление после 0.1.1: устранён stack overflow на глубоко
вложенном XML, добавлены защитные лимиты и улучшена работа npm-обёртки.
Ядро CLI/MCP, поддерживаемые форматы и платформы соответствуют 0.1.1 (и 0.1.0).

**Что нового**

- **Stack overflow на глубоко вложенном XML исправлен**: лимит глубины
  вложенности XML и скобочного формата — 512 (`MAX_XML_DEPTH`/`MAX_BRACE_DEPTH`),
  обходы итеративные; при превышении — понятная ошибка парсинга
  (`XML: превышена максимальная глубина вложенности (512)`), CLI завершается с
  кодом 1 без создания результата, MCP `build` возвращает `isError=true`, сервер
  продолжает отвечать.
- **Защита контейнера**: лимит размера документа/записи 256 MiB, защита от
  циклов и блоков нулевого размера в цепочке блоков, bounded inflate.
- **Авто-режим**: кэш привязан к источнику — `.source` сверяется с текущим
  источником, включая дефолтный URL; смена источника инвалидирует кэш и
  обновляет `.source`; `--offline` по-прежнему использует кэш без разбора URL.
- **Output guard**: `-o`/`output` нельзя направить внутрь каталога исходника
  `<Имя>/` (`Forms/*.xml`, `Form.xml`, `Module.bsl`, `Ext/ObjectModule.bsl`).
- **npm-обёртка**: fallback `vendor → cache` при ошибке записи в vendor,
  POSIX `SIGINT` не дублируется при stdin-TTY (`SIGTERM` форвардится всегда),
  требование Node.js ≥ 22 в README, npm-плашка в README репозитория.
- **Документация**: лимит глубины XML/brace 512 и поведение кэша/обёртки
  отражены в README и docs/development.

**Установка**

Как и раньше, доступны архив и сырой бинарник под вашу платформу из ассетов
ниже; рядом с каждым файлом — `.sha256`. Для npm-обёртки:
`npx -y onec-form-tool` или `npm i -g onec-form-tool`. Для авто-режима
`--bundle-url` по умолчанию указывает на
`https://github.com/OniVe/onec-form-tool/releases/latest/download`, поэтому в
релиз также входят данные: `bundles.json` и профили
`platform-range-8.3.20-8.3.27.v8fb`, `platform-8.5.1.v8fb`,
`platform-8.5.4.v8fb` (с `.sha256`).

- Контрольные суммы: `certutil -hashfile <файл> SHA256` (Windows),
  `sha256sum -c <файл>.sha256` (Linux) или `shasum -a 256 -c <файл>.sha256` (macOS)
- Аттестации: `gh attestation verify <файл> -R OniVe/onec-form-tool`

Ниже — SHA256-суммы всех ассетов (секция добавляется автоматически).

Подробности — в [README.md](https://github.com/OniVe/onec-form-tool/blob/master/README.md).
