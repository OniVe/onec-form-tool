use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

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
        "onec-form-tool-cli-{tag}-{}-{}-{}",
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

fn tool_command(args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_onec-form-tool"));
    cmd.args(args).current_dir(root());
    cmd.env_remove("ONEC_FORM_BUNDLE");
    cmd.env_remove("EPF_TOOL_BUNDLE");
    cmd
}

fn onec_form_tool(args: &[&str], env_bundle: Option<&Path>) -> Output {
    let mut cmd = tool_command(args);
    if let Some(path) = env_bundle {
        cmd.env("ONEC_FORM_BUNDLE", path);
    }
    cmd.output().unwrap()
}

fn tool_with_env(args: &[&str], envs: &[(&str, Option<&str>)]) -> Output {
    let mut cmd = tool_command(args);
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

fn bundle_build(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_bundle-build"))
        .args(args)
        .current_dir(root())
        .output()
        .unwrap()
}

fn stderr_text(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for entry in std::fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let target = dst.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir_recursive(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
fn onec_form_tool_help_exits_zero_and_usage_errors_exit_two() {
    for arg in ["--help", "-h", "help"] {
        let out = onec_form_tool(&[arg], None);
        assert_eq!(out.status.code(), Some(0), "{arg}: {}", stderr_text(&out));
        let help = stderr_text(&out);
        assert!(help.contains("Использование: onec-form-tool"), "{help}");
        assert!(!help.contains("epf-tool"), "{help}");
        assert!(help.contains("--target"), "{help}");
        assert!(help.contains("[--target <версия>]"), "{help}");
        assert!(help.contains("[--bundle <platform.v8fb>]"), "{help}");
        assert!(help.contains("--bundle-url"), "{help}");
        assert!(
            help.contains("https://github.com/OniVe/onec-form-tool/releases/latest/download"),
            "{help}"
        );
        assert!(help.contains("--cache-dir"), "{help}");
        assert!(help.contains("--offline"), "{help}");
        assert!(help.contains("--refresh"), "{help}");
        assert!(help.contains("2.21"), "{help}");
        assert!(help.contains("8.5.1"), "{help}");
        assert!(help.contains("ONEC_FORM_BUNDLE"), "{help}");
        assert!(help.contains("EPF_TOOL_BUNDLE"), "{help}");
        assert!(
            help.contains("для локального источника") && help.contains("уже наполненным кэшем"),
            "в help должна быть подсказка про локальный источник и offline только с наполненным кэшем: {help}"
        );
        assert!(
            help.contains("onec-form-tool mcp") && help.contains("inspect_bundle"),
            "в help должна быть команда mcp и список инструментов: {help}"
        );
    }
    let out = onec_form_tool(&[], None);
    assert_eq!(out.status.code(), Some(2));
    let out = onec_form_tool(&["unknown"], None);
    assert_eq!(out.status.code(), Some(2));
    let out = onec_form_tool(&["build", "Oracle449Nested", "--unknown"], None);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn onec_form_tool_build_help_exits_zero() {
    for args in [
        vec!["build", "--help"],
        vec!["build", "-h"],
        vec!["build", "Oracle449Nested", "--help"],
        vec!["build", "--target", "8.3.23", "--help"],
    ] {
        let out = onec_form_tool(&args, None);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{args:?}: {}",
            stderr_text(&out)
        );
        let help = stderr_text(&out);
        assert!(help.contains("Использование: onec-form-tool"), "{help}");
        assert!(help.contains("--bundle-url"), "{help}");
        assert!(
            help.contains("для локального источника") && help.contains("уже наполненным кэшем"),
            "{help}"
        );
    }
}

#[test]
fn onec_form_tool_mcp_help_exits_zero() {
    for arg in ["--help", "-h"] {
        let out = onec_form_tool(&["mcp", arg], None);
        assert_eq!(out.status.code(), Some(0), "{arg}: {}", stderr_text(&out));
        let help = stderr_text(&out);
        assert!(help.contains("Использование: onec-form-tool"), "{help}");
        assert!(help.contains("onec-form-tool mcp"), "{help}");
        assert!(help.contains("inspect_bundle"), "{help}");
        assert!(
            out.stdout.is_empty(),
            "mcp --help не должен писать в stdout: {}",
            String::from_utf8_lossy(&out.stdout)
        );
    }
    let out = onec_form_tool(&["mcp", "extra"], None);
    assert_eq!(out.status.code(), Some(2), "{}", stderr_text(&out));
    assert!(stderr_text(&out).contains("Использование: onec-form-tool"));
}

#[test]
fn onec_form_tool_bare_help_after_build_is_positional_not_help() {
    // Голый `help` после build — позиционный источник, а не справка.
    let out = onec_form_tool(&["build", "help"], None);
    assert_eq!(out.status.code(), Some(1), "{}", stderr_text(&out));
    let err = stderr_text(&out);
    assert!(!err.contains("Использование: onec-form-tool"), "{err}");
    assert!(err.contains("onec-form-tool:"), "{err}");

    // Лишний позиционный аргумент `help` после источника — ошибка аргументов rc=2.
    let out = onec_form_tool(&["build", "Oracle449Nested", "help"], None);
    assert_eq!(out.status.code(), Some(2), "{}", stderr_text(&out));
    assert!(stderr_text(&out).contains("Использование: onec-form-tool"));

    // Верхнеуровневый голый `help` (единственный аргумент) — по-прежнему справка rc=0.
    let out = onec_form_tool(&["help"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stderr_text(&out));
    assert!(stderr_text(&out).contains("Использование: onec-form-tool"));

    // Голый `help` с лишним аргументом на верхнем уровне — не справка (usage rc=2).
    let out = onec_form_tool(&["help", "extra"], None);
    assert_eq!(out.status.code(), Some(2), "{}", stderr_text(&out));
}

#[test]
fn onec_form_tool_build_requires_bundle_and_honors_bundle_sources() {
    let dir = temp_dir("bundle-src");
    let source = fixture("Oracle449Nested.xml");
    let source = source.to_str().unwrap();
    let out_path = dir.join("no-bundle.epf");
    let out_path = out_path.to_str().unwrap();

    let out = onec_form_tool(&["build", source, "-o", out_path], None);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr_text(&out);
    assert!(
        err.contains("ONEC_FORM_BUNDLE")
            && err.contains("EPF_TOOL_BUNDLE")
            && err.contains("--bundle")
            && err.contains("onec-form-tool:"),
        "{err}"
    );
    assert!(!Path::new(out_path).exists());

    let fixture_bundle = fixture("platform-8.3.20.v8fb");
    let fixture_bundle = fixture_bundle.to_str().unwrap();
    let out_cli = dir.join("via-cli.epf");
    let out_cli = out_cli.to_str().unwrap();
    let out = onec_form_tool(
        &["build", source, "--bundle", fixture_bundle, "-o", out_cli],
        None,
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr_text(&out));
    let built = std::fs::read(out_cli).unwrap();
    let entries = onec_form_tool::container::read_container(&built).unwrap();
    assert!(!entries.is_empty());

    let out_env = dir.join("via-env.epf");
    let out_env = out_env.to_str().unwrap();
    let out = onec_form_tool(
        &["build", source, "-o", out_env],
        Some(Path::new(fixture_bundle)),
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr_text(&out));
    assert!(onec_form_tool::container::read_container(&std::fs::read(out_env).unwrap()).is_ok());

    let out_missing = dir.join("missing-bundle.epf");
    let out_missing = out_missing.to_str().unwrap();
    let out = onec_form_tool(
        &[
            "build",
            source,
            "--bundle",
            dir.join("nope.v8fb").to_str().unwrap(),
            "-o",
            out_missing,
        ],
        None,
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(!Path::new(out_missing).exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn deeply_nested_xml_is_rejected_without_stack_overflow() {
    let dir = temp_dir("xml-depth");
    let depth = 10_000;
    let mut xml = String::new();
    for _ in 0..depth {
        xml.push_str("<a>");
    }
    xml.push('x');
    for _ in 0..depth {
        xml.push_str("</a>");
    }
    let source = dir.join("deep.xml");
    std::fs::write(&source, xml).unwrap();
    let out_path = dir.join("deep.epf");
    let bundle = release("platform-range-8.3.20-8.3.27.v8fb");
    let out = onec_form_tool(
        &[
            "build",
            source.to_str().unwrap(),
            "--bundle",
            bundle.to_str().unwrap(),
            "--platform",
            "8.3.23",
            "-o",
            out_path.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(out.status.code(), Some(1), "{}", stderr_text(&out));
    let err = stderr_text(&out);
    assert!(
        err.contains("превышена максимальная глубина вложенности"),
        "{err}"
    );
    assert!(!err.contains("overflowed its stack"), "{err}");
    assert!(
        !out_path.exists(),
        "out не должен создаваться при ошибке XML"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn output_cannot_overwrite_source_forms_or_module() {
    let dir = temp_dir("source-guard");
    let source_dir = dir.join("Oracle449Nested");
    copy_dir_recursive(&fixture("Oracle449Nested"), &source_dir);
    let source = dir.join("Oracle449Nested.xml");
    std::fs::copy(fixture("Oracle449Nested.xml"), &source).unwrap();
    let bundle = release("platform-range-8.3.20-8.3.27.v8fb");
    let bundle = bundle.to_str().unwrap();
    let source_s = source.to_str().unwrap();

    let form_file = source_dir.join("Forms").join("Форма.xml");
    let form_before = std::fs::read(&form_file).unwrap();
    for (tag, out_path) in [
        ("form", form_file.clone()),
        ("module", source_dir.join("Ext").join("ObjectModule.bsl")),
    ] {
        let out = onec_form_tool(
            &[
                "build",
                source_s,
                "--bundle",
                bundle,
                "--platform",
                "8.3.23",
                "-o",
                out_path.to_str().unwrap(),
            ],
            None,
        );
        assert_eq!(out.status.code(), Some(1), "{tag}: {}", stderr_text(&out));
        let err = stderr_text(&out);
        assert!(
            err.contains("каталога исходника") && err.contains("запрещена"),
            "{tag}: {err}"
        );
    }
    assert_eq!(
        std::fs::read(&form_file).unwrap(),
        form_before,
        "Form.xml не должен перезаписываться"
    );

    // Соседний файл и отдельный каталог вне base_dir разрешены.
    let neighbor_file = dir.join("Oracle449Nested-out.epf");
    let out = onec_form_tool(
        &[
            "build",
            source_s,
            "--bundle",
            bundle,
            "--platform",
            "8.3.23",
            "-o",
            neighbor_file.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr_text(&out));
    assert!(neighbor_file.is_file());

    let neighbor_dir = dir.join("Other");
    std::fs::create_dir_all(&neighbor_dir).unwrap();
    let neighbor_out = neighbor_dir.join("out.epf");
    let out = onec_form_tool(
        &[
            "build",
            source_s,
            "--bundle",
            bundle,
            "--platform",
            "8.3.23",
            "-o",
            neighbor_out.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr_text(&out));
    assert!(neighbor_out.is_file());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn output_cannot_overwrite_source_bundle_or_config_file() {
    let dir = temp_dir("protect");
    let source = fixture("Oracle449Nested.xml");
    let source_bytes = std::fs::read(&source).unwrap();
    let bundle = release("platform-range-8.3.20-8.3.27.v8fb");
    let bundle_bytes = std::fs::read(&bundle).unwrap();

    // Копия исходника со своим каталогом Forms/ — валидная сборка при output==source.
    let src_copy = dir.join("Src.xml");
    std::fs::copy(&source, &src_copy).unwrap();
    copy_dir_recursive(&fixture("Oracle449Nested"), &dir.join("Src"));
    let before = std::fs::read(&src_copy).unwrap();
    let out = onec_form_tool(
        &[
            "build",
            src_copy.to_str().unwrap(),
            "--bundle",
            bundle.to_str().unwrap(),
            "-o",
            src_copy.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(out.status.code(), Some(1), "{}", stderr_text(&out));
    let err = stderr_text(&out);
    assert!(
        err.contains("совпадает с исходником") && err.contains("запрещена"),
        "{err}"
    );
    assert_eq!(std::fs::read(&src_copy).unwrap(), before);
    assert_eq!(std::fs::read(&source).unwrap(), source_bytes);

    // output==bundle — запрещено, бандл не изменён.
    let bundle_copy = dir.join("bundle.v8fb");
    std::fs::copy(&bundle, &bundle_copy).unwrap();
    let out = onec_form_tool(
        &[
            "build",
            source.to_str().unwrap(),
            "--bundle",
            bundle_copy.to_str().unwrap(),
            "--platform",
            "8.3.23",
            "-o",
            bundle_copy.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(out.status.code(), Some(1), "{}", stderr_text(&out));
    assert!(
        stderr_text(&out).contains("совпадает с файлом бандла"),
        "{}",
        stderr_text(&out)
    );
    assert_eq!(std::fs::read(&bundle_copy).unwrap(), bundle_bytes);

    // output==config (файл) — запрещено, файл не изменён.
    let config_file = dir.join("cfg.dat");
    std::fs::write(&config_file, b"CFG-SENTINEL").unwrap();
    let out = onec_form_tool(
        &[
            "build",
            source.to_str().unwrap(),
            "--bundle",
            bundle.to_str().unwrap(),
            "--platform",
            "8.3.23",
            "--config",
            config_file.to_str().unwrap(),
            "-o",
            config_file.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(out.status.code(), Some(1), "{}", stderr_text(&out));
    assert!(
        stderr_text(&out).contains("совпадает с файлом конфигурации"),
        "{}",
        stderr_text(&out)
    );
    assert_eq!(std::fs::read(&config_file).unwrap(), b"CFG-SENTINEL");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn output_is_written_atomically_and_preserved_on_failure() {
    let dir = temp_dir("atomic-out");
    let source = fixture("Oracle449Nested.xml");
    let bundle = release("platform-range-8.3.20-8.3.27.v8fb");
    let out_path = dir.join("Out.epf");

    // Успешная перезапись существующего output.
    std::fs::write(&out_path, b"OLD-CONTENT").unwrap();
    let out = onec_form_tool(
        &[
            "build",
            source.to_str().unwrap(),
            "--bundle",
            bundle.to_str().unwrap(),
            "--platform",
            "8.3.23",
            "-o",
            out_path.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr_text(&out));
    let built = std::fs::read(&out_path).unwrap();
    assert_ne!(built, b"OLD-CONTENT");
    let entries = onec_form_tool::container::read_epf(&out_path).unwrap();
    assert!(!entries.is_empty());
    assert_eq!(epf_version_code(&out_path), "{80323,0}");

    // Ошибка сборки (битый XML) не портит старый output и не оставляет temp.
    let broken = dir.join("Broken.xml");
    std::fs::write(&broken, "<MetaDataObject><broken").unwrap();
    let before = built.clone();
    let out = onec_form_tool(
        &[
            "build",
            broken.to_str().unwrap(),
            "--bundle",
            bundle.to_str().unwrap(),
            "--platform",
            "8.3.23",
            "-o",
            out_path.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(out.status.code(), Some(1), "{}", stderr_text(&out));
    assert_eq!(std::fs::read(&out_path).unwrap(), before);

    // Ошибка rename (output — существующий каталог) чистит временный файл.
    let out_dir = dir.join("out-is-dir");
    std::fs::create_dir_all(&out_dir).unwrap();
    let out = onec_form_tool(
        &[
            "build",
            source.to_str().unwrap(),
            "--bundle",
            bundle.to_str().unwrap(),
            "--platform",
            "8.3.23",
            "-o",
            out_dir.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(out.status.code(), Some(1), "{}", stderr_text(&out));
    assert!(out_dir.is_dir());

    let leftovers: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".tmp-"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "остались временные файлы: {leftovers:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn onec_form_tool_platform_selector_validates_numeric_patches() {
    let dir = temp_dir("selector");
    let source = fixture("Oracle449Nested.xml");
    let source = source.to_str().unwrap();
    let bundle = fixture("platform-8.3.20.v8fb");
    let bundle = bundle.to_str().unwrap();
    let out_path = dir.join("out.epf");
    let out_path = out_path.to_str().unwrap();

    let ok = onec_form_tool(
        &[
            "build",
            source,
            "--bundle",
            bundle,
            "--platform",
            "8.3.20.2257",
            "-o",
            out_path,
        ],
        None,
    );
    assert_eq!(ok.status.code(), Some(0), "{}", stderr_text(&ok));

    let ok = onec_form_tool(
        &[
            "build", source, "--bundle", bundle, "--format", "4/49", "--xml", "2.13", "--compat",
            "8.3.20", "-o", out_path,
        ],
        None,
    );
    assert_eq!(ok.status.code(), Some(0), "{}", stderr_text(&ok));

    for bad_platform in [
        "8.3.20.zzz",
        "8.3.20.",
        "8.3.200",
        "8.3.21",
        "8.03.20",
        "8.3.20.0000",
    ] {
        let out = onec_form_tool(
            &[
                "build",
                source,
                "--bundle",
                bundle,
                "--platform",
                bad_platform,
                "-o",
                out_path,
            ],
            None,
        );
        assert_eq!(out.status.code(), Some(1), "platform={bad_platform}");
        assert!(
            stderr_text(&out).contains("нет профиля"),
            "platform={bad_platform}: {}",
            stderr_text(&out)
        );
    }
    for (flag, value) in [("--format", "4/50"), ("--compat", "8.3.21")] {
        let out = onec_form_tool(
            &[
                "build", source, "--bundle", bundle, flag, value, "-o", out_path,
            ],
            None,
        );
        assert_eq!(out.status.code(), Some(1), "{flag} {value}");
        assert!(stderr_text(&out).contains("нет профиля"));
    }

    let _ = std::fs::remove_dir_all(&dir);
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
fn manual_platform_mode_selects_profile_and_never_uses_network() {
    let dir = temp_dir("platform");
    let source = fixture("Oracle449Nested.xml");
    let source = source.to_str().unwrap();
    let range = release("platform-range-8.3.20-8.3.27.v8fb");
    let range = range.to_str().unwrap();
    let bundle_85 = release("platform-8.5.4.v8fb");
    let bundle_85 = bundle_85.to_str().unwrap();
    let bundle_851 = release("platform-8.5.1.v8fb");
    let bundle_851 = bundle_851.to_str().unwrap();

    // Ручной --platform: профиль определяется диапазоном бандла.
    for (version, expected_code) in [("8.3.20", "{80320,0}"), ("8.3.23", "{80323,0}")] {
        let out_platform = dir.join(format!("platform-{version}.epf"));
        let by_platform = onec_form_tool(
            &[
                "build",
                source,
                "--bundle",
                range,
                "--platform",
                version,
                "-o",
                out_platform.to_str().unwrap(),
            ],
            None,
        );
        assert_eq!(
            by_platform.status.code(),
            Some(0),
            "--platform {version}: {}",
            stderr_text(&by_platform)
        );
        assert_eq!(
            epf_version_code(&out_platform),
            expected_code,
            "--platform {version}"
        );
    }
    let out_854 = dir.join("platform-854.epf");
    let out = onec_form_tool(
        &[
            "build",
            source,
            "--bundle",
            bundle_85,
            "--platform",
            "8.5.4.2072",
            "-o",
            out_854.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr_text(&out));
    assert_eq!(epf_version_code(&out_854), "{80504,0}");

    let out_851 = dir.join("platform-851.epf");
    let out = onec_form_tool(
        &[
            "build",
            source,
            "--bundle",
            bundle_851,
            "--platform",
            "8.5.1.1664",
            "-o",
            out_851.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr_text(&out));
    assert_eq!(epf_version_code(&out_851), "{80501,0}");

    let out_851_sel = dir.join("platform-851-selectors.epf");
    let out = onec_form_tool(
        &[
            "build",
            source,
            "--bundle",
            bundle_851,
            "--platform",
            "8.5.1",
            "--format",
            "4/59",
            "--xml",
            "2.21",
            "--compat",
            "8.5.1",
            "-o",
            out_851_sel.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr_text(&out));
    assert_eq!(epf_version_code(&out_851_sel), "{80501,0}");

    let out_851_reject = dir.join("platform-851-reject.epf");
    let out = onec_form_tool(
        &[
            "build",
            source,
            "--bundle",
            bundle_851,
            "--platform",
            "8.5.4",
            "-o",
            out_851_reject.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr_text(&out).contains("нет профиля"));

    let simple_bundle = fixture("platform-8.3.20.v8fb");
    let simple_bundle = simple_bundle.to_str().unwrap();
    let out_bad_platform = dir.join("platform-bad.epf");
    let out_platform = onec_form_tool(
        &[
            "build",
            source,
            "--bundle",
            simple_bundle,
            "--platform",
            "8.3.21",
            "-o",
            out_bad_platform.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(out_platform.status.code(), Some(1));
    assert!(stderr_text(&out_platform).contains("нет профиля"));
    assert!(!out_bad_platform.exists());

    // --platform без бандла/env — ошибка без сетевого обращения.
    let out_no_bundle = dir.join("platform-no-bundle.epf");
    let out = tool_with_env(
        &[
            "build",
            source,
            "--platform",
            "8.3.23",
            "-o",
            out_no_bundle.to_str().unwrap(),
        ],
        &[("ONEC_FORM_BUNDLE", None), ("EPF_TOOL_BUNDLE", None)],
    );
    assert_eq!(out.status.code(), Some(1), "{}", stderr_text(&out));
    let err = stderr_text(&out);
    assert!(
        err.contains("--bundle")
            && err.contains("ONEC_FORM_BUNDLE")
            && err.contains("EPF_TOOL_BUNDLE"),
        "{err}"
    );
    assert!(!out_no_bundle.exists());

    // --target + --platform — несовместимые режимы (exit 2), файл не создан.
    let out_conflict = dir.join("conflict.epf");
    let out = onec_form_tool(
        &[
            "build",
            source,
            "--target",
            "8.3.23",
            "--platform",
            "8.3.23",
            "-o",
            out_conflict.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(out.status.code(), Some(2), "{}", stderr_text(&out));
    let err = stderr_text(&out);
    assert!(
        err.contains("--target")
            && err.contains("--platform")
            && err.contains("взаимоисключающие")
            && err.contains("несовместимые"),
        "{err}"
    );
    assert!(!out_conflict.exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn manual_bundle_rejects_wrong_extension_and_magic_with_clear_error() {
    let dir = temp_dir("bundle-format");
    let source = fixture("Oracle449Nested.xml");
    let source = source.to_str().unwrap();
    let out = dir.join("out.epf");

    let wrong_ext = dir.join("bundle.epf");
    std::fs::copy(fixture("platform-8.3.20.v8fb"), &wrong_ext).unwrap();
    let result = onec_form_tool(
        &[
            "build",
            source,
            "--bundle",
            wrong_ext.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(result.status.code(), Some(1), "{}", stderr_text(&result));
    let err = stderr_text(&result);
    assert!(
        err.contains("ожидалось расширение .v8fb") && err.contains("V8FB"),
        "{err}"
    );
    assert!(!out.exists());

    // Файл с расширением .v8fb, но чужим magic.
    let bad_magic = dir.join("bad-magic.v8fb");
    let mut bytes = std::fs::read(fixture("platform-8.3.20.v8fb")).unwrap();
    bytes[..4].copy_from_slice(b"XXXX");
    std::fs::write(&bad_magic, &bytes).unwrap();
    let result = onec_form_tool(
        &[
            "build",
            source,
            "--bundle",
            bad_magic.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(result.status.code(), Some(1), "{}", stderr_text(&result));
    let err = stderr_text(&result);
    assert!(
        err.contains("неверный magic") && err.contains("ожидался V8FB") && err.contains(".v8fb"),
        "{err}"
    );
    assert!(!out.exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn target_and_platform_version_validation_duplicates_and_missing_values() {
    let dir = temp_dir("versions");
    let source = fixture("Oracle449Nested.xml");
    let source = source.to_str().unwrap();
    let bundle = fixture("platform-8.3.20.v8fb");
    let bundle = bundle.to_str().unwrap();

    // Отсутствие значения и дубли флага — usage exit 2.
    for args in [
        vec!["build", source, "--target"],
        vec!["build", source, "--platform"],
        vec!["build", source, "--target", "8.3.23", "--target", "8.3.23"],
        vec![
            "build",
            source,
            "--platform",
            "8.3.20",
            "--platform",
            "8.3.20",
        ],
        vec!["build", source, "--bundle", bundle, "--platform"],
    ] {
        let out = onec_form_tool(&args, None);
        assert_eq!(
            out.status.code(),
            Some(2),
            "{args:?}: {}",
            stderr_text(&out)
        );
    }

    // --platform: пустая/неканоническая версия отвергаются селектором (rc=1).
    for bad in ["", "8.03.20", "8.3.20."] {
        let out_path = dir.join("bad-platform.epf");
        let out = onec_form_tool(
            &[
                "build",
                source,
                "--bundle",
                bundle,
                "--platform",
                bad,
                "-o",
                out_path.to_str().unwrap(),
            ],
            None,
        );
        assert_eq!(out.status.code(), Some(1), "--platform {bad:?}");
        assert!(
            stderr_text(&out).contains("нет профиля"),
            "{bad:?}: {}",
            stderr_text(&out)
        );
        assert!(!out_path.exists());
    }

    // --target (авто-режим): пустая/неканоническая версия отвергаются до
    // кэша/сети (rc=1), файл и каталог кэша не создаются.
    for bad in ["", "   ", "8.03.20", "8.3.20.", "не-версия"] {
        let cache = dir.join(format!("cache-bad-{}", bad.len()));
        let out_path = dir.join("bad-target.epf");
        let out = onec_form_tool(
            &[
                "build",
                source,
                "--target",
                bad,
                "--cache-dir",
                cache.to_str().unwrap(),
                "-o",
                out_path.to_str().unwrap(),
            ],
            None,
        );
        assert_eq!(out.status.code(), Some(1), "--target {bad:?}");
        let err = stderr_text(&out);
        assert!(
            err.contains("--target") && err.contains("некорректн"),
            "--target {bad:?}: {err}"
        );
        assert!(!out_path.exists());
        assert!(
            !cache.exists(),
            "--target {bad:?}: кэш не должен создаваться"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bundle_env_sources_priority_and_fallback() {
    let dir = temp_dir("env");
    let source = fixture("Oracle449Nested.xml");
    let source = source.to_str().unwrap();
    let valid_bundle = fixture("platform-8.3.20.v8fb");
    let valid_bundle = valid_bundle.to_str().unwrap();
    let missing_bundle = dir.join("missing.v8fb");
    let missing_bundle = missing_bundle.to_str().unwrap();

    let out_new = dir.join("via-new-env.epf");
    let out = tool_with_env(
        &["build", source, "-o", out_new.to_str().unwrap()],
        &[
            ("ONEC_FORM_BUNDLE", Some(valid_bundle)),
            ("EPF_TOOL_BUNDLE", None),
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr_text(&out));

    let out_old = dir.join("via-old-env.epf");
    let out = tool_with_env(
        &["build", source, "-o", out_old.to_str().unwrap()],
        &[
            ("ONEC_FORM_BUNDLE", None),
            ("EPF_TOOL_BUNDLE", Some(valid_bundle)),
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr_text(&out));

    let out_priority_env = dir.join("new-wins.epf");
    let out = tool_with_env(
        &["build", source, "-o", out_priority_env.to_str().unwrap()],
        &[
            ("ONEC_FORM_BUNDLE", Some(valid_bundle)),
            ("EPF_TOOL_BUNDLE", Some(missing_bundle)),
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr_text(&out));

    let out_priority_cli = dir.join("cli-wins.epf");
    let out = tool_with_env(
        &[
            "build",
            source,
            "--bundle",
            valid_bundle,
            "-o",
            out_priority_cli.to_str().unwrap(),
        ],
        &[
            ("ONEC_FORM_BUNDLE", Some(missing_bundle)),
            ("EPF_TOOL_BUNDLE", Some(missing_bundle)),
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr_text(&out));

    for path in [&out_new, &out_old, &out_priority_env, &out_priority_cli] {
        assert!(
            onec_form_tool::container::read_container(&std::fs::read(path).unwrap()).is_ok(),
            "{}",
            path.display()
        );
    }

    // M2/M5: пустая/пробельная ONEC_FORM_BUNDLE считается незаданной —
    // срабатывает fallback на EPF_TOOL_BUNDLE.
    for (tag, empty_or_space) in [("empty", ""), ("spaces", "   \t  ")] {
        let out = dir.join(format!("fallback-{tag}.epf"));
        let result = tool_with_env(
            &["build", source, "-o", out.to_str().unwrap()],
            &[
                ("ONEC_FORM_BUNDLE", Some(empty_or_space)),
                ("EPF_TOOL_BUNDLE", Some(valid_bundle)),
            ],
        );
        assert_eq!(
            result.status.code(),
            Some(0),
            "ONEC_FORM_BUNDLE={empty_or_space:?}: {}",
            stderr_text(&result)
        );
        assert!(onec_form_tool::container::read_container(&std::fs::read(&out).unwrap()).is_ok());
    }

    // Пробелы вокруг пути в env обрезаются.
    let out_spaced = dir.join("spaced-env.epf");
    let spaced = format!("  {valid_bundle}  ");
    let result = tool_with_env(
        &["build", source, "-o", out_spaced.to_str().unwrap()],
        &[
            ("ONEC_FORM_BUNDLE", Some(&spaced)),
            ("EPF_TOOL_BUNDLE", None),
        ],
    );
    assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));

    // Fail-closed: невалидная непустая новая env не откатывается на старую.
    let out_fail_closed = dir.join("fail-closed.epf");
    let result = tool_with_env(
        &["build", source, "-o", out_fail_closed.to_str().unwrap()],
        &[
            ("ONEC_FORM_BUNDLE", Some(missing_bundle)),
            ("EPF_TOOL_BUNDLE", Some(valid_bundle)),
        ],
    );
    assert_eq!(result.status.code(), Some(1), "{}", stderr_text(&result));
    assert!(!out_fail_closed.exists());

    // Пробельная старая env тоже считается незаданной.
    let out_no_bundle = dir.join("spaces-only.epf");
    let result = tool_with_env(
        &["build", source, "-o", out_no_bundle.to_str().unwrap()],
        &[
            ("ONEC_FORM_BUNDLE", Some("  ")),
            ("EPF_TOOL_BUNDLE", Some("\t")),
        ],
    );
    assert_eq!(result.status.code(), Some(1), "{}", stderr_text(&result));
    assert!(stderr_text(&result).contains("ONEC_FORM_BUNDLE"));
    assert!(!out_no_bundle.exists());

    // Явно пустой/пробельный --bundle не подставляет env — ошибка rc=1.
    for (tag, empty_value) in [("empty-arg", ""), ("spaces-arg", "   ")] {
        let out = dir.join(format!("bundle-{tag}.epf"));
        let result = tool_with_env(
            &[
                "build",
                source,
                "--bundle",
                empty_value,
                "-o",
                out.to_str().unwrap(),
            ],
            &[
                ("ONEC_FORM_BUNDLE", Some(valid_bundle)),
                ("EPF_TOOL_BUNDLE", Some(valid_bundle)),
            ],
        );
        assert_eq!(
            result.status.code(),
            Some(1),
            "{tag}: {}",
            stderr_text(&result)
        );
        let err = stderr_text(&result);
        assert!(err.contains("пустой путь в --bundle"), "{tag}: {err}");
        assert!(!out.exists(), "{tag}");
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bundle_build_help_exits_zero_and_usage_errors_exit_two() {
    for arg in ["--help", "-h", "help"] {
        let out = bundle_build(&[arg]);
        assert_eq!(out.status.code(), Some(0), "{arg}");
        let help = stderr_text(&out);
        assert!(help.contains("Использование"), "{help}");
        assert!(help.contains("--only-851"), "{help}");
    }
    let out = bundle_build(&["--unknown"]);
    assert_eq!(out.status.code(), Some(2));
    let out = bundle_build(&["--out"]);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn bundle_build_is_deterministic_atomic_and_cleans_temp_on_errors() {
    let dir = temp_dir("bundle-build");
    let out_a = dir.join("a.v8fb");
    let out_b = dir.join("b.v8fb");
    let data = root().join("data");
    let catalog = root().join("tools/platform_logform_catalog.json");

    for out in [&out_a, &out_b] {
        let result = bundle_build(&[
            "--data",
            data.to_str().unwrap(),
            "--catalog",
            catalog.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ]);
        assert_eq!(result.status.code(), Some(0), "{}", stderr_text(&result));
        let stdout = String::from_utf8_lossy(&result.stdout);
        assert!(
            stdout.contains("каталог покрыт: 65 object_types, 2272 свойств"),
            "{stdout}"
        );
    }
    let bytes_a = std::fs::read(&out_a).unwrap();
    let bytes_b = std::fs::read(&out_b).unwrap();
    assert_eq!(
        bytes_a, bytes_b,
        "bundle-build должен быть детерминированным"
    );
    let fixture_bytes = std::fs::read(fixture("platform-8.3.20.v8fb")).unwrap();
    assert_eq!(
        bytes_a, fixture_bytes,
        "фикстура должна совпадать со сборкой"
    );
    let loaded = onec_form_tool::bundle::CompiledBundle::load_file(&out_a).unwrap();
    assert_eq!(loaded.profiles().unwrap().len(), 1);

    // Ошибка не портит существующий выход и не оставляет временных файлов.
    let existing = dir.join("existing.v8fb");
    std::fs::write(&existing, b"SENTINEL").unwrap();
    let missing_data = dir.join("missing-data");
    let result = bundle_build(&[
        "--data",
        missing_data.to_str().unwrap(),
        "--catalog",
        catalog.to_str().unwrap(),
        "--out",
        existing.to_str().unwrap(),
    ]);
    assert_eq!(result.status.code(), Some(1));
    assert_eq!(std::fs::read(&existing).unwrap(), b"SENTINEL");

    // Ошибка атомарного переименования (out — каталог) тоже чистит temp.
    let out_dir = dir.join("out-is-dir");
    std::fs::create_dir_all(&out_dir).unwrap();
    let result = bundle_build(&[
        "--data",
        data.to_str().unwrap(),
        "--catalog",
        catalog.to_str().unwrap(),
        "--out",
        out_dir.to_str().unwrap(),
    ]);
    assert_eq!(result.status.code(), Some(1));
    assert!(out_dir.is_dir());
    let leftovers: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".tmp-"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "остались временные файлы: {leftovers:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
