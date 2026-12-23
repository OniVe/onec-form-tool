//! Интеграционные тесты stdio MCP-сервера (`onec-form-tool mcp`).
//! Сеть и Docker не используются: только локальные фикстуры и temp-каталоги.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn fixture(name: &str) -> PathBuf {
    root().join("tests").join("fixtures").join(name)
}

fn release(name: &str) -> PathBuf {
    root().join("profiles").join(name)
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "onec-form-tool-mcp-{tag}-{}-{}-{}",
        std::process::id(),
        n,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct McpClient {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    stderr_lines: Arc<Mutex<Vec<String>>>,
    next_id: i64,
    initialize_response: Value,
    stdout_lines_checked: usize,
}

impl McpClient {
    fn start() -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_onec-form-tool"));
        command
            .arg("mcp")
            .current_dir(root())
            .env_remove("ONEC_FORM_BUNDLE")
            .env_remove("EPF_TOOL_BUNDLE")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().expect("failed to spawn onec-form-tool mcp");
        let stdin = child.stdin.take().expect("stdin");
        let stdout = BufReader::new(child.stdout.take().expect("stdout"));
        let stderr = child.stderr.take().expect("stderr");
        // stderr вычитываем в фоне, чтобы пайп не заблокировал сервер.
        let stderr_lines = Arc::new(Mutex::new(Vec::new()));
        let sink = stderr_lines.clone();
        thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                sink.lock().expect("stderr sink").push(line);
            }
        });
        let mut client = Self {
            child,
            stdin,
            stdout,
            stderr_lines,
            next_id: 0,
            initialize_response: Value::Null,
            stdout_lines_checked: 0,
        };
        client.initialize();
        client
    }

    fn send(&mut self, message: Value) {
        writeln!(self.stdin, "{message}").expect("write stdin");
        self.stdin.flush().expect("flush stdin");
    }

    fn next_id(&mut self) -> i64 {
        self.next_id += 1;
        self.next_id
    }

    fn wait_for(&mut self, id: i64) -> Value {
        loop {
            let mut line = String::new();
            let read = self.stdout.read_line(&mut line).expect("read stdout");
            assert!(
                read > 0,
                "server closed stdout before response id={id}; stderr:\n{}",
                self.stderr_snapshot()
            );
            let trimmed = line.trim();
            assert!(
                !trimmed.is_empty(),
                "пустая строка в stdout MCP-протокола; stderr:\n{}",
                self.stderr_snapshot()
            );
            let value: Value = serde_json::from_str(trimmed).unwrap_or_else(|e| {
                panic!(
                    "не-JSON строка в stdout (протокол загрязнён): {e}; строка: {trimmed:?}; stderr:\n{}",
                    self.stderr_snapshot()
                )
            });
            self.stdout_lines_checked += 1;
            assert_eq!(
                value.get("jsonrpc").and_then(Value::as_str),
                Some("2.0"),
                "сообщение в stdout не JSON-RPC 2.0: {value}"
            );
            if value.get("id").and_then(Value::as_i64) == Some(id) {
                return value;
            }
        }
    }

    fn initialize(&mut self) {
        let id = self.next_id();
        self.send(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "onec-form-tool-tests", "version": "1.0.0" }
            }
        }));
        let response = self.wait_for(id);
        assert!(
            response.get("result").is_some(),
            "initialize failed: {response}"
        );
        self.initialize_response = response;
        self.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id();
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        self.wait_for(id)
    }

    fn list_tools(&mut self) -> Vec<Value> {
        let response = self.request("tools/list", json!({}));
        assert!(
            response.get("result").is_some(),
            "tools/list failed: {response}"
        );
        response["result"]["tools"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    }

    /// Вызов инструмента; возвращает `result` (content/isError), проверяя, что
    /// на уровне JSON-RPC ошибки нет.
    fn call_tool(&mut self, name: &str, arguments: Value) -> Value {
        let response = self.request(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        );
        assert!(
            response.get("result").is_some(),
            "tool call {name} failed at protocol level: {response}"
        );
        response["result"].clone()
    }

    fn stderr_snapshot(&self) -> String {
        self.stderr_lines.lock().expect("stderr sink").join("\n")
    }

    fn wait_for_stderr(&self, needle: &str, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if self.stderr_snapshot().contains(needle) {
                return true;
            }
            thread::sleep(Duration::from_millis(20));
        }
        false
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

fn result_text(result: &Value) -> String {
    result["content"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

fn is_error(result: &Value) -> bool {
    result
        .get("isError")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn success_json(result: &Value) -> Value {
    assert!(
        !is_error(result),
        "ожидался успешный tool result, получено: {result}"
    );
    let text = result_text(result);
    serde_json::from_str(&text)
        .unwrap_or_else(|e| panic!("ожидался JSON в content[0].text: {e}; text: {text}"))
}

fn assert_tool_error(result: &Value, needles: &[&str]) -> String {
    assert!(
        is_error(result),
        "ожидался isError=true, получено: {result}"
    );
    let text = result_text(result);
    assert!(!text.trim().is_empty(), "пустой текст ошибки: {result}");
    for needle in needles {
        assert!(text.contains(needle), "в ошибке нет {needle:?}: {text}");
    }
    text
}

fn epf_version_code(path: &Path) -> String {
    let entries = onec_form_tool::container::read_epf(path).expect("read_epf");
    let entry = entries
        .iter()
        .find(|e| e.name == "version")
        .expect("запись version");
    let node = onec_form_tool::brace::parse(std::str::from_utf8(&entry.data).unwrap()).unwrap();
    let code = node.as_list().unwrap()[0].as_list().unwrap()[2]
        .as_list()
        .unwrap();
    let atom = |n: &onec_form_tool::brace::Node| match n {
        onec_form_tool::brace::Node::Atom(s) => s.clone(),
        other => panic!("ожидался atom в version: {other:?}"),
    };
    format!("{{{},{}}}", atom(&code[0]), atom(&code[1]))
}

#[test]
fn initialize_and_tools_list_expose_schemas_and_instructions() {
    let mut client = McpClient::start();
    let init = &client.initialize_response["result"];
    assert_eq!(init["serverInfo"]["name"], "onec-form-tool");
    assert_eq!(init["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));
    assert!(
        init["capabilities"]["tools"].is_object(),
        "capabilities.tools должен быть объектом: {init}"
    );
    let instructions = init["instructions"].as_str().unwrap_or("");
    assert!(
        instructions.contains("build")
            && instructions.contains("platforms")
            && instructions.contains("inspect_bundle")
            && instructions.contains("target")
            && instructions.contains("bundle"),
        "instructions должны описывать инструменты и режимы: {instructions}"
    );

    let tools = client.list_tools();
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    assert_eq!(names, vec!["build", "platforms", "inspect_bundle"]);
    for tool in &tools {
        assert!(
            !tool["description"].as_str().unwrap_or("").trim().is_empty(),
            "пустое описание у {tool}"
        );
        assert_eq!(
            tool["inputSchema"]["type"], "object",
            "inputSchema должен быть object: {tool}"
        );
    }
    let build = tools.iter().find(|t| t["name"] == "build").unwrap();
    let build_props = build["inputSchema"]["properties"].as_object().unwrap();
    for key in [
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
    ] {
        assert!(build_props.contains_key(key), "нет параметра build.{key}");
    }
    assert_eq!(build["inputSchema"]["required"], json!(["source"]));
    assert_eq!(
        build_props["source"]["type"], "string",
        "source должен быть string"
    );
    assert_eq!(build_props["offline"]["type"], "boolean");
    assert_eq!(build_props["refresh"]["type"], "boolean");

    let platforms = tools.iter().find(|t| t["name"] == "platforms").unwrap();
    assert_eq!(platforms["inputSchema"]["type"], "object");
    assert!(
        platforms["inputSchema"]["required"]
            .as_array()
            .map(|r| r.is_empty())
            .unwrap_or(true),
        "у platforms не должно быть обязательных аргументов: {platforms}"
    );

    let inspect = tools
        .iter()
        .find(|t| t["name"] == "inspect_bundle")
        .unwrap();
    assert_eq!(inspect["inputSchema"]["required"], json!(["bundle"]));
    assert_eq!(
        inspect["inputSchema"]["properties"]["bundle"]["type"],
        "string"
    );

    assert!(
        client.wait_for_stderr("[onec-form-tool]", Duration::from_secs(5)),
        "диагностика сервера должна быть в stderr"
    );
    assert!(
        client.stdout_lines_checked >= 2,
        "ожидались ответы initialize и tools/list в stdout"
    );
}

#[test]
fn platforms_returns_supported_ranges_formats_and_defaults() {
    let mut client = McpClient::start();
    let result = client.call_tool("platforms", json!({}));
    let value = success_json(&result);
    assert_eq!(value["ok"], true);
    assert_eq!(
        value["default_bundle_url"],
        "https://github.com/OniVe/onec-form-tool/releases/latest/download"
    );
    let cache = &value["default_cache_dir"];
    assert!(
        cache["windows"]
            .as_str()
            .unwrap_or("")
            .contains("onec-form-tool")
            && cache["unix"]
                .as_str()
                .unwrap_or("")
                .contains("onec-form-tool"),
        "нет пояснения о каталоге кэша: {cache}"
    );

    let bundles = value["bundles"].as_array().unwrap();
    let range83 = bundles
        .iter()
        .find(|b| b["bundle"] == "platform-range-8.3.20-8.3.27.v8fb")
        .expect("бандл 8.3");
    assert_eq!(range83["platform_range"], ">=8.3.20,<8.3.28");
    assert_eq!(range83["formats"], json!(["4/49", "4/50"]));
    let xmls83: Vec<&str> = range83["xml_schemas"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for xml in ["2.13", "2.16", "2.20"] {
        assert!(xmls83.contains(&xml), "нет XML {xml}: {xmls83:?}");
    }
    let profiles83: Vec<&str> = range83["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| p["platform"].as_str())
        .collect();
    for platform in ["8.3.20", "8.3.21", "8.3.22", "8.3.23", "8.3.27"] {
        assert!(
            profiles83.contains(&platform),
            "нет профиля {platform}: {profiles83:?}"
        );
    }
    assert!(
        range83["notes"]
            .as_str()
            .unwrap_or("")
            .contains("8.3.24–8.3.26"),
        "нет оговорки про 8.3.24–8.3.26: {range83}"
    );

    let b854 = bundles
        .iter()
        .find(|b| b["bundle"] == "platform-8.5.4.v8fb")
        .expect("бандл 8.5.4");
    assert_eq!(b854["platform_range"], ">=8.5.4,<8.6");
    assert_eq!(b854["formats"], json!(["4/59"]));
    assert_eq!(b854["xml_schemas"], json!(["2.22"]));
    assert_eq!(b854["profiles"][0]["platform"], "8.5.4");

    let uncovered: Vec<&str> = value["uncovered"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(uncovered.iter().any(|u| u.contains("8.3.28")));
    assert!(uncovered.iter().any(|u| u.contains("8.5.0")));
    assert!(uncovered.iter().any(|u| u.contains("8.6")));
}

#[test]
fn inspect_bundle_reports_metadata_and_profiles() {
    let mut client = McpClient::start();

    let range = release("platform-range-8.3.20-8.3.27.v8fb");
    let result = client.call_tool(
        "inspect_bundle",
        json!({ "bundle": range.to_string_lossy() }),
    );
    let value = success_json(&result);
    assert_eq!(value["ok"], true);
    assert_eq!(value["bundle_id"], "platform-range-8.3.20-8.3.28");
    assert_eq!(value["platform_range"], ">=8.3.20,<8.3.28");
    let sha = value["payload_sha256"].as_str().unwrap();
    assert_eq!(sha.len(), 64);
    assert!(sha.chars().all(|c| c.is_ascii_hexdigit()), "{sha}");
    assert_eq!(value["overlays"], 2);
    assert_eq!(value["sections"], 34);
    let profiles = value["profiles"].as_array().unwrap();
    assert_eq!(profiles.len(), 3);
    let ids: Vec<&str> = profiles.iter().filter_map(|p| p["id"].as_str()).collect();
    assert_eq!(
        ids,
        vec!["platform-8.3.20", "platform-8.3.21", "platform-8.3.23"]
    );
    let p23 = profiles.iter().find(|p| p["platform"] == "8.3.23").unwrap();
    assert_eq!(p23["format"], "4/50");
    assert_eq!(p23["xml_schema"], "2.16");
    assert!(
        p23["compat"].as_array().unwrap().contains(&json!("8.3.23")),
        "{p23}"
    );
    assert_eq!(p23["layout"]["platform_version"], "80323");

    let b85 = release("platform-8.5.4.v8fb");
    let result = client.call_tool("inspect_bundle", json!({ "bundle": b85.to_string_lossy() }));
    let value = success_json(&result);
    assert_eq!(value["bundle_id"], "platform-8.5.4");
    assert_eq!(value["platform_range"], ">=8.5.4,<8.6");
    assert_eq!(value["overlays"], 0);
    assert_eq!(value["profiles"].as_array().unwrap().len(), 1);
    assert_eq!(value["profiles"][0]["platform"], "8.5.4");
    assert_eq!(value["profiles"][0]["format"], "4/59");
    assert_eq!(value["profiles"][0]["xml_schema"], "2.22");
}

#[test]
fn build_manual_epf_from_fixture() {
    let dir = temp_dir("build-epf");
    let mut client = McpClient::start();
    let out = dir.join("Out.epf");
    let bundle = release("platform-range-8.3.20-8.3.27.v8fb");
    let source = fixture("Oracle449Nested.xml");
    let result = client.call_tool(
        "build",
        json!({
            "source": source.to_string_lossy(),
            "bundle": bundle.to_string_lossy(),
            "platform": "8.3.23",
            "output": out.to_string_lossy(),
        }),
    );
    let value = success_json(&result);
    assert_eq!(value["ok"], true);
    assert_eq!(value["source"], source.to_string_lossy().as_ref());
    assert_eq!(value["output"], out.to_string_lossy().as_ref());
    assert_eq!(value["bundle"], bundle.to_string_lossy().as_ref());
    let bytes = value["bytes"].as_u64().unwrap();
    assert!(bytes > 0, "bytes должен быть > 0: {value}");
    let on_disk = std::fs::metadata(&out).unwrap();
    assert_eq!(on_disk.len(), bytes);
    let profile = &value["profile"];
    assert_eq!(profile["id"], "platform-8.3.23");
    assert_eq!(profile["platform"], "8.3.23");
    assert_eq!(profile["format"], "4/50");
    assert_eq!(profile["xml_schema"], "2.16");
    assert!(
        profile["compat"]
            .as_array()
            .unwrap()
            .contains(&json!("8.3.23")),
        "{profile}"
    );
    assert_eq!(profile["overlays"], json!([]));
    let entries =
        onec_form_tool::container::read_epf(&out).expect("результат должен читаться как EPF");
    assert!(!entries.is_empty());
    assert_eq!(epf_version_code(&out), "{80323,0}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_manual_erf_from_fixture() {
    let dir = temp_dir("build-erf");
    let mut client = McpClient::start();
    let out = dir.join("Out.erf");
    let bundle = release("platform-range-8.3.20-8.3.27.v8fb");
    let source = fixture("Oracle449Report.xml");
    let result = client.call_tool(
        "build",
        json!({
            "source": source.to_string_lossy(),
            "bundle": bundle.to_string_lossy(),
            "platform": "8.3.20",
            "output": out.to_string_lossy(),
        }),
    );
    let value = success_json(&result);
    assert_eq!(value["ok"], true);
    assert_eq!(value["profile"]["id"], "platform-8.3.20");
    assert_eq!(value["profile"]["format"], "4/49");
    assert_eq!(value["profile"]["xml_schema"], "2.13");
    assert_eq!(
        value["bytes"].as_u64().unwrap(),
        std::fs::metadata(&out).unwrap().len()
    );
    let entries =
        onec_form_tool::container::read_epf(&out).expect("результат должен читаться как ERF");
    assert!(!entries.is_empty());
    assert_eq!(epf_version_code(&out), "{80320,0}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_auto_from_local_publish_then_offline() {
    let dir = temp_dir("auto");
    let publish = dir.join("publish");
    std::fs::create_dir_all(&publish).unwrap();
    std::fs::copy(root().join("bundles.json"), publish.join("bundles.json")).unwrap();
    std::fs::copy(
        release("platform-range-8.3.20-8.3.27.v8fb"),
        publish.join("platform-range-8.3.20-8.3.27.v8fb"),
    )
    .unwrap();
    std::fs::copy(
        release("platform-8.5.4.v8fb"),
        publish.join("platform-8.5.4.v8fb"),
    )
    .unwrap();
    let cache = dir.join("cache");
    let source = fixture("Oracle449Nested.xml");
    let mut client = McpClient::start();

    // Первый вызов: локальный каталог-источник, бандл копируется в кэш и проверяется.
    let out1 = dir.join("auto.epf");
    let result = client.call_tool(
        "build",
        json!({
            "source": source.to_string_lossy(),
            "target": "8.3.23",
            "bundle_url": publish.to_string_lossy(),
            "cache_dir": cache.to_string_lossy(),
            "output": out1.to_string_lossy(),
        }),
    );
    let value = success_json(&result);
    assert_eq!(value["ok"], true);
    assert_eq!(value["profile"]["platform"], "8.3.23");
    assert_eq!(value["profile"]["format"], "4/50");
    assert_eq!(value["profile"]["xml_schema"], "2.16");
    assert!(
        value["bundle"]
            .as_str()
            .unwrap()
            .contains("platform-range-8.3.20-8.3.27.v8fb"),
        "{value}"
    );
    assert_eq!(epf_version_code(&out1), "{80323,0}");
    assert!(cache.join("bundles.json").is_file());
    assert!(cache.join("platform-range-8.3.20-8.3.27.v8fb").is_file());
    assert_eq!(
        std::fs::read(cache.join("platform-range-8.3.20-8.3.27.v8fb")).unwrap(),
        std::fs::read(release("platform-range-8.3.20-8.3.27.v8fb")).unwrap()
    );

    // Повторно: offline только из кэша, URL не задан и не используется.
    let out2 = dir.join("offline.epf");
    let result = client.call_tool(
        "build",
        json!({
            "source": source.to_string_lossy(),
            "target": "8.3.23",
            "cache_dir": cache.to_string_lossy(),
            "offline": true,
            "output": out2.to_string_lossy(),
        }),
    );
    let value = success_json(&result);
    assert_eq!(value["ok"], true);
    assert_eq!(value["profile"]["platform"], "8.3.23");
    assert_eq!(epf_version_code(&out2), "{80323,0}");

    // offline без кэша — понятная ошибка, а не паника.
    let empty_cache = dir.join("empty-cache");
    let out3 = dir.join("no-cache.epf");
    let result = client.call_tool(
        "build",
        json!({
            "source": source.to_string_lossy(),
            "target": "8.3.23",
            "cache_dir": empty_cache.to_string_lossy(),
            "offline": true,
            "output": out3.to_string_lossy(),
        }),
    );
    assert_tool_error(&result, &["--offline"]);
    assert!(!out3.exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tool_errors_are_reported_as_is_error_and_server_stays_alive() {
    let dir = temp_dir("errors");
    let source = fixture("Oracle449Nested.xml");
    let source_s = source.to_string_lossy().into_owned();
    let valid_bundle = release("platform-range-8.3.20-8.3.27.v8fb");
    let valid_bundle_s = valid_bundle.to_string_lossy().into_owned();
    let out = dir.join("should-not-exist.epf");
    let out_s = out.to_string_lossy().into_owned();

    let wrong_ext = dir.join("bundle.epf");
    std::fs::copy(fixture("platform-8.3.20.v8fb"), &wrong_ext).unwrap();
    let bad_magic = dir.join("bad-magic.v8fb");
    let mut bytes = std::fs::read(fixture("platform-8.3.20.v8fb")).unwrap();
    bytes[..4].copy_from_slice(b"XXXX");
    std::fs::write(&bad_magic, &bytes).unwrap();
    let missing_bundle = dir.join("nope.v8fb");

    let mut client = McpClient::start();

    // Неизвестный инструмент — tool error, не протокольная ошибка и не падение.
    let result = client.call_tool("unknown_tool", json!({}));
    assert_tool_error(&result, &["Неизвестный инструмент", "unknown_tool"]);

    // Отсутствует source.
    let result = client.call_tool("build", json!({}));
    assert_tool_error(&result, &["source"]);

    // Неверный тип source.
    let result = client.call_tool("build", json!({ "source": 123 }));
    assert_tool_error(&result, &["source", "строкой"]);

    // Неизвестный параметр.
    let result = client.call_tool(
        "build",
        json!({ "source": source_s, "bundle": valid_bundle_s, "bogus": true }),
    );
    assert_tool_error(&result, &["bogus"]);

    // target + bundle — конфликт режимов.
    let result = client.call_tool(
        "build",
        json!({
            "source": source_s,
            "target": "8.3.23",
            "bundle": valid_bundle_s,
            "output": out_s,
        }),
    );
    assert_tool_error(&result, &["--target", "--bundle", "несовместим"]);

    // platform без bundle/env — ошибка без сети.
    let result = client.call_tool(
        "build",
        json!({
            "source": source_s,
            "platform": "8.3.23",
            "output": out_s,
        }),
    );
    assert_tool_error(
        &result,
        &["ONEC_FORM_BUNDLE", "EPF_TOOL_BUNDLE", "--bundle"],
    );

    // Флаг авто-режима без target.
    let result = client.call_tool(
        "build",
        json!({
            "source": source_s,
            "bundle": valid_bundle_s,
            "offline": true,
            "output": out_s,
        }),
    );
    assert_tool_error(&result, &["--offline", "--target"]);

    // offline + refresh.
    let result = client.call_tool(
        "build",
        json!({
            "source": source_s,
            "target": "8.3.23",
            "offline": true,
            "refresh": true,
            "output": out_s,
        }),
    );
    assert_tool_error(&result, &["--offline", "--refresh"]);

    // Неверное расширение бандла (build и inspect_bundle).
    let result = client.call_tool(
        "build",
        json!({
            "source": source_s,
            "bundle": wrong_ext.to_string_lossy(),
            "output": out_s,
        }),
    );
    assert_tool_error(&result, &["ожидалось расширение .v8fb", "V8FB"]);
    let result = client.call_tool(
        "inspect_bundle",
        json!({ "bundle": wrong_ext.to_string_lossy() }),
    );
    assert_tool_error(&result, &["ожидалось расширение .v8fb"]);

    // Неверный magic .v8fb (build и inspect_bundle).
    let result = client.call_tool(
        "build",
        json!({
            "source": source_s,
            "bundle": bad_magic.to_string_lossy(),
            "output": out_s,
        }),
    );
    assert_tool_error(&result, &["неверный magic", "V8FB"]);
    let result = client.call_tool(
        "inspect_bundle",
        json!({ "bundle": bad_magic.to_string_lossy() }),
    );
    assert_tool_error(&result, &["неверный magic"]);

    // Несуществующие файлы.
    let result = client.call_tool(
        "build",
        json!({
            "source": source_s,
            "bundle": missing_bundle.to_string_lossy(),
            "output": out_s,
        }),
    );
    assert_tool_error(&result, &["nope.v8fb"]);
    let result = client.call_tool(
        "inspect_bundle",
        json!({ "bundle": missing_bundle.to_string_lossy() }),
    );
    assert_tool_error(&result, &["nope.v8fb"]);
    let result = client.call_tool(
        "build",
        json!({
            "source": fixture("NoSuchSource.xml").to_string_lossy(),
            "bundle": fixture("platform-8.3.20.v8fb").to_string_lossy(),
            "output": out_s,
        }),
    );
    assert_tool_error(&result, &["NoSuchSource.xml"]);
    let result = client.call_tool("inspect_bundle", json!({}));
    assert_tool_error(&result, &["bundle"]);

    // platforms с лишним аргументом — ошибка, не падение.
    let result = client.call_tool("platforms", json!({ "extra": 1 }));
    assert_tool_error(&result, &["extra"]);

    assert!(
        !out.exists(),
        "при ошибках выходной файл не должен создаваться: {}",
        out.display()
    );

    // После всех ошибок сервер продолжает отвечать.
    let result = client.call_tool("platforms", json!({}));
    let value = success_json(&result);
    assert_eq!(value["ok"], true);
    assert!(
        client.stdout_lines_checked >= 15,
        "все ответы должны были пройти через чистый JSON-RPC stdout"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
