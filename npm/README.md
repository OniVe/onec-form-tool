# onec-form-tool

npm-обёртка для [onec-form-tool](https://github.com/OniVe/onec-form-tool) —
CLI и stdio MCP-сервера для сборки внешних обработок (`.epf`) и внешних отчётов
(`.erf`) 1С:Предприятие 8 из исходников Designer XML без установленной платформы
1С. Обёртка скачивает нативный бинарник (**Windows x64/arm64**, **Linux x64**
(gnu/musl), **Linux arm64**, **macOS arm64/x64**) из GitHub Releases этой же
версии, сверяет sha256 и запускает его.

## Использование

```bash
npx -y onec-form-tool                              # stdio MCP-сервер (запускает `mcp`)
npx -y onec-form-tool mcp                          # то же явно
npx -y onec-form-tool --help                       # справка
npx -y onec-form-tool build src/epf/Имя.xml --target 8.3.23
```

Без аргументов обёртка запускает бинарник с командой `mcp`, поэтому
`npx -y onec-form-tool` сразу поднимает stdio MCP-сервер. Явные аргументы
(`mcp`, `build …`, `--help` и т. д.) передаются бинарнику как есть.

Пример конфигурации MCP-клиента:

```json
{
  "mcpServers": {
    "onec-form-tool": {
      "command": "npx",
      "args": ["-y", "onec-form-tool"]
    }
  }
}
```

Эквивалентный вариант — `"args": ["-y", "onec-form-tool", "mcp"]`.

## Как это работает

- при установке (`postinstall`) обёртка скачивает бинарник под вашу платформу
  (на Linux x64 вариант gnu/musl определяется автоматически);
  если сети нет или прокси блокирует — установка не падает, launcher повторит
  попытку при первом запуске;
- `--ignore-scripts` не проблема: скачивание произойдёт при первом
  `npx -y onec-form-tool`;
- sha256-сумма сверяется с файлом `.sha256` из того же релиза (fail-closed при
  несовпадении); скачанный бинарник кэшируется в `~/.onec-form-tool/<версия>/<платформа>/`
  и перепроверяется по сайдкар-хэшу при каждом запуске;
- stdout остаётся чистым (весь служебный вывод — в stderr с префиксом
  `onec-form-tool:`) — это важно для MCP stdio.

## Переменные окружения обёртки

| Переменная | Назначение |
| --- | --- |
| `ONEC_FORM_TOOL_BINARY` | путь к своему бинарнику — скачивание не выполняется |
| `ONEC_FORM_TOOL_DOWNLOAD_BASE` | зеркало для скачивания (по умолчанию GitHub Releases) |
| `ONEC_FORM_TOOL_SKIP_DOWNLOAD=1` | не скачивать бинарник при установке |

Переменные самого сервера (`ONEC_FORM_BUNDLE`, `EPF_TOOL_BUNDLE`, …) и
параметры авто-режима описаны в
[README репозитория](https://github.com/OniVe/onec-form-tool#переменные-окружения).

## Лицензия

Код проекта распространяется под двойной лицензией
[MIT](./LICENSE-MIT) OR [Apache-2.0](./LICENSE-APACHE).

Бинарники и данные платформенных профилей (`.v8fb`, `bundles.json`) являются
производными данными платформы 1С:Предприятие и не покрываются
MIT/Apache-лицензией проекта — подробности и дисклеймер в [NOTICE](./NOTICE),
происхождение — в
[docs/provenance.md](https://github.com/OniVe/onec-form-tool/blob/master/docs/provenance.md).
Проект не связан с 1С и не является официальным продуктом 1С; для работы
собранных файлов в платформе нужна собственная лицензия на 1С:Предприятие.
