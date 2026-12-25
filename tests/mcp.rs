//! Интеграционные тесты stdio MCP-сервера (`onec-form-tool mcp`).
//! Сеть и Docker не используются: только локальные фикстуры и temp-каталоги.

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Read, Write};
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
    buffered: Vec<Value>,
}

impl McpClient {
    fn start() -> Self {
        Self::start_with_env(&[])
    }

    fn start_with_env(envs: &[(&str, &str)]) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_onec-form-tool"));
        command
            .arg("mcp")
            .current_dir(root())
            .env_remove("ONEC_FORM_BUNDLE")
            .env_remove("EPF_TOOL_BUNDLE")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (name, value) in envs {
            command.env(name, value);
        }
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
            buffered: Vec::new(),
        };
        client.initialize();
        client
    }

    fn send(&mut self, message: Value) {
        writeln!(self.stdin, "{message}").expect("write stdin");
        self.stdin.flush().expect("flush stdin");
    }

    fn send_raw(&mut self, line: &str) {
        writeln!(self.stdin, "{line}").expect("write stdin");
        self.stdin.flush().expect("flush stdin");
    }

    fn next_id(&mut self) -> i64 {
        self.next_id += 1;
        self.next_id
    }

    fn wait_for(&mut self, id: i64) -> Value {
        if let Some(pos) = self
            .buffered
            .iter()
            .position(|value| value.get("id").and_then(Value::as_i64) == Some(id))
        {
            return self.buffered.remove(pos);
        }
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
            self.buffered.push(value);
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

    fn send_request(&mut self, method: &str, params: Value) -> i64 {
        let id = self.next_id();
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        id
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.send_request(method, params);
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

/// SHA-256 payload из заголовка .v8fb (magic 4, version 2, manifest_len 4,
/// payload_len 4, sha256 32; payload начинается после 46 + manifest_len).
fn payload_sha256_hex(path: &Path) -> String {
    let bytes = std::fs::read(path).expect("read v8fb");
    assert_eq!(&bytes[..4], b"V8FB");
    let manifest_len = u32::from_le_bytes(bytes[6..10].try_into().unwrap()) as usize;
    let payload_len = u32::from_le_bytes(bytes[10..14].try_into().unwrap()) as usize;
    assert_eq!(bytes.len(), 46 + manifest_len + payload_len);
    let payload = &bytes[46 + manifest_len..];
    let digest = Sha256::digest(payload);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256_file_hex(path: &Path) -> String {
    let bytes = std::fs::read(path).expect("read file");
    Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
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
        assert_eq!(
            tool["inputSchema"]["additionalProperties"],
            json!(false),
            "inputSchema должен запрещать неизвестные параметры: {tool}"
        );
        let props = tool["inputSchema"]["properties"]
            .as_object()
            .unwrap_or_else(|| panic!("нет properties в схеме {tool}"));
        for (key, prop) in props {
            assert!(
                prop["description"]
                    .as_str()
                    .is_some_and(|text| !text.trim().is_empty()),
                "пустое описание параметра {}.{key}: {tool}",
                tool["name"]
            );
            assert!(
                prop["type"].as_str().is_some(),
                "нет типа параметра {}.{key}: {tool}",
                tool["name"]
            );
        }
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
    assert_eq!(
        platforms["inputSchema"]["properties"],
        json!({}),
        "у platforms не должно быть параметров: {platforms}"
    );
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
    assert_eq!(b854["platforms"], "8.5.4–8.5.x");
    assert_eq!(b854["formats"], json!(["4/59"]));
    assert_eq!(b854["xml_schemas"], json!(["2.22"]));
    assert_eq!(b854["profiles"][0]["platform"], "8.5.4");
    assert!(
        b854["notes"].as_str().unwrap_or("").contains("8.5.0"),
        "в notes 8.5.4 должна быть оговорка про 8.5.0: {b854}"
    );
    let b851 = bundles
        .iter()
        .find(|b| b["bundle"] == "platform-8.5.1.v8fb")
        .expect("бандл 8.5.1");
    assert_eq!(b851["platform_range"], ">=8.5.1,<8.5.4");
    assert_eq!(b851["platforms"], "8.5.1–8.5.3");
    assert_eq!(b851["formats"], json!(["4/59"]));
    assert_eq!(b851["xml_schemas"], json!(["2.21"]));
    assert_eq!(b851["profiles"][0]["platform"], "8.5.1");
    assert_eq!(b851["profiles"][0]["format"], "4/59");
    assert_eq!(b851["profiles"][0]["xml_schema"], "2.21");

    let uncovered: Vec<&str> = value["uncovered"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(uncovered.iter().any(|u| u.contains("8.3.28")));
    assert!(
        uncovered
            .iter()
            .any(|u| u.contains("<8.3.20") || u.contains("8.3.0")),
        "в uncovered должны быть версии ниже 8.3.20: {uncovered:?}"
    );
    assert!(uncovered.iter().any(|u| u.contains("8.5.0")));
    assert!(uncovered.iter().any(|u| u.contains("8.6")));
    assert!(
        uncovered
            .iter()
            .all(|u| !u.contains("8.5.1") && !u.contains("8.5.3")),
        "8.5.1–8.5.3 больше не непокрыты: {uncovered:?}"
    );
    let xml_selectors: Vec<&str> = value["profile_selectors"]["xml"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(xml_selectors.contains(&"2.21"), "{xml_selectors:?}");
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
    assert_eq!(
        sha,
        payload_sha256_hex(&range),
        "payload_sha256 должен совпадать с фактическим SHA-256 payload"
    );
    assert_eq!(value["overlays"], 2);
    assert_eq!(value["sections"], 21);
    let profiles = value["profiles"].as_array().unwrap();
    assert_eq!(
        profiles.len(),
        5,
        "должны быть все resolved-варианты: {profiles:?}"
    );
    let ids: Vec<&str> = profiles.iter().filter_map(|p| p["id"].as_str()).collect();
    assert_eq!(
        ids,
        vec![
            "platform-8.3.20",
            "platform-8.3.21",
            "platform-8.3.21+platform-8.3.22-overlay",
            "platform-8.3.23",
            "platform-8.3.23+platform-8.3.27-overlay",
        ]
    );
    for base in ["platform-8.3.20", "platform-8.3.21", "platform-8.3.23"] {
        let profile = profiles.iter().find(|p| p["id"] == base).unwrap();
        assert_eq!(profile["overlays"], json!([]), "{base}: {profile}");
    }
    let ov22 = profiles
        .iter()
        .find(|p| p["id"] == "platform-8.3.21+platform-8.3.22-overlay")
        .unwrap();
    assert_eq!(ov22["platform"], "8.3.22", "{ov22}");
    assert_eq!(ov22["format"], "4/49", "{ov22}");
    assert_eq!(ov22["xml_schema"], "2.15", "{ov22}");
    assert_eq!(ov22["compat"], json!(["8.3.22"]), "{ov22}");
    assert_eq!(
        ov22["overlays"],
        json!(["platform-8.3.22-overlay"]),
        "{ov22}"
    );
    let ov27 = profiles
        .iter()
        .find(|p| p["id"] == "platform-8.3.23+platform-8.3.27-overlay")
        .unwrap();
    assert_eq!(ov27["platform"], "8.3.27", "{ov27}");
    assert_eq!(ov27["format"], "4/50", "{ov27}");
    assert_eq!(ov27["xml_schema"], "2.20", "{ov27}");
    assert_eq!(ov27["compat"], json!(["8.3.27"]), "{ov27}");
    assert_eq!(
        ov27["overlays"],
        json!(["platform-8.3.27-overlay"]),
        "{ov27}"
    );
    assert_eq!(ov27["layout"]["platform_version"], "80327", "{ov27}");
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
    assert_eq!(
        value["payload_sha256"],
        payload_sha256_hex(&b85),
        "payload_sha256 8.5.4 должен совпадать с фактическим"
    );
    assert_eq!(value["overlays"], 0);
    assert_eq!(value["profiles"].as_array().unwrap().len(), 1);
    assert_eq!(value["profiles"][0]["platform"], "8.5.4");
    assert_eq!(value["profiles"][0]["format"], "4/59");
    assert_eq!(value["profiles"][0]["xml_schema"], "2.22");

    let b851 = release("platform-8.5.1.v8fb");
    let result = client.call_tool(
        "inspect_bundle",
        json!({ "bundle": b851.to_string_lossy() }),
    );
    let value = success_json(&result);
    assert_eq!(value["bundle_id"], "platform-8.5.1");
    assert_eq!(value["platform_range"], ">=8.5.1,<8.5.4");
    assert_eq!(
        value["payload_sha256"],
        payload_sha256_hex(&b851),
        "payload_sha256 8.5.1 должен совпадать с фактическим"
    );
    assert_eq!(value["overlays"], 0);
    assert_eq!(value["profiles"].as_array().unwrap().len(), 1);
    assert_eq!(value["profiles"][0]["platform"], "8.5.1");
    assert_eq!(value["profiles"][0]["format"], "4/59");
    assert_eq!(value["profiles"][0]["xml_schema"], "2.21");
    assert_eq!(value["profiles"][0]["compat"], json!(["8.5.1"]));
    assert_eq!(value["profiles"][0]["layout"]["platform_version"], "80501");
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
    std::fs::copy(
        release("platform-8.5.1.v8fb"),
        publish.join("platform-8.5.1.v8fb"),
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

    // Авто-режим для 8.5.1: отдельный бандл platform-8.5.1.v8fb.
    let out_851 = dir.join("auto-851.epf");
    let result = client.call_tool(
        "build",
        json!({
            "source": source.to_string_lossy(),
            "target": "8.5.1",
            "bundle_url": publish.to_string_lossy(),
            "cache_dir": cache.to_string_lossy(),
            "output": out_851.to_string_lossy(),
        }),
    );
    let value = success_json(&result);
    assert_eq!(value["ok"], true);
    assert_eq!(value["profile"]["platform"], "8.5.1");
    assert_eq!(value["profile"]["format"], "4/59");
    assert_eq!(value["profile"]["xml_schema"], "2.21");
    assert!(
        value["bundle"]
            .as_str()
            .unwrap()
            .contains("platform-8.5.1.v8fb"),
        "{value}"
    );
    assert_eq!(epf_version_code(&out_851), "{80501,0}");
    assert!(cache.join("platform-8.5.1.v8fb").is_file());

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

    // Неизвестный инструмент — protocol error JSON-RPC -32602 (invalid_params),
    // без result; сервер продолжает работать.
    let response = client.request(
        "tools/call",
        json!({ "name": "unknown_tool", "arguments": {} }),
    );
    assert!(
        response.get("result").is_none(),
        "неизвестный инструмент не должен давать result: {response}"
    );
    assert_eq!(response["error"]["code"], -32602, "{response}");
    let message = response["error"]["message"].as_str().unwrap_or("");
    assert!(
        message.contains("unknown_tool") && message.contains("Неизвестный инструмент"),
        "сообщение об ошибке должно называть неизвестный инструмент: {response}"
    );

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

#[test]
fn arguments_handling_and_malformed_json_keep_server_alive() {
    let mut client = McpClient::start();

    // Отсутствие arguments = пустой объект: platforms работает без аргументов.
    let id = client.send_request("tools/call", json!({ "name": "platforms" }));
    let response = client.wait_for(id);
    assert!(response.get("result").is_some(), "{response}");
    let value = success_json(&response["result"]);
    assert_eq!(value["ok"], true);

    // arguments: null — protocol error -32602 (invalid_params), без result.
    let response = client.request(
        "tools/call",
        json!({ "name": "platforms", "arguments": null }),
    );
    assert!(response.get("result").is_none(), "{response}");
    assert_eq!(response["error"]["code"], -32602, "{response}");
    let detail = response["error"]["data"]["detail"].as_str().unwrap_or("");
    assert!(
        detail.contains("arguments") && detail.contains("null"),
        "{response}"
    );

    // Не-объект в arguments — protocol error -32602.
    for bad in [json!([]), json!("x"), json!(1)] {
        let response = client.request(
            "tools/call",
            json!({ "name": "platforms", "arguments": bad }),
        );
        assert!(
            response.get("result").is_none(),
            "arguments={bad}: {response}"
        );
        assert_eq!(
            response["error"]["code"], -32602,
            "arguments={bad}: {response}"
        );
    }

    // Неизвестное поле на уровне аргументов инструмента — tool error isError.
    let result = client.call_tool(
        "build",
        json!({
            "source": fixture("Oracle449Nested.xml").to_string_lossy(),
            "bogus": true
        }),
    );
    assert_tool_error(&result, &["bogus"]);

    // Неизвестное поле верхнего уровня params tools/call rmcp игнорирует
    // (фиксируем фактическое поведение): сервер отвечает и остаётся жив.
    let response = client.request(
        "tools/call",
        json!({ "name": "platforms", "arguments": {}, "unknownParamsField": 1 }),
    );
    assert!(response.get("result").is_some(), "{response}");

    // Malformed JSON: транспорт rmcp пропускает строку без ответа (известное
    // ограничение, задокументировано в docs/development.md); следующий
    // валидный запрос обслуживается, stdout остаётся чистым JSON-RPC.
    client.send_raw("{not json");
    let id = client.send_request(
        "tools/call",
        json!({ "name": "platforms", "arguments": {} }),
    );
    let response = client.wait_for(id);
    let value = success_json(&response["result"]);
    assert_eq!(value["ok"], true);
}

#[test]
fn eof_stdin_exits_zero_without_stdout_garbage() {
    let out = Command::new(env!("CARGO_BIN_EXE_onec-form-tool"))
        .arg("mcp")
        .current_dir(root())
        .env_remove("ONEC_FORM_BUNDLE")
        .env_remove("EPF_TOOL_BUNDLE")
        .stdin(Stdio::null())
        .output()
        .expect("spawn mcp with null stdin");
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        String::from_utf8_lossy(&out.stdout).trim().is_empty(),
        "stdout при EOF без запросов должен быть пуст: {:?}",
        String::from_utf8_lossy(&out.stdout)
    );

    let mut child = Command::new(env!("CARGO_BIN_EXE_onec-form-tool"))
        .arg("mcp")
        .current_dir(root())
        .env_remove("ONEC_FORM_BUNDLE")
        .env_remove("EPF_TOOL_BUNDLE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn mcp");
    {
        let mut stdin = child.stdin.take().unwrap();
        writeln!(
            stdin,
            "{}",
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2025-06-18",
                    "capabilities": {},
                    "clientInfo": { "name": "eof-test", "version": "1" }
                }
            })
        )
        .unwrap();
        writeln!(
            stdin,
            "{}",
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })
        )
        .unwrap();
        stdin.flush().unwrap();
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("MCP-сервер не завершился по EOF stdin");
        }
        thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(status.code(), Some(0), "EOF stdin должен давать код 0");
    let mut stdout = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut stdout)
        .unwrap();
    let mut lines = 0;
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let value: Value = serde_json::from_str(trimmed)
            .unwrap_or_else(|e| panic!("мусор в stdout после EOF: {e}: {trimmed:?}"));
        assert_eq!(value["jsonrpc"], "2.0", "{value}");
        lines += 1;
    }
    assert!(lines >= 1, "должен быть ответ initialize");
}

#[test]
fn platforms_matches_inspect_bundle_profiles_and_payload_sha() {
    let mut client = McpClient::start();
    let platforms = success_json(&client.call_tool("platforms", json!({})));
    let bundles = platforms["bundles"].as_array().unwrap();
    assert!(!bundles.is_empty());
    for entry in bundles {
        let file = entry["bundle"].as_str().unwrap();
        let path = release(file);
        let inspect = success_json(&client.call_tool(
            "inspect_bundle",
            json!({ "bundle": path.to_string_lossy() }),
        ));
        assert_eq!(
            inspect["platform_range"], entry["platform_range"],
            "platform_range {file}"
        );
        assert_eq!(
            inspect["payload_sha256"],
            payload_sha256_hex(&path),
            "payload_sha256 {file}"
        );
        let listed = entry["profiles"].as_array().unwrap();
        let actual = inspect["profiles"].as_array().unwrap();
        assert_eq!(
            listed.len(),
            actual.len(),
            "число профилей {file}: {listed:?} vs {actual:?}"
        );
        for lp in listed {
            let matched = actual
                .iter()
                .find(|ap| {
                    ap["platform"] == lp["platform"]
                        && ap["format"] == lp["format"]
                        && ap["xml_schema"] == lp["xml_schema"]
                })
                .unwrap_or_else(|| {
                    panic!("профиль platforms {lp} не найден в inspect {file}: {actual:?}")
                });
            let is_overlay = lp["overlay"].as_bool().unwrap_or(false);
            assert_eq!(
                !matched["overlays"].as_array().unwrap().is_empty(),
                is_overlay,
                "overlay-флаг {lp} не согласован с inspect {matched}"
            );
        }
    }
}

#[test]
fn selectors_overlay_and_config_via_mcp() {
    let dir = temp_dir("selectors");
    let mut client = McpClient::start();
    let bundle = release("platform-range-8.3.20-8.3.27.v8fb");

    // Селекторы format+xml+compat выбирают overlay-вариант 8.3.27 (без platform).
    let out = dir.join("sel-overlay.epf");
    let result = client.call_tool(
        "build",
        json!({
            "source": fixture("Oracle450Overlay.xml").to_string_lossy(),
            "bundle": bundle.to_string_lossy(),
            "format": "4/50",
            "xml": "2.20",
            "compat": "8.3.27",
            "output": out.to_string_lossy(),
        }),
    );
    let value = success_json(&result);
    assert_eq!(
        value["profile"]["id"],
        "platform-8.3.23+platform-8.3.27-overlay"
    );
    assert_eq!(value["profile"]["platform"], "8.3.27");
    assert_eq!(value["profile"]["format"], "4/50");
    assert_eq!(value["profile"]["xml_schema"], "2.20");
    assert_eq!(
        value["profile"]["overlays"],
        json!(["platform-8.3.27-overlay"])
    );
    assert_eq!(epf_version_code(&out), "{80327,0}");

    // platform 8.3.22 резолвит overlay 8.3.22 — согласовано с inspect_bundle.
    let out22 = dir.join("ov22.epf");
    let result = client.call_tool(
        "build",
        json!({
            "source": fixture("Oracle449Nested.xml").to_string_lossy(),
            "bundle": bundle.to_string_lossy(),
            "platform": "8.3.22",
            "output": out22.to_string_lossy(),
        }),
    );
    let value = success_json(&result);
    assert_eq!(
        value["profile"]["id"],
        "platform-8.3.21+platform-8.3.22-overlay"
    );
    assert_eq!(value["profile"]["platform"], "8.3.22");
    assert_eq!(
        value["profile"]["overlays"],
        json!(["platform-8.3.22-overlay"])
    );
    assert_eq!(epf_version_code(&out22), "{80322,0}");

    // config через MCP: DynamicList собирается с tests/fixtures/cf.
    let out_cfg = dir.join("dynamic.epf");
    let result = client.call_tool(
        "build",
        json!({
            "source": fixture("Oracle449DynamicList.xml").to_string_lossy(),
            "bundle": bundle.to_string_lossy(),
            "platform": "8.3.20",
            "config": fixture("cf").to_string_lossy(),
            "output": out_cfg.to_string_lossy(),
        }),
    );
    let value = success_json(&result);
    assert_eq!(value["profile"]["id"], "platform-8.3.20");
    assert_eq!(epf_version_code(&out_cfg), "{80320,0}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn target_conflicts_with_platform_and_env_via_mcp() {
    let dir = temp_dir("conflicts");
    let out = dir.join("out.epf");
    let source = fixture("Oracle449Nested.xml");
    let bundle = release("platform-range-8.3.20-8.3.27.v8fb");

    let mut client = McpClient::start();
    let result = client.call_tool(
        "build",
        json!({
            "source": source.to_string_lossy(),
            "target": "8.3.23",
            "platform": "8.3.23",
            "output": out.to_string_lossy(),
        }),
    );
    assert_tool_error(&result, &["--target", "--platform", "несовместим"]);
    assert!(!out.exists());

    let mut client_env =
        McpClient::start_with_env(&[("ONEC_FORM_BUNDLE", bundle.to_str().unwrap())]);
    let result = client_env.call_tool(
        "build",
        json!({
            "source": source.to_string_lossy(),
            "target": "8.3.23",
            "output": out.to_string_lossy(),
        }),
    );
    assert_tool_error(&result, &["--target", "ONEC_FORM_BUNDLE", "несовместим"]);
    assert!(!out.exists());

    let mut client_env2 =
        McpClient::start_with_env(&[("EPF_TOOL_BUNDLE", bundle.to_str().unwrap())]);
    let result = client_env2.call_tool(
        "build",
        json!({
            "source": source.to_string_lossy(),
            "target": "8.3.23",
            "output": out.to_string_lossy(),
        }),
    );
    assert_tool_error(&result, &["--target", "EPF_TOOL_BUNDLE", "несовместим"]);
    // Ручной режим через env продолжает работать.
    let out_env = dir.join("env.epf");
    let result = client_env2.call_tool(
        "build",
        json!({
            "source": source.to_string_lossy(),
            "platform": "8.3.23",
            "output": out_env.to_string_lossy(),
        }),
    );
    let value = success_json(&result);
    assert_eq!(value["profile"]["platform"], "8.3.23");
    assert_eq!(epf_version_code(&out_env), "{80323,0}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_and_inspect_agree_after_bundle_replacement_in_same_process() {
    let dir = temp_dir("replace");
    let shared = dir.join("shared.v8fb");
    std::fs::copy(fixture("platform-8.3.20.v8fb"), &shared).unwrap();
    let source = fixture("Oracle449Nested.xml");
    let mut client = McpClient::start();

    let out1 = dir.join("a.epf");
    let result = client.call_tool(
        "build",
        json!({
            "source": source.to_string_lossy(),
            "bundle": shared.to_string_lossy(),
            "platform": "8.3.20",
            "output": out1.to_string_lossy(),
        }),
    );
    let value = success_json(&result);
    assert_eq!(value["profile"]["id"], "platform-8.3.20");
    assert_eq!(epf_version_code(&out1), "{80320,0}");

    // Подменяем .v8fb по тому же пути на диапазонный бандл.
    std::fs::copy(release("platform-range-8.3.20-8.3.27.v8fb"), &shared).unwrap();
    let inspect = success_json(&client.call_tool(
        "inspect_bundle",
        json!({ "bundle": shared.to_string_lossy() }),
    ));
    assert_eq!(inspect["bundle_id"], "platform-range-8.3.20-8.3.28");
    assert_eq!(inspect["profiles"].as_array().unwrap().len(), 5);

    // build по тому же пути обязан использовать новый файл, а не process-кэш.
    let out2 = dir.join("b.epf");
    let result = client.call_tool(
        "build",
        json!({
            "source": source.to_string_lossy(),
            "bundle": shared.to_string_lossy(),
            "platform": "8.3.23",
            "output": out2.to_string_lossy(),
        }),
    );
    let value = success_json(&result);
    assert_eq!(value["profile"]["id"], "platform-8.3.23");
    assert_eq!(value["profile"]["platform"], "8.3.23");
    assert_eq!(epf_version_code(&out2), "{80323,0}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto_refresh_reloads_replaced_cache_bundle_in_same_process() {
    let dir = temp_dir("refresh");
    let publish = dir.join("publish");
    let cache = dir.join("cache");
    std::fs::create_dir_all(&publish).unwrap();
    let cached_name = "platform-range-8.3.20-8.3.27.v8fb";
    std::fs::copy(
        release("platform-range-8.3.20-8.3.27.v8fb"),
        publish.join(cached_name),
    )
    .unwrap();
    std::fs::copy(root().join("bundles.json"), publish.join("bundles.json")).unwrap();
    let source83 = fixture("Oracle449Nested.xml");
    let source85 = fixture("Oracle459Features.xml");
    let mut client = McpClient::start();

    let out1 = dir.join("first.epf");
    let result = client.call_tool(
        "build",
        json!({
            "source": source83.to_string_lossy(),
            "target": "8.3.23",
            "bundle_url": publish.to_string_lossy(),
            "cache_dir": cache.to_string_lossy(),
            "output": out1.to_string_lossy(),
        }),
    );
    let value = success_json(&result);
    assert_eq!(value["profile"]["platform"], "8.3.23");

    // Публикуем по тому же имени файла другой бандл (8.5.4) с новым манифестом.
    let new_bundle_src = release("platform-8.5.4.v8fb");
    std::fs::copy(&new_bundle_src, publish.join(cached_name)).unwrap();
    let new_size = std::fs::metadata(&new_bundle_src).unwrap().len();
    let manifest = json!({
        "version": 1,
        "bundles": [{
            "file": cached_name,
            "sha256": sha256_file_hex(&new_bundle_src),
            "size": new_size,
            "platform_range": ">=8.5.4,<8.6"
        }]
    });
    std::fs::write(
        publish.join("bundles.json"),
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();

    let out2 = dir.join("second.epf");
    let result = client.call_tool(
        "build",
        json!({
            "source": source85.to_string_lossy(),
            "target": "8.5.4",
            "bundle_url": publish.to_string_lossy(),
            "cache_dir": cache.to_string_lossy(),
            "refresh": true,
            "output": out2.to_string_lossy(),
        }),
    );
    let value = success_json(&result);
    assert_eq!(value["profile"]["id"], "platform-8.5.4");
    assert_eq!(value["profile"]["format"], "4/59");
    assert_eq!(epf_version_code(&out2), "{80504,0}");
    let cached = success_json(&client.call_tool(
        "inspect_bundle",
        json!({ "bundle": cache.join(cached_name).to_string_lossy() }),
    ));
    assert_eq!(cached["bundle_id"], "platform-8.5.4");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn concurrent_builds_are_serialized_and_keep_outputs_valid() {
    let dir = temp_dir("concurrent");
    let out_same = dir.join("same.epf");
    let out_other = dir.join("other.epf");
    let source = fixture("Oracle449Nested.xml");
    let bundle = release("platform-range-8.3.20-8.3.27.v8fb");
    let mut client = McpClient::start();

    let id_a = client.send_request(
        "tools/call",
        json!({
            "name": "build",
            "arguments": {
                "source": source.to_string_lossy(),
                "bundle": bundle.to_string_lossy(),
                "platform": "8.3.20",
                "output": out_same.to_string_lossy(),
            }
        }),
    );
    let id_b = client.send_request(
        "tools/call",
        json!({
            "name": "build",
            "arguments": {
                "source": source.to_string_lossy(),
                "bundle": bundle.to_string_lossy(),
                "platform": "8.3.23",
                "output": out_same.to_string_lossy(),
            }
        }),
    );
    let id_c = client.send_request(
        "tools/call",
        json!({
            "name": "build",
            "arguments": {
                "source": source.to_string_lossy(),
                "bundle": bundle.to_string_lossy(),
                "platform": "8.3.23",
                "output": out_other.to_string_lossy(),
            }
        }),
    );
    let id_ping = client.send_request("ping", json!({}));
    let id_platforms = client.send_request(
        "tools/call",
        json!({ "name": "platforms", "arguments": {} }),
    );

    // ping/platforms не ждут окончания сборок.
    let ping = client.wait_for(id_ping);
    assert!(ping.get("result").is_some(), "ping не ответил: {ping}");
    let platforms = client.wait_for(id_platforms);
    assert!(
        platforms.get("result").is_some(),
        "platforms не ответил: {platforms}"
    );

    for (id, name) in [
        (id_a, "same-8.3.20"),
        (id_b, "same-8.3.23"),
        (id_c, "other"),
    ] {
        let response = client.wait_for(id);
        let value = success_json(&response["result"].clone());
        assert_eq!(value["ok"], true, "{name}: {response}");
        let bytes = value["bytes"].as_u64().unwrap();
        assert!(bytes > 0, "{name}");
    }
    let same_code = epf_version_code(&out_same);
    assert!(
        same_code == "{80320,0}" || same_code == "{80323,0}",
        "output не должен быть перемешан: {same_code}"
    );
    let entries = onec_form_tool::container::read_epf(&out_same).unwrap();
    assert!(!entries.is_empty());
    assert_eq!(epf_version_code(&out_other), "{80323,0}");
    let temp_leftovers: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".tmp-"))
        .collect();
    assert!(
        temp_leftovers.is_empty(),
        "временные файлы остались: {temp_leftovers:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn output_into_cache_or_config_directory_is_tool_error() {
    let dir = temp_dir("protect-output");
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
    std::fs::copy(
        release("platform-8.5.1.v8fb"),
        publish.join("platform-8.5.1.v8fb"),
    )
    .unwrap();
    let cache = dir.join("cache");
    let source = fixture("Oracle449Nested.xml");
    let mut client = McpClient::start();

    // Обычный output вне кэша/конфига работает и наполняет кэш.
    let ok_out = dir.join("build").join("normal.epf");
    let result = client.call_tool(
        "build",
        json!({
            "source": source.to_string_lossy(),
            "target": "8.3.23",
            "bundle_url": publish.to_string_lossy(),
            "cache_dir": cache.to_string_lossy(),
            "output": ok_out.to_string_lossy(),
        }),
    );
    let value = success_json(&result);
    assert_eq!(value["ok"], true);
    assert_eq!(epf_version_code(&ok_out), "{80323,0}");

    let manifest_path = cache.join("bundles.json");
    let manifest_before = std::fs::read(&manifest_path).unwrap();
    let bundle_name = "platform-range-8.3.20-8.3.27.v8fb";
    let bundle_before = std::fs::read(cache.join(bundle_name)).unwrap();

    // output == cache/bundles.json → isError, кэш цел.
    let result = client.call_tool(
        "build",
        json!({
            "source": source.to_string_lossy(),
            "target": "8.3.23",
            "bundle_url": publish.to_string_lossy(),
            "cache_dir": cache.to_string_lossy(),
            "output": manifest_path.to_string_lossy(),
        }),
    );
    assert_tool_error(&result, &["каталога кэша", "запрещена"]);
    assert_eq!(std::fs::read(&manifest_path).unwrap(), manifest_before);
    assert_eq!(
        std::fs::read(cache.join(bundle_name)).unwrap(),
        bundle_before
    );

    // Политика: любой output внутри cache_dir запрещён.
    let cache_out = cache.join("out.epf");
    let result = client.call_tool(
        "build",
        json!({
            "source": source.to_string_lossy(),
            "target": "8.3.23",
            "bundle_url": publish.to_string_lossy(),
            "cache_dir": cache.to_string_lossy(),
            "output": cache_out.to_string_lossy(),
        }),
    );
    assert_tool_error(&result, &["каталога кэша"]);
    assert!(!cache_out.exists());

    // Offline после отказов работает: манифест/бандл целы.
    let offline_out = dir.join("offline.epf");
    let result = client.call_tool(
        "build",
        json!({
            "source": source.to_string_lossy(),
            "target": "8.3.23",
            "cache_dir": cache.to_string_lossy(),
            "offline": true,
            "output": offline_out.to_string_lossy(),
        }),
    );
    let value = success_json(&result);
    assert_eq!(value["ok"], true);

    // --config <каталог>: output на существующий файл/внутрь → isError, файл цел.
    let cfg = dir.join("config");
    std::fs::create_dir_all(&cfg).unwrap();
    let cfg_file = cfg.join("existing.dat");
    std::fs::write(&cfg_file, b"CFG-SENTINEL").unwrap();
    let bundle = release("platform-range-8.3.20-8.3.27.v8fb");
    let result = client.call_tool(
        "build",
        json!({
            "source": source.to_string_lossy(),
            "bundle": bundle.to_string_lossy(),
            "platform": "8.3.23",
            "config": cfg.to_string_lossy(),
            "output": cfg_file.to_string_lossy(),
        }),
    );
    assert_tool_error(&result, &["каталога конфигурации", "запрещена"]);
    assert_eq!(std::fs::read(&cfg_file).unwrap(), b"CFG-SENTINEL");

    let cfg_out = cfg.join("new.epf");
    let result = client.call_tool(
        "build",
        json!({
            "source": source.to_string_lossy(),
            "bundle": bundle.to_string_lossy(),
            "platform": "8.3.23",
            "config": cfg.to_string_lossy(),
            "output": cfg_out.to_string_lossy(),
        }),
    );
    assert_tool_error(&result, &["каталога конфигурации"]);
    assert!(!cfg_out.exists());

    // Контроль: соседний каталог с общим строковым префиксом — не config-каталог.
    let sibling_out = dir.join("config-sibling").join("ok.epf");
    let result = client.call_tool(
        "build",
        json!({
            "source": source.to_string_lossy(),
            "bundle": bundle.to_string_lossy(),
            "platform": "8.3.23",
            "config": cfg.to_string_lossy(),
            "output": sibling_out.to_string_lossy(),
        }),
    );
    let value = success_json(&result);
    assert_eq!(value["ok"], true);
    assert_eq!(epf_version_code(&sibling_out), "{80323,0}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn concurrent_inspect_bundle_calls_are_correct_and_ping_responsive() {
    let mut client = McpClient::start();
    let range = release("platform-range-8.3.20-8.3.27.v8fb");
    let b85 = release("platform-8.5.4.v8fb");
    let b851 = release("platform-8.5.1.v8fb");
    let cases = [
        (range.clone(), "platform-range-8.3.20-8.3.28", 5usize),
        (b85.clone(), "platform-8.5.4", 1usize),
        (b851.clone(), "platform-8.5.1", 1usize),
        (range.clone(), "platform-range-8.3.20-8.3.28", 5usize),
        (b85.clone(), "platform-8.5.4", 1usize),
    ];
    let mut ids = Vec::new();
    for (path, expected_id, expected_profiles) in &cases {
        let id = client.send_request(
            "tools/call",
            json!({
                "name": "inspect_bundle",
                "arguments": { "bundle": path.to_string_lossy() }
            }),
        );
        ids.push((id, *expected_id, *expected_profiles));
    }
    let ping_id = client.send_request("ping", json!({}));
    let ping = client.wait_for(ping_id);
    assert!(ping.get("result").is_some(), "ping не ответил: {ping}");

    for (id, expected_id, expected_profiles) in ids {
        let response = client.wait_for(id);
        let value = success_json(&response["result"].clone());
        assert_eq!(value["ok"], true, "{expected_id}: {response}");
        assert_eq!(value["bundle_id"], expected_id);
        let profiles = value["profiles"].as_array().unwrap();
        assert_eq!(profiles.len(), expected_profiles, "{expected_id}");
        let payload_sha = value["payload_sha256"].as_str().unwrap();
        assert_eq!(payload_sha.len(), 64, "{expected_id}");
        assert!(payload_sha.chars().all(|c| c.is_ascii_hexdigit()));
    }
}

#[test]
fn cancelled_queued_build_does_not_start_and_ping_stays_responsive() {
    let manifest_bytes = std::fs::read(root().join("bundles.json")).unwrap();
    let bundle_bytes = std::fs::read(release("platform-range-8.3.20-8.3.27.v8fb")).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let _server = thread::spawn(move || {
        for _ in 0..2 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut buf = Vec::new();
            let mut chunk = [0u8; 1024];
            loop {
                match stream.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        buf.extend_from_slice(&chunk[..n]);
                        if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() > 64 * 1024 {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            let text = String::from_utf8_lossy(&buf);
            let path = text
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1))
                .unwrap_or("/");
            let (status, payload) = if path.ends_with("bundles.json") {
                thread::sleep(Duration::from_millis(800));
                ("200 OK", manifest_bytes.clone())
            } else if path.ends_with(".v8fb") {
                ("200 OK", bundle_bytes.clone())
            } else {
                ("404 Not Found", b"not found".to_vec())
            };
            let header = format!(
                "HTTP/1.0 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&payload);
            let _ = stream.flush();
            let _ = stream.shutdown(std::net::Shutdown::Write);
            let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
            let mut sink = [0u8; 1024];
            while matches!(stream.read(&mut sink), Ok(n) if n > 0) {}
        }
    });

    let dir = temp_dir("cancel");
    let out1 = dir.join("first.epf");
    let out2 = dir.join("cancelled.epf");
    let source = fixture("Oracle449Nested.xml");
    let mut client = McpClient::start();
    let slow_id = client.send_request(
        "tools/call",
        json!({
            "name": "build",
            "arguments": {
                "source": source.to_string_lossy(),
                "target": "8.3.23",
                "bundle_url": format!("http://{addr}"),
                "cache_dir": dir.join("cache").to_string_lossy(),
                "output": out1.to_string_lossy(),
            }
        }),
    );
    // Даём первой сборке взять семафор и уйти в сетевой запрос к серверу.
    thread::sleep(Duration::from_millis(200));
    let cancelled_id = client.send_request(
        "tools/call",
        json!({
            "name": "build",
            "arguments": {
                "source": source.to_string_lossy(),
                "bundle": release("platform-range-8.3.20-8.3.27.v8fb").to_string_lossy(),
                "platform": "8.3.23",
                "output": out2.to_string_lossy(),
            }
        }),
    );
    thread::sleep(Duration::from_millis(100));
    client.send(json!({
        "jsonrpc": "2.0",
        "method": "notifications/cancelled",
        "params": { "requestId": cancelled_id, "reason": "test cancel queued build" }
    }));

    // ping отвечает, пока первая сборка ждёт сеть и вторая стоит в очереди.
    let ping_id = client.send_request("ping", json!({}));
    let ping = client.wait_for(ping_id);
    assert!(ping.get("result").is_some(), "ping не ответил: {ping}");

    let slow = client.wait_for(slow_id);
    let slow_value = success_json(&slow["result"].clone());
    assert_eq!(slow_value["ok"], true);
    assert_eq!(epf_version_code(&out1), "{80323,0}");

    // Если бы отмена игнорировалась, вторая сборка стартовала бы сразу после
    // первой и успела бы записать output за это время.
    thread::sleep(Duration::from_millis(1500));
    assert!(
        !out2.exists(),
        "отменённая в очереди сборка не должна была запускаться и писать output"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn deeply_nested_xml_is_a_tool_error_and_server_stays_alive() {
    let dir = temp_dir("xml-depth");
    let depth = 4_000;
    let mut xml = String::new();
    for _ in 0..depth {
        xml.push_str("<a>");
    }
    xml.push('x');
    for _ in 0..depth {
        xml.push_str("</a>");
    }
    let deep_source = dir.join("deep.xml");
    std::fs::write(&deep_source, xml).unwrap();
    let out = dir.join("deep.epf");
    let bundle = release("platform-range-8.3.20-8.3.27.v8fb");
    let mut client = McpClient::start();

    let result = client.call_tool(
        "build",
        json!({
            "source": deep_source.to_string_lossy(),
            "bundle": bundle.to_string_lossy(),
            "platform": "8.3.23",
            "output": out.to_string_lossy(),
        }),
    );
    let text = assert_tool_error(&result, &["превышена максимальная глубина вложенности"]);
    assert!(!text.contains("overflowed its stack"), "{text}");
    assert!(!out.exists(), "out не должен создаваться при ошибке XML");

    // Сервер продолжает отвечать: следующий валидный build успешен.
    let good_out = dir.join("good.epf");
    let good_source = fixture("Oracle449Nested.xml");
    let result = client.call_tool(
        "build",
        json!({
            "source": good_source.to_string_lossy(),
            "bundle": bundle.to_string_lossy(),
            "platform": "8.3.23",
            "output": good_out.to_string_lossy(),
        }),
    );
    let value = success_json(&result);
    assert_eq!(value["ok"], true);
    assert!(good_out.exists());
    let _ = std::fs::remove_dir_all(&dir);
}
