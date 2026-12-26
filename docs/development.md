# Разработка onec-form-tool

Инженерные подробности: устройство `.v8fb`, генерация данных `data/`,
тестирование и подготовка релиза. Пользовательские инструкции (сборка, флаги,
режимы, кэш, поддерживаемые платформы и ограничения) — в
[README.md](../README.md).

## Структура проекта

- `src/main.rs` — CLI: авто- и ручной режимы, разбор флагов/env, коды 0/1/2;
- `src/build_api.rs` — общая логика сборки EPF/ERF для CLI и MCP: выбор
  режима, конфликты, бандл/профиль, сборка; до записи отклоняет `output`,
  совпадающий с исходником/бандлом/файлом `--config` или лежащий внутри
  каталога `--config` либо каталога кэша авто-режима;
- `src/mcp.rs` — stdio MCP-сервер (`onec-form-tool mcp`, `rmcp`): инструменты
  `build`, `platforms`, `inspect_bundle`; ошибки выполнения — tool result
  `isError`, неизвестный инструмент — protocol error `-32602`
  (`invalid_params`); `build` выполняется в `spawn_blocking` и сериализуется
  семафором, чтобы не блокировать runtime и не гонять запись output;
  `inspect_bundle` тоже выполняется в `spawn_blocking` под отдельным
  семафором (1), ограничивая параллельную память; отмена запроса
  (`notifications/cancelled`) проверяется до старта `build`, при ожидании
  семафора (`biased`, ветвь отмены первая) и повторно после получения permit —
  отменённая до старта или в очереди сборка не запускается и output не пишет;
  уже запущенная синхронная сборка не прерывается, её output может быть
  записан, а `rmcp` при `notifications/cancelled` подавляет ответ по
  отменённому id (клиент не получает ни `result`, ни `error`); EOF stdin
  завершает сервер после завершения текущей blocking-операции (ожидание
  ограничено сетевым таймаутом);
- `src/auto_bundle.rs` — авто-режим `--target`: разбор `bundles.json`, выбор
  бандла по `platform_range`, кэш (`.source`, атомарная загрузка, свип
  временных файлов), источники `http(s)://`, `file://` и локальный каталог;
- `src/bundle.rs` — бинарный `.v8fb` v2 (чтение v1/v2): per-section deflate,
  shared-секции, ленивая распаковка, валидация профилей и overlays, селектор
  вариантов, компилятор из `data/*`;
- `src/form.rs` — сборка управляемых форм 4/49, 4/50 и 4/59, oracle-кодеки,
  валидация noop-свойств;
- `src/epf.rs` — чтение метаданных EPF/ERF и сборка контейнера;
- `src/mxl.rs` — сборка бинарного макета MXL (`MOXCEL`) из `Template.xml`
  табличного документа (подмножество фазы A, fail-closed);
- `src/container.rs` — 32-битный контейнер 1С и raw-deflate записей;
- `src/xml.rs` — DOM-обёртка над `roxmltree`;
- `src/brace.rs` — скобочный формат 1С (`{...}`), парсер и писатель;
- `src/bin/bundle-build.rs` — компилятор `.v8fb` из `data/*`;
  `src/bin/gen-data.rs` — генератор базовых данных `data/`;
  `src/bin/oracle-schema.rs` — пробные исходники и обучение oracle-схемы;
  `src/bin/extract-platform-model.rs` — извлечение XDTO-каталога платформы;
- `tools/` — XDTO-каталоги платформ (`platform_logform_catalog.json`,
  `_8321.json`, `_8322.json`, `_8323.json`, `_8327.json`, `_85.json`,
  `_851.json`) и компактные схемы (`schema_449.json`,
  `std_table_commands.json`);
- `data/` — сгенерированные шаблоны, метаданные, пути, кодеки, события и
  карты;
- `profiles/` — релизные `.v8fb`-профили (provenance в
  [provenance.md](provenance.md));
- `tests/` — unit- и integration-тесты (включая `tests/mcp.rs` для stdio
  MCP-сервера), `tests/fixtures/` — синтетические исходники, test-only бандлы
  и golden-сборки.

## Формат `.v8fb` v2 (чтение v1/v2)

`.v8fb` — бинарный предкомпилированный бандл (не JSON и не динамическая
библиотека). Заголовок (46 байт): magic `V8FB`, версия формата u16 (`2` —
текущая записываемая, `1` — только чтение), длины manifest/payload и SHA-256
payload. `payload_sha256`, SHA-256 секций и контрольная сумма manifest
считаются по сохранённым байтам (для сжатых секций — по сжатому потоку),
поэтому проверяются при загрузке без распаковки.

Совместимость с прежними бинарями: v2-бандлы читает только новый бинарь
(эта версия); бинарь v0.1.2 и старше поддерживает только v1
(`FORMAT_VERSION = 1`) и отвергает v2 явной ошибкой «неподдерживаемая версия
формата 2 (ожидалась 1)» (fail-closed). Новый загрузчик читает v1 и v2
(включая старые v2-бандлы без shared). Бинарь и бандлы обновляются вместе:
после публикации v2-бандлов в `releases/latest` авто-режим старого бинаря
перестанет работать до обновления.

Manifest v2 (`version u16 = 2`) содержит `bundle_id`, `platform_range`,
профили и overlays (как в v1), затем таблицу секций: владелец, имя,
`offset u32`, `len u32` (длина сохранённых байт), `sha256 [32]`,
`encoding u8` (`0` = raw, `1` = raw-deflate), `raw_len u32` (несжатая длина);
в конце SHA-256 тела manifest. Manifest v1 (`version u16 = 1`) — те же поля
без `encoding`/`raw_len`, все секции raw (`raw_len = len`). Версия manifest
должна совпадать с версией заголовка. При разборе manifest отвергаются:
неизвестная версия, неизвестный `encoding`, `encoding=0` при `raw_len != len`,
`raw_len > 64 MiB` на секцию (`MAX_SECTION_RAW_LEN`) и суммарный `raw_len`
всех секций manifest > 64 MiB (`MAX_TOTAL_RAW_LEN`, агрегатная защита от
zip-bomb: 10 секций по 64 MiB дали бы пик ~640 MiB).
В manifest v2 владелец `owner = ""` (пустая строка) зарезервирован под
shared-секции (id профилей и overlay непустые); в v1 пустой `owner`
запрещён. Shared-секция валидируется fail-closed: имя только из
`REQUIRED_SECTIONS`, уникальность пары `(owner, name)` (дубликат shared с тем
же именем отвергается), покрытие payload без дыр и перекрытий как у обычных
секций, неизвестный `owner` отвергается; shared не считается секцией overlay
(у overlay по-прежнему должна быть хотя бы одна собственная секция). Старые
v2-бандлы без shared (все `owner` непустые) и v1 читаются как раньше.

Payload v2 — предразобранные секции `templates`, `item_meta`, `contexts`,
`oracle_props`, `color_maps`, `events`, `std_pictures`, `std_commands`,
`attrs_settings`, `profile_layout`; каждая сжимается отдельно
`DeflateEncoder` (`flate2`, `Compression::best()`, детерминированно). Если
сжатая длина `>=` исходной, секция хранится raw (`encoding=0`, `raw_len=len`).
Декодирование секции при `resolve`/`validate_all`: `encoding=1` —
`DeflateDecoder` + `take(raw_len + 1)` с проверкой ровно `raw_len` байт и
полного потребления stored-потока (`total_in() == len`, иначе ошибка
«лишние байты после конца deflate-потока»; любое расхождение — ошибка
fail-closed); `encoding=0` — `raw_len == len`. Ленивость:
`raw_payload` хранит сохранённые (сжатые) байты; `from_bytes_lazy`/
`load_file_lazy` проверяют заголовок, manifest, SHA-256 и границы секций без
распаковки, а `resolve` распаковывает только секции выбранного варианта
(база или активные overlay-секции), включая только реально нужные
shared-секции; строгие `from_bytes`/`load_file`/`validate_all` распаковывают и
проверяют все профили и overlay-варианты, а также все секции manifest
(включая shared и перекрытые/неиспользуемые owner-секции). Effective-секции варианта
разрешаются в порядке shared (по имени) → owner-specific секции базы
(перекрывают shared) → активные overlay-секции (перекрывают всё); если для
обязательной секции нет ни owner-specific, ни shared — ошибка «у профиля
'...' нет секции '...'».
`to_bytes` для v2 даёт побайтно тот же детерминированный v2-файл, для
загруженного v1 — возвращает исходные байты v1 (заголовок/манифест v1, raw
payload). `bundle-build` (все режимы) и `compile_*` выпускают только v2.
При сборке одинаковые по `(name, raw bytes)` секции, принадлежащие двум и
более базовым профилям, дедуплицируются в одну shared-секцию `owner=""`
(сжимается один раз; детерминированный порядок первого вхождения); секции
overlay (8.3.22/8.3.27) в shared не переносятся и остаются owner-specific.
При отсутствии дубликатов вывод не меняется байт-в-байт (одиночные бандлы).

В процессе бандл кэшируется по каноническому пути и отпечатку файла (длина +
mtime + SHA-256 первых 4 КиБ): при замене файла (в т.ч. после `--refresh`)
перечитывается, размер кэша ограничен (вытеснение); загрузка файла ограничена
лимитом 256 MiB (`BUNDLE_MAX_BYTES`) до чтения по метаданным. Хэш префикса
ловит замену файла той же длины и с тем же mtime, если изменился
заголовок/magic/начало manifest; изменение только в хвосте при неизменных
длине и mtime не обнаруживается — осознанный компромисс, чтобы не читать файл
дважды. JSON и `brace::parse` для платформенных данных в рантайме не
выполняются.

### Профили и валидация

- Ядро поддерживает профили `(form_format, form_layout)` = `(4, 49)`,
  `(4, 50)`, `(4, 59)`.
- При загрузке и сборке проверяются согласованность формата, кода версии
  платформы (`8.3.20` ↔ `80320`, `8.3.21` ↔ `80321`, `8.3.22` ↔ `80322`,
  `8.3.23` ↔ `80323`, `8.3.27` ↔ `80327`, `8.5.1` ↔ `80501`,
  `8.5.4` ↔ `80504`), версии контейнера `216/0`,
  `platform_version_patch`, `xml_schema`, диапазона и каноничность метаданных
  (без пробелов и ведущих нулей). Пара `platform` ↔ `xml_schema` для
  известных платформ фиксирована: `8.3.20`→`2.13`, `8.3.21`→`2.14`,
  `8.3.22`→`2.15`, `8.3.23`→`2.16`, `8.3.27`→`2.20`, `8.5.1`→`2.21`,
  `8.5.4`→`2.22` (проверяется в manifest профиля/overlay и в
  `PlatformProfile::validate`; для неизвестных кодов — любая каноническая
  схема). Раскладки `5/*` и любые рассогласования отвергаются.
- `PlatformProfile::validate` проверяет шаблоны формы: наличие
  `FormHead`/`FormTail`, `FormHead[0]` = 49/50/59 и длину `FormTail` 23/24/36.
  Заголовок формы v14 для 8.5.1–8.5.3 (4/59, код `80501..80503`), v15 для
  8.5.4+ (4/59, `80504+`) и v13 для 8.3 (4/49, 4/50) формируется в
  `build_form_header` по коду раскладки/платформы и в бандле не хранится.
- XML-схема исходника сверяется с `profile.xml_schema`: более новая схема
  исходника — ошибка, равная или более старая допускается (`2.16` собирается
  профилем 8.3.27/2.20, `2.13` — профилями 8.5.1/2.21 и 8.5.4/2.22).
- `platform_range` — сравнения `>=`, `>`, `<=`, `<`, `=` через запятую.
  Профиль обязан входить в свой диапазон и диапазон бандла; overlay-диапазон
  — подмножество диапазона профиля.
- `compat` — явный непустой список версий или `"*"`; пустой список не
  является wildcard.
- id профилей и overlays уникальны глобально; overlay перечисляется в
  `overlays` профиля, его `format` совпадает с профилем, `platform` и
  `xml_schema` совпадают либо являются допустимым обновлением в диапазоне,
  `compat` — подмножество compat профиля, overlay без секций отвергается.
- Монотонность overlay проверяется для `oracle_props` (все поля, включая
  `event_data`) и `events` (имена и GUID): удалять/понижать свойства и события
  базы нельзя. Остальные секции (`templates`, `contexts`, `item_meta`,
  `std_pictures`, `std_commands`, `color_maps`, `attrs_settings`,
  `profile_layout`) заменяются overlay целиком.
- Resolved-варианты — база и комбинации `база+overlay`; у overlay-варианта
  собственный id `<id-базы>+<id-overlay>` и effective-поля активного overlay
  (`platform`, `platform_range`, `format`, `xml_schema`, `compat`,
  `platform_version`).
- С `--target` активные overlay определяются по их `platform_range`, затем
  вариант сверяется с селекторами. Без `--target`, но с `--format`/`--xml`/
  `--compat`, перебираются все варианты и каждый матчится по effective-полям;
  полностью пустой селектор применяет все объявленные overlay профиля.
- Manifest не может быть пустым; секции payload покрывают payload без
  перекрытий и дыр; дубликаты ключей отвергаются; глубина AST ≤ 512;
  непроверенный count не преаллоцируется (fallible `try_reserve`,
  ограниченный `MAX_PREALLOC`); для v2 проверяются `encoding`/`raw_len` и
  лимит `MAX_SECTION_RAW_LEN` с агрегатным `MAX_TOTAL_RAW_LEN` на manifest;
  shared-секции валидируются по тем же правилам
  (`owner=""`, известное имя, уникальность, покрытие payload, v1 — отказ).
  `CompiledBundle::to_bytes` сохраняет manifest, overlays и payload побайтно
  (v2 — в v2, загруженный v1 — в v1), включая shared-записи.

### `bundle-build`

```sh
bundle-build [--data <dir>] [--catalog <json>] [--out <file>] \
  [--range | --range-85 | --only-85 | --only-851]
```

- по умолчанию: `--data data`, `--catalog tools/platform_logform_catalog.json`,
  `--out tests/fixtures/platform-8.3.20.v8fb` (одиночный бандл 8.3.20);
- `--range` — диапазонный бандл `>=8.3.20,<8.3.28`: база 8.3.20/4/49,
  база 8.3.21/4/49 + overlay 8.3.22, база 8.3.23/4/50 + overlay 8.3.27;
  каталоги `_8321`/`_8322`/`_8323`/`_8327` берутся из каталога файла
  `--catalog`; по умолчанию `--out profiles/platform-range-8.3.20-8.3.27.v8fb`;
- `--only-85` — отдельный бандл 8.5.4 `>=8.5.4,<8.6` (профиль 8.5.4, 4/59,
  XML 2.22, 69/2939); по умолчанию `--out profiles/platform-8.5.4.v8fb`;
- `--only-851` — отдельный бандл 8.5.1 `>=8.5.1,<8.5.4` (профиль 8.5.1, 4/59,
  XML 2.21, 68/2859); по умолчанию `--out profiles/platform-8.5.1.v8fb`;
- `--range-85` — combined-бандл `>=8.3.20,<8.6` (8.3-профили + 8.5.1 + 8.5.4),
  только тестовая фикстура, в `bundles.json` не входит; по умолчанию
  `--out tests/fixtures/platform-range-8.3.20-8.5.v8fb`;
- режимы взаимоисключающие. Компилятор проверяет покрытие каталога и пишет
  результат во временный файл в каталоге `--out`, проверяет SHA-256 и полное
  декодирование, затем атомарно переименовывает. Сборка детерминирована и
  выпускает `.v8fb` v2 (per-section deflate, несжимаемые секции — raw).

## Генерация данных `data/`

Все таблицы в `data/` — собственные сгенерированные данные. Для обучения
нужна установленная платформа 1С:Предприятие 8 в режиме Designer (загрузка
`/LoadExternalDataProcessorOrReportFromFiles` и выгрузка
`/DumpExternalDataProcessorOrReportToFiles`); в самом инструменте платформа не
используется.

### Общий pipeline

1. `extract-platform-model` извлекает XDTO-каталог `logform` из ресурсов
   платформы:

   ```sh
   cargo run --release --bin extract-platform-model -- \
     --res <mngbase_root.res> --core-res <mngcore_root.res> \
     --out tools/platform_logform_catalog.json
   ```

   Для 8.3.20 в каталоге 65 `objectTypes` и 94 `valueType`; каталоги
   `_8321`/`_8322` (66/95/2384), `_8323` (66/2404), `_8327` (66/2405),
   `_85` (69/130/2939), `_851` (68/130/2859) извлекаются аналогично.

2. `gen-data` переносит базовые данные из эталонного проекта (в нём должны
   быть `src/epf/<Имя>.xml`, каталог `<Имя>/` и `build/<Имя>.epf`):

   ```sh
   cargo run --release --bin gen-data -- --reference <каталог> --out data
   ```

   Результат: `templates_449.json`, `events.json`,
   `attrs_settings_base64.txt`, `std_pictures.json`, `props_449.json`; схема
   свойств — `tools/schema_449.json`.

3. `oracle-schema` строит пробные исходники, а по собранным платформой EPF
   вычисляет шаблоны, бинарные пути, кодеки и события:

   ```sh
   # 1. Базовые шаблоны и метаданные новых типов элементов
   cargo run --release --bin oracle-schema -- emit-baseline <dir>
   #    собрать платформой <dir>/out.epf
   cargo run --release --bin oracle-schema -- learn-baseline <dir> data

   # 2. Все свойства элементов + события + свойства Form
   cargo run --release --bin oracle-schema -- emit-props <dir> <catalog.json>
   #    собрать платформой <dir>/<ctx>/out.epf, FormEvents/out.epf, FormProps/out.epf
   cargo run --release --bin oracle-schema -- learn-props <dir> <catalog.json> data

   # 3. Карты цветов/стилей и стандартных картинок
   cargo run --release --bin oracle-schema -- emit-color-map <dir>
   #    собрать ColorMap/out.epf и FontMap/out.epf
   cargo run --release --bin oracle-schema -- learn-color-map <dir> data

   cargo run --release --bin oracle-schema -- emit-picture-map <dir> <names.txt>
   #    собрать PictureMap/out.epf
   cargo run --release --bin oracle-schema -- learn-picture-map <dir> data

   # 4. Контекстная карта стандартных команд: ctx<TAB>command
   cargo run --release --bin oracle-schema -- emit-command-map <dir> <names.tsv>
   #    собрать <dir>/<ctx>/out.epf
   cargo run --release --bin oracle-schema -- learn-command-map <dir> data
   ```

   `learn-baseline` определяет поколение 4/49 по результату платформенной
   сборки (тела `Field` 59/`raw[0]=37` и `PDFDocumentField` 60 против 57/35 у
   8.3.20), а не по наличию `<PDFDocumentField>` в исходном XML.

### Наборы данных

**4/49, 8.3.20.** `templates_449.json`, `templates_oracle_449.json`,
`item_meta_449.json`, `oracle_props_449.json` (65 контекстов, 2272 свойства,
включая 58 свойств `Form`), `color_maps_449.json`, `std_pictures_449.json`,
`std_commands_449.json`, `props_449.json`, `events.json`,
`attrs_settings_base64.txt`.

**4/49, 8.3.21/8.3.22.** Каталоги `_8321`/`_8322` идентичны (66 `object_types`,
95 `value_types`, 2384 свойства; добавлены `PDFDocumentField`, `Table` в
контекстах, `GanttChartField.TableLocation`, `Table.AllowGettingCurrentRowURL`,
enum `GanttChartTableLocation`). Данные:
`templates_449_8321.json`, `templates_oracle_449_8321.json`,
`item_meta_449_8321.json`, `oracle_props_449_8321.json` (66/2384, 17
глобальных событий), `oracle_props_449_8322.json` (то же плюс
`Table.Events.URLGetProcessing`/`URLListGetProcessing`; путь `Border`
нормализован к слоту рамки). Шаблоны 8.3.21 и 8.3.22 идентичны: `Field`
59/`raw0=37`, `PDFDocumentField` 60, Gantt `raw39` 12, `Table` 99,
`FormTail` 23. Профиль 8.3.21 (`platform-8.3.21`, `[8.3.21,8.3.23)`, XML
2.14, compat `["8.3.21","8.3.22"]`) содержит полные секции; overlay 8.3.22
(`platform-8.3.22-overlay`, `[8.3.22,8.3.23)`, XML 2.15, compat `["8.3.22"]`)
— только `oracle_props` и `profile_layout`; effective id —
`platform-8.3.21+platform-8.3.22-overlay`. Общие с 8.3.20 карты
переиспользуются и компилируются в самодостаточные секции профиля/overlay.

**4/50, 8.3.23/8.3.27.** `templates_450.json`, `templates_oracle_450.json`,
`item_meta_450.json`, `props_450.json`, `oracle_props_450.json` (66/2404);
`templates_450_8327.json`, `templates_oracle_450_8327.json`,
`item_meta_450_8327.json`, `oracle_props_450_8327.json` (66/2405); общие
`color_maps_450.json`, `std_pictures_450.json`, `std_commands_450.json`,
`events.json`, `attrs_settings_base64.txt`. База 8.3.23
(`platform-8.3.23`, `[8.3.23,8.3.28)`, XML 2.16, 4/50) содержит полные
секции; overlay 8.3.27 (`platform-8.3.27-overlay`, `[8.3.27,8.3.28)`, XML
2.20, версия 80327) — только отличающиеся секции (`oracle_props` и
`profile_layout`). XML-загрузчик 8.3.27 отвергает 25 из 30 событий
`Table.Events`, но бинарный шаблон и каталог совпадают с 8.3.23, поэтому
`oracle_props_450_8327.json` восстановлен из базы (все 30 событий с теми же
GUID/путями), а монотонность overlay проверяется при сборке и загрузке.
`learn-baseline`/`learn-props` учитывают layout 50 (`FormTail` 24 слота,
`PDFDocumentField` с обязательными вложенными элементами 42/52/58 и новые
свойства `InputField`/`GanttChartField`/`Table`/`Form`/`PDFDocumentField`).

**4/59, 8.5.4.** Каталог `platform_logform_catalog_85.json` (69 `objectTypes`,
130 `valueTypes`, 2939 свойств). Данные: `templates_459.json`,
`templates_oracle_459.json`, `item_meta_459.json`, `props_459.json`,
`oracle_props_459.json`, `color_maps_459.json`, `std_pictures_459.json`,
`std_commands_459.json`, `attrs_settings_459.txt`. Генерация:

```sh
cargo run --release --bin oracle-schema -- emit-baseline <dir> 8.5
#    собрать платформой <dir>/out.epf
cargo run --release --bin oracle-schema -- learn-baseline <dir> data
cargo run --release --bin oracle-schema -- emit-props <dir> tools/platform_logform_catalog_85.json
#    собрать платформой <dir>/<ctx>/out.epf
cargo run --release --bin oracle-schema -- learn-props <dir> tools/platform_logform_catalog_85.json data
```

Профиль `platform-8.5.4` (4/59, XML 2.22, compat `8.5.4`, диапазон
`>=8.5.4,<8.6`, контейнер `{216,0,{80504,0}}`, header v15, `props[0]=59`,
`FormTail` 36 слотов, `Field` 74/`raw0=48`). Генератор воспроизводит 3
свойства формы через реальные эффекты (`ScaleVariant` → слот 61,
`WindowViewMode` → слот 55, `CreateButtonsGroupPicture` → слот 51) и 76
записей панелей `RowActionsPanel`/`SelectedItemsActionsPanel` как
`platform_rejected` (платформа молча отбрасывает явные панели). Часть свойств
остаётся `noop` с валидацией по каталогу (enum/boolean/integer/decimal/
string, `LFEDataPath`, `Color`, `CommandsContent`, `FormItemRef` и др.);
неизвестный тип каталога — ошибка fail-closed.

**4/59, 8.5.1.** Каталог `platform_logform_catalog_851.json` (68
`objectTypes`, 130 `valueTypes`, 2859 свойств; в каталоге отсутствует
`RepresentableDocumentField`). Данные: `templates_851.json`,
`templates_oracle_851.json`, `item_meta_851.json`, `oracle_props_851.json`;
общие файлы взяты без копий: `props_459.json`, `events.json`,
`std_pictures.json`, `std_pictures_459.json`, `color_maps_459.json`,
`std_commands_459.json`, `attrs_settings_459.txt`. Генерация:

```sh
cargo run --release --bin oracle-schema -- emit-baseline <dir> 8.5.1
#    собрать платформой <dir>/out.epf
cargo run --release --bin oracle-schema -- learn-baseline <dir> data
cargo run --release --bin oracle-schema -- emit-props <dir> tools/platform_logform_catalog_851.json
#    собрать платформой <dir>/<ctx>/out.epf
cargo run --release --bin oracle-schema -- learn-props <dir> tools/platform_logform_catalog_851.json data
```

Профиль `platform-8.5.1` (4/59, XML 2.21, compat `8.5.1`, диапазон
`>=8.5.1,<8.5.4`, контейнер `{216,0,{80501,0}}`, header v14, `props[0]=59`,
`FormTail` 36 слотов). 8.5.1 поддерживает `ScaleVariant`, `WindowViewMode`,
`CreateButtonsGroupPicture`, `TextSize`, `FormBag`, `CommandSet` и вложенный
`Table` как 8.5.4, но отвергает `RepresentableDocumentField`; явные панели
`RowActionsPanel`/`SelectedItemsActionsPanel` и `Table.RowActionsShowType=ShowAlways`
отвергаются (74 записи `platform_rejected`, в 8.5.4 — 76). В 8.5.1
`PictureField.PictureColor`/`TextColor` меняют оба слота `raw39` (10 и 25) в
4-элементном формате цвета `{4,kind,{arg},kind}`; `PictureDecoration.TextColor`/
`PictureColor` остаются `noop` (отдельной oracle-пробы нет). Golden —
`tests/fixtures/Oracle851Features.xml` и собранный 8.5.1.1664
`tests/fixtures/Oracle851Features.epf` (7353 байт, sha256
`d84409f9dd11bcba83f3226f73f3cee9a31a10dd35903f673d56be9e6acb2d98`).

## Метаданные EPF/ERF (фазы A–C)

- Корень: `Name`, `Synonym`, `Comment`, `DefaultForm`, `AuxiliaryForm`
  (`inner4`: EPF idx 6, ERF idx 11; ссылка `...Form.<Имя>` резолвится в UUID
  формы); у ERF `MainDataCompositionSchema` — только непустая ссылка
  `ExternalReport.<Имя>.Template.<Макет>` на `Template` вида
  `DataCompositionSchema` (UUID в `inner4[5]`, пара шаблона добавляется в
  `copyinfo`; вариант `Ext/MainDataCompositionSchema.xml` отвергается).
  Отвергнутые платформой свойства (`IncludeHelpInContents`,
  `ExtendedPresentation`, `Explanation`, `UsePurposes`,
  `UseStandardCommands`) и неизвестные свойства корня — ошибка fail-closed;
  пустые ERF `DefaultSettingsForm`/`AuxiliarySettingsForm`/
  `DefaultVariantForm`/`VariantsStorage`/`SettingsStorage` игнорируются, как
  платформой.
- `ChildObjects`: `Form` (управляемые формы), `Attribute` (инлайн в заголовке
  объекта; группы EPF `ec6bb5e5-...`, ERF `7e7123e0-...`; типы `xs:string`
  → `S` (`Length=0` — `{"S"}`; `AllowedLength` `Variable`=1/`Fixed`=0),
  `xs:decimal` → `N` (`AllowedSign` `Any`=0/`Nonnegative`=1), `xs:dateTime`
  → `D` (`DateTime` → `{"D"}`, `Date` → `{"D","D"}`, `Time` → `{"D","T"}`),
  `xs:boolean` → `B`; ссылочные `cfg:CatalogRef.*`/`DocumentRef.*`/`EnumRef.*`
  → `{"#",TypeId}` по `GeneratedType category="Ref"` в каталоге `--config`,
  с добавлением пары объекта и `generated_types` в `copyinfo`; составные типы
  → `{"Pattern",...}` сортировкой по внутренним TypeId/clsid платформы
  (проверено на `EnumRef`/`DocumentRef`/`xs:string`/`CatalogRef`)),
  `TabularSection` (инлайн; нужны `GeneratedType` `TabularSection` и
  `TabularSectionRow`; группы EPF `2bcef0d1-...` + `5d24a9d1-...`, ERF
  `b077d780-...` + `c339c860-...`; свойства `ToolTip`/`FillChecking`
  `ShowError`; вложенные `Attribute` — те же богатые, ссылочные типы в ТЧ
  допустимы; `Use` отвергается), `Template` (`SpreadsheetDocument`=0,
  `BinaryData`=1, `HTMLDocument`=3, `TextDocument`=4,
  `DataCompositionSchema`=6, `DataCompositionAppearanceTemplate`=7,
  `AddIn`=9; `GeographicalMap` отвергается; записи `<uuid>` и `<uuid>.0`,
  имена в `versions`; обычные макеты в `copyinfo` не входят, кроме
  `HTMLDocument` — платформа добавляет его пару в `copyinfo`). `Command` и
  `StandardCommand` отвергаются («не является подчинённым»), как и неизвестные
  дочерние объекты.
- Слоты свойств `Attribute` (`inner(23)`): `PasswordMode` (2), `Format` (3),
  `ToolTip` (4), `MarkNegatives` (5), `Mask` (6), `MultiLine` (7),
  `MinValue`/`MaxValue` (8/9: `{"U"}` nil, `{"N",val}`, `{"D",YYYYMMDDHHMMSS}`),
  `ChoiceFoldersAndItems` (10: `Items`=0, `FoldersAndItems`=2; `Folders` —
  fail-closed), `ChoiceForm` (11: UUID своей формы или формы конфигурации по
  `--config`, иначе ZERO; форма конфигурации добавляет пару вида 2 в
  `copyinfo`), `QuickChoice` (12: `DontUse`=0/`Use`=1/`Auto`=2; булево
  отвергается), `FillChecking` (13: `DontCheck`=0/`ShowError`=1),
  константы 14 `{5006,0}`, 15 `{3,0,0}`, `ChoiceParameters` (16: пусто
  `{0,0}`, непустое `{0,n,"Имя",{"#",5c14e26f-...,{0,TypeId,ZERO}}}` для
  `xr:DesignTimeRef` `.<Имя>.EmptyRef`), `ExtendedEdit` (17), `EditFormat`
  (18), 19 `{"S",""}`, 20 `0`, `CreateOnInput` (21: `Auto`=0/`Use`=2),
  `ChoiceHistoryOnInput` (22: `Auto`=0/`DontUse`=1).
  `Indexing`/`FullTextSearch`/`DataHistory` принимаются и игнорируются
  (платформа пишет предупреждение «не входит в состав объекта метаданных
  Attribute», но сборка успешна); `FillFromFillingValue`/`FillValue`/`Use`
  отвергаются; `ChoiceParameterLinks` непустой — fail-closed (синтаксис не
  установлен).
- `Template` payload: `TextDocument` — raw-байты `Template.txt`;
  `BinaryData`/`AddIn` — скобочный `{1,{#base64:...}}` из `Template.bin`;
  `HTMLDocument` — `Ext/Template.xml` (`Help/Page`, одна страница) +
  `Ext/Template/<lang>.html`; payload `{5,1,"lang",{#base64:<BOM+HTML>},0}`,
  разметка канонизируется (закрывающие теги кроме `<br>`, кавычки, нижний
  регистр, сырые `script`/`style`, BOM); `SpreadsheetDocument` — бинарный
  MXL (`MOXCEL\0`, версия `11` для 8.3.20–8.3.21 и `12` для 8.3.22+ и
  8.5.x, BOM + скобочный документ), собираемый `src/mxl.rs` из
  `Template.xml` (поддержано подмножество: языки, колонки, строки/ячейки с
  `f`/`parameter`/`detailParameter`/`tl`/`v`/`d`/`r`, форматы, шрифты
  `Absolute`/`StyleItem style:NormalTextFont`, `NamedItemCells`; в 8.5.x
  `StyleItem` кодируется тегом 8, а цвета — `{4,3,{...},3}`; неизвестные
  элементы отвергаются; `xs:decimal`/`xs:boolean`/`protection` и высота
  шрифта валидируются строго, `xs:dateTime` проверяется на полный формат
  и диапазоны (месяц/день/високосность/время), `indexTo >= index` при пределах
  `index`/`indexTo` <= 1 000 000 и сумме строк <= 65 536, дубли
  `languageSettings`/`templateMode`/`defaultFormatIndex`/`height` и
  вложенных полей (`currentLanguage`/`defaultLanguage`, `<row>`,
  `columns`/`columnsItem`, `namedItem`/`area`, `cell`, `item` формата) —
  ошибка fail-closed); `DataCompositionAppearanceTemplate` — XML с BOM и
  CRLF (в 8.5 добавляется `xmlns:pal=...`); `DataCompositionSchema` —
  исходный XML с UTF-8 BOM (платформа в golden упаковывает его во внутренний
  трёхчастный конверт; принят платформами 8.3.20/8.3.27/8.5.1, dump-back
  совпадает с golden — см. `docs/provenance.md`).
- Кросс-платформенные отличия: ERF `inner4` — версия 4 (13 элементов) в
  8.3.x и версия 5 (14 элементов, последний ZERO) в 8.5.1/8.5.4 (код
  платформы >= 80501); дескриптор управляемой/вспомогательной формы —
  `{13,...}` в 8.3.x, `{14,...,0}` в 8.5.1, `{15,...,0,1}` в 8.5.4;
  обычная форма `.0` (`[form,module]`) не меняется.
- `InternalInfo`: дублирующийся `GeneratedType category="Object"` — ошибка;
  отсутствие — платформа генерирует случайные `TypeId`/`ValueId` (инструмент
  делает то же через `gen_uuid`, поэтому байты недетерминированы); лишние
  `GeneratedType` других категорий игнорируются (платформа пишет
  предупреждение); дублирующийся `GeneratedType` с совпадающим `name`
  (category=Ref) в `--config` — ошибка fail-closed; дубли контейнеров
  `InternalInfo`/`Properties`/`ChildObjects` у корня, `Attribute`,
  `TabularSection`, `Template` и `Form` — ошибка; имена из XML (форм,
  макетов, языка `<Page>`, объектов `--config`, ссылочных типов) —
  одиночный компонент пути с проверкой нахождения внутри каталога;
  ссылки layout формы (`metadata`, `ChoiceForm`, `cfg:`-типы,
  `CommonCommand`) в `--config` также проверяются как одиночные компоненты
  пути (`validate_path_name`/`checked_join`); `DefaultForm`/`AuxiliaryForm`
  — полный формат `<ExternalDataProcessor|ExternalReport>.<Имя>.Form.<Форма>`
  (точный регистр); `ChoiceForm` — тот же формат для своей формы или
  `<Вид>.<Имя>.Form.<Форма>` (форма конфигурации через `--config`, также с
  проверкой имени); `MinValue`/`MaxValue` — конечные числа, даты
  `xs:dateTime` (включая MXL-ячейки) — формат и диапазоны
  месяца/дня/времени; дубли `ChoiceParameters` и атрибут `name` в чужом
  пространстве имён — ошибка.
- Свойства дескриптора формы (`Forms/<Имя>.xml`, управляемые и обычные
  формы): `FormType` обязателен (`Managed`/`Ordinary`); `IncludeHelpInContents`
  (строго `true`/`false`) кодируется в `class_body[2]` (`1`/`0`),
  `UsePurposes` — в `class_body[4]` как
  `{n,{"#",1708fdaa-cbce-4289-b373-07a5a74bee91,<код>},...}`
  (`PlatformApplication`=1, `MobilePlatformApplication`=2, пустой список `{0}`,
  порядок и повторы сохраняются), `ExtendedPresentation` — в `inner[2]` как
  `lstr_meta` (`{0}` или `{count,"lang","text",...}`). `class_body[3]` —
  признак типа формы (`1` — Managed, `0` — Ordinary); версия заголовка
  выбирается как для управляемых форм (`13` для 8.3, `14`/`15` для 4/59
  8.5.1–8.5.3/8.5.4+; для обычной формы 8.5.1.1664 подтверждена v14).
  Неизвестные значения/структуры и свойства дескриптора — ошибка fail-closed.
- Обычные формы (`FormType Ordinary`): исходник `Forms/<Имя>/Ext/Form.bin`
  проверяется как вложенный контейнер ровно с записями `form`, `module`
  (`form` — непустой UTF-8 скобочный документ, `module` — UTF-8; допускается
  пустой модуль с BOM); его байты пишутся в запись `<uuid>.0` без изменений
  (платформа 8.3.20.2257 копирует `Form.bin` побайтно), заголовок `<uuid>`
  собирается из дескриптора; отдельные `Ext/Form.xml` и
  `Ext/Form/Module.bsl` для обычной формы отвергаются, отсутствие/повреждение
  `Form.bin` — ошибка. `DefaultForm`/`AuxiliaryForm` резолвятся на обычные
  формы так же, как на управляемые; EPF и ERF используют общий код (у ERF
  свои классы групп форм/`copyinfo`, report-bag управляемых форм).
- `copyinfo` (сверено с платформами 8.3.20.2257 и 8.5.1.1664): пары форм
  включаются только для форм, на которые ссылаются `DefaultForm`/
  `AuxiliaryForm` (остальные формы в `copyinfo` не попадают); пара объекта и
  начальная запись `generated_types` добавляются только при наличии
  управляемой формы в `ChildObjects` (у EPF/ERF только с обычными формами
  `copyinfo` содержит лишь пары форм, а `generated_types` = `{0}`).
- В `src/form.rs` report-bag добавляется только формам отчёта с отчётными
  свойствами (`ReportFormType` и т.п.): вспомогательная форма ERF без них
  кодируется как обычная управляемая форма (сверено с golden 8.3.20.2257).
- Golden-фикстуры `tests/fixtures/OracleMeta*.xml` + каталоги и
  `OracleMeta*.epf/.erf` собраны платформой 8.3.20.2257-r10 (исходные кейсы
  `epf_attr`, `epf_attrs_types`, `epf_ts_gen`, `epf_ts_gen_dp`,
  `epf_tpl_text/bin/mxl`, `epf_aux_form`, `erf_attr`, `erf_ts_gen`,
  `erf_aux_form`, `erf_dcs_tpl`, а для фазы B — `OracleMetaOrdinaryForm`,
  `OracleMetaOrdinaryDefaultForm`, `OracleMetaOrdinaryReport`). Тест
  `builds_meta_fixtures_equivalent_to_golden_8320` сверяет структуру
  root/header/entries/versions (volatile UUID `versions` игнорируются),
  MXL/текст/BinaryData — побайтно, вложенные контейнеры (включая обычную
  форму `[form,module]`) — по именам и байтам записей; для DCS сверяется
  наличие XML в `.0` и метаданные. Тест
  `meta_fixtures_build_on_profiles_851_and_854` проверяет
  сборку и совпадение root-заголовка метаданных на 8.5.1/8.5.4 (формы 4/59
  отличаются раскладкой, поэтому их form0 не сравнивается с 4/49 golden).
  Негативные тесты покрывают Command/StandardCommand, отвергнутые свойства
  корня, неизвестные типы/свойства реквизитов, `TabularSection` без
  `InternalInfo` и с `Use`, дубль/отсутствие Object `GeneratedType` и
  `Ext/MainDataCompositionSchema.xml`, а также обычные формы без/с битым
  `Form.bin`, неверный порядок записей `Form.bin`, конфликтующие
  `Ext/Form.xml`/`Module.bsl`, отсутствующий/неизвестный `FormType` и
  неизвестные значения/структуры `IncludeHelpInContents`, `UsePurposes`,
  `ExtendedPresentation`.
- Фаза C (богатые реквизиты/ТЧ, макеты, DCS/MXL, кросс-платформенные
  отличия): `tests/fixtures/p_*`, `x_*`, `cf_ref` и `tests/epf_phase_c.rs`.
  Golden 8.3.20 (`p_a_rich_safe.epf`, `p_erf_rich_safe.erf`,
  `p_ts_props/two/noattrs`, `p_ts_ref_cfg`, `p_tpl_html/addin_synth/appearance/
  dcs_props/mxl_props`, `x_epf_rich`, `x_form_ordinary`, `p_ref_*`)
  сверяются структурно (UUID `versions` и timestamp вложенных контейнеров
  игнорируются; MXL/HTML/AddIn/Appearance — побайтно/по скобочному дереву;
  DCS — наличие raw-XML в `.0` против конверта golden). Для 8.3.27/8.5.1
  добавлены golden `*_8327`/`*_851`; для 8.5.4 (без образа платформы)
  проверяется совпадение корневого заголовка метаданных и payload-макетов с
  8.5.1, а также версии `inner4`/дескрипторов форм (`5`/`14`→`15`).
  Пробы MXL: 8.3.20/8.3.21 — v11, 8.3.22/8.3.23/8.3.27/8.5.1 — v12
  (8.3.22 — фактическая граница смены версии; 8.5.1 дополнительно меняет
  кодирование шрифта StyleItem/цветов). Платформенный dump-back наших
  DCS/MXL на 8.3.20.2257, 8.3.27.2342, 8.5.1.1664 чистый, `Template.xml`
  совпадает с dump-back golden.

## Тестирование и golden-фикстуры

Запуск: `cargo test`.

- Unit-тесты в `src/` покрывают загрузчик и валидатор `.v8fb` (magic,
  версии v1/v2, SHA-256, границы секций, дубликаты ключей, hostile count,
  per-section deflate/raw, битый deflate/`raw_len`/усечение/zip-bomb,
  ленивую распаковку и строгую проверку, round-trip v1/v2,
  `platform_range`/селекторы, монотонность overlay), формат контейнера,
  скобочный формат, auto-режим и CLI.
- Глубина вложенности XML (`src/xml.rs`, `MAX_XML_DEPTH = 512`) и скобочного
  формата (`src/brace.rs`, `MAX_BRACE_DEPTH = 512`) ограничена; превышение —
  обычная ошибка парсинга `XML: превышена максимальная глубина вложенности
  (512)` / `скобочный формат: превышена максимальная глубина вложенности
  (512)`, обходы итеративные (без stack overflow); тесты на границе
  512/513/10000 и deep-XML через CLI/MCP.
- Integration-тесты в `tests/` проверяют профили 4/49, 4/50, 4/59 и overlay,
  селекторы, покрытие каталогов (`catalog_coverage.rs`), CLI (`cli.rs`),
  авто-режим (`cli_auto.rs`), устойчивость к враждебным входам
  (`hostile_alloc.rs`), MCP (`mcp.rs`: схемы, аргументы, ошибки протокола,
  замена бандла/кэш, конкурентные сборки, EOF).
- Известное ограничение stdio-транспорта `rmcp`: строка с некорректным JSON
  пропускается без JSON-RPC ответа (parse error не отправляется), следующий
  валидный запрос обслуживается; EOF stdin завершает сервер с кодом 0.
- Авто-режим тестируется без реального интернета: локальный HTTP-сервер на
  `127.0.0.1:0`, `file://` и локальный каталог; проверяются выбор бандла,
  кэш, `--offline`, `--refresh`, битый sha256, лимиты манифеста (512 записей,
  1 MiB) и бандла (256 MiB), `.source`, пересечения `platform_range`, свип
  временных файлов и конфликты режимов.
- Все фикстуры в `tests/fixtures/` синтетические; реальные обработки в
  репозиторий не входят. Golden `.epf`/`.erf` собраны платформами 1С
  (8.3.20, 8.3.21, 8.3.22, 8.3.23, 8.3.27, 8.5.1, 8.5.4); эквивалентность
  проверяется структурно (дерево `form0`/скобочные структуры), а не только по
  байтам. Тесты сверяют корневой `bundles.json` с релизными файлами
  `profiles/` по sha256/size; test-only бандлы лежат в `tests/fixtures/`.
  После пересборки бандлов обновите манифест.

## Подготовка релиза

1. Собрать релизные бандлы:

   ```sh
   cargo run --release --bin bundle-build -- --range \
     --data data --catalog tools/platform_logform_catalog.json \
     --out profiles/platform-range-8.3.20-8.3.27.v8fb
   cargo run --release --bin bundle-build -- --only-85 \
     --data data --catalog tools/platform_logform_catalog.json \
     --out profiles/platform-8.5.4.v8fb
   cargo run --release --bin bundle-build -- --only-851 \
     --data data --catalog tools/platform_logform_catalog.json \
     --out profiles/platform-8.5.1.v8fb
   ```

2. Убедиться, что `bundles.json` в корне репозитория содержит актуальные
   `sha256` и `size` для `platform-range-8.3.20-8.3.27.v8fb`,
   `platform-8.5.1.v8fb` и `platform-8.5.4.v8fb` (записи не пересекаются по
   `platform_range`).

3. При бампе версии обновить её согласованно: `Cargo.toml`, `npm/package.json`,
   `server.json` (верхнеуровневый `version` и `packages[0].version`) и
   `.github/release-body.md` (`[X.Y.Z]`). Job `release` в `ci.yml` проверяет
   совпадение версий `npm/package.json` и `server.json` с `Cargo.toml`/тегом
   (`node -p`) и запускает офлайн-валидатор
   `node npm/scripts/validate-server.js` (identity, схема, env), а
   `npm-publish.yml` — совпадение identity/версий `npm/package.json` и
   `server.json` с тегом до `npm publish`.

4. К GitHub Release с тегом workflow прикладывает `bundles.json`,
   `platform-range-8.3.20-8.3.27.v8fb`, `platform-8.5.1.v8fb`,
   `platform-8.5.4.v8fb` и их `.sha256` автоматически. При `--bundle-url` по умолчанию
   `https://github.com/OniVe/onec-form-tool/releases/latest/download`
   манифест запрашивается как `<base>/bundles.json`, бандл — как
   `<base>/<file>` (HTTP-клиент `ureq` с rustls, редиректы поддерживаются).

5. Локальная проверка без релиза: скопировать `bundles.json` и все три `.v8fb`
   в один каталог и запустить сборку с `--bundle-url ./<каталог>` или
   `file:///...`. Combined-бандл `platform-range-8.3.20-8.5.v8fb` (`--range-85`)
   остаётся тестовой фикстурой и в релизный манифест не входит.

6. Публикация npm-пакета `onec-form-tool` и записи MCP Registry
   (`io.github.OniVe/onec-form-tool`) выполняется workflow
   `.github/workflows/npm-publish.yml` по тегу `v*` (или вручную
   `workflow_dispatch` на теге `refs/tags/v*`): тесты обёртки, валидация
   `server.json` и проверка identity/версий до публикации, ожидание полного
   набора ассетов GitHub Release, `npm publish` через OIDC trusted publishing,
   публикация в MCP Registry через `mcp-publisher login github-oidc` и
   проверка записи в реестре после публикации.
   Для `npm publish` нужна настройка trusted publisher на npm для пакета
   `onec-form-tool` (репозиторий `OniVe/onec-form-tool`, workflow
   `npm-publish.yml`). Локально `npm publish` не запускается; перед тегом
   проверяются `cd npm && node --test`,
   `node npm/scripts/validate-server.js` и `npm pack --dry-run` в `npm/`
   (валидатор — dev-инструмент и в тарбол не входит: `files` содержит только
   `scripts/install.js`).

## CI и публикация

`.github/workflows/ci.yml` запускается на push в `main` (и `master`), теги `v*`,
pull request и вручную (`workflow_dispatch`). Job `test` (Windows и Linux)
проверяет LF-переводы строк по `.gitattributes` (каталоги `data/**`,
`tests/fixtures/**`, `tools/**` и `*.bat`/`*.cmd` исключены), запускает
`cargo fmt --all -- --check`, `cargo clippy --locked --all-targets -- -D warnings`,
`cargo test --locked` и `cargo build --release --locked`. На Linux дополнительно
шаг «Test release scripts» гоняет автотесты релизных скриптов
(`python3 .github/scripts/test_platforms.py` и
`bash .github/scripts/test_release_state.sh` с mock `gh`), а шаг
«Verify release bundles and manifest» собирает `bundle-build --range` и
`--only-85`, `--only-851` во временный каталог, сверяет байты, sha256 и размер с
`profiles/*.v8fb` и `bundles.json` и проверяет чистоту `git diff`.

Job `msrv` (ubuntu-latest) ставит Rust 1.89.0 и проверяет заявленный в
`Cargo.toml` MSRV командой `cargo check --locked --all-targets`; job входит в
`needs` job `release`, поэтому релиз не публикуется при нарушении MSRV.

Job `npm` (windows-latest и ubuntu-latest, Node 24) запускает `node --test` в
каталоге `npm` — тесты обёртки без сети (локальный HTTP-сервер и fake-бинарник;
каждый тест-файл использует собственный temp-каталог vendor через внутренний
`ONEC_FORM_TOOL_VENDOR_ROOT` и не трогает `npm/vendor`) — и
`node scripts/validate-server.js` (офлайн-валидация `server.json`). Job `npm`
входит в `needs` job `release`, поэтому релиз гейтится тестами и валидатором
обёртки.

Список платформ — единый источник `.github/platforms.json` (7 платформ); из него
`job platforms` строит матрицу сборки. `build-matrix` собирает все платформы на
push в `main`/`master` и `workflow_dispatch` (не на PR и не на теге). По тегу
`vX.Y.Z` job `release` проверяет, что `version` в `Cargo.toml` совпадает с тегом,
версии `npm/package.json` и `server.json` совпадают с версией `Cargo.toml`,
а `.github/release-body.md` не пуст и содержит `[X.Y.Z]`, собирает архивы
(`.zip` для Windows, `.tar.gz` для Unix) + сырые бинарники + `.sha256` и отдаёт
их workflow-артефактами. Job `publish-release` скачивает полный набор, добавляет
`bundles.json` и `profiles/*.v8fb` с `.sha256`, проверяет состав по
`python3 .github/scripts/platforms.py names <версия>` и sha256 каждого файла
(`release-state.sh` различает `missing` / `ok <draft> <names>` / `error`),
создаёт черновик, подписывает файлы GitHub-аттестациями и публикует релиз только
целиком. Полный опубликованный релиз — no-op; неполный черновик пересоздаётся;
опубликованный релиз с другим набором ассетов не пересоздаётся (fail-closed:
для изменения состава нужен новый тег/версия). При сбое или отмене удаляется
только черновик; опубликованный релиз не удаляется никогда.

Локальная проверка без GitHub:

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --offline -j 1
cargo build --release --offline --locked
python3 .github/scripts/platforms.py matrix
python3 .github/scripts/platforms.py names 0.1.0
python3 .github/scripts/test_platforms.py
bash .github/scripts/test_release_state.sh
bash -n .github/scripts/release-state.sh
(cd npm && node --test)
(cd npm && node scripts/validate-server.js)
(cd npm && npm pack --dry-run)
```
