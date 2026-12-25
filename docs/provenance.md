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
| `tests/fixtures/platform-8.3.20.v8fb` | 8.3.20.2257 | `data/*` и `tools/platform_logform_catalog.json` | `bundle-build --data data --catalog tools/platform_logform_catalog.json --out tests/fixtures/platform-8.3.20.v8fb` | test-only фикстура профиля 8.3.20 |
| `tests/fixtures/platform-range-8.3.20-8.5.v8fb` | 8.3.20.2257, 8.3.21.1895, 8.3.22.2557, 8.3.23, 8.3.27, 8.5.1.1664, 8.5.4.2072 | `data/*` и каталоги `platform_logform_catalog*.json` | `bundle-build --range-85 --data data --catalog tools/platform_logform_catalog.json --out tests/fixtures/platform-range-8.3.20-8.5.v8fb` | test-only combined-бандл (`>=8.3.20,<8.6`), в `bundles.json` не входит |
| `tests/fixtures/*.epf`, `tests/fixtures/*.erf` (golden) | 8.3.20.2257, 8.3.21.1895, 8.3.22.2557, 8.3.23, 8.3.27, 8.5.1.1664, 8.5.4.2072 | пробные исходники `Oracle*.xml` собраны платформой 1С | сборка платформой (`/LoadExternalDataProcessorOrReportFromFiles`) | golden-сборки для структурного сравнения |

## SHA-256 бандлов

Все команды запускаются из корня репозитория; для `--only-85`/`--only-851`
каталоги `platform_logform_catalog_85.json`/`platform_logform_catalog_851.json`
берутся рядом с `--catalog`.

| Файл | Назначение | SHA-256 | Размер, байт |
|---|---|---|---|
| `profiles/platform-range-8.3.20-8.3.27.v8fb` | релизный 8.3-бандл | `ad9251a4e5f1818aba519766181b7bf8c43394b19dd7d0a00ff2b744e8f96aaf` | 1787926 |
| `profiles/platform-8.5.1.v8fb` | релизный 8.5.1-бандл | `634803d45972b91a58f65e2064b7cdb92e430caa9e08a4b22ea19d2526236e37` | 483974 |
| `profiles/platform-8.5.4.v8fb` | релизный 8.5.4-бандл | `10acfdc6a2798154f3fec4db086179925dfcb1d44d305dd84e1f16f0e6b05846` | 496585 |
| `tests/fixtures/platform-8.3.20.v8fb` | test-only, 8.3.20 | `2ab9c97674e554f439fb0817555106716a41417f10828b426380992ce0313b5d` | 386495 |
| `tests/fixtures/platform-range-8.3.20-8.5.v8fb` | test-only, combined | `2014f1c4b98fb325409eeee8576a79e2f41fe5eada351dc7fd558c27f323869e` | 2768225 |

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
