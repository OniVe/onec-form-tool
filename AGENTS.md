# AGENTS.md

## Приоритеты
1. Явное указание пользователя в задаче.
2. SPEC.md активной фичи (если есть).
3. Ближайший AGENTS.md (вложенный).
4. Этот файл.
5. Глобальный AGENTS.md.
При конфликте — остановись и спроси.

## Команды
Все команды — из корня репозитория, если не указано иное.

| Задача | Команда | Примечание |
|---|---|---|
| Установка | `cargo fetch --locked` | Rust 1.89+; Node ≥ 22 для `npm/` |
| Сборка | `cargo build --release --locked` | `target/release/onec-form-tool`; офлайн — `--offline` |
| Тесты | `cargo test --locked` | Без сети: `cargo test --offline -j 1` |
| Один тест | `cargo test --locked --test cli bundle_build_is_deterministic` | Фильтр — подстрока имени; таргеты — `tests/*.rs` (в т.ч. `cli`, `cli_auto`, `mcp`) |
| Тесты npm | `cd npm && node --test` | Без сети; Node ≥ 22 |
| Один тест npm | `cd npm && node --test test/binary.test.mjs` | Файлы `npm/test/*.test.mjs` |
| Формат | `cargo fmt --all -- --check` | Обязателен в CI |
| Линт | `cargo clippy --locked --all-targets -- -D warnings` | Предупреждения — ошибки |
| MSRV/типы | `cargo check --locked --all-targets` | CI job `msrv`, Rust 1.89.0 |
| Валидация | `cd npm && node scripts/validate-server.js` | Офлайн-проверка `server.json` |
| Запуск | `target/release/onec-form-tool --help` | `mcp` — stdio MCP; stdout только JSON-RPC |
| Ручная сборка | `target/release/onec-form-tool build src/epf/Имя.xml --platform 8.3.23 --bundle profiles/platform-range-8.3.20-8.3.27.v8fb` | Без сети и кэша; раскладка — в `README.md` |

## Стек
- Rust 1.89+ (MSRV), edition 2024.
- CLI + MCP stdio (`rmcp`).
- Платформа 1С для сборки/тестов не нужна.
- `.v8fb` v1: профили 4/49, 4/50, 4/59.
- npm-обёртка: Node ≥ 22, без внешних зависимостей; `server.json` — MCP Registry.

## Границы
- `target/`, `build/`, `.local/`, `npm/vendor/`, `npm/node_modules/`, `docs/planning/` — gitignored.
- `bench/`, `reports/` — локальные (untracked), не коммитить.
- `data/**` — generated (`gen-data`/`oracle-schema`); не править вручную.
- `tools/platform_logform_catalog*.json` — extracted (`extract-platform-model`); не править вручную.
- `tools/schema_449.json`, `tools/std_table_commands.json` — generated схемы; не править вручную.
- `profiles/*.v8fb` — релизные бандлы (`bundle-build`); `tests/fixtures/*.v8fb` — test-only.
- `tests/fixtures/*.epf`, `*.erf` — golden-сборки 1С; не пересобирать без платформы и согласования.
- Синтетические фикстуры в `tests/fixtures/` (не производные 1С) — можно без вопроса.
- `bundles.json` — релизный манифест: version 1, `sha256`/`size` совпадают с `profiles/`.
- `Cargo.lock` отслеживается git; изменения только через Cargo.
- `.github/platforms.json` — единый источник списка 7 платформ.
- Новый код — в `src/` и `src/bin/`; интеграционные тесты — в `tests/`.
- Фикстуры — в `tests/fixtures/`.
- npm-обёртка и тесты — в `npm/`; релизные скрипты — в `.github/scripts/`; workflow — в `.github/workflows/`.

## Конвенции
- MSRV — Rust 1.89.0 (CI `msrv`); не использовать возможности новее.
- Текст — LF; `*.bat`/`*.cmd` — CRLF; `data/**`, `tests/fixtures/**`, `tools/**` не нормализовать.
- Документация (`README.md`, `docs/**`, `npm/README.md`) — на русском; `NOTICE`/`LICENSE-*` — как есть.
- Новые авторские коммиты — на русском, Conventional Commits (`feat:`, `fix:`, `docs:`, `test:`); исторические коммиты и merge-коммиты GitHub не переписывать.
- CLI: коды `0` успех, `1` ошибка сборки/ввода-вывода/селектора, `2` ошибка аргументов/конфликт режимов.
- Авто `--target` и ручной `--platform`/`--bundle`/env взаимоисключающи.
- Конфликт режимов — код 2 до сети и записи.
- `--offline` использует только кэш и несовместим с `--refresh`.
- Env: `--bundle` > `ONEC_FORM_BUNDLE` > `EPF_TOOL_BUNDLE`; непустые env конфликтуют с `--target`.
- `--bundle` без селектора — профиль по умолчанию.
- `output` не равен source/bundle/config и не внутри config/source/cache.
- MCP: stdout только JSON-RPC, логи в stderr.
- Ошибки инструментов MCP — `isError: true`; неизвестный инструмент — `-32602`.
- MCP `build`/`inspect_bundle` — `spawn_blocking`, семафор 1.
- Отмена MCP проверяется до старта и в очереди.
- `.v8fb` v1: magic `V8FB`; проверять manifest, SHA-256, границы, `platform_range`, `compat`, overlays.
- Overlay проверяет монотонность `oracle_props`/`events`.
- Неподдерживаемые конструкции и свойства — ошибка fail-closed, не молчаливый пропуск.
- Глубина XML и скобочного формата ≤ 512 (`MAX_XML_DEPTH`/`MAX_BRACE_DEPTH`); обходы итеративные.
- Лимиты: манифест ≤ 1 MiB и ≤ 512 записей; бандл ≤ 256 MiB.
- Тесты без реальной сети: локальный HTTP `127.0.0.1:0`, `file://`, каталог.
- `.epf`/`.erf` могут различаться байтами (timestamp); сравнивать структуру.
- После пересборки `profiles/*.v8fb` обновить `bundles.json` и `docs/provenance.md`.
- Combined-фикстура `platform-range-8.3.20-8.5.v8fb` — test-only.
- Версии синхронны: `Cargo.toml`, `npm/package.json`, `server.json` (два поля), `.github/release-body.md`.
- Тег `vX.Y.Z` обязан совпадать с версией.
- Изменения `src/build_api.rs` (общая логика CLI/MCP) покрывать тестами `cli`, `cli_auto`, `mcp`.
- Actions в workflow — пин по SHA; не заменять на теги.
- Не добавлять устаревшее расширение `epfb` (с точкой или в верхнем регистре): CI-grep падает.
- npm-обёртка без аргументов запускает `mcp`.
- Ошибка сети в `postinstall` не валит установку.
- Тесты npm используют temp-vendor через `ONEC_FORM_TOOL_VENDOR_ROOT`.
- Тесты npm не трогают `npm/vendor`.

## Проверка
```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```
```sh
cd npm && node --test
cd npm && node scripts/validate-server.js
```
- Бандлы (только после согласования, см. «Сначала спроси»): пересобрать `--range` и `--only-85`, обновить `bundles.json`/`docs/provenance.md`, сверить sha256/size/diff.
- CLI/MCP: `cargo test --locked --test cli --test cli_auto --test mcp`.
- Локальные `cd npm && node scripts/validate-server.js` и `cd npm && npm pack --dry-run` разрешены без запроса.
- Готово = команды зелёные + тесты/документация обновлены + CI-инварианты (LF, бандлы, версии) соблюдены.

## Никогда / сначала спроси

### Никогда
- Не коммитить и не печатать секреты, токены, ключи, `~/.npmrc`.
- Не коммитить gitignored-пути из раздела «Границы», а также локальные `bench/` и `reports/`.
- Не править вручную `data/**` и `tools/**` (генерируются).
- Не править вручную `profiles/*.v8fb`, `tests/fixtures/*.v8fb`, golden `*.epf`/`*.erf`.
- Не запускать `npm publish`, `gh release`, `mcp-publisher` и не создавать/не пушить тег `v*` без явного запроса владельца.
- Не использовать реальную сеть в тестах.
- Не писать в stdout MCP-сервера ничего, кроме JSON-RPC.
- Не менять зависимости в обход Cargo.
- Не менять лицензионный статус производных данных 1С (см. `NOTICE`).

### Сначала спроси
- Новые зависимости, смена MSRV/edition.
- Публичный контракт CLI/MCP, env, `.v8fb`, `bundles.json`, `server.json`.
- Пересборка релизных бандлов, смена sha256 или `docs/provenance.md`.
- Bump версий (4 файла), тег/релиз.
- Изменение `.github/workflows/**`, `.github/platforms.json`.
- `.github/scripts/**` и `.github/dependabot.yml`.
- Изменение `data/**`, `tools/**`, `NOTICE`, лицензий; удаление публичных файлов.

## Ловушки
- `--target` может скачивать бандлы с GitHub Releases и писать кэш.
- Локально — ручной режим или `--bundle-url ./dir`/`file://` без `--offline`.
- `--offline` не разбирает URL.
- Без кэша или при повреждении — ошибка.
- Кэш привязан к источнику через `.source`; смена `--bundle-url` инвалидирует кэш.
- `bundles.json` не подписан: sha256/size — целостность файла, не доверие манифесту.
- `--platform` без `--bundle`/env — ошибка (код 1); сеть не используется.
- MCP `notifications/cancelled` подавляет ответ `rmcp`; запущенная сборка может записать output.
- EOF stdin MCP ждёт текущую blocking-сборку/загрузку до ~120 с.
- `-o` по умолчанию `build/<Имя>.epf`; для ERF явно задавать `.erf`.
- `bench/` и `reports/` — локальные (untracked), в git не добавлять.
- CI пересобирает бандлы во временный каталог и падает при отличии от `profiles/*.v8fb` или `git diff`.

## Указатели
- `README.md` — CLI/MCP, флаги, режимы, коды возврата.
- `docs/development.md` — `.v8fb`, `bundle-build`, data pipeline, релиз, CI.
- `docs/provenance.md` — происхождение артефактов и SHA-256.
- `NOTICE` — лицензии и ограничения на производные данные 1С.
- `.github/workflows/ci.yml` — CI; `.github/workflows/npm-publish.yml` — npm/MCP Registry.
- `.github/platforms.json` — 7 платформ; `.github/scripts/platforms.py` — матрица/имена ассетов.
- `npm/README.md` — обёртка и env; `npm/package.json`; `server.json`.
- `bundles.json`, `profiles/` — release; `tests/fixtures/` — test-only и golden.
- `src/build_api.rs`, `src/auto_bundle.rs`, `src/bundle.rs`, `src/mcp.rs`, `src/main.rs`.
- `tests/` — интеграционные тесты; `src/bin/` — вспомогательные бинарники.

