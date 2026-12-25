# AGENTS.md

## Приоритеты

1. Явное указание пользователя в задаче.
2. SPEC.md активной фичи.
3. Ближайший AGENTS.md (вложенный).
4. Этот файл.
5. Глобальный AGENTS.md.
Правила «Никогда» обязательны и при явной задаче.
Исключения — только где явно сказано «без явного запроса владельца».
При конфликте — остановись и спроси.

## Команды

Все команды — из корня репозитория, если не указано иное.

| Задача | Команда | Примечание |
|---|---|---|
| Установка | `cargo fetch --locked` | Rust 1.89+; Node ≥ 22 для `npm/` |
| Сборка | `cargo build --release --locked` | `target/release/onec-form-tool`; офлайн — `--offline` |
| Тесты | `cargo test --locked` | Без сети: `cargo test --offline -j 1` |
| Один тест | `cargo test --locked --test cli bundle_build_is_deterministic` | Фильтр — подстрока; таргеты — `tests/*.rs` (например, `cli`, `cli_auto`, `mcp`) |
| Тесты npm | `cd npm && node --test` | Без сети |
| Один тест npm | `cd npm && node --test test/binary.test.mjs` | `npm/test/*.test.mjs` |
| Формат | `cargo fmt --all -- --check` | в CI |
| Линт | `cargo clippy --locked --all-targets -- -D warnings` | Предупреждения — ошибки |
| MSRV/типы | `cargo check --locked --all-targets` | CI job `msrv` |
| Валидация | `cd npm && node scripts/validate-server.js` | Офлайн `server.json` |
| Запуск | `target/release/onec-form-tool --help` | `mcp` — stdio MCP |
| Ручная сборка | `target/release/onec-form-tool build src/epf/Имя.xml --platform 8.3.23 --bundle profiles/platform-range-8.3.20-8.3.27.v8fb` | Без сети/кэша; раскладка — `README.md` |

## Границы

- Сборка/кэш: `target/`, `build/`, `.local/` — gitignored.
- `npm/vendor/`, `npm/node_modules/`, `docs/planning/` — gitignored.
- `reports/` — локальный, не коммитить; стенд производительности — `tests/bench/`.
- Generated/extracted, бандлы, v8fb-фикстуры, golden (кроме синтетики) — не править вручную.
- `data/**` — generated (`gen-data`/`oracle-schema`).
- `tools/platform_logform_catalog*.json` — extracted (`extract-platform-model`).
- `tools/schema_449.json`, `tools/std_table_commands.json` — generated схемы.
- `profiles/*.v8fb` — релизные бандлы (`bundle-build`).
- `tests/fixtures/*.v8fb` — test-only.
- `tests/fixtures/*.epf`, `*.erf` — golden 1С; не пересобирать без платформы и согласования.
- Синтетические фикстуры `tests/fixtures/` (не 1С) — без вопроса.
- `bundles.json` — манифест (version 1); `sha256`/`size` = `profiles/`.
- `Cargo.lock` в git; менять только через Cargo.
- `.github/platforms.json` — список 7 платформ.
- Новый код — `src/`, `src/bin/`.
- Тесты — `tests/`; фикстуры — `tests/fixtures/`.
- npm-обёртка/тесты — `npm/`.
- Релиз-скрипты — `.github/scripts/`; workflow — `.github/workflows/`.

## Конвенции

- MSRV — Rust 1.89.0; новых возможностей не использовать.
- Текст — LF; `*.bat`/`*.cmd` — CRLF.
- `data/**`, `tests/fixtures/**`, `tools/**` не нормализовать.
- Документация (`README.md`, `docs/**`, `npm/README.md`) — на русском.
- `NOTICE`/`LICENSE-*` — как есть.
- Новые авторские коммиты — на русском, Conventional Commits.
- Исторические и merge-коммиты GitHub не переписывать.
- Авто `--target` и ручной `--platform`/`--bundle`/env взаимоисключающи.
- CLI/MCP, env, кэш, `.v8fb`, коды, лимиты — в `README.md`/`docs/development.md`.
- `.v8fb` v2 (чтение также v1): magic `V8FB`.
- Проверять manifest, SHA-256, границы, `platform_range`, `compat`, overlays.
- Overlay: монотонность `oracle_props`/`events`.
- Тесты без сети: локальный HTTP `127.0.0.1:0`, `file://`, каталог.
- Combined-фикстура `platform-range-8.3.20-8.5.v8fb` — test-only.
- Версии синхронны: `Cargo.toml`, `npm/package.json`, `server.json` (два поля), `.github/release-body.md`.
- Тег `vX.Y.Z` совпадает с версией.
- Изменения `src/build_api.rs` (CLI/MCP) покрывать тестами `cli`, `cli_auto`, `mcp`.
- Actions в workflow — пин по SHA.
- Не добавлять устаревшее расширение (см. шаг «Verify release bundles and manifest» в `.github/workflows/ci.yml`): CI-grep падает.
- Ошибка сети в `postinstall` не валит установку.
- Тесты npm: temp-vendor через `ONEC_FORM_TOOL_VENDOR_ROOT`; `npm/vendor` не трогать.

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
- Бандлы — после согласования (см. «Сначала спроси»): пересобрать `--range`/`--only-85`/`--only-851`, обновить `bundles.json`/`docs/provenance.md`, сверить sha256/size/diff.
- CLI/MCP: `cargo test --locked --test cli --test cli_auto --test mcp`.
- Локальные `cd npm && node scripts/validate-server.js` и `cd npm && npm pack --dry-run` — без запроса.
- Готово = команды зелёные + тесты/документация обновлены + CI-инварианты (LF, бандлы, версии).

## Никогда / сначала спроси

### Никогда
- Не коммитить и не печатать секреты, токены, ключи, `~/.npmrc`.
- Не коммитить gitignored-пути и локальный `reports/`.
- Не править вручную generated/бандлы/фикстуры/golden (см. «Границы»).
- Не запускать `npm publish`, `gh release`, `mcp-publisher` и не пушить тег `v*` без явного запроса владельца.
- Не использовать реальную сеть в тестах.
- Не писать в stdout MCP-сервера ничего, кроме JSON-RPC.
- Не менять зависимости в обход Cargo.
- Не менять лицензионный статус производных данных 1С (см. `NOTICE`).

### Сначала спроси
- Новые зависимости, смена MSRV/edition.
- Публичный контракт CLI/MCP, env, `.v8fb`, `bundles.json`, `server.json`.
- Пересборка бандлов, смена sha256 или `docs/provenance.md`.
- Bump версий (4 файла).
- Тег/релиз.
- Изменение `.github/workflows/**`.
- `.github/platforms.json`; `.github/scripts/**`; `.github/dependabot.yml`.
- Изменение `data/**`, `tools/**`, `NOTICE`, лицензий.
- Удаление публичных файлов.

## Ловушки

- `--target` скачивает бандлы с GitHub Releases в кэш.
- Локально — ручной режим или `--bundle-url ./dir`/`file://` без `--offline`.
- `--offline` не разбирает URL.
- Без кэша/при повреждении — ошибка.
- Кэш привязан к источнику (`.source`); смена `--bundle-url` его инвалидирует.
- `bundles.json` не подписан: sha256/size — целостность, не доверие.
- `--platform` без `--bundle`/env — ошибка; сеть не используется.
- MCP `notifications/cancelled` подавляет ответ `rmcp`.
- Запущенная сборка может записать output.
- EOF stdin MCP ждёт текущую blocking-сборку/загрузку до ~120 с.
- `-o` по умолчанию `build/<Имя>.epf`; для ERF явно `.erf`.
- `git add -A` захватывает локальный untracked — добавлять файлы явно.
- CI пересобирает бандлы и падает при отличии от `profiles/*.v8fb` или `git diff`.

## Указатели

- `README.md` — CLI/MCP, флаги, режимы, коды.
- `docs/development.md` — `.v8fb`, `bundle-build`, data pipeline, релиз, CI.
- `docs/provenance.md` — происхождение, SHA-256.
- `NOTICE` — лицензии и ограничения 1С.
- `.github/workflows/ci.yml` — CI.
- `.github/workflows/npm-publish.yml` — npm/MCP Registry.
- `.github/platforms.json` — 7 платформ.
- `.github/scripts/platforms.py` — матрица/имена ассетов.
- `npm/README.md` — обёртка и env; `npm/package.json`.
- `server.json` — MCP Registry.
- `bundles.json`, `profiles/` — release.
- `tests/fixtures/` — test-only и golden.
- `src/build_api.rs`, `src/auto_bundle.rs`, `src/bundle.rs`.
- `src/mcp.rs`, `src/main.rs`.
- `tests/` — интеграционные тесты; `src/bin/` — вспомогательные бинарники.
