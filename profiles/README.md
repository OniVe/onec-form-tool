# Профили платформы 1С:Предприятие

В этом каталоге лежат релизные бинарные профили платформы `.v8fb`
(`platform-range-8.3.20-8.3.27.v8fb`, `platform-8.5.1.v8fb` и
`platform-8.5.4.v8fb`), которые
прикладываются к GitHub Release вместе с `bundles.json` и используются
авто-режимом `--target` и ручным режимом `--bundle`. Происхождение данных,
команды генерации и SHA-256 описаны в
[docs/provenance.md](../docs/provenance.md) и [NOTICE](../NOTICE); эти
производные данные платформы 1С не покрываются MIT/Apache-лицензией проекта.
Тестовые (test-only) фикстуры `platform-8.3.20.v8fb` и
`platform-range-8.3.20-8.5.v8fb` остаются в `tests/fixtures/`.
