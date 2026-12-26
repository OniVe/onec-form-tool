# onec-form-tool

[![CI](https://github.com/OniVe/onec-form-tool/actions/workflows/ci.yml/badge.svg)](https://github.com/OniVe/onec-form-tool/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/OniVe/onec-form-tool)](https://github.com/OniVe/onec-form-tool/releases)
[![npm](https://img.shields.io/npm/v/onec-form-tool)](https://www.npmjs.com/package/onec-form-tool)

`onec-form-tool` — автономный CLI и stdio MCP-сервер на Rust для сборки внешних
обработок (`.epf`) и внешних отчётов (`.erf`) 1С:Предприятие 8 из исходников
Designer XML. Для сборки не нужны установленная платформа 1С, Python или
сервер: профиль платформы берётся из `.v8fb`-бандла.

Сеть нужна только авто-режиму `--target` для загрузки бандла (или `npx` для
npm-обёртки); ручной режим с локальным бандлом и `--offline` с наполненным
кэшем работают без сети. Для работы собранных файлов в 1С нужна собственная
лицензия на платформу 1С.

Инструмент упаковывает исходники в бинарный контейнер EPF/ERF. Проверка
синтаксиса BSL и форм в его задачи не входит.

## Возможности

- сборка `.epf` и `.erf` для платформ 8.3.20–8.3.27 и 8.5.1–8.5.4 (форматы
  4/49, 4/50, 4/59);
- авто-режим `--target`: сам выбирает и при необходимости скачивает нужный
  `.v8fb` по манифесту `bundles.json` с проверкой sha256 и размера (если
  `size` указан в манифесте), умеет работать из кэша и офлайн;
- ручной режим `--platform` / `--bundle` / переменные окружения — без сети и
  кэша;
- MCP-сервер по stdio (`build`, `platforms`, `inspect_bundle`);
- Windows, Linux и macOS, без телеметрии.

## Быстрый старт

```sh
# готовый бинарник из GitHub Releases или npm-обёртки
npx -y onec-form-tool build src/epf/Имя.xml --target 8.3.23

# или сборка из исходников (Rust 1.89+)
cargo fetch --locked
cargo build --release --locked
target/release/onec-form-tool build src/epf/Имя.xml --target 8.3.23
```

Для офлайн-сборки после `cargo fetch --locked` добавьте `--offline` к
`cargo build` (на чистом клоне без скачанных зависимостей `--offline` падает).

По умолчанию результат пишется в `build/Имя.epf`; для отчёта укажите
`-o build/Имя.erf`.

### Авто-режим

`--target <версия>` выбирает единственный подходящий бандл по `platform_range`
из `bundles.json`, проверяет кэш и при необходимости скачивает манифест и бандл
с GitHub Releases (или из источника `--bundle-url`).

```sh
onec-form-tool build src/epf/Имя.xml --target 8.3.23
onec-form-tool build src/epf/Имя.xml --target 8.5.1
onec-form-tool build src/epf/Имя.xml --target 8.3.23 --offline
onec-form-tool build src/epf/Имя.xml --target 8.3.23 --bundle-url ./publish
onec-form-tool build src/epf/Имя.xml --target 8.3.23 --cache-dir ./.cache/bundles
onec-form-tool build src/epf/Имя.xml --target 8.3.23 --refresh
```

- `--bundle-url` принимает HTTP(S), `file://` или локальный каталог с
  `bundles.json` и `.v8fb` (по умолчанию — `releases/latest/download`).
- `--offline` использует только уже наполненный кэш (URL не разбирается).
  `--refresh` перекачивает манифест и бандл заново и несовместим с `--offline`.
- Кэш привязан к источнику; по умолчанию лежит в
  `%LOCALAPPDATA%\onec-form-tool\bundles` (Windows) или
  `$XDG_CACHE_HOME/onec-form-tool/bundles` / `$HOME/.cache/onec-form-tool/bundles`
  (Linux и macOS).
- Манифест не подписан: sha256 и размер (если `size` указан в манифесте)
  защищают целостность бандла, но источник должен быть доверенным (HTTPS или
  локальный каталог).
- `.v8fb` v2 совместим только с новым бинарём: бинарь v0.1.2 и старше читает
  только v1 и на v2-бандле завершается ошибкой формата
  (`неподдерживаемая версия формата 2 (ожидалась 1)`); новый загрузчик читает
  и v1, и v2.
- Обновляйте бинарь вместе с бандлами: после публикации v2-бандлов `--target`
  по умолчанию (`releases/latest/download`) у старого бинаря перестанет
  работать до обновления.

### Манифест `bundles.json`

Формат: `version` = `1`; непустой массив `bundles` (≤ 512 записей) из
объектов с полями `file`, `sha256` (64 hex-символа), `size` (необязателен;
если задан — проверяется) и `platform_range` (сравнения `>=`, `>`, `<=`, `<`,
`=` через запятую).

- Лимиты: манифест ≤ 1 MiB, бандл ≤ 256 MiB.
- `file` — простое имя `[A-Za-z0-9._-]+` с расширением `.v8fb`, без ведущей
  или замыкающей точки и зарезервированных имён Windows (`CON`, `PRN`, `AUX`,
  `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`); имена уникальны без учёта регистра,
  диапазоны `platform_range` не пересекаются.
- Для `--target` выбирается ровно один подходящий бандл; неоднозначность или
  отсутствие покрытия — ошибка до скачивания.
- Для `--bundle-url file://` допустим только пустой host или `localhost`;
  непустой host (кроме `localhost`) отклоняется. `file:////server/share`
  (пустой host и путь, начинающийся с `//`) на Windows трактуется как
  UNC-путь; для сетевого расположения передавайте UNC-путь напрямую
  (`\\server\share`), а не через `file://`.

### Ручной режим

Ручной режим не обращается к сети и не использует кэш: бандл задаётся флагом
`--bundle` или переменной окружения.

```sh
onec-form-tool build src/epf/Имя.xml --platform 8.3.23 \
  --bundle profiles/platform-range-8.3.20-8.3.27.v8fb
ONEC_FORM_BUNDLE=profiles/platform-range-8.3.20-8.3.27.v8fb \
  onec-form-tool build Имя --platform 8.3.27
onec-form-tool build Имя --bundle tests/fixtures/platform-8.3.20.v8fb
```

## Использование

Ожидаемая раскладка исходников (краткое имя `Имя` означает `src/epf/Имя.xml`):

```text
src/epf/<Имя>.xml                     корневой XML ExternalDataProcessor/ExternalReport
src/epf/<Имя>/
  Ext/ObjectModule.bsl                модуль объекта
  Forms/<Форма>.xml                   описание формы (FormType Managed/Ordinary)
  Forms/<Форма>/Ext/Form.xml          разметка управляемой формы
  Forms/<Форма>/Ext/Form/Module.bsl   модуль управляемой формы
  Forms/<Форма>/Ext/Form.bin          обычная форма: контейнер [form,module]
```

### Флаги

| Флаг | Описание |
|---|---|
| `--target <версия>` | авто-режим: целевая версия платформы |
| `--platform <версия>` | ручной режим: профиль в локальном бандле (нужен `--bundle` или env) |
| `--bundle <файл>` | ручной режим: локальный `.v8fb`; без селектора — профиль по умолчанию только у однопрофильного бандла |
| `--bundle-url <URL>` | авто-режим: база с `bundles.json` и `.v8fb` |
| `--cache-dir <dir>` | авто-режим: каталог кэша бандлов |
| `--offline` | авто-режим: только кэш, без сети |
| `--refresh` | авто-режим: перекачать манифест и бандл |
| `--format <4/49\|4/50\|4/59>` | селектор формата формы |
| `--xml <2.13\|2.14\|2.15\|2.16\|2.20\|2.21\|2.22>` | селектор XML-схемы исходника |
| `--compat <версия>` | селектор совместимости профиля |
| `-o`, `--output <файл>` | путь результата (по умолчанию `build/<Имя>.epf`) |
| `--config <src/cf>` | каталог конфигурации для `DynamicList` и ссылок на метаданные |
| `-h`, `--help` | справка (в том числе `build --help`) |

Селекторы уточняют профиль в обоих режимах. XML-схема исходника не может быть
новее схемы профиля. `--config` обычно определяется автоматически как `src/cf`.

`-o` не должен совпадать с исходником, бандлом или файлом `--config`, а также
находиться внутри каталога `--config`, каталога исходника `<Имя>/` или каталога
кэша авто-режима (включая `bundles.json`, `.source`, `.v8fb`). Нарушение —
ошибка до записи (CLI — код 1, MCP — `isError: true`).

### Переменные окружения

- `ONEC_FORM_BUNDLE` — путь к локальному `.v8fb` для ручного режима; приоритет
  `--bundle` > `ONEC_FORM_BUNDLE` > `EPF_TOOL_BUNDLE` (устаревшее имя).
- Пустые и пробельные значения считаются незаданными, пробелы вокруг пути
  обрезаются. При пустом/пробельном `ONEC_FORM_BUNDLE` используется fallback
  на `EPF_TOOL_BUNDLE`; невалидный непустой `ONEC_FORM_BUNDLE` не откатывается
  на `EPF_TOOL_BUNDLE` (код 1). В авто-режиме непустое (после обрезки)
  значение конфликтует с `--target` (код 2).

### Режимы и коды возврата

- `--target` — авто-режим; совместим с селекторами, `-o`, `--config` и
  флагами авто-режима; несовместим с `--bundle`, `--platform` и непустыми
  `ONEC_FORM_BUNDLE`/`EPF_TOOL_BUNDLE` (код 2).
- `--platform` + `--bundle`/env и `--bundle` без `--target`/`--platform` —
  ручной режим. Без селектора допустим только однопрофильный бандл; для
  диапазонного нужен `--platform`/`--format`/`--xml`/`--compat`.
- В ручном режиме `--bundle-url`, `--cache-dir`, `--offline`, `--refresh`
  запрещены (код 2).
- `--target --offline --refresh`, повтор флага, отсутствие значения,
  неизвестный флаг — ошибка аргументов (код 2), без сети и записи.
- `--platform` без `--bundle`/env — ошибка, код 1 (сеть не используется).
- Пустые/неканонические версии в `--target`/`--platform` и пустые пути
  `--bundle`/`--cache-dir`/`--bundle-url` (кроме `--bundle-url` с `--offline`)
  — ошибка, код 1.

Коды возврата: `0` — успех; `1` — ошибка сборки, ввода-вывода или селектора;
`2` — ошибка аргументов или конфликт режимов.

## Поддерживаемые платформы и форматы

| Платформа | Формат формы | XML | Каталог (типов / свойств) | Бандл |
|---|---|---|---|---|
| 8.3.20 | 4/49 | 2.13 | 65 / 2272 | `platform-range-8.3.20-8.3.27.v8fb` |
| 8.3.21 | 4/49 | 2.14 | 66 / 2384 | `platform-range-8.3.20-8.3.27.v8fb` (база) |
| 8.3.22 | 4/49 | 2.15 | 66 / 2384 | `platform-range-8.3.20-8.3.27.v8fb` (overlay 8.3.22) |
| 8.3.23 | 4/50 | 2.16 | 66 / 2404 | `platform-range-8.3.20-8.3.27.v8fb` (база) |
| 8.3.27 | 4/50 | 2.20 | 66 / 2405 | `platform-range-8.3.20-8.3.27.v8fb` (overlay 8.3.27) |
| 8.5.1 | 4/59 | 2.21 | 68 / 2859 | `platform-8.5.1.v8fb` |
| 8.5.4 | 4/59 | 2.22 | 69 / 2939 | `platform-8.5.4.v8fb` |

- Диапазон 8.3.24–8.3.26 покрыт базой 8.3.23, но отдельно платформой не
  проверялся; в `compat` входят только 8.3.23 и 8.3.27 (например,
  `--compat 8.3.24` — ошибка).
- Диапазон 8.5.1–8.5.3 покрыт профилем 8.5.1, а 8.5.4 и последующие 8.5.x —
  профилем 8.5.4 (в `compat` входят 8.5.1 и 8.5.4 соответственно).
- Не покрыты версии ниже 8.3.20, 8.3.28–8.4.x, 8.5.0 и 8.6+.

### Что поддерживается

- `ExternalDataProcessor` (EPF) и `ExternalReport` (ERF): корневые свойства
  `Name`, `Synonym`, `Comment`, `DefaultForm`, `AuxiliaryForm`; у ERF —
  `MainDataCompositionSchema` ссылкой `ExternalReport.<Имя>.Template.<Макет>`
  на шаблон вида `DataCompositionSchema`;
- дочерние объекты метаданных: `Attribute` (инлайн в заголовке объекта;
  типы `xs:string` с `Length`/`AllowedLength` `Variable`/`Fixed` и
  `Length=0`, `xs:decimal` с `Digits`/`FractionDigits`/`AllowedSign`
  `Any`/`Nonnegative`, `xs:dateTime` с `DateTime`/`Date`/`Time`,
  `xs:boolean`, ссылочные `cfg:CatalogRef.*`/`DocumentRef.*`/`EnumRef.*`
  через `--config` по `GeneratedType category="Ref"`, составные типы в
  порядке платформы; свойства `Synonym`/`Comment`/`Format`/`EditFormat`/
  `ToolTip`, `PasswordMode`, `MarkNegatives`, `Mask`, `MultiLine`,
  `ExtendedEdit`, `MinValue`/`MaxValue` (`xsi:nil`, `xs:decimal`,
  `xs:dateTime`), `FillChecking` `DontCheck`/`ShowError`,
  `ChoiceFoldersAndItems` `Items`/`FoldersAndItems`, `ChoiceForm` (своя
  форма или форма конфигурации через `--config`), `QuickChoice`
  `DontUse`/`Use`/`Auto`, `CreateOnInput` `Auto`/`Use`,
  `ChoiceHistoryOnInput` `Auto`/`DontUse`, `ChoiceParameters` (пусто или
  `xr:DesignTimeRef` вида `Catalog|Document|Enum.<Имя>.EmptyRef`);
  `Indexing`/`FullTextSearch`/`DataHistory` принимаются и игнорируются,
  как платформой; ссылочные типы и свойства реквизитов добавляют пары в
  `copyinfo`), `TabularSection` (свойства `Synonym`/`Comment`/`ToolTip`
  и `FillChecking` `DontCheck`/`ShowError`; несколько ТЧ и ТЧ без
  атрибутов; вложенные `Attribute` — те же богатые, включая ссылочные из
  `--config`; требуются `GeneratedType` `TabularSection` и
  `TabularSectionRow` в `InternalInfo`), `Template` видов `TextDocument`,
  `BinaryData`, `HTMLDocument` (`Ext/Template.xml` со списком страниц
  `Help/Page` и `Ext/Template/<lang>.html`; одна страница; разметка
  канонизируется по поведению платформы), `SpreadsheetDocument` (сборка
  бинарного MXL `MOXCEL`), `DataCompositionSchema` (исходный XML с BOM;
  у ERF — в `copyinfo`, если указан в `MainDataCompositionSchema`),
  `DataCompositionAppearanceTemplate` (XML с BOM и CRLF; в 8.5 добавляется
  `xmlns:pal`) и `AddIn` (`{1,{#base64:...}}`);
- управляемые формы 4/49, 4/50, 4/59: реквизиты (примитивные и ссылочные через
  `--config`, табличные значения, `DynamicList`), команды, параметры, события,
  свойства заголовка формы, модули в CRLF (UTF-8 BOM у модуля объекта);
- обычные формы (`FormType Ordinary`) в EPF и ERF: исходник
  `Forms/<Имя>/Ext/Form.bin` — вложенный контейнер `[form,module]`
  (раскладка и модуль обычной формы), записываемый в `<uuid>.0` как есть;
  заголовок `<uuid>`, имена записей в `versions`, резолв
  `DefaultForm`/`AuxiliaryForm` на обычные формы (как и на управляемые);
- свойства дескриптора формы `IncludeHelpInContents`, `UsePurposes`
  (`PlatformApplication`/`MobilePlatformApplication`) и `ExtendedPresentation`
  для управляемых и обычных форм: разбираются из `Forms/<Имя>.xml` и
  кодируются в заголовок формы по эталону платформы;
- элементы форм из каталога платформы, включая `InputField`, поля ввода,
  выбора и документов, `Table` и вложенные `<Table>` по allowlist, кнопки,
  группы, страницы, таблицы, командные панели и дополнения;
- свойства 8.5.1/8.5.4 (`ScaleVariant`, `WindowViewMode`, `FormItemRef`,
  цвета, шрифты, `StdPicture.*`, `Shortcut` и др.) по oracle-схеме;
  `RepresentableDocumentField` в 8.5.1 отсутствует и отвергается.
- кросс-платформенные заголовки: у ERF `inner4` версии 4 (13 элементов)
  в 8.3.x и версии 5 (14 элементов) в 8.5.1/8.5.4; дескрипторы форм —
  версии 13 (8.3.x), 14 (8.5.1) и 15 (8.5.4), обычная форма `.0`
  переносится без изменений.
- бинарный MXL: версия 11 для 8.3.20–8.3.21 и 12 для 8.3.22+ и 8.5.x
  (подтверждено пробами 8.3.20/8.3.21/8.3.22/8.3.23/8.3.27/8.5.1);
  в 8.5.x шрифт `StyleItem` и цвета кодируются вариантом v12 платформы
  8.5 (для 8.5.4 — по структуре 8.5.1).

### Ограничения

- Неподдерживаемые конструкции завершают сборку понятной ошибкой, а не
  игнорируются: `Command` и `StandardCommand` (платформа не считает их
  подчинёнными
  `ExternalDataProcessor`/`ExternalReport`), вариант ERF с
  `Ext/MainDataCompositionSchema.xml`, неизвестные дочерние объекты,
  отвергнутые платформой свойства корня (`IncludeHelpInContents`,
  `ExtendedPresentation`, `Explanation`, `UsePurposes`,
  `UseStandardCommands`), неизвестные/непроверенные свойства реквизитов и
  табличных частей (включая `TabularSection.Use`), неизвестные типы
  реквизитов. Отвергаются также `Attribute.FillFromFillingValue`,
  `Attribute.FillValue`, `Attribute.Use` (платформа не включает их в
  состав `Attribute`), булево `QuickChoice`, `ChoiceFoldersAndItems=Folders`
  и непустой `ChoiceParameterLinks` (синтаксис не установлен — fail-closed);
  непустые `ChoiceParameters` поддержаны только для `xr:DesignTimeRef`
  `.<Имя>.EmptyRef`.
- Обычная форма (`FormType Ordinary`) принимается только из
  `Forms/<Имя>/Ext/Form.bin` — валидного вложенного контейнера с записями
  ровно `form` и `module` в этом порядке; `Ext/Form.xml` и
  `Ext/Form/Module.bsl` для обычной формы отвергаются (её модуль хранится
  внутри `Form.bin`), отсутствие или повреждение `Form.bin` — ошибка.
  `FormType` обязателен (`Managed` или `Ordinary`); отсутствующее или
  неизвестное значение — ошибка fail-closed.
- Свойства дескриптора формы разбираются строго: `IncludeHelpInContents` —
  только `true`/`false`; `UsePurposes` — только `v8:Value` с
  `xsi:type="app:ApplicationUsePurpose"` и значениями
  `PlatformApplication`/`MobilePlatformApplication` (порядок и повторы
  сохраняются), пустой список допустим; `ExtendedPresentation` — пусто или
  локализованная строка `v8:item`/`v8:lang`/`v8:content`. Неизвестные
  значения, типы и структуры, а также неизвестные свойства дескриптора —
  ошибка fail-closed.
- Для `Template` вида `SpreadsheetDocument` поддержано подмножество XML
  `Template.xml` (языки, колонки, строки/ячейки с простыми значениями и
  параметрами, форматы, шрифт `Absolute`/`StyleItem style:NormalTextFont`,
  именованные области `NamedItemCells`); неизвестные элементы и форматы
  завершают сборку ошибкой fail-closed.
- Значения `SpreadsheetDocument` проверяются строго: `xs:decimal` — только
  конечное число, `xs:boolean` — только `true`/`false`, `protection` —
  только `true`/`false`, высота шрифта — конечное число
  `0 < height <= 4096`; повторы `languageSettings`, `templateMode`,
  `defaultFormatIndex`, `height` и вложенных полей (`currentLanguage`/
  `defaultLanguage`, `<row>`, `columns`, `namedItem`, `cell`) отвергаются;
  `xs:dateTime` проверяется на полный формат и диапазоны (включая
  MXL-ячейки). Для строк `rowsItem`:
  `indexTo >= index`, `index`/`indexTo` не больше 1 000 000, суммарное
  число строк после разворачивания диапазонов — не больше 65 536;
  превышение — ошибка fail-closed до цикла/аллокации.
- Имена форм, макетов, языков HTML-страниц, объектов `--config` и
  ссылочных типов, а также ссылок layout формы (`metadata`, `ChoiceForm`,
  `cfg:`-типов, `CommonCommand`) в `--config` должны быть одиночным
  компонентом пути (непустые, не
  `.`/`..`, без `/`, `\`, `:`, управляющих символов и абсолютных путей);
  итоговый путь проверяется на нахождение внутри каталога исходника или
  `--config`. Дубли контейнеров `Properties`/`InternalInfo`/`ChildObjects`
  отвергаются fail-closed. `MinValue`/`MaxValue` `xs:decimal` — только
  конечные числа; даты `xs:dateTime` проверяются на диапазоны
  (месяц/день/високосность/время); `DefaultForm`/`AuxiliaryForm` требуют
  полный формат вида `ExternalDataProcessor.<Имя>.Form.<Форма>` (или
  `ExternalReport`) с точным совпадением имени; `ChoiceForm` принимает
  также `<Вид>.<Имя>.Form.<Форма>` формы конфигурации через `--config`;
  дубли `ChoiceParameters` и `GeneratedType category="Ref"` в `--config`
  отвергаются.
- Для `Template` вида `DataCompositionSchema` инструмент записывает исходный
  XML (UTF-8 BOM) в `<uuid>.0`; платформа в golden упаковывает его во
  внутренний трёхчастный конверт (`SchemaFile`/`Settings`), который
  инструмент не генерирует. Исходный XML принимается платформами
  8.3.20.2257, 8.3.27.2342 и 8.5.1.1664 без ошибок в `designer.log`, а
  dump-back даёт тот же `Template.xml`, что и для golden-конверта; поэтому
  побайтная эквивалентность `.0` с конвертом платформы не заявлена.
- `Template` вида `HTMLDocument` принимается только по раскладке
  `Ext/Template.xml` (`<Help><Page>ru</Page></Help>`) +
  `Ext/Template/<lang>.html` с ровно одной страницей; один
  `Ext/Template.html` без `Template.xml`, несколько страниц и
  `GeographicalMap` отвергаются fail-closed. Разметка HTML канонизируется
  (UTF-8 BOM, закрывающие теги кроме `<br>`, двойные кавычки атрибутов,
  нижний регистр тегов/атрибутов, сырые `script`/`style`); нестандартные
  конструкции HTML (незакрытые теги, сложные вложенные правила HTML5)
  могут не совпасть с канонизацией платформы.
- Отсутствие `GeneratedType category="Object"` принимается как платформой:
  `TypeId`/`ValueId` генерируются случайно (как UUID `versions`), поэтому
  байты `.epf/.erf` недетерминированы и в этом случае.
- Ряд структурных свойств и панелей (в т.ч. в 4/59, 8.5.1 и 8.5.4)
  отвергается fail-closed; неподдерживаемый тип свойства — ошибка.
- В 8.5.1/8.5.4 значения `WindowViewMode` `InMainWindow`/`InDialogWindow`
  отвергаются (платформа пишет их недетерминированно).
- В 8.5.1 `RepresentableDocumentField` не поддерживается (в 8.5.4 тип
  поддержан); явные панели `RowActionsPanel`/`SelectedItemsActionsPanel`
  отвергаются.
- В 4/59 явные `RowActionsPanel`/`SelectedItemsActionsPanel` и непустой
  `PredefinedChildItems` отвергаются (XML-загрузчик платформы их отбрасывает);
  автоматически создаваемые панели поддержаны.
- Байты `.epf` могут отличаться между запусками из-за timestamp контейнера,
  генерируемых UUID в записи `versions` и случайных `TypeId`/`ValueId` при
  отсутствии `GeneratedType category="Object"` (`src/epf.rs`); сравнивайте
  структуру, а не байты (golden-тесты игнорируют UUID `versions`).
- Глубина вложенности исходного XML и скобочного формата ограничена 512
  уровнями; превышение — ошибка парсинга без переполнения стека.
- В ручном режиме нужен локальный `.v8fb`: встроенных данных платформы в
  бинарнике нет.

## Производительность

На одном хосте (Windows 10, i5-12400, 16 ГБ) ручной офлайн-режим
`onec-form-tool` (release, замер 2026-12-25 после перехода на `.v8fb` v2 с
per-section deflate и ленивой распаковкой; перезамер) собирает:

- 27 кейсов на 23 фикстурах — медианные 18.7–26.7 мс.
- `1cv8 DESIGNER` (файловая ИБ + клиентская лицензия) на тех же исходниках —
  1.46–1.65 с (8 из 10 успешных 8.3.20 — 1.46–1.53 с), то есть ×57–82 на
  типичных кейсах (для 8.5.1 — ×72).
- Пик памяти — ≈8.9–10.1 MiB (медианы четырёх кейсов, polling
  `PeakWorkingSet64`) против 473–693 MiB у DESIGNER.

| Платформа | `onec-form-tool`, median | `1cv8 DESIGNER`, median¹ | Ускорение |
|---|---:|---:|---:|
| 8.3.20 | 18.7–23.2 мс | 1.46–7.53 с² | ×63–402 |
| 8.3.21 | 21.4 мс | 1.54 с | ×72 |
| 8.3.22 | 23.0 мс | 1.56 с | ×68 |
| 8.3.23 | 19.4–24.2 мс | 1.49–1.53 с | ×62–79 |
| 8.3.27 | 23.2–26.7 мс | 1.51–1.65 с | ×57–71 |
| 8.5.1 | 22.0 мс | 1.58 с | ×72 |

¹ Файловая ИБ + клиентская лицензия, N=3 (8.5.1 — 1/1 успешно). ² 8 из 10
успешных кейсов — 1.46–1.53 с (типично ×63–82); `Oracle449DynamicList`/`Features`
~7.5 с на ИБ с загруженной конфигурацией; `Oracle449FormKindsReg` — fail.

### Как измеряли

- `onec-form-tool`: 1 прогрев + 10 прогонов (медиана); DESIGNER — N=3
  (+1 прогрев; из замеров 2026-12-24/25).
- Бинарь замера: HEAD `8125813`, sha256 `2dc9ef9d…`, 6 711 296 Б; 8.5.1
  замерен 2026-12-25.

Числа — примерный снимок одного прогона на указанном хосте: фоновая нагрузка
даёт разброс ±15–20% к общему диапазону на тихой машине; отдельные профили
и старт `--help` в повторных прогонах могут отклоняться сильнее (до +36% и
до +59%), числа — снимок, а не предел. Пик памяти снят polling-опросом (3–7
опросов на прогон).

```sh
bun tests/bench/perf-tool.ts --runs 10 --startup-runs 20
pwsh -File tests/bench/perf-memory.ps1 -Runs 5
```

Отчёты по умолчанию пишутся во временный каталог ОС. История оптимизаций,
методика, ограничения и подробные таблицы — в [docs/perf.md](docs/perf.md).

## MCP-сервер (stdio)

```sh
onec-form-tool mcp
```

stdout используется только для JSON-RPC, логи и диагностика пишутся в stderr.
Ошибки инструментов возвращаются как tool result с `isError: true`; неизвестный
инструмент — JSON-RPC `-32602`. Инструменты:

- `build` — собрать `.epf`/`.erf`; аргументы соответствуют флагам CLI
  (`source`, `target`, `bundle`, `platform`, `bundle_url`, `cache_dir`,
  `offline`, `refresh`, `format`, `xml`, `compat`, `output`, `config`).
  Возвращает JSON `{ok, source, output, bytes, bundle, profile}`.
- `platforms` — справочник: покрытые версии, бандлы, профили, форматы,
  селекторы и каталог кэша по умолчанию.
- `inspect_bundle` — `{bundle}` → сведения о `.v8fb`, включая все разрешённые
  профили и overlay-варианты.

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

Через npm-обёртку: `"command": "npx", "args": ["-y", "onec-form-tool"]`.
Пути в аргументах локальны для процесса сервера. Для ERF явно задавайте
`output` с расширением `.erf`; к `output` применяются те же ограничения, что
и к `-o`.

Подробности об отмене запросов и EOF — в
[docs/development.md](docs/development.md).

## Релизы и npm

Готовые бинарники и данные — в [GitHub Releases](https://github.com/OniVe/onec-form-tool/releases):
архивы и сырые бинарники для Windows x64/arm64, Linux x64 (glibc и musl) и
arm64, macOS arm64/x64, рядом `.sha256` и GitHub-аттестации. Туда же
прикладываются `bundles.json`, релизные `.v8fb` и их `.sha256`.

```sh
certutil -hashfile onec-form-tool-<версия>-win-x64.zip SHA256        # Windows
sha256sum -c onec-form-tool-<версия>-linux-x64.tar.gz.sha256         # Linux
shasum -a 256 -c onec-form-tool-<версия>-osx-arm64.tar.gz.sha256     # macOS
gh attestation verify onec-form-tool-<версия>-win-x64.exe -R OniVe/onec-form-tool
```

На macOS скачанному через браузер бинарнику может мешать карантин Gatekeeper:
`xattr -d com.apple.quarantine <файл>`.

npm-пакет `onec-form-tool` (Node.js ≥ 22) скачивает бинарник под вашу
платформу, сверяет sha256 и запускает его. Без аргументов запускается
stdio MCP-сервер.

```sh
npx -y onec-form-tool                     # MCP-сервер
npx -y onec-form-tool --help              # справка
npx -y onec-form-tool build src/epf/Имя.xml --target 8.3.23
```

Переменные обёртки и детали — в [npm/README.md](npm/README.md).

## Лицензирование и происхождение данных

- Код проекта — двойная лицензия MIT OR Apache-2.0:
  [LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE).
- Данные платформенных профилей (`data/*`, `tools/*.json`, `profiles/*.v8fb`,
  `tests/fixtures/*.v8fb` и golden `*.epf`/`*.erf`) — производные данные
  платформы 1С и **не покрываются** MIT/Apache-лицензией проекта; см.
  [NOTICE](NOTICE), [docs/provenance.md](docs/provenance.md) и
  [profiles/README.md](profiles/README.md).
- Проект не связан с 1С и не является официальным продуктом 1С; для работы
  собранных файлов нужна собственная лицензия на платформу 1С.

## Разработка

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cd npm && node --test
cd npm && node scripts/validate-server.js
```

Устройство `.v8fb`, генерация `data/`, `bundle-build`, тестирование, CI и
подготовка релиза описаны в [docs/development.md](docs/development.md).
Структура проекта:

- `src/main.rs` — CLI; `src/build_api.rs` — общая логика CLI и MCP;
- `src/mcp.rs` — stdio MCP-сервер; `src/auto_bundle.rs` — авто-режим, кэш и
  загрузка бандлов; `src/bundle.rs` — `.v8fb` v2 (per-section deflate,
  shared-секции, чтение v1);
- `src/form.rs`, `src/epf.rs`, `src/container.rs`, `src/xml.rs`,
  `src/brace.rs` — сборка форм, контейнер EPF/ERF, XML и скобочный формат;
- `src/bin/` — `bundle-build`, `gen-data`, `oracle-schema`,
  `extract-platform-model`;
- `data/` — сгенерированные данные; `tools/` — XDTO-каталоги и схемы;
  `profiles/` — релизные `.v8fb`; `tests/` — тесты и фикстуры;
  `npm/` — npm-обёртка; `.github/` — CI и релизные скрипты.
