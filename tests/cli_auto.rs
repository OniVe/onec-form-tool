use onec_form_tool::auto_bundle::{MANIFEST_FILE, MANIFEST_MAX_BYTES, Manifest, SOURCE_FILE};
use onec_form_tool::bundle::{self, sha256_hex};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn fixture(name: &str) -> PathBuf {
    root().join("tests").join("fixtures").join(name)
}

fn release(name: &str) -> PathBuf {
    root().join("profiles").join(name)
}

/// Релизные бандлы живут в profiles/, test-only — в tests/fixtures/.
fn bundle(name: &str) -> PathBuf {
    let release = release(name);
    if release.is_file() {
        release
    } else {
        fixture(name)
    }
}

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "onec-form-tool-auto-{tag}-{}-{}-{}",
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

fn tool(args: &[&str], envs: &[(&str, Option<&str>)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_onec-form-tool"));
    cmd.args(args).current_dir(root());
    cmd.env_remove("ONEC_FORM_BUNDLE");
    cmd.env_remove("EPF_TOOL_BUNDLE");
    for (name, value) in envs {
        match value {
            Some(v) => {
                cmd.env(name, v);
            }
            None => {
                cmd.env_remove(name);
            }
        }
    }
    cmd.output().unwrap()
}

fn stderr_text(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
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

fn assert_no_temp(dir: &Path) {
    if !dir.exists() {
        return;
    }
    for entry in std::fs::read_dir(dir).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(!name.contains(".tmp-"), "остался временный файл: {name}");
    }
}

fn root_manifest() -> Manifest {
    let text = std::fs::read_to_string(root().join(MANIFEST_FILE)).unwrap();
    Manifest::parse(&text).unwrap()
}

fn sha_of_bundle(file: &str) -> String {
    sha256_hex(&std::fs::read(bundle(file)).unwrap())
}

fn publish_dir(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::copy(root().join(MANIFEST_FILE), dir.join(MANIFEST_FILE)).unwrap();
    for entry in root_manifest().bundles {
        std::fs::copy(bundle(&entry.file), dir.join(&entry.file)).unwrap();
    }
}

struct TestServer {
    addr: String,
    hits: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    files: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    handle: Option<JoinHandle<()>>,
}

impl TestServer {
    fn start(files: HashMap<String, Vec<u8>>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        listener.set_nonblocking(true).unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let files = Arc::new(Mutex::new(files));
        let hits_thread = hits.clone();
        let stop_thread = stop.clone();
        let files_thread = files.clone();
        let handle = std::thread::spawn(move || {
            while !stop_thread.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let files = files_thread.clone();
                        let hits = hits_thread.clone();
                        std::thread::spawn(move || handle_connection(stream, &files, &hits));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            addr,
            hits,
            stop,
            files,
            handle: Some(handle),
        }
    }

    fn from_fixtures() -> Self {
        let manifest_bytes = std::fs::read(root().join(MANIFEST_FILE)).unwrap();
        let manifest = Manifest::parse(std::str::from_utf8(&manifest_bytes).unwrap()).unwrap();
        let mut files = HashMap::new();
        files.insert(MANIFEST_FILE.to_string(), manifest_bytes);
        for entry in manifest.bundles {
            files.insert(
                entry.file.clone(),
                std::fs::read(bundle(&entry.file)).unwrap(),
            );
        }
        Self::start(files)
    }

    fn set_file(&self, name: &str, bytes: Vec<u8>) {
        self.files.lock().unwrap().insert(name.to_string(), bytes);
    }

    fn hits(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }

    fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn handle_connection(
    mut stream: TcpStream,
    files: &Arc<Mutex<HashMap<String, Vec<u8>>>>,
    hits: &AtomicUsize,
) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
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
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => continue,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return,
        }
    }
    let text = String::from_utf8_lossy(&buf);
    let Some(line) = text.lines().next() else {
        return;
    };
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_path = parts.next().unwrap_or("/");
    let path = raw_path
        .split('?')
        .next()
        .unwrap_or(raw_path)
        .trim_start_matches('/')
        .to_string();
    hits.fetch_add(1, Ordering::SeqCst);
    let found = if method == "GET" {
        files.lock().unwrap().get(&path).cloned()
    } else {
        None
    };
    let (status, payload) = match found {
        Some(bytes) => ("200 OK", bytes),
        None => ("404 Not Found", b"not found".to_vec()),
    };
    let header = format!(
        "HTTP/1.0 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        payload.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(&payload);
    let _ = stream.flush();
    let _ = stream.shutdown(Shutdown::Write);
    // Дочитываем запрос до закрытия клиентом, чтобы Windows не слал RST.
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let mut sink = [0u8; 1024];
    while matches!(stream.read(&mut sink), Ok(n) if n > 0) {}
}

fn local_file_url(dir: &Path) -> String {
    let mut path = dir.to_string_lossy().replace('\\', "/");
    if !path.starts_with('/') {
        path.insert(0, '/');
    }
    let encoded = path.replace(' ', "%20");
    format!("file://{encoded}")
}

#[test]
fn bundles_json_matches_fixtures_and_selects_by_target() {
    let manifest = root_manifest();
    assert_eq!(manifest.version, 1);
    assert_eq!(manifest.bundles.len(), 3);
    assert!(
        manifest.bundles[0].sha256.starts_with("ad9251a4"),
        "{}",
        manifest.bundles[0].sha256
    );
    assert!(
        manifest.bundles[1].sha256.starts_with("10acfdc6"),
        "{}",
        manifest.bundles[1].sha256
    );
    assert!(
        manifest.bundles[2].sha256.starts_with("634803d4"),
        "{}",
        manifest.bundles[2].sha256
    );
    for entry in &manifest.bundles {
        assert_eq!(
            sha_of_bundle(&entry.file),
            entry.sha256,
            "sha256 манифеста не совпадает с фикстурой {}",
            entry.file
        );
    }
    for (target, expected) in [
        ("8.3.20", "platform-range-8.3.20-8.3.27.v8fb"),
        ("8.3.23", "platform-range-8.3.20-8.3.27.v8fb"),
        ("8.3.27", "platform-range-8.3.20-8.3.27.v8fb"),
        ("8.3.20.2257", "platform-range-8.3.20-8.3.27.v8fb"),
        ("8.5.1", "platform-8.5.1.v8fb"),
        ("8.5.1.1664", "platform-8.5.1.v8fb"),
        ("8.5.2", "platform-8.5.1.v8fb"),
        ("8.5.3", "platform-8.5.1.v8fb"),
        ("8.5.4", "platform-8.5.4.v8fb"),
        ("8.5.4.2072", "platform-8.5.4.v8fb"),
    ] {
        assert_eq!(
            manifest.select(target).unwrap().file,
            expected,
            "target {target}"
        );
    }
    assert_eq!(manifest.bundles[0].platform_range, ">=8.3.20,<8.3.28");
    assert_eq!(manifest.bundles[1].platform_range, ">=8.5.4,<8.6");
    assert_eq!(manifest.bundles[2].platform_range, ">=8.5.1,<8.5.4");
    for uncovered in ["8.3.28", "8.4", "8.5", "8.5.0", "8.6"] {
        let err = manifest.select(uncovered).unwrap_err();
        assert!(
            err.contains(uncovered) && err.contains("не покрыта"),
            "{uncovered}: {err}"
        );
    }
    assert!(manifest.select("8.6").is_err());
    assert!(manifest.select("8.03.23").is_err());
}

#[test]
fn auto_manifest_overlapping_ranges_rejected_before_download() {
    let dir = temp_dir("overlap");
    let source = fixture("Oracle449Nested.xml");
    let source = source.to_str().unwrap();
    let publish = dir.join("publish");
    publish_dir(&publish);
    let root_text = std::fs::read_to_string(root().join(MANIFEST_FILE)).unwrap();
    let mut value: Value = serde_json::from_str(&root_text).unwrap();
    value["bundles"][1]["platform_range"] = json!(">=8.3.20,<8.6");
    std::fs::write(
        publish.join(MANIFEST_FILE),
        serde_json::to_string(&value).unwrap(),
    )
    .unwrap();
    let cache = dir.join("cache");
    let out = dir.join("out.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            publish.to_str().unwrap(),
            "--cache-dir",
            cache.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(1), "{}", stderr_text(&result));
    let err = stderr_text(&result);
    assert!(
        err.contains("пересека")
            && err.contains("platform-range-8.3.20-8.3.27.v8fb")
            && err.contains("platform-8.5.4.v8fb"),
        "{err}"
    );
    assert!(!out.exists());
    assert!(!cache.exists());

    // Тот же пересекающийся манифест по HTTP: запрашивается только манифест,
    // бандл не скачивается.
    let mut files = HashMap::new();
    files.insert(
        MANIFEST_FILE.to_string(),
        std::fs::read(publish.join(MANIFEST_FILE)).unwrap(),
    );
    files.insert(
        "platform-range-8.3.20-8.3.27.v8fb".to_string(),
        std::fs::read(bundle("platform-range-8.3.20-8.3.27.v8fb")).unwrap(),
    );
    let server = TestServer::start(files);
    let base = format!("http://{}", server.addr);
    let cache_http = dir.join("cache-http");
    let out_http = dir.join("out-http.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            &base,
            "--cache-dir",
            cache_http.to_str().unwrap(),
            "-o",
            out_http.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(1), "{}", stderr_text(&result));
    let err = stderr_text(&result);
    assert!(err.contains("пересека"), "{err}");
    assert_eq!(server.hits(), 1, "ожидался только запрос манифеста");
    assert!(!out_http.exists());
    assert!(!cache_http.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto_target_downloads_over_http_uses_cache_and_offline() {
    let dir = temp_dir("http");
    let cache = dir.join("cache");
    let source = fixture("Oracle449Nested.xml");
    let source = source.to_str().unwrap();
    let mut server = TestServer::from_fixtures();
    let base = format!("http://{}", server.addr);

    // 1. Первый запуск: скачивает манифест и 8.3-бандл, собирает профиль 8.3.23.
    let out_8323 = dir.join("out-8323.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            &base,
            "--cache-dir",
            cache.to_str().unwrap(),
            "-o",
            out_8323.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
    assert_eq!(epf_version_code(&out_8323), "{80323,0}");
    assert_eq!(server.hits(), 2, "ожидались запросы манифеста и 8.3-бандла");
    let cached_8323 = cache.join("platform-range-8.3.20-8.3.27.v8fb");
    assert!(cached_8323.is_file());
    assert_eq!(
        sha256_hex(&std::fs::read(&cached_8323).unwrap()),
        sha_of_bundle("platform-range-8.3.20-8.3.27.v8fb")
    );
    assert!(cache.join(MANIFEST_FILE).is_file());
    assert_no_temp(&cache);

    // 2. --target 8.5.4.2072: кэш-манифест покрывает 8.5.4, но файла
    //    второго бандла в кэше нет → по M2 манифест перекачивается из
    //    источника, затем качается только второй бандл.
    let out_854 = dir.join("out-854.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.5.4.2072",
            "--bundle-url",
            &base,
            "--cache-dir",
            cache.to_str().unwrap(),
            "-o",
            out_854.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
    assert_eq!(epf_version_code(&out_854), "{80504,0}");
    assert_eq!(
        server.hits(),
        4,
        "манифест перекачивается при отсутствии файла бандла, затем качается 8.5-бандл"
    );
    let cached_854 = cache.join("platform-8.5.4.v8fb");
    assert!(cached_854.is_file());
    assert_eq!(
        sha256_hex(&std::fs::read(&cached_854).unwrap()),
        sha_of_bundle("platform-8.5.4.v8fb")
    );
    assert_no_temp(&cache);

    // 3. Сервер остановлен: валидный кэш используется без сети (и без --offline).
    server.stop();
    let out_cached = dir.join("out-cached.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            &base,
            "--cache-dir",
            cache.to_str().unwrap(),
            "-o",
            out_cached.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
    assert_eq!(epf_version_code(&out_cached), "{80323,0}");

    // 4. --offline с кэшем: оба профиля собираются без сети.
    for (target, expected_code, tag) in [
        ("8.3.23", "{80323,0}", "offline-8323"),
        ("8.5.4.2072", "{80504,0}", "offline-854"),
    ] {
        let out = dir.join(format!("out-{tag}.epf"));
        let result = tool(
            &[
                "build",
                source,
                "--target",
                target,
                "--cache-dir",
                cache.to_str().unwrap(),
                "--offline",
                "-o",
                out.to_str().unwrap(),
            ],
            &[],
        );
        assert_eq!(
            result.status.code(),
            Some(0),
            "{tag}: {}",
            stderr_text(&result)
        );
        assert_eq!(epf_version_code(&out), expected_code);
    }

    // 5. --refresh при остановленном сервере обязан обратиться к сети и
    //    понятно упасть, не портя кэш.
    let out_refresh = dir.join("out-refresh-fail.epf");
    let before = std::fs::read(&cached_8323).unwrap();
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            &base,
            "--cache-dir",
            cache.to_str().unwrap(),
            "--refresh",
            "-o",
            out_refresh.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(1), "{}", stderr_text(&result));
    let err = stderr_text(&result);
    assert!(err.contains(&format!("{base}/{MANIFEST_FILE}")), "{err}");
    assert!(!out_refresh.exists());
    assert_eq!(std::fs::read(&cached_8323).unwrap(), before);
    assert_no_temp(&cache);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto_offline_requires_cache_and_reports_missing_or_corrupt_files() {
    let dir = temp_dir("offline");
    let source = fixture("Oracle449Nested.xml");
    let source = source.to_str().unwrap();
    let cache = dir.join("cache");
    let out = dir.join("out.epf");

    // Без кэша --offline: понятная ошибка с путём/URL/подсказкой, кэш не создаётся.
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--cache-dir",
            cache.to_str().unwrap(),
            "--offline",
            "-o",
            out.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(1), "{}", stderr_text(&result));
    let err = stderr_text(&result);
    assert!(err.contains("--offline"), "{err}");
    assert!(
        err.contains(&cache.join(MANIFEST_FILE).display().to_string()),
        "{err}"
    );
    assert!(
        err.contains("https://github.com/OniVe/onec-form-tool/releases/latest/download"),
        "{err}"
    );
    assert!(
        err.contains("--cache-dir") && err.contains("--bundle-url"),
        "{err}"
    );
    assert!(!out.exists());
    assert!(!cache.exists(), "offline не должен создавать кэш");

    // --offline без кэша и с неподдерживаемой схемой URL: ошибка офлайна,
    // а не ошибка разбора URL (URL в --offline не разбирается).
    let cache_ftp = dir.join("cache-ftp-empty");
    let out_ftp = dir.join("out-ftp-empty.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            "ftp://x/y",
            "--cache-dir",
            cache_ftp.to_str().unwrap(),
            "--offline",
            "-o",
            out_ftp.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(1), "{}", stderr_text(&result));
    let err = stderr_text(&result);
    assert!(
        err.contains("--offline")
            && err.contains("ftp://x/y")
            && err.contains(&cache_ftp.join(MANIFEST_FILE).display().to_string()),
        "{err}"
    );
    assert!(!err.contains("неподдерживаемая схема"), "{err}");
    assert!(!out_ftp.exists());
    assert!(!cache_ftp.exists());

    // --offline без кэша и с пустым/пробельным --bundle-url: понятная
    // офлайн-ошибка, а не "пустой --bundle-url".
    for (tag, value) in [("empty", ""), ("blank", "   ")] {
        let cache_empty_url = dir.join(format!("cache-empty-url-{tag}"));
        let out_empty_url = dir.join(format!("out-empty-url-{tag}.epf"));
        let result = tool(
            &[
                "build",
                source,
                "--target",
                "8.3.23",
                "--bundle-url",
                value,
                "--cache-dir",
                cache_empty_url.to_str().unwrap(),
                "--offline",
                "-o",
                out_empty_url.to_str().unwrap(),
            ],
            &[],
        );
        assert_eq!(
            result.status.code(),
            Some(1),
            "{tag}: {}",
            stderr_text(&result)
        );
        let err = stderr_text(&result);
        assert!(err.contains("--offline"), "{tag}: {err}");
        assert!(
            err.contains(&cache_empty_url.join(MANIFEST_FILE).display().to_string()),
            "{tag}: {err}"
        );
        assert!(!err.contains("пустой --bundle-url"), "{tag}: {err}");
        assert!(!out_empty_url.exists(), "{tag}");
        assert!(!cache_empty_url.exists(), "{tag}");
    }

    // Вне --offline пустой/пробельный --bundle-url — по-прежнему ошибка rc=1.
    for (tag, value) in [("empty", ""), ("blank", "   ")] {
        let out_online_empty = dir.join(format!("out-online-empty-url-{tag}.epf"));
        let result = tool(
            &[
                "build",
                source,
                "--target",
                "8.3.23",
                "--bundle-url",
                value,
                "--cache-dir",
                cache.to_str().unwrap(),
                "-o",
                out_online_empty.to_str().unwrap(),
            ],
            &[],
        );
        assert_eq!(
            result.status.code(),
            Some(1),
            "{tag}: {}",
            stderr_text(&result)
        );
        assert!(
            stderr_text(&result).contains("пустой --bundle-url"),
            "{tag}: {}",
            stderr_text(&result)
        );
        assert!(!out_online_empty.exists(), "{tag}");
    }

    // Наполняем кэш через локальный каталог.
    let publish = dir.join("publish");
    publish_dir(&publish);
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            publish.to_str().unwrap(),
            "--cache-dir",
            cache.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
    assert!(cache.join(MANIFEST_FILE).is_file());
    assert_no_temp(&cache);

    // --offline с кэшем: rc=0.
    let out_offline = dir.join("out-offline.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--cache-dir",
            cache.to_str().unwrap(),
            "--offline",
            "-o",
            out_offline.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
    assert_eq!(epf_version_code(&out_offline), "{80323,0}");

    // --offline с валидным кэшем не разбирает --bundle-url (ftp:// допустим).
    let out_offline_ftp = dir.join("out-offline-ftp.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            "ftp://x/y",
            "--cache-dir",
            cache.to_str().unwrap(),
            "--offline",
            "-o",
            out_offline_ftp.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
    assert_eq!(epf_version_code(&out_offline_ftp), "{80323,0}");

    // --offline с валидным кэшем не отклоняет пустой/пробельный --bundle-url.
    for (tag, value) in [("empty", ""), ("blank", "   ")] {
        let out_offline_empty = dir.join(format!("out-offline-{tag}-url.epf"));
        let result = tool(
            &[
                "build",
                source,
                "--target",
                "8.3.23",
                "--bundle-url",
                value,
                "--cache-dir",
                cache.to_str().unwrap(),
                "--offline",
                "-o",
                out_offline_empty.to_str().unwrap(),
            ],
            &[],
        );
        assert_eq!(
            result.status.code(),
            Some(0),
            "{tag}: {}",
            stderr_text(&result)
        );
        assert_eq!(epf_version_code(&out_offline_empty), "{80323,0}");
    }

    // Манифест в кэше покрывает 8.5.4, но файл 8.5-бандла не скачан.
    let out_missing = dir.join("out-missing.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.5.4.2072",
            "--cache-dir",
            cache.to_str().unwrap(),
            "--offline",
            "-o",
            out_missing.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(1), "{}", stderr_text(&result));
    let err = stderr_text(&result);
    assert!(
        err.contains("отсутствует в кэше")
            && err.contains("platform-8.5.4.v8fb")
            && err.contains("--offline"),
        "{err}"
    );
    assert!(!out_missing.exists());

    // Цель вне диапазонов кэш-манифеста.
    let out_uncovered = dir.join("out-uncovered.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.6",
            "--cache-dir",
            cache.to_str().unwrap(),
            "--offline",
            "-o",
            out_uncovered.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(1), "{}", stderr_text(&result));
    let err = stderr_text(&result);
    assert!(
        err.contains("не подходит") && err.contains("8.6") && err.contains("--offline"),
        "{err}"
    );
    assert!(!out_uncovered.exists());

    // Повреждённый файл в кэше при --offline: ошибка с ожидаемым/фактическим sha.
    let cached_8323 = cache.join("platform-range-8.3.20-8.3.27.v8fb");
    std::fs::write(&cached_8323, b"BROKEN CACHE").unwrap();
    let out_corrupt = dir.join("out-corrupt.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--cache-dir",
            cache.to_str().unwrap(),
            "--offline",
            "-o",
            out_corrupt.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(1), "{}", stderr_text(&result));
    let err = stderr_text(&result);
    assert!(err.contains("повреждён"), "{err}");
    assert!(
        err.contains(&sha_of_bundle("platform-range-8.3.20-8.3.27.v8fb")),
        "{err}"
    );
    assert!(err.contains(&sha256_hex(b"BROKEN CACHE")), "{err}");
    assert!(!out_corrupt.exists());
    assert_no_temp(&cache);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto_bad_sha_manifest_or_file_fails_with_details_and_no_temp() {
    let dir = temp_dir("bad-sha");
    let source = fixture("Oracle449Nested.xml");
    let source = source.to_str().unwrap();
    let server = TestServer::from_fixtures();
    let base = format!("http://{}", server.addr);

    // A. Неверный sha256 в манифесте (файл скачан, но не совпал).
    let manifest_text = std::fs::read_to_string(root().join(MANIFEST_FILE)).unwrap();
    let good_sha = sha_of_bundle("platform-range-8.3.20-8.3.27.v8fb");
    let bad_sha = "0".repeat(64);
    assert!(manifest_text.contains(&good_sha));
    server.set_file(
        MANIFEST_FILE,
        manifest_text.replace(&good_sha, &bad_sha).into_bytes(),
    );
    let cache_a = dir.join("cache-a");
    let out_a = dir.join("out-a.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            &base,
            "--cache-dir",
            cache_a.to_str().unwrap(),
            "-o",
            out_a.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(1), "{}", stderr_text(&result));
    let err = stderr_text(&result);
    assert!(err.contains("sha256"), "{err}");
    assert!(err.contains(&bad_sha), "ожидаемый sha: {err}");
    assert!(err.contains(&good_sha), "полученный sha: {err}");
    assert!(
        err.contains(&format!("{base}/platform-range-8.3.20-8.3.27.v8fb")),
        "{err}"
    );
    assert!(!out_a.exists());
    assert!(!cache_a.join("platform-range-8.3.20-8.3.27.v8fb").exists());
    assert!(!cache_a.join(MANIFEST_FILE).exists());
    assert!(err.contains("--refresh"), "подсказка --refresh: {err}");
    assert_no_temp(&cache_a);

    // B. Манифест верный, но сервер отдаёт битый файл.
    server.set_file(
        MANIFEST_FILE,
        std::fs::read(root().join(MANIFEST_FILE)).unwrap(),
    );
    server.set_file(
        "platform-range-8.3.20-8.3.27.v8fb",
        b"CORRUPT BUNDLE".to_vec(),
    );
    let cache_b = dir.join("cache-b");
    let out_b = dir.join("out-b.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            &base,
            "--cache-dir",
            cache_b.to_str().unwrap(),
            "-o",
            out_b.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(1), "{}", stderr_text(&result));
    let err = stderr_text(&result);
    assert!(err.contains("sha256"), "{err}");
    assert!(err.contains(&good_sha), "{err}");
    assert!(err.contains(&sha256_hex(b"CORRUPT BUNDLE")), "{err}");
    assert!(
        err.contains(&format!("{base}/platform-range-8.3.20-8.3.27.v8fb")),
        "{err}"
    );
    assert!(!out_b.exists());
    assert!(!cache_b.join("platform-range-8.3.20-8.3.27.v8fb").exists());
    assert!(!cache_b.join(MANIFEST_FILE).exists());
    assert!(err.contains("--refresh"), "подсказка --refresh: {err}");
    assert_no_temp(&cache_b);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto_http_404_and_unreachable_report_url() {
    let dir = temp_dir("http-errors");
    let source = fixture("Oracle449Nested.xml");
    let source = source.to_str().unwrap();
    let mut server = TestServer::start(HashMap::new());
    let base = format!("http://{}", server.addr);

    // 404 на манифесте.
    let cache_404 = dir.join("cache-404-manifest");
    let out_404 = dir.join("out-404-manifest.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            &base,
            "--cache-dir",
            cache_404.to_str().unwrap(),
            "-o",
            out_404.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(1), "{}", stderr_text(&result));
    let err = stderr_text(&result);
    assert!(err.contains("404"), "{err}");
    assert!(err.contains(&format!("{base}/{MANIFEST_FILE}")), "{err}");
    assert!(!out_404.exists());
    assert!(!cache_404.exists());
    assert_no_temp(&cache_404);

    // 404 на бандле (манифест есть).
    server.set_file(
        MANIFEST_FILE,
        std::fs::read(root().join(MANIFEST_FILE)).unwrap(),
    );
    let cache_bundle_404 = dir.join("cache-404-bundle");
    let out_bundle_404 = dir.join("out-404-bundle.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            &base,
            "--cache-dir",
            cache_bundle_404.to_str().unwrap(),
            "-o",
            out_bundle_404.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(1), "{}", stderr_text(&result));
    let err = stderr_text(&result);
    assert!(err.contains("404"), "{err}");
    assert!(
        err.contains(&format!("{base}/platform-range-8.3.20-8.3.27.v8fb")),
        "{err}"
    );
    assert!(!out_bundle_404.exists());
    assert!(
        !cache_bundle_404
            .join("platform-range-8.3.20-8.3.27.v8fb")
            .exists()
    );
    assert_no_temp(&cache_bundle_404);

    // Недоступный сервер (порт закрыт).
    let dead_base = base.clone();
    server.stop();
    let cache_dead = dir.join("cache-dead");
    let out_dead = dir.join("out-dead.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            &dead_base,
            "--cache-dir",
            cache_dead.to_str().unwrap(),
            "-o",
            out_dead.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(1), "{}", stderr_text(&result));
    let err = stderr_text(&result);
    assert!(
        err.contains(&format!("{dead_base}/{MANIFEST_FILE}")),
        "{err}"
    );
    assert!(!out_dead.exists());
    assert!(!cache_dead.exists());
    assert_no_temp(&cache_dead);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto_refresh_redownloads_and_failed_refresh_keeps_cache_intact() {
    let dir = temp_dir("refresh");
    let cache = dir.join("cache");
    let source = fixture("Oracle449Nested.xml");
    let source = source.to_str().unwrap();
    let server = TestServer::from_fixtures();
    let base = format!("http://{}", server.addr);

    let build = |tag: &str, refresh: bool| {
        let out = dir.join(format!("out-{tag}.epf"));
        let mut args = vec![
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            base.as_str(),
            "--cache-dir",
            cache.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
        ];
        if refresh {
            args.push("--refresh");
        }
        let result = tool(&args, &[]);
        (result, out)
    };

    let (result, out1) = build("first", false);
    assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
    assert_eq!(epf_version_code(&out1), "{80323,0}");
    assert_eq!(server.hits(), 2);

    // Повторный запуск без --refresh: сеть не используется.
    let (result, out2) = build("cached", false);
    assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
    assert_eq!(epf_version_code(&out2), "{80323,0}");
    assert_eq!(server.hits(), 2, "кэш должен исключать сетевые запросы");

    // --refresh перекачивает манифест и бандл.
    let (result, out3) = build("refresh", true);
    assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
    assert_eq!(epf_version_code(&out3), "{80323,0}");
    assert_eq!(server.hits(), 4, "--refresh: манифест + бандл");

    // Битый sha при --refresh: ошибка, старый кэш не испорчен, temp удалён.
    let cached_path = cache.join("platform-range-8.3.20-8.3.27.v8fb");
    let original = std::fs::read(&cached_path).unwrap();
    server.set_file("platform-range-8.3.20-8.3.27.v8fb", b"BROKEN".to_vec());
    let (result, out_fail) = build("refresh-fail", true);
    assert_eq!(result.status.code(), Some(1), "{}", stderr_text(&result));
    assert!(
        stderr_text(&result).contains("sha256"),
        "{}",
        stderr_text(&result)
    );
    assert!(!out_fail.exists());
    assert_eq!(std::fs::read(&cached_path).unwrap(), original);
    assert_no_temp(&cache);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto_bundle_url_accepts_local_dir_and_file_url() {
    let dir = temp_dir("local-url");
    let publish = dir.join("publish with space");
    publish_dir(&publish);
    let source = fixture("Oracle449Nested.xml");
    let source = source.to_str().unwrap();

    // Локальный каталог.
    let cache_dir = dir.join("cache-dir");
    let out_dir = dir.join("out-dir.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            publish.to_str().unwrap(),
            "--cache-dir",
            cache_dir.to_str().unwrap(),
            "-o",
            out_dir.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
    assert_eq!(epf_version_code(&out_dir), "{80323,0}");
    let cached_8323 = cache_dir.join("platform-range-8.3.20-8.3.27.v8fb");
    assert!(cached_8323.is_file());
    assert_eq!(
        sha256_hex(&std::fs::read(&cached_8323).unwrap()),
        sha_of_bundle("platform-range-8.3.20-8.3.27.v8fb")
    );
    assert!(cache_dir.join(MANIFEST_FILE).is_file());
    assert_no_temp(&cache_dir);

    // file:// URL (с percent-кодированием пробела в пути).
    let file_url = local_file_url(&publish);
    assert!(file_url.starts_with("file://"));
    let cache_file = dir.join("cache-file");
    let out_file = dir.join("out-file.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            &file_url,
            "--cache-dir",
            cache_file.to_str().unwrap(),
            "-o",
            out_file.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(
        result.status.code(),
        Some(0),
        "file_url={file_url}: {}",
        stderr_text(&result)
    );
    assert_eq!(epf_version_code(&out_file), "{80323,0}");
    assert!(
        cache_file
            .join("platform-range-8.3.20-8.3.27.v8fb")
            .is_file()
    );
    assert!(cache_file.join(MANIFEST_FILE).is_file());
    assert_no_temp(&cache_file);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto_target_outside_manifest_ranges_fails_without_cache_or_output() {
    let dir = temp_dir("uncovered");
    let publish = dir.join("publish");
    publish_dir(&publish);
    let source = fixture("Oracle449Nested.xml");
    let source = source.to_str().unwrap();
    for target in ["8.3.28", "8.4", "8.5", "8.5.0", "8.6"] {
        let cache = dir.join(format!("cache-{target}"));
        let out = dir.join(format!("out-{target}.epf"));
        let result = tool(
            &[
                "build",
                source,
                "--target",
                target,
                "--bundle-url",
                publish.to_str().unwrap(),
                "--cache-dir",
                cache.to_str().unwrap(),
                "-o",
                out.to_str().unwrap(),
            ],
            &[],
        );
        assert_eq!(
            result.status.code(),
            Some(1),
            "{target}: {}",
            stderr_text(&result)
        );
        let err = stderr_text(&result);
        assert!(
            err.contains(target) && err.contains("не покрыта"),
            "{target}: {err}"
        );
        assert!(err.contains("platform-8.5.4.v8fb"), "{target}: {err}");
        assert!(!out.exists(), "{target}");
        assert!(
            !cache.exists(),
            "{target}: кэш не создаётся до выбора бандла"
        );
    }
    // HTTP: запрашивается только манифест, бандл не скачивается.
    let server = TestServer::from_fixtures();
    let base = format!("http://{}", server.addr);
    let cache_http = dir.join("cache-http");
    let out_http = dir.join("out-http.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.28",
            "--bundle-url",
            &base,
            "--cache-dir",
            cache_http.to_str().unwrap(),
            "-o",
            out_http.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(1), "{}", stderr_text(&result));
    assert_eq!(server.hits(), 1, "только манифест, без скачивания бандла");
    assert!(!out_http.exists());
    assert!(!cache_http.exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto_mode_conflicts_exit_2_and_manual_auto_flags_are_rejected() {
    let dir = temp_dir("conflicts");
    let source = fixture("Oracle449Nested.xml");
    let source = source.to_str().unwrap();
    let server = TestServer::from_fixtures();
    let base = format!("http://{}", server.addr);
    let cache = dir.join("cache");
    let out = dir.join("out.epf");
    let valid_bundle = fixture("platform-8.3.20.v8fb");
    let valid_bundle = valid_bundle.to_str().unwrap();

    // --target + --bundle.
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle",
            valid_bundle,
            "--bundle-url",
            &base,
            "--cache-dir",
            cache.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(2), "{}", stderr_text(&result));
    let err = stderr_text(&result);
    assert!(
        err.contains("--target") && err.contains("--bundle"),
        "{err}"
    );
    assert!(err.contains("несовместим"), "{err}");
    assert!(!out.exists());
    assert!(!cache.exists());
    assert_eq!(server.hits(), 0, "конфликт не должен ходить в сеть");

    // --target + --bundle "" (флаг задан — тоже конфликт режимов).
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle",
            "",
            "--bundle-url",
            &base,
            "--cache-dir",
            cache.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(2), "{}", stderr_text(&result));
    assert!(!out.exists());
    assert_eq!(server.hits(), 0);

    // --target + --platform.
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--platform",
            "8.3.23",
            "--bundle-url",
            &base,
            "--cache-dir",
            cache.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(2), "{}", stderr_text(&result));
    let err = stderr_text(&result);
    assert!(
        err.contains("--target")
            && err.contains("--platform")
            && err.contains("несовместимые")
            && err.contains("взаимоисключающие"),
        "{err}"
    );
    assert!(!out.exists());
    assert_eq!(server.hits(), 0);

    // --target + непустая env (ONEC_FORM_BUNDLE / EPF_TOOL_BUNDLE).
    for env_name in ["ONEC_FORM_BUNDLE", "EPF_TOOL_BUNDLE"] {
        let result = tool(
            &[
                "build",
                source,
                "--target",
                "8.3.23",
                "--bundle-url",
                &base,
                "--cache-dir",
                cache.to_str().unwrap(),
                "-o",
                out.to_str().unwrap(),
            ],
            &[(env_name, Some(valid_bundle))],
        );
        assert_eq!(
            result.status.code(),
            Some(2),
            "{env_name}: {}",
            stderr_text(&result)
        );
        let err = stderr_text(&result);
        assert!(err.contains(env_name), "{env_name}: {err}");
        assert!(
            err.contains("уберите env") && err.contains("--platform"),
            "{env_name}: {err}"
        );
        assert!(!out.exists());
        assert!(!cache.exists());
        assert_eq!(server.hits(), 0, "{env_name}: сеть запрещена при конфликте");
    }

    // --target + --offline + --refresh — конфликт флагов авто-режима.
    let cache_conflict = dir.join("cache-conflict");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--offline",
            "--refresh",
            "--bundle-url",
            &base,
            "--cache-dir",
            cache_conflict.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(2), "{}", stderr_text(&result));
    let err = stderr_text(&result);
    assert!(
        err.contains("--offline") && err.contains("--refresh"),
        "{err}"
    );
    assert!(!out.exists());
    assert!(!cache_conflict.exists());
    assert_eq!(server.hits(), 0);

    // Флаги авто-режима без --target отвергаются (ручной режим не ходит в сеть).
    for (flag, value) in [
        ("--offline", None),
        ("--refresh", None),
        ("--cache-dir", Some("cache")),
        ("--bundle-url", Some("http://127.0.0.1:9")),
    ] {
        let mut args = vec!["build", source, "--bundle", valid_bundle];
        args.push(flag);
        if let Some(value) = value {
            args.push(value);
        }
        let out_manual = dir.join("out-manual.epf");
        args.extend(["-o", out_manual.to_str().unwrap()]);
        let result = tool(&args, &[]);
        assert_eq!(
            result.status.code(),
            Some(2),
            "{flag}: {}",
            stderr_text(&result)
        );
        let err = stderr_text(&result);
        assert!(
            err.contains("только с --target") && err.contains(flag),
            "{flag}: {err}"
        );
        assert!(!out_manual.exists());
    }

    // Пустые/пробельные env в авто-режиме считаются незаданными и не мешают.
    let out_ok = dir.join("out-auto-env-empty.epf");
    let cache_ok = dir.join("cache-ok");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            &base,
            "--cache-dir",
            cache_ok.to_str().unwrap(),
            "-o",
            out_ok.to_str().unwrap(),
        ],
        &[
            ("ONEC_FORM_BUNDLE", Some("   ")),
            ("EPF_TOOL_BUNDLE", Some("")),
        ],
    );
    assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
    assert_eq!(epf_version_code(&out_ok), "{80323,0}");
    assert_eq!(server.hits(), 2);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto_target_matches_manual_platform_profile_version_entry() {
    let dir = temp_dir("equiv");
    let source = fixture("Oracle449Nested.xml");
    let source = source.to_str().unwrap();
    let publish = dir.join("publish");
    publish_dir(&publish);
    let cache = dir.join("cache");

    for (target, expected, bundle_name) in [
        ("8.3.23", "{80323,0}", "platform-range-8.3.20-8.3.27.v8fb"),
        ("8.5.1", "{80501,0}", "platform-8.5.1.v8fb"),
        ("8.5.4.2072", "{80504,0}", "platform-8.5.4.v8fb"),
    ] {
        let manual_bundle = bundle(bundle_name);
        let manual_bundle = manual_bundle.to_str().unwrap();
        let out_manual = dir.join(format!("manual-{target}.epf"));
        let result = tool(
            &[
                "build",
                source,
                "--bundle",
                manual_bundle,
                "--platform",
                target,
                "-o",
                out_manual.to_str().unwrap(),
            ],
            &[],
        );
        assert_eq!(
            result.status.code(),
            Some(0),
            "manual {target}: {}",
            stderr_text(&result)
        );
        assert_eq!(epf_version_code(&out_manual), expected);

        let out_auto = dir.join(format!("auto-{target}.epf"));
        let result = tool(
            &[
                "build",
                source,
                "--target",
                target,
                "--bundle-url",
                publish.to_str().unwrap(),
                "--cache-dir",
                cache.to_str().unwrap(),
                "-o",
                out_auto.to_str().unwrap(),
            ],
            &[],
        );
        assert_eq!(
            result.status.code(),
            Some(0),
            "auto {target}: {}",
            stderr_text(&result)
        );
        assert_eq!(
            epf_version_code(&out_auto),
            expected,
            "авто-режим --target {target} должен собрать тот же профиль, что ручной --platform"
        );
        assert_eq!(epf_version_code(&out_auto), epf_version_code(&out_manual));

        // Сравниваем и version-entry побайтно (детерминированный признак профиля).
        let version_entry = |path: &Path| {
            let entries = onec_form_tool::container::read_epf(path).unwrap();
            entries
                .into_iter()
                .find(|e| e.name == "version")
                .unwrap()
                .data
        };
        assert_eq!(version_entry(&out_auto), version_entry(&out_manual));
    }

    // Селекторы --format/--xml/--compat уточняют профиль в выбранном бандле.
    for (target, xml, compat, expected_code) in [
        ("8.5.4", "2.22", "8.5.4", "{80504,0}"),
        ("8.5.1", "2.21", "8.5.1", "{80501,0}"),
    ] {
        let out_selectors = dir.join(format!("auto-selectors-{target}.epf"));
        let result = tool(
            &[
                "build",
                source,
                "--target",
                target,
                "--format",
                "4/59",
                "--xml",
                xml,
                "--compat",
                compat,
                "--bundle-url",
                publish.to_str().unwrap(),
                "--cache-dir",
                cache.to_str().unwrap(),
                "-o",
                out_selectors.to_str().unwrap(),
            ],
            &[],
        );
        assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
        assert_eq!(epf_version_code(&out_selectors), expected_code);
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto_file_url_host_is_validated() {
    let dir = temp_dir("file-host");
    let publish = dir.join("publish");
    publish_dir(&publish);
    let source = fixture("Oracle449Nested.xml");
    let source = source.to_str().unwrap();
    let base_url = local_file_url(&publish);
    let localhost_url = format!(
        "file://localhost{}",
        base_url.strip_prefix("file://").unwrap()
    );
    for (tag, url) in [("plain", base_url), ("localhost", localhost_url)] {
        let cache = dir.join(format!("cache-{tag}"));
        let out = dir.join(format!("out-{tag}.epf"));
        let result = tool(
            &[
                "build",
                source,
                "--target",
                "8.3.23",
                "--bundle-url",
                &url,
                "--cache-dir",
                cache.to_str().unwrap(),
                "-o",
                out.to_str().unwrap(),
            ],
            &[],
        );
        assert_eq!(
            result.status.code(),
            Some(0),
            "{url}: {}",
            stderr_text(&result)
        );
    }
    for (index, bad) in [
        "file://server/share",
        "file://localhostfoo/bar",
        "file://localhostfoo",
    ]
    .into_iter()
    .enumerate()
    {
        let cache = dir.join(format!("cache-bad-{index}"));
        let out = dir.join(format!("out-bad-{index}.epf"));
        let result = tool(
            &[
                "build",
                source,
                "--target",
                "8.3.23",
                "--bundle-url",
                bad,
                "--cache-dir",
                cache.to_str().unwrap(),
                "-o",
                out.to_str().unwrap(),
            ],
            &[],
        );
        assert_eq!(
            result.status.code(),
            Some(1),
            "{bad}: {}",
            stderr_text(&result)
        );
        let err = stderr_text(&result);
        assert!(
            err.contains("хост") && err.contains("не поддерживается"),
            "{bad}: {err}"
        );
        assert!(
            !err.contains("не удалось получить манифест"),
            "{bad}: {err}"
        );
        assert!(!out.exists(), "{bad}");
        assert!(!cache.exists(), "{bad}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto_stale_cache_manifest_is_refetched_when_cached_bundle_missing_or_corrupt() {
    let dir = temp_dir("stale-manifest");
    let source = fixture("Oracle449Nested.xml");
    let source = source.to_str().unwrap();
    let b8328 = "platform-range-8.3.20-8.3.27.v8fb";
    let new_fixture = bundle("platform-range-8.3.20-8.5.v8fb");
    let new_sha = sha_of_bundle("platform-range-8.3.20-8.5.v8fb");
    let new_size = std::fs::metadata(&new_fixture).unwrap().len();
    for mode in ["missing", "corrupt"] {
        let case = dir.join(mode);
        let publish = case.join("publish");
        publish_dir(&publish);
        let cache = case.join("cache");
        let out1 = case.join("out1.epf");
        let result = tool(
            &[
                "build",
                source,
                "--target",
                "8.3.23",
                "--bundle-url",
                publish.to_str().unwrap(),
                "--cache-dir",
                cache.to_str().unwrap(),
                "-o",
                out1.to_str().unwrap(),
            ],
            &[],
        );
        assert_eq!(
            result.status.code(),
            Some(0),
            "{mode}: {}",
            stderr_text(&result)
        );
        let cached_bundle = cache.join(b8328);
        assert!(cached_bundle.is_file());
        match mode {
            "missing" => std::fs::remove_file(&cached_bundle).unwrap(),
            "corrupt" => std::fs::write(&cached_bundle, b"BROKEN OLD CACHE").unwrap(),
            _ => unreachable!(),
        }
        // Источник обновился: тот же filename, новый контент и sha/size.
        std::fs::copy(&new_fixture, publish.join(b8328)).unwrap();
        let mut manifest = std::fs::read_to_string(root().join(MANIFEST_FILE)).unwrap();
        let old_sha = sha_of_bundle(b8328);
        assert!(manifest.contains(&old_sha));
        manifest = manifest.replace(&old_sha, &new_sha);
        assert!(manifest.contains("\"size\": 1787926"));
        manifest = manifest.replace("\"size\": 1787926", &format!("\"size\": {new_size}"));
        std::fs::write(publish.join(MANIFEST_FILE), manifest).unwrap();
        let out2 = case.join("out2.epf");
        let result = tool(
            &[
                "build",
                source,
                "--target",
                "8.3.23",
                "--bundle-url",
                publish.to_str().unwrap(),
                "--cache-dir",
                cache.to_str().unwrap(),
                "-o",
                out2.to_str().unwrap(),
            ],
            &[],
        );
        assert_eq!(
            result.status.code(),
            Some(0),
            "{mode}: {}",
            stderr_text(&result)
        );
        assert_eq!(epf_version_code(&out2), "{80323,0}");
        assert_eq!(sha256_hex(&std::fs::read(&cached_bundle).unwrap()), new_sha);
        let cached_manifest =
            Manifest::parse(&std::fs::read_to_string(cache.join(MANIFEST_FILE)).unwrap()).unwrap();
        assert_eq!(cached_manifest.bundles[0].sha256, new_sha);
        assert_eq!(cached_manifest.bundles[0].size, Some(new_size));
        assert_no_temp(&cache);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto_manifest_file_name_validation_and_escape() {
    let dir = temp_dir("file-names");
    let source = fixture("Oracle449Nested.xml");
    let source = source.to_str().unwrap();
    let bad_cases = [
        ("esc", r#""evil\u001b[2J.v8fb""#, "\\u{1b}"),
        ("con", r#""CON.v8fb""#, "зарезервированное"),
        ("dot", r#""name.""#, "точкой"),
        ("space", r#""a b.v8fb""#, "имя файла"),
        ("cyrillic", r#""имя.v8fb""#, "имя файла"),
        ("ext", r#""a.epf""#, "ожидалось расширение .v8fb"),
        ("bin", r#""a.bin""#, "ожидалось расширение .v8fb"),
    ];
    for (tag, file_json, needle) in bad_cases {
        let publish = dir.join(format!("pub-{tag}"));
        std::fs::create_dir_all(&publish).unwrap();
        let manifest = format!(
            r#"{{"version":1,"bundles":[{{"file":{file_json},"sha256":"{}","platform_range":">=8.3.20,<8.3.28"}}]}}"#,
            "a".repeat(64)
        );
        std::fs::write(publish.join(MANIFEST_FILE), manifest).unwrap();
        let cache = dir.join(format!("cache-{tag}"));
        let out = dir.join(format!("out-{tag}.epf"));
        let result = tool(
            &[
                "build",
                source,
                "--target",
                "8.3.23",
                "--bundle-url",
                publish.to_str().unwrap(),
                "--cache-dir",
                cache.to_str().unwrap(),
                "-o",
                out.to_str().unwrap(),
            ],
            &[],
        );
        assert_eq!(
            result.status.code(),
            Some(1),
            "{tag}: {}",
            stderr_text(&result)
        );
        assert!(
            !result.stderr.contains(&0x1b),
            "{tag}: сырой ESC в stderr: {:?}",
            result.stderr
        );
        let err = stderr_text(&result);
        assert!(err.contains(needle), "{tag}: {err}");
        assert!(!out.exists(), "{tag}");
        assert!(!cache.exists(), "{tag}: кэш не должен создаваться");
    }
    // Валидное имя из белого списка (латиница/цифры/._-) работает.
    let publish = dir.join("pub-valid");
    publish_dir(&publish);
    let bundle_name = "my_bundle-1.2.v8fb";
    let bundle_fixture = bundle("platform-range-8.3.20-8.3.27.v8fb");
    std::fs::copy(&bundle_fixture, publish.join(bundle_name)).unwrap();
    let manifest = format!(
        r#"{{"version":1,"bundles":[{{"file":"{bundle_name}","sha256":"{}","size":{},"platform_range":">=8.3.20,<8.3.28"}}]}}"#,
        sha_of_bundle("platform-range-8.3.20-8.3.27.v8fb"),
        std::fs::metadata(&bundle_fixture).unwrap().len()
    );
    std::fs::write(publish.join(MANIFEST_FILE), manifest).unwrap();
    let out_valid = dir.join("out-valid.epf");
    let cache_valid = dir.join("cache-valid");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            publish.to_str().unwrap(),
            "--cache-dir",
            cache_valid.to_str().unwrap(),
            "-o",
            out_valid.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
    assert_eq!(epf_version_code(&out_valid), "{80323,0}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto_manifest_and_local_limits_are_enforced() {
    let dir = temp_dir("limits");
    let source = fixture("Oracle449Nested.xml");
    let source = source.to_str().unwrap();
    let publish = dir.join("publish");
    publish_dir(&publish);
    let mut text = std::fs::read_to_string(root().join(MANIFEST_FILE)).unwrap();
    let target_len = MANIFEST_MAX_BYTES as usize + 1;
    assert!(text.len() < target_len);
    text.push_str(&" ".repeat(target_len - text.len()));
    std::fs::write(publish.join(MANIFEST_FILE), &text).unwrap();

    // Локальный манифест сверх лимита.
    let cache_local = dir.join("cache-local");
    let out_local = dir.join("out-local.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            publish.to_str().unwrap(),
            "--cache-dir",
            cache_local.to_str().unwrap(),
            "-o",
            out_local.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(1), "{}", stderr_text(&result));
    let err = stderr_text(&result);
    assert!(
        err.contains("лимит") && err.contains(MANIFEST_FILE),
        "{err}"
    );
    assert!(!out_local.exists());
    assert!(!cache_local.exists());

    // HTTP-манифест сверх лимита (Content-Length / фактический размер).
    let mut files = HashMap::new();
    files.insert(MANIFEST_FILE.to_string(), text.clone().into_bytes());
    files.insert(
        "platform-range-8.3.20-8.3.27.v8fb".to_string(),
        std::fs::read(bundle("platform-range-8.3.20-8.3.27.v8fb")).unwrap(),
    );
    let server = TestServer::start(files);
    let base = format!("http://{}", server.addr);
    let cache_http = dir.join("cache-http");
    let out_http = dir.join("out-http.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            &base,
            "--cache-dir",
            cache_http.to_str().unwrap(),
            "-o",
            out_http.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(1), "{}", stderr_text(&result));
    let err = stderr_text(&result);
    assert!(
        err.contains("лимит") && err.contains(&format!("{base}/{MANIFEST_FILE}")),
        "{err}"
    );
    assert_eq!(server.hits(), 1);
    assert!(!out_http.exists());
    assert!(!cache_http.exists());

    // Кэш-манифест сверх лимита при --offline — понятная ошибка с лимитом.
    let cache_big = dir.join("cache-big");
    std::fs::create_dir_all(&cache_big).unwrap();
    std::fs::write(cache_big.join(MANIFEST_FILE), &text).unwrap();
    let out_offline = dir.join("out-offline.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--cache-dir",
            cache_big.to_str().unwrap(),
            "--offline",
            "-o",
            out_offline.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(1), "{}", stderr_text(&result));
    let err = stderr_text(&result);
    assert!(err.contains("--offline") && err.contains("лимит"), "{err}");
    assert!(!out_offline.exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto_sweeps_stale_temp_files_in_cache() {
    let dir = temp_dir("temp-sweep");
    let publish = dir.join("publish");
    publish_dir(&publish);
    let cache = dir.join("cache");
    std::fs::create_dir_all(&cache).unwrap();
    let old_temp = cache.join(".old.v8fb.tmp-999-1-0");
    let new_temp = cache.join(".new.v8fb.tmp-999-2-0");
    let old_file = cache.join("old.v8fb");
    let old_tmp_like = cache.join("foo.tmp-bar.v8fb");
    let old_notes = cache.join("user-notes.tmp-old");
    std::fs::write(&old_temp, b"old").unwrap();
    std::fs::write(&new_temp, b"new").unwrap();
    std::fs::write(&old_file, b"keep").unwrap();
    std::fs::write(&old_tmp_like, b"keep").unwrap();
    std::fs::write(&old_notes, b"keep").unwrap();
    let old_time = SystemTime::now() - Duration::from_secs(25 * 60 * 60);
    for path in [&old_temp, &old_file, &old_tmp_like, &old_notes] {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(old_time).unwrap();
    }
    let source = fixture("Oracle449Nested.xml");
    let source = source.to_str().unwrap();
    let out = dir.join("out.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            publish.to_str().unwrap(),
            "--cache-dir",
            cache.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
    assert!(!old_temp.exists(), "устаревший temp удалён");
    assert!(new_temp.exists(), "свежий temp не трогается");
    assert!(old_file.exists(), "обычный файл не трогается");
    assert!(old_tmp_like.exists(), "foo.tmp-bar.v8fb не трогается");
    assert!(old_notes.exists(), "user-notes.tmp-old не трогается");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto_sweep_keeps_valid_cache_bundle_with_tmp_in_name_offline() {
    let dir = temp_dir("temp-sweep-named-bundle");
    let publish = dir.join("publish");
    publish_dir(&publish);
    let root_text = std::fs::read_to_string(root().join(MANIFEST_FILE)).unwrap();
    let mut value: Value = serde_json::from_str(&root_text).unwrap();
    value["bundles"][0]["file"] = json!("foo.tmp-bar.v8fb");
    std::fs::write(
        publish.join(MANIFEST_FILE),
        serde_json::to_string(&value).unwrap(),
    )
    .unwrap();
    std::fs::copy(
        bundle("platform-range-8.3.20-8.3.27.v8fb"),
        publish.join("foo.tmp-bar.v8fb"),
    )
    .unwrap();
    let cache = dir.join("cache");
    let source = fixture("Oracle449Nested.xml");
    let source = source.to_str().unwrap();
    let out1 = dir.join("out1.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            publish.to_str().unwrap(),
            "--cache-dir",
            cache.to_str().unwrap(),
            "-o",
            out1.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
    let cached = cache.join("foo.tmp-bar.v8fb");
    assert!(cached.is_file());
    let notes = cache.join("user-notes.tmp-old");
    std::fs::write(&notes, b"keep").unwrap();
    let old_time = SystemTime::now() - Duration::from_secs(25 * 60 * 60);
    for path in [&cached, &notes] {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(old_time).unwrap();
    }
    let out2 = dir.join("out2.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--cache-dir",
            cache.to_str().unwrap(),
            "--offline",
            "-o",
            out2.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
    assert_eq!(epf_version_code(&out2), "{80323,0}");
    assert!(
        cached.is_file(),
        "валидный кэш-бандл foo.tmp-bar.v8fb не удалён свипом"
    );
    assert!(
        notes.is_file(),
        "посторонний user-notes.tmp-old не удалён свипом"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto_explicit_url_missing_or_broken_source_is_not_cache_hit() {
    let dir = temp_dir("source-unknown");
    let source = fixture("Oracle449Nested.xml");
    let source = source.to_str().unwrap();
    let publish = dir.join("publish");
    publish_dir(&publish);
    let cache = dir.join("cache");
    let out = dir.join("out.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            publish.to_str().unwrap(),
            "--cache-dir",
            cache.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
    let source_file = cache.join(SOURCE_FILE);
    assert!(source_file.is_file());
    let saved_valid_source = std::fs::read_to_string(&source_file).unwrap();
    let dead = dir.join("no-such-source");
    let expect_not_cache_hit = |tag: &str| {
        let out_dead = dir.join(format!("out-dead-{tag}.epf"));
        let result = tool(
            &[
                "build",
                source,
                "--target",
                "8.3.23",
                "--bundle-url",
                dead.to_str().unwrap(),
                "--cache-dir",
                cache.to_str().unwrap(),
                "-o",
                out_dead.to_str().unwrap(),
            ],
            &[],
        );
        assert_eq!(
            result.status.code(),
            Some(1),
            "{tag}: {}",
            stderr_text(&result)
        );
        assert!(!out_dead.exists(), "{tag}");
        let err = stderr_text(&result);
        assert!(err.contains("не удалось получить манифест"), "{tag}: {err}");
        assert!(err.contains("no-such-source"), "{tag}: {err}");
    };

    // Legacy-кэш без .source (c621552): явный недоступный --bundle-url не cache-hit.
    std::fs::remove_file(&source_file).unwrap();
    expect_not_cache_hit("missing-source");

    // Битый .source (не UTF-8).
    std::fs::write(&source_file, [0xff, 0xfe, 0xfd]).unwrap();
    expect_not_cache_hit("non-utf8-source");

    // Огромный .source (>4096 байт).
    std::fs::write(&source_file, vec![b'x'; 5000]).unwrap();
    expect_not_cache_hit("oversized-source");

    // После успешной проверки из явного валидного источника .source пересоздан.
    std::fs::write(&source_file, [0xff, 0xfe]).unwrap();
    let out_ok = dir.join("out-ok.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            publish.to_str().unwrap(),
            "--cache-dir",
            cache.to_str().unwrap(),
            "-o",
            out_ok.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
    assert_eq!(
        std::fs::read_to_string(&source_file).unwrap().trim(),
        saved_valid_source.trim(),
        ".source пересоздан с тем же нормализованным ключом"
    );

    // HTTP: удалённый .source при явном том же URL — свежий манифест (1 запрос),
    // бандл из кэша; повтор — cache-hit без сети.
    let server = TestServer::from_fixtures();
    let base = format!("http://{}", server.addr);
    let cache_http = dir.join("cache-http");
    let out_http = dir.join("out-http.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            &base,
            "--cache-dir",
            cache_http.to_str().unwrap(),
            "-o",
            out_http.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
    assert_eq!(server.hits(), 2);
    std::fs::remove_file(cache_http.join(SOURCE_FILE)).unwrap();
    let out_http2 = dir.join("out-http2.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            &base,
            "--cache-dir",
            cache_http.to_str().unwrap(),
            "-o",
            out_http2.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
    assert_eq!(
        server.hits(),
        3,
        "без .source: свежий манифест, бандл из кэша"
    );
    assert_eq!(
        std::fs::read_to_string(cache_http.join(SOURCE_FILE))
            .unwrap()
            .trim(),
        base
    );
    let out_http3 = dir.join("out-http3.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            &base,
            "--cache-dir",
            cache_http.to_str().unwrap(),
            "-o",
            out_http3.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
    assert_eq!(
        server.hits(),
        3,
        "повтор с тем же явным URL — cache-hit без сети"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto_local_source_key_is_stable_when_source_directory_removed() {
    let dir = temp_dir("local-source-key");
    let source = fixture("Oracle449Nested.xml");
    let source = source.to_str().unwrap();
    let publish = dir.join("publish-gone");
    publish_dir(&publish);
    let cache = dir.join("cache");
    let out1 = dir.join("out1.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            publish.to_str().unwrap(),
            "--cache-dir",
            cache.to_str().unwrap(),
            "-o",
            out1.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
    let source_file = cache.join(SOURCE_FILE);
    let saved_source = std::fs::read_to_string(&source_file).unwrap();
    assert!(
        !saved_source.trim().starts_with(r"\\?\"),
        "ключ локального источника сохраняется без verbatim-префикса: {saved_source}"
    );
    #[cfg(windows)]
    {
        // Эмулируем .source от c1ad9cc: canonical-вид \\?\C:\...
        let legacy = format!(r"\\?\{}", saved_source.trim());
        std::fs::write(&source_file, legacy).unwrap();
    }
    std::fs::remove_dir_all(&publish).unwrap();
    let out2 = dir.join("out2.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            publish.to_str().unwrap(),
            "--cache-dir",
            cache.to_str().unwrap(),
            "-o",
            out2.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(
        result.status.code(),
        Some(0),
        "тот же явный локальный источник после удаления каталога: {}",
        stderr_text(&result)
    );
    assert_eq!(epf_version_code(&out2), "{80323,0}");

    // Другой локальный источник (недоступный) — не cache-hit: попытка взять
    // манифест из него завершается ошибкой.
    let other = dir.join("publish-other-missing");
    let out3 = dir.join("out3.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            other.to_str().unwrap(),
            "--cache-dir",
            cache.to_str().unwrap(),
            "-o",
            out3.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(1), "{}", stderr_text(&result));
    let err = stderr_text(&result);
    assert!(err.contains("не удалось получить манифест"), "{err}");
    assert!(err.contains("publish-other-missing"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto_manifest_duplicates_size_and_source_identity() {
    let dir = temp_dir("manifest-contract");
    let source = fixture("Oracle449Nested.xml");
    let source = source.to_str().unwrap();
    let b8328 = "platform-range-8.3.20-8.3.27.v8fb";
    let root_text = std::fs::read_to_string(root().join(MANIFEST_FILE)).unwrap();

    // Дубликат file отвергается до скачивания.
    let pub_dup = dir.join("pub-dup");
    publish_dir(&pub_dup);
    let mut value: Value = serde_json::from_str(&root_text).unwrap();
    let first = value["bundles"][0].clone();
    value["bundles"].as_array_mut().unwrap().push(first);
    std::fs::write(
        pub_dup.join(MANIFEST_FILE),
        serde_json::to_string(&value).unwrap(),
    )
    .unwrap();
    let cache_dup = dir.join("cache-dup");
    let out_dup = dir.join("out-dup.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            pub_dup.to_str().unwrap(),
            "--cache-dir",
            cache_dup.to_str().unwrap(),
            "-o",
            out_dup.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(1), "{}", stderr_text(&result));
    let err = stderr_text(&result);
    assert!(err.contains("дубликат") && err.contains(b8328), "{err}");
    assert!(!out_dup.exists());
    assert!(!cache_dup.exists());

    // size в манифесте проверяется для скачанного/локального файла.
    let pub_size = dir.join("pub-size");
    publish_dir(&pub_size);
    let mut value: Value = serde_json::from_str(&root_text).unwrap();
    value["bundles"][0]["size"] = json!(123);
    std::fs::write(
        pub_size.join(MANIFEST_FILE),
        serde_json::to_string(&value).unwrap(),
    )
    .unwrap();
    let cache_size = dir.join("cache-size");
    let out_size = dir.join("out-size.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            pub_size.to_str().unwrap(),
            "--cache-dir",
            cache_size.to_str().unwrap(),
            "-o",
            out_size.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(1), "{}", stderr_text(&result));
    let err = stderr_text(&result);
    assert!(err.contains("размер") && err.contains("--refresh"), "{err}");
    assert!(!out_size.exists());
    assert!(!cache_size.exists());

    // size проверяется и для файла кэша (--offline — ошибка, online — свежий манифест).
    let pub_main = dir.join("pub-main");
    publish_dir(&pub_main);
    let cache = dir.join("cache");
    let out1 = dir.join("out1.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            pub_main.to_str().unwrap(),
            "--cache-dir",
            cache.to_str().unwrap(),
            "-o",
            out1.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
    let manifest_path = cache.join(MANIFEST_FILE);
    let mut cache_value: Value =
        serde_json::from_str(&std::fs::read_to_string(&manifest_path).unwrap()).unwrap();
    cache_value["bundles"][0]["size"] = json!(123);
    std::fs::write(&manifest_path, serde_json::to_string(&cache_value).unwrap()).unwrap();
    let out_off = dir.join("out-off.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--cache-dir",
            cache.to_str().unwrap(),
            "--offline",
            "-o",
            out_off.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(1), "{}", stderr_text(&result));
    let err = stderr_text(&result);
    assert!(err.contains("--offline") && err.contains("размер"), "{err}");
    assert!(!out_off.exists());
    let out2 = dir.join("out2.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            pub_main.to_str().unwrap(),
            "--cache-dir",
            cache.to_str().unwrap(),
            "-o",
            out2.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
    let restored = Manifest::parse(&std::fs::read_to_string(&manifest_path).unwrap()).unwrap();
    assert_eq!(
        restored.bundles[0].size,
        Some(std::fs::metadata(bundle(b8328)).unwrap().len())
    );

    // Идентичность кэша относительно явно заданного --bundle-url.
    let server_a = TestServer::from_fixtures();
    let base_a = format!("http://{}", server_a.addr);
    let cache_id = dir.join("cache-id");
    let out_a = dir.join("out-id-a.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            &base_a,
            "--cache-dir",
            cache_id.to_str().unwrap(),
            "-o",
            out_a.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
    assert_eq!(server_a.hits(), 2);
    let server_b = TestServer::from_fixtures();
    let base_b = format!("http://{}", server_b.addr);
    let out_b = dir.join("out-id-b.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            &base_b,
            "--cache-dir",
            cache_id.to_str().unwrap(),
            "-o",
            out_b.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
    assert_eq!(epf_version_code(&out_b), "{80323,0}");
    assert_eq!(
        server_b.hits(),
        1,
        "смена явного --bundle-url: манифест перекачан, файл кэша переиспользован"
    );
    assert_eq!(
        std::fs::read_to_string(cache_id.join(SOURCE_FILE))
            .unwrap()
            .trim(),
        base_b
    );
    let out_b2 = dir.join("out-id-b2.epf");
    let result = tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--bundle-url",
            &base_b,
            "--cache-dir",
            cache_id.to_str().unwrap(),
            "-o",
            out_b2.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
    assert_eq!(
        server_b.hits(),
        1,
        "повторный запуск с тем же URL — кэш без сети"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sha256_and_platform_version_helpers_have_exact_values() {
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        bundle::validate_platform_version("8.3.23").unwrap(),
        "8.3.23"
    );
    assert_eq!(
        bundle::validate_platform_version("8.5.4.2072").unwrap(),
        "8.5.4.2072"
    );
    for bad in ["", "   ", "8..3", "8.03.20", "8.3.x"] {
        assert!(bundle::validate_platform_version(bad).is_err(), "{bad}");
    }
}

#[test]
fn output_cannot_overwrite_cache_or_config_directory() {
    let dir = temp_dir("protect-output");
    let publish = dir.join("publish");
    publish_dir(&publish);
    let cache = dir.join("cache");
    let source = fixture("Oracle449Nested.xml");
    let source_s = source.to_string_lossy().into_owned();
    let publish_s = publish.to_string_lossy().into_owned();
    let cache_s = cache.to_string_lossy().into_owned();

    // Обычный output вне кэша/конфига работает и наполняет кэш.
    let out_ok = dir.join("build").join("out.epf");
    let out_ok_s = out_ok.to_string_lossy().into_owned();
    let out = tool(
        &[
            "build",
            &source_s,
            "--target",
            "8.3.23",
            "--bundle-url",
            &publish_s,
            "--cache-dir",
            &cache_s,
            "-o",
            &out_ok_s,
        ],
        &[],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr_text(&out));
    assert_eq!(epf_version_code(&out_ok), "{80323,0}");

    let manifest_path = cache.join(MANIFEST_FILE);
    let manifest_before = std::fs::read(&manifest_path).unwrap();
    let source_file = cache.join(SOURCE_FILE);
    let source_before = std::fs::read(&source_file).unwrap();
    let bundle_name = "platform-range-8.3.20-8.3.27.v8fb";
    let bundle_before = std::fs::read(cache.join(bundle_name)).unwrap();

    // output == cache/bundles.json: ошибка до записи, кэш цел.
    let out = tool(
        &[
            "build",
            &source_s,
            "--target",
            "8.3.23",
            "--bundle-url",
            &publish_s,
            "--cache-dir",
            &cache_s,
            "-o",
            manifest_path.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(out.status.code(), Some(1), "{}", stderr_text(&out));
    let err = stderr_text(&out);
    assert!(
        err.contains("каталога кэша") && err.contains("запрещена"),
        "{err}"
    );
    assert_eq!(std::fs::read(&manifest_path).unwrap(), manifest_before);
    assert_eq!(std::fs::read(&source_file).unwrap(), source_before);
    assert_eq!(
        std::fs::read(cache.join(bundle_name)).unwrap(),
        bundle_before
    );

    // Политика: любой output внутри cache_dir запрещён.
    let cache_out = cache.join("out.epf");
    let out = tool(
        &[
            "build",
            &source_s,
            "--target",
            "8.3.23",
            "--bundle-url",
            &publish_s,
            "--cache-dir",
            &cache_s,
            "-o",
            cache_out.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(out.status.code(), Some(1), "{}", stderr_text(&out));
    assert!(
        stderr_text(&out).contains("каталога кэша"),
        "{}",
        stderr_text(&out)
    );
    assert!(!cache_out.exists());

    // После отказов кэш по-прежнему пригоден для offline-сборки.
    let out_offline = dir.join("offline.epf");
    let out = tool(
        &[
            "build",
            &source_s,
            "--target",
            "8.3.23",
            "--cache-dir",
            &cache_s,
            "--offline",
            "-o",
            out_offline.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr_text(&out));
    assert_eq!(epf_version_code(&out_offline), "{80323,0}");

    // --config <каталог>: output на существующий файл и внутрь каталога запрещён.
    let cfg = dir.join("config");
    std::fs::create_dir_all(&cfg).unwrap();
    let cfg_file = cfg.join("existing.dat");
    std::fs::write(&cfg_file, b"CFG-SENTINEL").unwrap();
    let bundle = release("platform-range-8.3.20-8.3.27.v8fb");
    let bundle_s = bundle.to_string_lossy().into_owned();
    let cfg_s = cfg.to_string_lossy().into_owned();
    let out = tool(
        &[
            "build",
            &source_s,
            "--bundle",
            &bundle_s,
            "--platform",
            "8.3.23",
            "--config",
            &cfg_s,
            "-o",
            cfg_file.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(out.status.code(), Some(1), "{}", stderr_text(&out));
    let err = stderr_text(&out);
    assert!(
        err.contains("каталога конфигурации") && err.contains("запрещена"),
        "{err}"
    );
    assert_eq!(std::fs::read(&cfg_file).unwrap(), b"CFG-SENTINEL");

    let cfg_out = cfg.join("new.epf");
    let out = tool(
        &[
            "build",
            &source_s,
            "--bundle",
            &bundle_s,
            "--platform",
            "8.3.23",
            "--config",
            &cfg_s,
            "-o",
            cfg_out.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(out.status.code(), Some(1), "{}", stderr_text(&out));
    assert!(stderr_text(&out).contains("каталога конфигурации"));
    assert!(!cfg_out.exists());

    // Контроль: соседний каталог с общим строковым префиксом — не config-каталог.
    let sibling_out = dir.join("config-out").join("ok.epf");
    let out = tool(
        &[
            "build",
            &source_s,
            "--bundle",
            &bundle_s,
            "--platform",
            "8.3.23",
            "--config",
            &cfg_s,
            "-o",
            sibling_out.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr_text(&out));
    assert_eq!(epf_version_code(&sibling_out), "{80323,0}");

    // help описывает ограничение -o/--output.
    let help = tool(&["--help"], &[]);
    let help_text = stderr_text(&help);
    assert!(
        help_text.contains("каталога --config") && help_text.contains("каталога кэша авто-режима"),
        "{help_text}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
