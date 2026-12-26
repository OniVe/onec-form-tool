# Происхождение данных и артефактов

Код `onec-form-tool` распространяется под двойной лицензией MIT OR
Apache-2.0 ([LICENSE-MIT](../LICENSE-MIT), [LICENSE-APACHE](../LICENSE-APACHE)).
Данные, извлечённые из платформы 1С:Предприятие, и производные от них
бандлы/фикстуры **не покрываются** MIT/Apache-лицензией проекта; условия и
дисклеймер приведены в [NOTICE](../NOTICE). Платформа 1С при сборке
инструмента не используется — она нужна была только для получения эталонных
данных и golden-сборок; для использования результатов с 1С нужна собственная
лицензия на платформу 1С.

## Таблица артефактов

| Артефакт | Версия платформы | Источник | Команда генерации | Назначение |
|---|---|---|---|---|
| `data/events.json`, `data/std_pictures.json`, `data/attrs_settings_base64.txt`, `data/props_449.json` | 8.3.20.2257 | эталонный проект и пробные сборки платформой | `gen-data --reference <каталог> --out data` | общие шаблоны, события, картинки, настройки реквизитов |
| `data/templates_449.json`, `data/item_meta_449.json`, `data/color_maps_449.json`, `data/std_commands_449.json`, `data/oracle_props_449.json`, `data/templates_oracle_449.json` | 8.3.20.2257 | пробные сборки платформой (`emit-baseline`/`emit-props`/`emit-color-map`/`emit-picture-map`/`emit-command-map` + `learn-*`) | `oracle-schema` | профиль 4/49, база 8.3.20 |
| `data/templates_449_8321.json`, `data/templates_oracle_449_8321.json`, `data/item_meta_449_8321.json`, `data/oracle_props_449_8321.json`, `data/oracle_props_449_8322.json`, `data/color_maps_450.json`, `data/std_pictures_450.json`, `data/std_commands_450.json` | 8.3.21.1895, 8.3.22.2557 | пробные сборки платформой и каталоги `_8321`/`_8322` | `oracle-schema`, `gen-data` | база 8.3.21 и overlay 8.3.22 (4/49) |
| `data/templates_450.json`, `data/templates_oracle_450.json`, `data/item_meta_450.json`, `data/props_450.json`, `data/oracle_props_450.json`, `data/templates_450_8327.json`, `data/templates_oracle_450_8327.json`, `data/item_meta_450_8327.json`, `data/oracle_props_450_8327.json` | 8.3.23, 8.3.27 | пробные сборки платформой и каталоги `_8323`/`_8327` | `oracle-schema`, `gen-data` | база 8.3.23 и overlay 8.3.27 (4/50) |
| `data/templates_459.json`, `data/templates_oracle_459.json`, `data/item_meta_459.json`, `data/props_459.json`, `data/oracle_props_459.json`, `data/color_maps_459.json`, `data/std_pictures_459.json`, `data/std_commands_459.json`, `data/attrs_settings_459.txt` | 8.5.4.2072 | пробные сборки платформой и каталог `_85` | `oracle-schema`, `gen-data` | профиль 8.5.4 (4/59) |
| `data/templates_851.json`, `data/templates_oracle_851.json`, `data/item_meta_851.json`, `data/oracle_props_851.json` (общие `props_459.json`, `events.json`, `std_pictures*.json`, `color_maps_459.json`, `std_commands_459.json`, `attrs_settings_459.txt`) | 8.5.1.1664 | пробные сборки платформой и каталог `_851` | `oracle-schema`, `gen-data` | профиль 8.5.1 (4/59) |
| `tools/platform_logform_catalog.json`, `tools/platform_logform_catalog_8321.json`, `tools/platform_logform_catalog_8322.json`, `tools/platform_logform_catalog_8323.json`, `tools/platform_logform_catalog_8327.json`, `tools/platform_logform_catalog_85.json`, `tools/platform_logform_catalog_851.json` | 8.3.20.2257, 8.3.21.1895, 8.3.22.2557, 8.3.23, 8.3.27, 8.5.4.2072, 8.5.1.1664 | ресурсы платформы `mngbase_root.res`/`mngcore_root.res` (XDTO-каталог `logform`) | `extract-platform-model --res <mngbase_root.res> --core-res <mngcore_root.res> --out <catalog.json>` | XDTO-каталоги типов и свойств платформы |
| `tools/schema_449.json`, `tools/std_table_commands.json` | 8.3.20.2257 | эталонный проект и каталог платформы | `gen-data` | компактная схема свойств 4/49 и карта стандартных команд таблиц |
| `profiles/platform-range-8.3.20-8.3.27.v8fb` | 8.3.20.2257, 8.3.21.1895, 8.3.22.2557, 8.3.23, 8.3.27 | `data/*` и `tools/platform_logform_catalog*.json` | `bundle-build --range --data data --catalog tools/platform_logform_catalog.json --out profiles/platform-range-8.3.20-8.3.27.v8fb` | релизный 8.3-бандл (`>=8.3.20,<8.3.28`) |
| `profiles/platform-8.5.1.v8fb` | 8.5.1.1664 | `data/*` и `tools/platform_logform_catalog_851.json` | `bundle-build --only-851 --data data --catalog tools/platform_logform_catalog.json --out profiles/platform-8.5.1.v8fb` | релизный 8.5.1-бандл (`>=8.5.1,<8.5.4`) |
| `profiles/platform-8.5.4.v8fb` | 8.5.4.2072 | `data/*` и `tools/platform_logform_catalog_85.json` | `bundle-build --only-85 --data data --catalog tools/platform_logform_catalog.json --out profiles/platform-8.5.4.v8fb` | релизный 8.5.4-бандл (`>=8.5.4,<8.6`) |
| `tests/fixtures/platform-8.3.20.v8fb` | 8.3.20.2257 | `data/*` и `tools/platform_logform_catalog.json` | `bundle-build --data data --catalog tools/platform_logform_catalog.json --out tests/fixtures/platform-8.3.20.v8fb` | test-only фикстура профиля 8.3.20 (формат v2) |
| `tests/fixtures/platform-8.3.20-v1.v8fb` | 8.3.20.2257 | прежняя сборка `.v8fb` v1 (до перехода на v2) | сохранена из прежней сборки | test-only фикстура совместимости чтения v1 |
| `tests/fixtures/platform-range-8.3.20-8.5.v8fb` | 8.3.20.2257, 8.3.21.1895, 8.3.22.2557, 8.3.23, 8.3.27, 8.5.1.1664, 8.5.4.2072 | `data/*` и каталоги `platform_logform_catalog*.json` | `bundle-build --range-85 --data data --catalog tools/platform_logform_catalog.json --out tests/fixtures/platform-range-8.3.20-8.5.v8fb` | test-only combined-бандл (`>=8.3.20,<8.6`), в `bundles.json` не входит |
| `tests/fixtures/*.epf`, `tests/fixtures/*.erf` (golden) | 8.3.20.2257, 8.3.21.1895, 8.3.22.2557, 8.3.23, 8.3.27, 8.5.1.1664, 8.5.4.2072 | пробные исходники `Oracle*.xml` собраны платформой 1С | сборка платформой (`/LoadExternalDataProcessorOrReportFromFiles`) | golden-сборки для структурного сравнения |
| `tests/fixtures/OracleMeta*.xml` + каталоги `OracleMeta*/` и golden `OracleMeta*.epf/.erf` | 8.3.20.2257-r10 | синтетические кейсы task-159 (`epf_attr`, `epf_attrs_types`, `epf_ts_gen`, `epf_ts_gen_dp`, `epf_tpl_text/bin/mxl`, `epf_aux_form`, `erf_attr`, `erf_ts_gen`, `erf_aux_form`, `erf_dcs_tpl`) | сборка платформой (`/LoadExternalDataProcessorOrReportFromFiles`) | golden-сборки метаданных EPF/ERF (фаза A): реквизиты, табличные части, макеты, AuxiliaryForm, ERF DCS |
| `tests/fixtures/OracleMetaOrdinary*.xml` + каталоги `OracleMetaOrdinary*/` и golden `OracleMetaOrdinary*.epf/.erf` | 8.3.20.2257-r10 | синтетические кейсы фазы B (`OracleMetaOrdinaryForm`, `OracleMetaOrdinaryDefaultForm`, `OracleMetaOrdinaryReport`; `Form.bin` взят из эталонной конфигурации `DataProcessors/РегистрацияИзмененийДляОбменаДанными/Forms/СообщениеОбОбычномИнтерфейсе/Ext/Form.bin`) | сборка платформой (`/LoadExternalDataProcessorOrReportFromFiles`), `designer.log` без ошибок | golden-сборки EPF/ERF с обычными формами и свойствами дескриптора (`IncludeHelpInContents`, `UsePurposes`, `ExtendedPresentation`); пробы тех же свойств и `copyinfo` также сверены на 8.3.20.2257-r10 и (для заголовка обычной формы v14) на 8.5.1.1664 |
| `tests/fixtures/p_*.xml`, `tests/fixtures/x_*.xml` + каталоги `p_*/`, `x_*/`, `tests/fixtures/cf_ref/` и golden `p_*.epf/.erf`, `x_*.epf` (8.3.20), `*_8327`, `*_851` | 8.3.20.2257-r10, 8.3.27.2342-r6, 8.5.1.1664-r1 (MXL-граница также 8.3.21.1895, 8.3.22.2557, 8.3.23.2236-r2) | синтетические кейсы фазы C (богатые `Attribute`/`TabularSection`, `Template` HTML/Appearance/AddIn/MXL/DCS, `ChoiceForm`/`ChoiceParameters`/ссылочные типы из `cf_ref`, `x_form_ordinary`) | сборка платформой (`/LoadExternalDataProcessorOrReportFromFiles`), `designer.log` чистый; для `p_ref_*` и `p_ts_ref_cfg` — с загруженной конфигурацией `cf_ref`; DCS/MXL наших сборок прогнаны через `/DumpExternalDataProcessorOrReportToFiles` на 8.3.20.2257-r10, 8.3.27.2342-r6, 8.5.1.1664-r1 (лог чистый, `Template.xml` совпадает с dump-back golden) | golden фазы C и кросс-платформенные проверки (8.3.27/8.5.1; 8.5.4 — по структуре 8.5.1, без образа платформы). `p_erf_rich_safe.erf` и `x_epf_rich.epf` для 8.3.20 пересобраны 8.3.20.2257-r10 после синхронизации UUID фикстуры с golden 8.3.27/8.5.1 |

## SHA-256 бандлов

Все команды запускаются из корня репозитория; для `--only-85`/`--only-851`
каталоги `platform_logform_catalog_85.json`/`platform_logform_catalog_851.json`
берутся рядом с `--catalog`.

| Файл | Назначение | SHA-256 | Размер, байт |
|---|---|---|---|
| `profiles/platform-range-8.3.20-8.3.27.v8fb` | релизный 8.3-бандл | `4e1eacce5ae0e657c4154d9c2e139ef3076098f86f69b6fc646541814ccf865b` | 143066 |
| `profiles/platform-8.5.1.v8fb` | релизный 8.5.1-бандл | `340bc609dce3b692fa868a515c3e28b503e661473ac90c1ba688f80fa9c2a3e9` | 47225 |
| `profiles/platform-8.5.4.v8fb` | релизный 8.5.4-бандл | `2bc77c73e1bc0a0d4aa8767a39f7453fdb95b4004a69b3836524a0f61b0be74c` | 47583 |
| `tests/fixtures/platform-8.3.20.v8fb` | test-only, 8.3.20 | `c693dc22b923c2da543d49ef3258de730d0f5cd33f39299f27649679fb1debb0` | 42020 |
| `tests/fixtures/platform-8.3.20-v1.v8fb` | test-only, 8.3.20, формат v1 | `2ab9c97674e554f439fb0817555106716a41417f10828b426380992ce0313b5d` | 386495 |
| `tests/fixtures/platform-range-8.3.20-8.5.v8fb` | test-only, combined | `6b646ac2aafe346051fc985a1509112d55165bbc901324543b1f9625936181e5` | 210930 |

Бандлы `profiles/*.v8fb` и `tests/fixtures/*.v8fb` (кроме
`platform-8.3.20-v1.v8fb`) собраны в формате `.v8fb` v2 с per-section
raw-deflate-сжатием секций (уровень `Compression::best()` flate2, детерминированно;
несжимаемые секции хранятся raw). В v2 одинаковые по `(name, raw bytes)` секции
двух и более базовых профилей выносятся в общие shared-секции с зарезервированным
`owner = ""` (content-addressed дедупликация; overlay-секции остаются
owner-specific). Range-бандл содержит 21 секцию вместо 34, combined-фикстура —
33 вместо 54; одиночные бандлы 8.5.1/8.5.4 и `platform-8.3.20.v8fb` не изменились.
Загрузчик читает v1, старые v2 без shared и v2 с shared; `bundle-build`
выпускает только v2. Сохранённый `platform-8.3.20-v1.v8fb` — прежний v1-бандл
(386495 байт) для теста обратной совместимости чтения.

Манифест `bundles.json` в корне содержит `sha256` и `size` релизных бандлов
из `profiles/`. После пересборки бандлов обновите манифест и таблицу выше.
При публикации тега `vX.Y.Z` workflow прикладывает к GitHub Release
`bundles.json` и все файлы `profiles/*.v8fb` вместе с `.sha256` и
аттестациями происхождения.

## Лицензии

- Код проекта — [LICENSE-MIT](../LICENSE-MIT) OR [LICENSE-APACHE](../LICENSE-APACHE).
- Производные данные платформы 1С и дисклеймер — [NOTICE](../NOTICE).
- Зависимости (`flate2`, `roxmltree`, `serde_json`, `sha2`, `ureq`/`rustls`
  и транзитивные) распространяются под собственными лицензиями.
