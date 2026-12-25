//! MCP-сервер (stdio, JSON-RPC через newline-разделённые сообщения).
//!
//! stdout используется только транспортом MCP; вся диагностика идёт в stderr.
//! Инструменты: `build`, `platforms`, `inspect_bundle`.

use crate::auto_bundle::DEFAULT_BUNDLE_URL;
use crate::build_api::{self, BuildErrorKind, BuildRequest, ProfileSummary};
use crate::bundle::CompiledBundle;

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    JsonObject, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData as McpError, RoleServer, ServerHandler, ServiceExt};
use serde_json::{Map, Value, json};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

const SERVER_NAME: &str = "onec-form-tool";

const INSTRUCTIONS: &str = "\
onec-form-tool собирает внешние обработки 1С (.epf) и внешние отчёты (.erf) из исходников Designer XML \
без установленной платформы 1С, используя локальный или загруженный .v8fb-бандл профиля платформы.

Инструменты:
- build — собрать .epf/.erf из исходника XML (source обязателен). Выбор бандла:
  * авто-режим: target (например 8.3.23, 8.5.1, 8.5.4, 8.5.4.2072) — бандл выбирается по bundles.json, \
проверяется sha256 и при необходимости скачивается в кэш; допустимы bundle_url, cache_dir, offline, refresh. \
Авто-режим несовместим с platform, bundle и непустыми ONEC_FORM_BUNDLE/EPF_TOOL_BUNDLE.
  * ручной режим: bundle (путь к локальному .v8fb) или env ONEC_FORM_BUNDLE/EPF_TOOL_BUNDLE (приоритет \
bundle > ONEC_FORM_BUNDLE > EPF_TOOL_BUNDLE); platform выбирает профиль по версии; без target/platform — \
профиль по умолчанию. Ручной режим сеть не использует; bundle_url/cache_dir/offline/refresh запрещены.
  * селекторы профиля в обоих режимах: format (4/49, 4/50, 4/59), xml (2.13–2.16, 2.20, 2.21, 2.22), compat.
  * output по умолчанию build/<Имя>.epf; config — каталог конфигурации для DynamicList/ссылок.
  * output не должен совпадать с исходником, файлом бандла или файлом config и находиться \
внутри каталога config или каталога кэша авто-режима (bundles.json, .source, .v8fb) — \
ошибка до записи (isError=true).
- platforms — справка о поддержке платформ, бандлах, форматах, XML-схемах, непокрытых версиях, \
умолчаниях bundle_url/кэша и режимах.
- inspect_bundle — сводка локального .v8fb: bundle_id, platform_range, sha256 payload, число overlays и \
секций, список resolved-профилей, включая эффективные overlay-варианты <base>+<overlay> \
(id, platform, format, xml_schema, compat, active overlays, layout).
inspect_bundle и build выполняются в spawn_blocking с семафорами (build — 1, inspect_bundle — 1), \
поэтому долгие операции не блокируют runtime; отмена запроса (notifications/cancelled): \
отменённый до старта или в очереди build не запускается и output не пишет, уже запущенная \
синхронная сборка не прерывается (output может быть записан), ответ по отменённому id \
подавляется протоколом MCP (клиент не получает ни result, ни error); EOF stdin завершает \
сервер после завершения текущей blocking-операции.

Внимание: параметры путей (source, bundle, output, config, cache_dir) — локальные пути процесса сервера; \
относительные пути разрешаются от его рабочего каталога. Авто-режим (target) может обращаться к сети \
(по умолчанию на bundle_url) и писать в кэш; для полностью локальной работы используйте ручной режим \
с bundle или авто-режим с локальным bundle_url (каталог/file://) и cache_dir без offline (offline — \
только для уже наполненного кэша). Неизвестный инструмент — protocol error JSON-RPC -32602 \
(invalid_params); ошибки выполнения инструментов возвращаются как tool result с isError=true; \
stdout занят только протоколом MCP.";

struct OnecFormToolServer {
    tools: Vec<Tool>,
}

impl OnecFormToolServer {
    fn new() -> Self {
        Self {
            tools: vec![build_tool(), platforms_tool(), inspect_bundle_tool()],
        }
    }

    async fn dispatch(
        &self,
        name: &str,
        args: Map<String, Value>,
        context: &RequestContext<RoleServer>,
    ) -> Result<CallToolResult, McpError> {
        match name {
            "build" => {
                let _permit = match wait_for_build_permit(
                    build_semaphore(),
                    || context.ct.is_cancelled(),
                    context.ct.cancelled(),
                )
                .await
                {
                    Ok(permit) => permit,
                    Err(BuildPermitError::Cancelled) => {
                        // rmcp при notifications/cancelled подавляет ответ по
                        // отменённому id; сборка не запускается, output не пишется.
                        return Ok(error_result(
                            "build отменён клиентом до начала выполнения (notifications/cancelled)",
                        ));
                    }
                    Err(BuildPermitError::Closed(error)) => {
                        return Err(McpError::internal_error(
                            format!("build: семафор сборки закрыт: {error}"),
                            None,
                        ));
                    }
                };
                let outcome = match tokio::task::spawn_blocking(move || run_build(args)).await {
                    Ok(outcome) => outcome,
                    Err(error) => Err(format!("build: сбой выполнения сборки: {error}")),
                };
                if context.ct.is_cancelled() {
                    // Уже запущенная синхронная сборка не прерывается, output мог
                    // быть записан; rmcp не отправляет ответ по отменённому id
                    // (ни result, ни error). Ветка не даёт вернуть успех, если
                    // ответ всё же будет доставлен.
                    return Ok(error_result(
                        "build отменён клиентом во время выполнения: сборка не прерывалась, output мог быть записан до отмены",
                    ));
                }
                Ok(match outcome {
                    Ok(value) => json_result(&value),
                    Err(message) => error_result(message),
                })
            }
            "platforms" => Ok(match run_platforms(args) {
                Ok(value) => json_result(&value),
                Err(message) => error_result(message),
            }),
            "inspect_bundle" => {
                let _permit = inspect_semaphore().acquire().await.map_err(|error| {
                    McpError::internal_error(
                        format!("inspect_bundle: семафор закрыт: {error}"),
                        None,
                    )
                })?;
                let outcome =
                    match tokio::task::spawn_blocking(move || run_inspect_bundle(args)).await {
                        Ok(outcome) => outcome,
                        Err(error) => Err(format!("inspect_bundle: сбой выполнения: {error}")),
                    };
                Ok(match outcome {
                    Ok(value) => json_result(&value),
                    Err(message) => error_result(message),
                })
            }
            other => Err(McpError::invalid_params(
                format!("Неизвестный инструмент (unknown tool): {other}"),
                None,
            )),
        }
    }
}

fn build_semaphore() -> &'static tokio::sync::Semaphore {
    static BUILD_SEMAPHORE: OnceLock<tokio::sync::Semaphore> = OnceLock::new();
    BUILD_SEMAPHORE.get_or_init(|| tokio::sync::Semaphore::new(1))
}

fn inspect_semaphore() -> &'static tokio::sync::Semaphore {
    static INSPECT_SEMAPHORE: OnceLock<tokio::sync::Semaphore> = OnceLock::new();
    INSPECT_SEMAPHORE.get_or_init(|| tokio::sync::Semaphore::new(1))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum BuildPermitError {
    Cancelled,
    Closed(String),
}

/// Ожидание permit семафора сборки с учётом отмены запроса:
/// 1) отмена проверяется до ожидания;
/// 2) в `select!` с `biased` ветвь отмены идёт первой — при одновременной
///    готовности permit и отмены выбирается отмена;
/// 3) после получения permit отмена проверяется повторно (до `spawn_blocking`),
///    чтобы отменённая в очереди сборка не стартовала и не писала output.
async fn wait_for_build_permit<'a, F>(
    semaphore: &'a tokio::sync::Semaphore,
    is_cancelled: impl Fn() -> bool,
    cancelled: F,
) -> Result<tokio::sync::SemaphorePermit<'a>, BuildPermitError>
where
    F: std::future::Future<Output = ()>,
{
    if is_cancelled() {
        return Err(BuildPermitError::Cancelled);
    }
    tokio::pin!(cancelled);
    let permit = tokio::select! {
        biased;
        _ = &mut cancelled => return Err(BuildPermitError::Cancelled),
        result = semaphore.acquire() => result.map_err(|error| BuildPermitError::Closed(error.to_string()))?,
    };
    if is_cancelled() {
        return Err(BuildPermitError::Cancelled);
    }
    Ok(permit)
}

impl ServerHandler for OnecFormToolServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(SERVER_NAME, env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        Ok(ListToolsResult::with_all_items(self.tools.clone()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let args = request.arguments.unwrap_or_default();
        Ok(self.dispatch(&request.name, args, &context).await?.into())
    }
}

/// Запуск MCP-сервера по stdio. Логи — только в stderr.
pub async fn run_stdio() -> Result<(), String> {
    eprintln!("[{SERVER_NAME}] MCP-сервер запущен (stdio)");
    let running = match OnecFormToolServer::new()
        .serve(rmcp::transport::io::stdio())
        .await
    {
        Ok(running) => running,
        Err(rmcp::service::ServerInitializeError::ConnectionClosed(_)) => {
            // EOF до initialize (например, stdin=/dev/null) — штатное завершение.
            eprintln!("[{SERVER_NAME}] MCP: stdin закрыт до initialize (EOF)");
            return Ok(());
        }
        Err(e) => return Err(format!("MCP: ошибка запуска: {e}")),
    };
    running
        .waiting()
        .await
        .map_err(|e| format!("MCP: ошибка завершения: {e}"))?;
    Ok(())
}

fn json_result(value: &Value) -> CallToolResult {
    let text = serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string());
    CallToolResult::success(vec![ContentBlock::text(text)])
}

fn error_result(message: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(message.into())])
}

fn schema(props: Value, required: &[&str]) -> Arc<JsonObject> {
    let mut map = JsonObject::new();
    map.insert("type".into(), json!("object"));
    map.insert("properties".into(), props);
    if !required.is_empty() {
        map.insert("required".into(), json!(required));
    }
    map.insert("additionalProperties".into(), json!(false));
    Arc::new(map)
}

fn build_tool() -> Tool {
    let description = "\
Собрать внешнюю обработку (.epf) или внешний отчёт (.erf) 1С из исходника Designer XML. \
Авто-режим: target (выбор .v8fb по bundles.json, кэш, при необходимости загрузка; совместим с \
bundle_url/cache_dir/offline/refresh). Ручной режим: bundle или env ONEC_FORM_BUNDLE/EPF_TOOL_BUNDLE \
(приоритет bundle > ONEC_FORM_BUNDLE > EPF_TOOL_BUNDLE) с необязательным platform; без target/platform — \
профиль по умолчанию. Селекторы профиля: format, xml, compat. Результат — JSON с ok, source, output, \
bytes, bundle и profile (id, platform, format, xml_schema, compat, overlays, layout).";
    let props = json!({
        "source": {
            "type": "string",
            "description": "Обязательный путь к исходнику XML (src/epf/Имя.xml, tests/fixtures/...xml или абсолютный) либо короткое имя Имя → src/epf/Имя.xml."
        },
        "target": {
            "type": "string",
            "description": "Авто-режим платформы: целевая версия (8.3.23, 8.5.1, 8.5.4, 8.5.4.2072, …). Выбирает бандл по bundles.json. Несовместим с platform, bundle и непустыми ONEC_FORM_BUNDLE/EPF_TOOL_BUNDLE."
        },
        "platform": {
            "type": "string",
            "description": "Ручной режим: версия платформы для выбора профиля из локального бандла. Требует bundle или env; несовместим с target."
        },
        "bundle": {
            "type": "string",
            "description": "Ручной режим: путь к локальному .v8fb-бандлу (приоритет выше env ONEC_FORM_BUNDLE > EPF_TOOL_BUNDLE). Без target/platform выбирается профиль по умолчанию."
        },
        "bundle_url": {
            "type": "string",
            "description": "Только с target: база с bundles.json и .v8fb (http(s)://, file:// или локальный каталог); по умолчанию DEFAULT_BUNDLE_URL."
        },
        "cache_dir": {
            "type": "string",
            "description": "Только с target: каталог кэша бандлов (по умолчанию системный кэш onec-form-tool/bundles)."
        },
        "offline": {
            "type": "boolean",
            "description": "Только с target: использовать только локальный кэш, сеть запрещена. Несовместим с refresh."
        },
        "refresh": {
            "type": "boolean",
            "description": "Только с target: перекачать манифест и бандл, игнорируя кэш. Несовместим с offline."
        },
        "format": {
            "type": "string",
            "description": "Селектор профиля: формат формы 4/49, 4/50 или 4/59."
        },
        "xml": {
            "type": "string",
            "description": "Селектор профиля: версия XML-схемы исходника (2.13, 2.14, 2.15, 2.16, 2.20, 2.21, 2.22)."
        },
        "compat": {
            "type": "string",
            "description": "Селектор профиля: версия совместимости (compat) выбранного профиля/overlay."
        },
        "output": {
            "type": "string",
            "description": "Путь результата; по умолчанию build/<Имя>.epf. Не должен совпадать с исходником, бандлом или файлом config и находиться внутри каталога config или каталога кэша авто-режима."
        },
        "config": {
            "type": "string",
            "description": "Каталог конфигурации (как --config) для DynamicList и ссылок на метаданные."
        }
    });
    Tool::new(
        "build".to_string(),
        description.to_string(),
        schema(props, &["source"]),
    )
}

fn platforms_tool() -> Tool {
    let description = "\
Справка о поддержке платформ и бандлов: покрытые диапазоны (8.3.20–8.3.27, 8.5.1–8.5.x), имена .v8fb, \
профили, форматы форм, XML-схемы, непокрытые версии (включая <8.3.20, 8.3.28–8.4.x и 8.5.0), дефолтный \
bundle_url, каталог кэша, режимы и селекторы профиля. Аргументов не требует.";
    Tool::new(
        "platforms".to_string(),
        description.to_string(),
        schema(json!({}), &[]),
    )
}

fn inspect_bundle_tool() -> Tool {
    let description = "\
Показать сводку локального .v8fb-бандла: bundle_id, platform_range, payload_sha256, число overlays и \
секций, список resolved-профилей, включая эффективные overlay-варианты <base>+<overlay> \
(id, platform, platform_range, format, xml_schema, compat, active overlays, layout).";
    let props = json!({
        "bundle": {
            "type": "string",
            "description": "Обязательный путь к локальному .v8fb-файлу (расширение .v8fb, magic V8FB)."
        }
    });
    Tool::new(
        "inspect_bundle".to_string(),
        description.to_string(),
        schema(props, &["bundle"]),
    )
}

fn check_keys(args: &Map<String, Value>, allowed: &[&str], tool: &str) -> Result<(), String> {
    for key in args.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!(
                "инструмент {tool}: неизвестный параметр «{key}» (допустимы: {})",
                allowed.join(", ")
            ));
        }
    }
    Ok(())
}

fn req_string(args: &Map<String, Value>, key: &str) -> Result<String, String> {
    match args.get(key) {
        None | Some(Value::Null) => Err(format!(
            "не задан обязательный параметр «{key}» (непустая строка)"
        )),
        Some(Value::String(text)) if !text.trim().is_empty() => Ok(text.clone()),
        Some(Value::String(_)) => Err(format!(
            "не задан обязательный параметр «{key}» (непустая строка)"
        )),
        Some(_) => Err(format!("параметр «{key}» должен быть строкой")),
    }
}

fn opt_string(args: &Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(format!("параметр «{key}» должен быть строкой")),
    }
}

fn opt_bool(args: &Map<String, Value>, key: &str) -> Result<bool, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(format!("параметр «{key}» должен быть булевым (true/false)")),
    }
}

fn parse_build_args(args: &Map<String, Value>) -> Result<BuildRequest, String> {
    check_keys(
        args,
        &[
            "source",
            "target",
            "platform",
            "bundle",
            "bundle_url",
            "cache_dir",
            "offline",
            "refresh",
            "format",
            "xml",
            "compat",
            "output",
            "config",
        ],
        "build",
    )?;
    let source = req_string(args, "source")?;
    Ok(BuildRequest {
        source,
        target: opt_string(args, "target")?,
        platform: opt_string(args, "platform")?,
        bundle: opt_string(args, "bundle")?,
        bundle_url: opt_string(args, "bundle_url")?,
        cache_dir: opt_string(args, "cache_dir")?,
        offline: opt_bool(args, "offline")?,
        refresh: opt_bool(args, "refresh")?,
        format: opt_string(args, "format")?,
        xml: opt_string(args, "xml")?,
        compat: opt_string(args, "compat")?,
        output: opt_string(args, "output")?,
        config: opt_string(args, "config")?,
    })
}

fn run_build(args: Map<String, Value>) -> Result<Value, String> {
    let request = parse_build_args(&args)?;
    let result = build_api::execute(&request).map_err(|error| match error.kind {
        BuildErrorKind::Conflict => format!("конфликт параметров: {}", error.message),
        BuildErrorKind::Failure => error.message,
    })?;
    Ok(json!({
        "ok": true,
        "source": result.source.display().to_string(),
        "output": result.output.display().to_string(),
        "bytes": result.bytes,
        "bundle": result.bundle.display().to_string(),
        "profile": result.profile.to_json(),
    }))
}

fn run_platforms(args: Map<String, Value>) -> Result<Value, String> {
    check_keys(&args, &[], "platforms")?;
    Ok(platforms_info())
}

fn run_inspect_bundle(args: Map<String, Value>) -> Result<Value, String> {
    check_keys(&args, &["bundle"], "inspect_bundle")?;
    let raw = req_string(&args, "bundle")?;
    let trimmed = raw.trim();
    let path = PathBuf::from(trimmed);
    build_api::validate_bundle_extension(&path)?;
    let bundle = CompiledBundle::load_file(&path)?;
    let resolved = bundle.resolved_variants()?;
    let profiles: Vec<Value> = resolved
        .iter()
        .map(|profile| ProfileSummary::from_profile(profile).to_json())
        .collect();
    Ok(json!({
        "ok": true,
        "bundle": path.display().to_string(),
        "bundle_id": bundle.bundle_id(),
        "platform_range": bundle.platform_range(),
        "payload_sha256": bundle.payload_sha256_hex(),
        "overlays": bundle.overlay_count(),
        "sections": bundle.section_count(),
        "profiles": profiles,
    }))
}

fn platforms_info() -> Value {
    json!({
        "ok": true,
        "default_bundle_url": DEFAULT_BUNDLE_URL,
        "default_cache_dir": {
            "windows": "%LOCALAPPDATA%\\onec-form-tool\\bundles",
            "unix": "$XDG_CACHE_HOME/onec-form-tool/bundles или $HOME/.cache/onec-form-tool/bundles"
        },
        "bundles": [
            {
                "bundle": "platform-range-8.3.20-8.3.27.v8fb",
                "platform_range": ">=8.3.20,<8.3.28",
                "platforms": "8.3.20–8.3.27",
                "profiles": [
                    {"platform": "8.3.20", "format": "4/49", "xml_schema": "2.13"},
                    {"platform": "8.3.21", "format": "4/49", "xml_schema": "2.14"},
                    {"platform": "8.3.22", "format": "4/49", "xml_schema": "2.15", "overlay": true},
                    {"platform": "8.3.23", "format": "4/50", "xml_schema": "2.16"},
                    {"platform": "8.3.27", "format": "4/50", "xml_schema": "2.20", "overlay": true}
                ],
                "formats": ["4/49", "4/50"],
                "xml_schemas": ["2.13", "2.14", "2.15", "2.16", "2.20"],
                "notes": "8.3.24–8.3.26 покрыты диапазоном базы 8.3.23 (>=8.3.23,<8.3.28), но отдельно платформой не проверялись; их значения не входят в compat. 8.3.22 и 8.3.27 поставляются overlay-обновлениями."
            },
            {
                "bundle": "platform-8.5.1.v8fb",
                "platform_range": ">=8.5.1,<8.5.4",
                "platforms": "8.5.1–8.5.3",
                "profiles": [
                    {"platform": "8.5.1", "format": "4/59", "xml_schema": "2.21"}
                ],
                "formats": ["4/59"],
                "xml_schemas": ["2.21"],
                "notes": "8.5.1–8.5.3 покрыты профилем 8.5.1 (4/59, XML 2.21); RepresentableDocumentField платформой 8.5.1 не поддерживается."
            },
            {
                "bundle": "platform-8.5.4.v8fb",
                "platform_range": ">=8.5.4,<8.6",
                "platforms": "8.5.4–8.5.x",
                "profiles": [
                    {"platform": "8.5.4", "format": "4/59", "xml_schema": "2.22"}
                ],
                "formats": ["4/59"],
                "xml_schemas": ["2.22"],
                "notes": "Покрывает 8.5.4 и последующие 8.5.x (<8.6); 8.5.0 не покрыта."
            }
        ],
        "uncovered": ["8.3.0–8.3.19 (<8.3.20)", "8.3.28–8.4.x", "8.5.0", "8.6+"],
        "profile_selectors": {
            "platform": "версия платформы (например 8.3.23, 8.5.1, 8.5.4.2072)",
            "format": ["4/49", "4/50", "4/59"],
            "xml": ["2.13", "2.14", "2.15", "2.16", "2.20", "2.21", "2.22"],
            "compat": "версия совместимости из compat выбранного профиля/overlay"
        },
        "modes": {
            "auto": "target: выбор бандла по bundles.json, проверка sha256/размера, кэш; bundle_url (http(s)://, file://, локальный каталог), cache_dir, offline, refresh; несовместим с platform, bundle и непустыми ONEC_FORM_BUNDLE/EPF_TOOL_BUNDLE; offline и refresh несовместимы",
            "manual": "bundle или env ONEC_FORM_BUNDLE/EPF_TOOL_BUNDLE (приоритет bundle > ONEC_FORM_BUNDLE > EPF_TOOL_BUNDLE; пустые/пробельные env считаются незаданными); platform необязателен; сеть и кэш не используются; bundle_url/cache_dir/offline/refresh запрещены",
            "default_output": "build/<Имя>.epf",
            "tools": ["build", "platforms", "inspect_bundle"]
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::{pending, ready};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn wait_for_build_permit_rejects_pre_cancelled_without_acquiring() {
        let sem = tokio::sync::Semaphore::new(1);
        let result = wait_for_build_permit(&sem, || true, pending::<()>()).await;
        assert_eq!(result.err(), Some(BuildPermitError::Cancelled));
        assert_eq!(sem.available_permits(), 1);
    }

    #[tokio::test]
    async fn wait_for_build_permit_prefers_cancellation_over_ready_permit() {
        let sem = tokio::sync::Semaphore::new(1);
        // Оба источника готовы одновременно: благодаря biased отмена первая,
        // permit остаётся свободным.
        let result = wait_for_build_permit(&sem, || false, ready(())).await;
        assert_eq!(result.err(), Some(BuildPermitError::Cancelled));
        assert_eq!(sem.available_permits(), 1);
    }

    #[tokio::test]
    async fn wait_for_build_permit_rechecks_cancellation_after_acquire() {
        let sem = tokio::sync::Semaphore::new(1);
        let checks = AtomicUsize::new(0);
        // pre-check: false, post-acquire: true → permit получен, но отмена
        // обнаружена до запуска сборки; permit возвращается семафору.
        let result = wait_for_build_permit(
            &sem,
            || checks.fetch_add(1, Ordering::SeqCst) >= 1,
            pending::<()>(),
        )
        .await;
        assert_eq!(result.err(), Some(BuildPermitError::Cancelled));
        assert_eq!(checks.load(Ordering::SeqCst), 2);
        assert_eq!(sem.available_permits(), 1);
    }

    #[tokio::test]
    async fn wait_for_build_permit_acquires_when_not_cancelled_and_reports_closed() {
        let sem = tokio::sync::Semaphore::new(1);
        let permit = match wait_for_build_permit(&sem, || false, pending::<()>()).await {
            Ok(permit) => permit,
            Err(error) => panic!("ожидался permit: {error:?}"),
        };
        assert_eq!(sem.available_permits(), 0);
        drop(permit);
        assert_eq!(sem.available_permits(), 1);

        let closed = tokio::sync::Semaphore::new(0);
        closed.close();
        let err = match wait_for_build_permit(&closed, || false, pending::<()>()).await {
            Ok(_) => panic!("ожидалась ошибка закрытого семафора"),
            Err(error) => error,
        };
        assert!(matches!(err, BuildPermitError::Closed(_)));
    }
}
