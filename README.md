# onec-form-tool

[![CI](https://github.com/OniVe/onec-form-tool/actions/workflows/ci.yml/badge.svg)](https://github.com/OniVe/onec-form-tool/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/OniVe/onec-form-tool)](https://github.com/OniVe/onec-form-tool/releases)
[![npm](https://img.shields.io/npm/v/onec-form-tool)](https://www.npmjs.com/package/onec-form-tool)

`onec-form-tool` — автономный CLI на Rust для сборки внешних обработок (`.epf`)
и внешних отчётов (`.erf`) 1С:Предприятие 8 из исходников Designer XML — без
установленной платформы 1С при сборке (за счёт поставляемого `.v8fb`-профиля),
Python, сервера и телеметрии. Для работы собранного результата в 1С нужна
собственная лицензия на платформу 1С.

Инструмент только упаковывает исходники в бинарный контейнер EPF/ERF.
Синтаксические проверки BSL и форм не входят в его задачи. Ручной режим
полностью работает без сети: профиль платформы берётся из локального
`.v8fb`-бандла. Авто-режим `--target` сам выбирает нужный диапазонный
`.v8fb`-бандл по манифесту `bundles.json` с проверкой sha256 и размера, умеет
скачивать и кэшировать бандлы и работать офлайн из кэша.

## Возможности

- сборка внешних обработок `.epf` и внешних отчётов `.erf`;
- профили управляемых форм `4/49`, `4/50`, `4/59`;
- платформы 8.3.20–8.3.27 и 8.5.4 (см. [таблицу](#поддерживаемые-платформы-и-форматы));
- бинарные бандлы платформенных профилей `.v8fb` (magic `V8FB`, версия 1);
- авто-режим `--target`: выбор единственного подходящего бандла по
  `platform_range` из `bundles.json`, кэш, `--bundle-url`, `--offline`,
  `--refresh`;
- ручной режим `--platform` / `--bundle` / переменные окружения — без сети и
  без кэша;
- MCP-сервер по stdio (`onec-form-tool mcp`): инструменты `build`,
  `platforms`, `inspect_bundle`;
- без телеметрии;
- кроссплатформенность: Windows и Unix.

## Требования и сборка

- Rust 1.89+ (edition 2024);
- `cargo build --release --offline` (или `cargo build --release`, если
  зависимости ещё не скачаны);
- бинарник: `target/release/onec-form-tool.exe` (Windows) или
  `target/release/onec-form-tool` (Unix);
- тесты: `cargo test` (в том числе `cargo test --offline`).

## Быстрый старт

### Авто-режим

```sh
onec-form-tool build src/epf/Имя.xml --target 8.3.23
# результат по умолчанию: build/Имя.epf
```

`--target <версия>` — явный авто-режим. Инструмент выбирает бандл по
`bundles.json`, проверяет кэш (манифест, файл, sha256 и размер) и при
необходимости скачивает манифест и бандл. По умолчанию `--bundle-url` равен
`https://github.com/OniVe/onec-form-tool/releases/latest/download`:
манифест берётся из `<base>/bundles.json`, файлы — из `<base>/<file>`.

Если релизные ассеты ещё не выложены или нужен локальный запуск, укажите свой
источник через `--bundle-url` (каталог с `bundles.json` и `.v8fb`, `file://`
или HTTP(S)) либо используйте ручной режим.

```sh
# только локальный кэш (должен быть заранее наполнен), сеть запрещена
onec-form-tool build src/epf/Имя.xml --target 8.3.23 --offline
# свой источник: локальный каталог, file:// или HTTP(S)
onec-form-tool build src/epf/Имя.xml --target 8.3.23 --bundle-url ./publish
onec-form-tool build src/epf/Имя.xml --target 8.3.23 --bundle-url file:///path/to/bundles
# свой каталог кэша
onec-form-tool build src/epf/Имя.xml --target 8.3.23 --cache-dir ./.cache/bundles
# игнорировать кэш и заново скачать манифест и бандл (несовместим с --offline)
onec-form-tool build src/epf/Имя.xml --target 8.3.23 --refresh
```

`--offline` не использует `--bundle-url`: он читает только уже наполненный
кэш (без кэша — ошибка). Локальный источник (`--bundle-url ./publish`,
`file://` или HTTP(S)) используется **без** `--offline`.

Для локального источника скопируйте `bundles.json` и нужные `.v8fb` из
`profiles` в один каталог (например, `./publish`) и передайте
`--bundle-url ./publish`.

### Ручной режим

Ручной режим не обращается к сети и не использует кэш: бандл задаётся флагом
`--bundle` или переменной окружения.

```sh
onec-form-tool build src/epf/Имя.xml --platform 8.3.23 \
  --bundle profiles/platform-range-8.3.20-8.3.27.v8fb
ONEC_FORM_BUNDLE=profiles/platform-range-8.3.20-8.3.27.v8fb \
  onec-form-tool build Имя --platform 8.3.27
EPF_TOOL_BUNDLE=tests/fixtures/platform-8.3.20.v8fb \
  onec-form-tool build Имя --platform 8.3.20
# --bundle без --target/--platform: профиль по умолчанию
onec-form-tool build Имя --bundle tests/fixtures/platform-8.3.20.v8fb
```

## Релизы

Готовые бинарники и данные — в [GitHub Releases](https://github.com/OniVe/onec-form-tool/releases):
архивы `onec-form-tool-<версия>-<платформа>` и сырые бинарники для каждой из семи
платформ; рядом с каждым файлом — `.sha256`, хэши также перечислены в описании
релиза. Каждый файл релиза подписан GitHub-аттестацией (Sigstore) — проверяемое
происхождение сборки.

| Платформа | Архив | Сырой бинарник |
| --- | --- | --- |
| Windows x64 | `onec-form-tool-<версия>-win-x64.zip` | `onec-form-tool-<версия>-win-x64.exe` |
| Windows arm64 | `onec-form-tool-<версия>-win-arm64.zip` | `onec-form-tool-<версия>-win-arm64.exe` |
| Linux x64 (glibc) | `onec-form-tool-<версия>-linux-x64.tar.gz` | `onec-form-tool-<версия>-linux-x64` |
| Linux x64 (musl, static) | `onec-form-tool-<версия>-linux-musl-x64.tar.gz` | `onec-form-tool-<версия>-linux-musl-x64` |
| Linux arm64 | `onec-form-tool-<версия>-linux-arm64.tar.gz` | `onec-form-tool-<версия>-linux-arm64` |
| macOS arm64 | `onec-form-tool-<версия>-osx-arm64.tar.gz` | `onec-form-tool-<версия>-osx-arm64` |
| macOS x64 | `onec-form-tool-<версия>-osx-x64.tar.gz` | `onec-form-tool-<версия>-osx-x64` |

**Ассеты данных.** Авто-режим `--target` по умолчанию берёт манифест и бандлы с
`https://github.com/OniVe/onec-form-tool/releases/latest/download`, поэтому к
каждому релизу прикладываются `bundles.json`, релизные профили
`platform-range-8.3.20-8.3.27.v8fb` и `platform-8.5.4.v8fb` и их `.sha256`.
Происхождение и контрольные суммы — в [profiles/README.md](profiles/README.md) и
[docs/provenance.md](docs/provenance.md); профили-бандлы — производные данные
платформы 1С и не покрываются MIT/Apache-лицензией проекта (см. [NOTICE](NOTICE)).

```sh
# проверка контрольной суммы
certutil -hashfile onec-form-tool-<версия>-win-x64.zip SHA256        # Windows
sha256sum -c onec-form-tool-<версия>-linux-x64.tar.gz.sha256         # Linux
shasum -a 256 -c onec-form-tool-<версия>-osx-arm64.tar.gz.sha256     # macOS

# проверка происхождения сборки (GitHub attestation)
gh attestation verify onec-form-tool-<версия>-win-x64.exe -R OniVe/onec-form-tool
```

На macOS скачанный через браузер бинарник может ловить карантин Gatekeeper —
снимите его (`xattr -d com.apple.quarantine <файл>`).

### npm / npx

Пакет `onec-form-tool` в npm — обёртка, которая скачивает готовый бинарник
под вашу платформу из GitHub Releases, сверяет sha256 и запускает его.
Требуется Node.js ≥ 22 (`engines.node` в `npm/package.json`).

```sh
npx -y onec-form-tool                     # stdio MCP-сервер (запускает `mcp`)
npx -y onec-form-tool --help              # справка
npx -y onec-form-tool build src/epf/Имя.xml --target 8.3.23
```

Без аргументов обёртка запускает `mcp`, поэтому `npx -y onec-form-tool` сразу
поднимает stdio MCP-сервер. Подробности, пример конфигурации MCP-клиента и
переменные обёртки — в [npm/README.md](npm/README.md). Пакет публикуется
workflow `.github/workflows/npm-publish.yml` по тегу `v*` (после публикации
GitHub Release) в npm и MCP Registry (`io.github.OniVe/onec-form-tool`).

## Использование

Ожидаемая раскладка исходников (краткое имя `Имя` означает `src/epf/Имя.xml`):

```text
src/epf/<Имя>.xml                     корневой XML ExternalDataProcessor/ExternalReport
src/epf/<Имя>/
  Ext/ObjectModule.bsl                модуль объекта
  Forms/<Форма>.xml                   описание формы
  Forms/<Форма>/Ext/Form.xml          разметка управляемой формы
  Forms/<Форма>/Ext/Form/Module.bsl   модуль формы
```

### Флаги

| Флаг | Режим | Описание |
|---|---|---|
| `--target <версия>` | авто | целевая версия платформы; выбор бандла по `bundles.json` |
| `--platform <версия>` | ручной | выбор профиля в локальном бандле; требует `--bundle` или env |
| `--bundle <файл>` | ручной | локальный `.v8fb`-бандл; без селектора — профиль по умолчанию |
| `--bundle-url <URL>` | авто | база с `bundles.json` и `.v8fb`: `http(s)://`, `file://` или локальный каталог |
| `--cache-dir <dir>` | авто | каталог кэша бандлов |
| `--offline` | авто | только локальный кэш, сеть запрещена |
| `--refresh` | авто | перекачать манифест и бандл, игнорируя кэш; несовместим с `--offline` |
| `--format <4/49\|4/50\|4/59>` | оба | селектор формата формы |
| `--xml <2.13\|2.14\|2.15\|2.16\|2.20\|2.22>` | оба | селектор XML-схемы исходника |
| `--compat <версия>` | оба | селектор совместимости профиля |
| `-o`, `--output <файл>` | оба | путь результата (по умолчанию `build/<Имя>.epf`); нельзя на исходник/бандл/файл `--config` и внутрь каталога `--config` или кэша авто-режима |
| `--config <src/cf>` | оба | каталог конфигурации для `DynamicList` и ссылок на метаданные |
| `-h`, `--help` | — | справка (в любой позиции, включая `build --help`), код 0 |

Верхнеуровневый `help` работает только единственным аргументом; после `build` это позиционный аргумент.

### Переменные окружения

- `ONEC_FORM_BUNDLE` — путь к локальному `.v8fb` для ручного режима; приоритет
  `--bundle` > `ONEC_FORM_BUNDLE` > `EPF_TOOL_BUNDLE` (устаревшее имя, fallback).
- Пустые/пробельные значения считаются незаданными; пробелы вокруг пути
  обрезаются. Невалидный непустой `ONEC_FORM_BUNDLE` не откатывается на
  `EPF_TOOL_BUNDLE` (код 1). В авто-режиме env не используется: непустое
  значение конфликтует с `--target` (уберите env или используйте ручной
  режим), код 2.

### Режимы и запрещённые комбинации

| Комбинация | Поведение |
|---|---|
| `--target` (+ селекторы, `-o`, `--config`, флаги авто-режима) | авто-режим |
| `--platform` + `--bundle`/env | ручной режим, профиль по версии |
| `--bundle` без `--target`/`--platform` | ручной режим, профиль по умолчанию |
| `--platform` без `--bundle`/env | ошибка, код 1, сеть не используется |
| `--target` + `--bundle`, `--platform` или непустые env | запрещено, код 2, без сети и вывода |
| ручной режим + любой из `--bundle-url`, `--cache-dir`, `--offline`, `--refresh` | запрещено, код 2 |
| `--target --offline --refresh` | запрещено, код 2 |
| повтор флага, отсутствие значения, неизвестный флаг | ошибка аргументов, код 2 |
| пустая/неканоническая версия в `--target`/`--platform`, пустой `--bundle`/`--cache-dir`/`--bundle-url` (кроме `--bundle-url` в `--offline`) | ошибка, код 1 |

Коды возврата: `0` — успех; `1` — ошибка сборки, ввода-вывода или селектора; `2` — ошибка аргументов или конфликт режимов.

### Селекторы профиля, `-o` и `--config`

```sh
onec-form-tool build src/epf/Имя.xml --target 8.5.4.2072 \
  --format 4/59 --xml 2.22 --compat 8.5.4 -o build/Имя.epf
onec-form-tool build src/epf/Имя.xml --target 8.3.27
onec-form-tool build src/epf/Имя.xml --target 8.3.23 --config src/cf
onec-form-tool build src/epf/Имя.xml --bundle tests/fixtures/platform-8.3.20.v8fb \
  --format 4/49 --xml 2.13
```

- Версии канонические, без ведущих нулей; допустим числовой patch-компонент
  (`8.5.4.2072`). XML-схема исходника новее схемы профиля — ошибка; равная
  или более старая допускается.
- `--compat` должен входить в compat выбранного профиля/overlay (например,
  8.3.23, 8.3.27 или 8.5.4). Уточнение профиля работает в обоих режимах;
  `--config` нужен для `DynamicList` и ссылок на метаданные (обычно
  определяется автоматически как `src/cf`).
- `-o`/`--output` не должен совпадать с исходником, файлом бандла или файлом
  `--config`, а также находиться внутри каталога `--config` (если `--config`
  указывает на существующий каталог) или внутри каталога кэша авто-режима
  (`--cache-dir`, включая `bundles.json`, `.source` и `.v8fb`). Нарушение —
  понятная ошибка до записи (CLI — код 1, MCP — `isError=true`); исходные
  файлы, конфигурация и кэш не изменяются.

## Авто-режим и бандлы

### Манифест `bundles.json`

```json
{
  "version": 1,
  "bundles": [
    {"file": "platform-range-8.3.20-8.3.27.v8fb",
     "sha256": "ad9251a4e5f1818aba519766181b7bf8c43394b19dd7d0a00ff2b744e8f96aaf",
     "size": 1787926, "platform_range": ">=8.3.20,<8.3.28"},
    {"file": "platform-8.5.4.v8fb",
     "sha256": "10acfdc6a2798154f3fec4db086179925dfcb1d44d305dd84e1f16f0e6b05846",
     "size": 496585, "platform_range": ">=8.5.4,<8.6"}
  ]
}
```

- `version` обязан быть `1`; `bundles` — непустой массив не более чем из 512
  записей; манифест — не более 1 MiB; бандл — не более 256 MiB. `sha256` —
  64 hex-символа; `size` необязателен, но если задан, проверяется.
- `file` — простое имя по белому списку `[A-Za-z0-9._-]+` с расширением
  `.v8fb`, без зарезервированных имён Windows; имена уникальны без учёта
  регистра.
- `platform_range` — сравнения `>=`, `>`, `<=`, `<`, `=` через запятую.
  Диапазоны записей не должны пересекаться (включая одинаковые и вложенные);
  проверка за O(n log n), пересечение — ошибка до скачивания.
- Для `--target` выбирается ровно один подходящий бандл; неоднозначность или
  отсутствие покрытия — ошибка до скачивания. Поля `bundle_id`/`name`
  необязательны и игнорируются загрузчиком.

Покрытие релизных бандлов:

| `--target` | Бандл |
|---|---|
| 8.3.20–8.3.27 (`>=8.3.20,<8.3.28`) | `platform-range-8.3.20-8.3.27.v8fb` |
| 8.5.4–8.5.x (`>=8.5.4,<8.6`) | `platform-8.5.4.v8fb` |

Не покрыты: 8.3.0–8.3.19 (ниже 8.3.20), 8.3.28–8.4.x, 8.5.0–8.5.3, 8.6 и выше.

### Кэш и загрузка

- Каталог кэша по умолчанию: Windows — `%LOCALAPPDATA%\onec-form-tool\bundles`;
  Unix — `$XDG_CACHE_HOME/onec-form-tool/bundles` или
  `$HOME/.cache/onec-form-tool/bundles`. В кэше лежат `bundles.json`, файлы
  `.v8fb` и служебный `.source` (ключ источника).
- Cache-hit: кэш-манифест покрывает `--target`, sha256 и размер файла
  совпадают с манифестом, а `.source` совпадает с текущим источником
  (включая дефолтный URL) — сеть не используется даже без `--offline`.
  Кэш привязан к источнику: смена источника или явный `--bundle-url`,
  отличающийся от `.source`, инвалидирует кэш; манифест и `.source`
  сохраняются только после успешной проверки бандла.
- Загрузка идёт во временный файл в каталоге кэша; sha256 и размер проверяются
  до атомарного переименования. Ошибка не портит кэш, временный файл
  удаляется; устаревшие временные файлы (старше 24 часов) удаляются
  best-effort.
- `--offline` использует только кэш (URL не разбирается); без кэша или при
  повреждении — ошибка с путём кэша и источником. `--refresh` игнорирует кэш
  и перекачивает манифест и бандл; с `--offline` несовместим.
- Для `file://` допустим только пустой host или `localhost`; UNC через
  `file://` не поддерживается (используйте `\\server\share`). Модель доверия:
  sha256 и размер связывают бандл с манифестом, но манифест не подписан —
  используйте HTTPS или доверенный источник; `--offline` опирается на ранее
  проверенный кэш.

## Поддерживаемые платформы и форматы

| Платформа | Формат формы | XML | Каталог (типов / свойств) | Бандл |
|---|---|---|---|---|
| 8.3.20 | 4/49 | 2.13 | 65 / 2272 | `platform-range-8.3.20-8.3.27.v8fb` |
| 8.3.21 | 4/49 | 2.14 | 66 / 2384 | `platform-range-8.3.20-8.3.27.v8fb` (база) |
| 8.3.22 | 4/49 | 2.15 | 66 / 2384 | `platform-range-8.3.20-8.3.27.v8fb` (overlay 8.3.22) |
| 8.3.23 | 4/50 | 2.16 | 66 / 2404 | `platform-range-8.3.20-8.3.27.v8fb` (база) |
| 8.3.27 | 4/50 | 2.20 | 66 / 2405 | `platform-range-8.3.20-8.3.27.v8fb` (overlay 8.3.27) |
| 8.5.4 | 4/59 | 2.22 | 69 / 2939 | `platform-8.5.4.v8fb` |

8.3.24–8.3.26 контрактно покрыты диапазоном базы 8.3.23 (`>=8.3.23,<8.3.28`),
но отдельно платформой не проверялись; их значения не входят в `compat`.
Версии ниже 8.3.20 (8.3.0–8.3.19) не покрыты.

### Что поддерживается

- корневые XML-схемы 2.13–2.16, 2.20, 2.22; `ExternalDataProcessor` (EPF) и
  `ExternalReport` (ERF: заголовок отчёта, группы/копиинфо, свойства формы
  отчёта `ReportFormType`, `AutoShowState`, `ReportResultViewMode`,
  `ReportResult`, `DetailsData`, `VariantAppearance`, пустой
  `MainDataCompositionSchema`);
- модуль объекта и модули форм (текст в CRLF, UTF-8 BOM у модуля объекта);
- реквизиты формы: примитивные и ссылочные типы (через `--config`), табличные
  значения, `MainAttribute`, `SavedData`, `FillCheck`, роли `View`/`Edit`,
  `DynamicList` (ручной запрос, `MainTable`, `filter`/`order`/
  `conditionalAppearance`/`GroupItems`);
- команды формы, `CommandSet`, `CommandInterface`, `Parameters`, события формы
  и элементов, свойства заголовка формы (включая `SettingsStorage`, `BaseForm`,
  `CommandInterface`), `Form.SaveWindowSettings`;
- элементы формы: `InputField`, `LabelField`, `CheckBoxField`, `RadioButtonField`,
  `CalendarField`, `ChartField`, `GanttChartField`, `SpreadSheetDocumentField`,
  `FormattedDocumentField`, `PDFDocumentField`, `RepresentableDocumentField`
  (8.5.4), остальные типы из каталога, декорации, кнопки, группы, страницы,
  таблицы, командные панели и дополнения (`AutoCommandBar`, `ContextMenu`,
  `ExtendedTooltip`, `SearchStringAddition`, `ViewStatusAddition`,
  `SearchControlAddition`);
- `Table` и вложенный `<Table>` (4/50: `InputField`, `PDFDocumentField`; 4/59:
  `InputField`, `PDFDocumentField`, `LabelField`, `CheckBoxField`,
  `PictureField`, `TextDocumentField`, `RepresentableDocumentField`);
- multiple-values и свойства выбора `InputField` в 4/50 (`MultipleValues*`,
  `AutofillHint`, `ExtendedEditMultipleValues`), `GanttChartField`-свойства,
  `PDFDocumentField.ViewStatusLocation` в overlay 8.3.27;
- свойства 8.5.4: `ScaleVariant`, `WindowViewMode`, `CreateButtonsGroupPicture`,
  `FormItemRef`/form-bag; цвета (`auto`, `#RRGGBB`, `web:*`, `win:*`,
  `style:*`), шрифты, рамки, `StdPicture.*`, `Shortcut` и др. по oracle-схеме.

### Ограничения

- Неподдерживаемые конструкции завершают сборку понятной ошибкой, а не
  игнорируются молча: непустой `MainDataCompositionSchema` и макеты отчёта,
  обычные (неуправляемые) формы, `AuxiliaryForm`, дочерние объекты кроме
  `Form`, макеты/табличные документы; внешние команды метаданных
  `StandardCommand.*` (доступны `CommonCommand.*`, `Form.StandardCommand.*`,
  `Form.Command.*`, `0:<uuid>`).
- Отвергаются структурные свойства уровня корня `<Form>` (`ContextMenu`,
  `ExtendedTooltip`, `SearchStringAddition`, `SearchControlAddition`,
  `ViewStatusAddition`), `Source` у дополнений, `Form.Table` и вложенный
  `<Table>` вне allowlist (в 4/49 — любой вложенный).
- В 4/59 явные `RowActionsPanel`/`SelectedItemsActionsPanel` и любое непустое
  `<PredefinedChildItems>` отвергаются fail-closed; автоматически создаваемые
  платформой панели поддержаны.
- В 8.5.4 `WindowViewMode` `InMainWindow`/`InDialogWindow` отвергаются
  (платформа пишет их недетерминированно), `Table.RowActionsShowType=ShowAlways`
  отвергается загрузчиком 8.5.4; часть свойств — noop с валидацией по
  каталогу (`ShowInCard`/`FixInCard`/`DisplayImportance` и др.), неизвестный
  тип каталога — ошибка.
- Байты `.epf` могут отличаться между запусками (timestamp контейнера) при
  одинаковом логическом содержимом — сравнивайте структуру
  формы/контейнера.
- Глубина вложенности исходного XML и скобочного формата ограничена 512
  уровнями (`MAX_XML_DEPTH`/`MAX_BRACE_DEPTH`); превышение — понятная ошибка
  парсинга (`XML: превышена максимальная глубина вложенности (512)` или
  `скобочный формат: превышена максимальная глубина вложенности (512)`), без
  переполнения стека.
- Ручной режим требует локальный `.v8fb`: встроенных данных платформы в
  бинарнике нет.

## MCP-сервер (stdio)

Та же сборка доступна как MCP-сервер (Model Context Protocol) по stdio:

```sh
onec-form-tool mcp
onec-form-tool mcp --help
```

stdout используется только для newline-разделённых JSON-RPC-сообщений MCP;
логи и диагностика пишутся в stderr. Ошибки выполнения инструментов возвращаются как
tool result с `isError: true` (сервер продолжает работать), а не завершают
процесс. Неизвестный инструмент — protocol error JSON-RPC `-32602`
(`invalid_params`), без `result`. Строка с некорректным JSON пропускается
транспортом `rmcp` без ответа (известное ограничение, см.
[docs/development.md](docs/development.md)); сервер продолжает работать.

Пример конфигурации MCP-клиента:

```json
{
  "mcpServers": {
    "onec-form-tool": {
      "command": "C:\\path\\to\\onec-form-tool.exe",
      "args": ["mcp"]
    }
  }
}
```

Для Unix укажите путь к `target/release/onec-form-tool` (или установленному
бинарнику).

Через npm-обёртку: `"command": "npx", "args": ["-y", "onec-form-tool"]`
(без аргументов обёртка сама добавляет `mcp`) — см. [npm/README.md](npm/README.md).

Инструменты:

- `build` — собрать `.epf`/`.erf` из исходника Designer XML; аргументы
  соответствуют флагам CLI: `source` (обязателен), `target` — авто-режим,
  `bundle`/`platform` — ручной режим (плюс env `ONEC_FORM_BUNDLE`/
  `EPF_TOOL_BUNDLE`), `bundle_url`, `cache_dir`, `offline`, `refresh`,
  селекторы `format`/`xml`/`compat`, `output`, `config`. Возвращает JSON
  `{ok, source, output, bytes, bundle, profile}` (профиль: `id`, `platform`,
  `platform_range`, `format`, `xml_schema`, `compat`, `overlays`, `layout`).
- `platforms` — справка без аргументов: покрытые диапазоны и бандлы
  (`8.3.20–8.3.27`, `8.5.4–8.5.x`), профили, форматы, XML-схемы, непокрытые
  версии (включая ниже 8.3.20 и 8.3.28–8.4.x), `bundle_url` и каталог кэша по
  умолчанию, режимы и селекторы.
- `inspect_bundle` — `{bundle}` (путь к локальному `.v8fb`) → `bundle_id`,
  `platform_range`, `payload_sha256`, число `overlays` и `sections`, массив
  `profiles` — resolved-варианты профилей, включая эффективные overlay-варианты
  `<base>+<overlay>` (id, platform, platform_range, format, xml_schema,
  compat, активные `overlays`, layout). Для 8.3-бандла это 5 вариантов:
  `platform-8.3.20`, `platform-8.3.21`,
  `platform-8.3.21+platform-8.3.22-overlay`, `platform-8.3.23`,
  `platform-8.3.23+platform-8.3.27-overlay` — они согласованы с тем, что
  реально резолвит `build` (`platform` 8.3.22 → overlay 8.3.22, 8.3.27 →
  overlay 8.3.27).

Примеры аргументов `tools/call`:

```json
{"source": "src/epf/Имя.xml", "target": "8.3.23", "bundle_url": "./publish", "cache_dir": "./.cache/bundles"}
{"source": "src/epf/Имя.xml", "bundle": "profiles/platform-range-8.3.20-8.3.27.v8fb", "platform": "8.3.23", "output": "build/Имя.epf"}
{"bundle": "profiles/platform-8.5.4.v8fb"}
```

Пути в аргументах — локальные для процесса сервера (относительные
разрешаются от его рабочего каталога). Авто-режим `target` может обращаться к
сети по `bundle_url` (по умолчанию `DEFAULT_BUNDLE_URL`) и писать в кэш; для
полностью локальной работы используйте ручной режим с `bundle` или авто-режим
с локальным `bundle_url` (каталог или `file://`) и `cache_dir` **без**
`offline` (`offline` — только для уже наполненного кэша). Для ERF
рекомендуется явно задавать `output` с расширением `.erf` (по умолчанию
`build/<Имя>.epf`). Конфликты режимов и недопустимые флаги возвращаются как
ошибка инструмента с тем же смыслом, что и у CLI. `output` подчиняется тем же
ограничениям, что и `-o` CLI: нельзя на исходник/бандл/файл `config`, внутрь
каталога `config`, каталога кэша авто-режима или каталога исходника
`<Имя>/` (Forms/*.xml, Ext/ObjectModule.bsl и т. п.).

Отмена и EOF: при `notifications/cancelled` MCP-протокол (`rmcp`) подавляет
ответ по отменённому запросу — клиент не получает ни `result`, ни `error`.
`build` проверяет отмену до старта, при ожидании семафора (`biased`: ветвь
отмены первая) и повторно сразу после получения permit — отменённая до старта
или в очереди сборка не запускается и output не пишет. Уже запущенная
синхронная сборка не прерывается: её output может быть записан, но ответ по
отменённому id не отправляется (ни `result`, ни `isError`). `inspect_bundle` и
`build` выполняются в `spawn_blocking` под отдельными семафорами (по 1),
поэтому `ping` и `platforms` остаются отзывчивыми. При EOF stdin MCP-сервер
завершается; если в этот момент идёт blocking-сборка или сетевая загрузка,
runtime ждёт её завершения (до сетевого таймаута, около 120 с).

## Лицензирование и происхождение данных

- Код проекта распространяется под двойной лицензией MIT OR Apache-2.0:
  [LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE).
- Данные и бандлы платформенных профилей (`data/*`, `tools/*.json`,
  `profiles/*.v8fb`, `tests/fixtures/*.v8fb` и golden `*.epf`/`*.erf`)
  являются производными/выводом платформы 1С:Предприятие и **не покрываются**
  MIT/Apache-лицензией проекта; подробности и дисклеймер — в
  [NOTICE](NOTICE), происхождение и контрольные суммы — в
  [docs/provenance.md](docs/provenance.md).
- Проект не связан с 1С и не является официальным продуктом 1С; товарные
  знаки 1С принадлежат правообладателю. Для работы с 1С (использования
  собранных файлов в платформе) нужна собственная лицензия на платформу 1С.
- Зависимости проекта распространяются под своими лицензиями.

## Разработка

Тесты: `cargo test` (и `cargo test --offline`), для npm-обёртки — `cd npm && node --test`;
проверки перед PR —
`cargo fmt --all -- --check`, `cargo clippy --locked --all-targets -- -D warnings`,
`cargo test --locked`. CI (`.github/workflows/ci.yml`) выполняет их на Windows и
Linux, проверяет LF-переводы строк по `.gitattributes` и на Linux пересобирает
`bundle-build` в tmp-каталог, сверяя результат с `profiles/*.v8fb` и
`bundles.json`. Структура проекта (кратко):

- `src/main.rs` — CLI (авто/ручной режимы, коды 0/1/2);
- `src/build_api.rs` — общая логика сборки для CLI и MCP (режимы, конфликты,
  выбор бандла/профиля, сборка);
- `src/mcp.rs` — stdio MCP-сервер (`onec-form-tool mcp`, `rmcp`): инструменты
  `build`, `platforms`, `inspect_bundle`;
- `src/auto_bundle.rs` — авто-режим: `bundles.json`, выбор бандла, кэш,
  загрузка, sha256 и атомарная запись;
- `src/bundle.rs` — `.v8fb` v1: загрузчик, профили/overlays, селектор,
  компилятор из `data/*`;
- `src/form.rs`, `src/epf.rs`, `src/container.rs`, `src/xml.rs`, `src/brace.rs`
  — сборка форм 4/49, 4/50, 4/59, контейнер EPF/ERF, XML и скобочный формат;
- `src/bin/` — `bundle-build`, `gen-data`, `oracle-schema`,
  `extract-platform-model`;
- `data/` — сгенерированные шаблоны, пути, кодеки, события и карты;
- `tools/` — XDTO-каталоги платформ и компактные схемы;
- `profiles/` — релизные `.v8fb`-профили (provenance в
  [docs/provenance.md](docs/provenance.md));
- `tests/` — unit/integration-тесты и синтетические фикстуры
  (`tests/fixtures/`); `tests/mcp.rs` — интеграционные тесты MCP-сервера
  поверх stdio (без сети).

Сборка бандлов:

```sh
# 8.3-диапазон: >=8.3.20,<8.3.28 (8.3.20–8.3.27, 4/49 + 4/50 с overlay)
cargo run --release --bin bundle-build -- --range \
  --data data --catalog tools/platform_logform_catalog.json \
  --out profiles/platform-range-8.3.20-8.3.27.v8fb

# 8.5.4: >=8.5.4,<8.6, профиль 8.5.4 (4/59, XML 2.22, 69/2939)
cargo run --release --bin bundle-build -- --only-85 \
  --data data --catalog tools/platform_logform_catalog.json \
  --out profiles/platform-8.5.4.v8fb

# combined >=8.3.20,<8.6 — только тестовая фикстура, в bundles.json не входит
cargo run --release --bin bundle-build -- --range-85 \
  --data data --catalog tools/platform_logform_catalog.json \
  --out tests/fixtures/platform-range-8.3.20-8.5.v8fb
```

`--range`, `--only-85` и `--range-85` взаимоисключающие; по умолчанию собирается одиночный бандл 8.3.20.

| Файл | Назначение | sha256 (начало) | Размер |
|---|---|---|---|
| `profiles/platform-range-8.3.20-8.3.27.v8fb` | релизный 8.3-бандл | `ad9251a4…` | 1787926 |
| `profiles/platform-8.5.4.v8fb` | релизный 8.5.4-бандл | `10acfdc6…` | 496585 |
| `tests/fixtures/platform-8.3.20.v8fb` | synthetic-бандл профиля 8.3.20 (test-only) | `2ab9c976…` | 386495 |
| `tests/fixtures/platform-range-8.3.20-8.5.v8fb` | combined, только для тестов | `14fdc2b5…` | 2284379 |

Релиз публикуется по тегу `vX.Y.Z`: обновите `version` в `Cargo.toml` и заголовок
`[X.Y.Z]` в `.github/release-body.md`, убедитесь, что `bundles.json` и
`profiles/*.v8fb` актуальны, и отправьте тег. Workflow соберёт бинарники для семи
платформ (`.github/platforms.json`), приложит `bundles.json` и профили с `.sha256`,
проверит полный набор и опубликует GitHub Release с аттестациями.

Подробности о генерации данных, устройстве `.v8fb`/overlays, тестах и
подготовке релиза — в [docs/development.md](docs/development.md).
