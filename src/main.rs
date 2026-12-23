use onec_form_tool::auto_bundle::{self, AutoOptions, DEFAULT_BUNDLE_URL};
use onec_form_tool::bundle::{self, ProfileSelector};
use onec_form_tool::epf;

use std::path::Path;
use std::path::PathBuf;

fn print_usage() {
    eprintln!(
        "onec-form-tool — сборка внешних обработок (.epf) и отчётов (.erf) 1С из исходников Designer XML."
    );
    eprintln!(
        "Использование: onec-form-tool build <src/epf/Имя.xml | Имя> [--target <версия>] [--bundle <platform.v8fb>] [--platform <версия>] [--format <4/49|4/50|4/59>] [--xml <2.13|2.14|2.15|2.16|2.20|2.22>] [--compat <версия>] [-o|--output <build/Имя.epf>] [--config <src/cf>] [--bundle-url <URL>] [--cache-dir <dir>] [--offline] [--refresh]"
    );
    eprintln!("Режимы:");
    eprintln!(
        "  --target <версия> — авто-режим: сам выбирает единственный подходящий .v8fb под целевую платформу по манифесту bundles.json (например 8.3.23 → platform-range-8.3.20-8.3.27.v8fb, 8.5.4 → platform-8.5.4.v8fb), проверяет sha256 в кэше и при необходимости скачивает бандл."
    );
    eprintln!(
        "    С --target допустимы --format/--xml/--compat (уточняют профиль в выбранном бандле), -o/--config и флаги авто-режима."
    );
    eprintln!(
        "    С --target НЕсовместимы --bundle, --platform и непустые ONEC_FORM_BUNDLE/EPF_TOOL_BUNDLE (env в авто-режиме не используется; уберите env или используйте --platform)."
    );
    eprintln!(
        "  --platform <версия> — ручной режим: выбор профиля из локального бандла; требует --bundle или ONEC_FORM_BUNDLE/EPF_TOOL_BUNDLE; сеть и авто-скачивание никогда не используются."
    );
    eprintln!(
        "  --bundle <platform.v8fb> без --target/--platform — ручной режим, профиль по умолчанию."
    );
    eprintln!("Параметры авто-режима (только с --target):");
    eprintln!(
        "  --bundle-url <URL> — база с bundles.json и .v8fb: http(s)://, file:// или локальный каталог; по умолчанию {DEFAULT_BUNDLE_URL}"
    );
    eprintln!(
        "    Дефолтный URL заработает после публикации релиза: репозиторий https://github.com/OniVe/onec-form-tool пока локальный и не опубликован; до публикации укажите свой --bundle-url (локальный каталог, file:// или HTTP)."
    );
    eprintln!(
        "  --cache-dir <dir> — каталог кэша; по умолчанию Windows: %LOCALAPPDATA%\\onec-form-tool\\bundles, Unix: $XDG_CACHE_HOME/onec-form-tool/bundles или $HOME/.cache/onec-form-tool/bundles"
    );
    eprintln!("  --offline — только локальный кэш, сеть запрещена (без кэша — понятная ошибка)");
    eprintln!("  --refresh — перекачать манифест и бандл, игнорируя кэш (несовместим с --offline)");
    eprintln!(
        "Ручной режим: бандл задаётся в порядке приоритета --bundle > ONEC_FORM_BUNDLE > EPF_TOOL_BUNDLE (устаревшая, fallback); пустые/пробельные значения env считаются незаданными."
    );
    eprintln!(
        "Без --target/--bundle/ONEC_FORM_BUNDLE/EPF_TOOL_BUNDLE сборка невозможна: встроенных данных платформы нет."
    );
    eprintln!(
        "Уточнение профиля (в обоих режимах): --format <4/49|4/50|4/59> --xml <2.13|2.14|2.15|2.16|2.20|2.22> --compat <версия>."
    );
    eprintln!(
        "По умолчанию результат пишется в build/<Имя>.epf (-o/--output <файл> переопределяет)."
    );
    eprintln!(
        "Каталог конфигурации --config <src/cf> нужен только для DynamicList и ссылок на метаданные."
    );
}

fn usage() -> ! {
    print_usage();
    std::process::exit(2);
}

fn fail(message: impl std::fmt::Display) -> ! {
    eprintln!("onec-form-tool: {message}");
    std::process::exit(1);
}

fn conflict(message: impl std::fmt::Display) -> ! {
    eprintln!("onec-form-tool: {message}");
    std::process::exit(2);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("-h" | "--help") => {
            print_usage();
            return;
        }
        Some("help") if args.len() == 1 => {
            print_usage();
            return;
        }
        _ => {}
    }
    let Some((cmd, rest)) = args.split_first() else {
        usage();
    };
    if cmd != "build" {
        usage();
    }
    let mut source_arg: Option<&str> = None;
    let mut output_arg: Option<&str> = None;
    let mut config_arg: Option<&str> = None;
    let mut bundle_arg: Option<&str> = None;
    let mut target_arg: Option<&str> = None;
    let mut platform_arg: Option<&str> = None;
    let mut format_arg: Option<&str> = None;
    let mut xml_arg: Option<&str> = None;
    let mut compat_arg: Option<&str> = None;
    let mut bundle_url_arg: Option<&str> = None;
    let mut cache_dir_arg: Option<&str> = None;
    let mut offline = false;
    let mut refresh = false;
    let mut i = 0;
    macro_rules! take_value {
        ($slot:expr) => {{
            i += 1;
            let Some(v) = rest.get(i) else {
                usage();
            };
            if $slot.replace(v.as_str()).is_some() {
                usage();
            }
        }};
    }
    while i < rest.len() {
        match rest[i].as_str() {
            "-h" | "--help" => {
                print_usage();
                return;
            }
            "-o" | "--output" => take_value!(output_arg),
            "--config" => take_value!(config_arg),
            "--bundle" => take_value!(bundle_arg),
            "--target" => take_value!(target_arg),
            "--platform" => take_value!(platform_arg),
            "--format" => take_value!(format_arg),
            "--xml" => take_value!(xml_arg),
            "--compat" => take_value!(compat_arg),
            "--bundle-url" => take_value!(bundle_url_arg),
            "--cache-dir" => take_value!(cache_dir_arg),
            "--offline" => {
                if offline {
                    usage();
                }
                offline = true;
            }
            "--refresh" => {
                if refresh {
                    usage();
                }
                refresh = true;
            }
            a if a.starts_with('-') => usage(),
            a => {
                if source_arg.replace(a).is_some() {
                    usage();
                }
            }
        }
        i += 1;
    }
    let Some(source_arg) = source_arg else {
        usage();
    };

    let target_mode = target_arg.is_some();
    if target_mode && platform_arg.is_some() {
        conflict(
            "флаги --target и --platform — несовместимые (взаимоисключающие) режимы: --target — авто-режим, --platform — ручной режим; используйте что-то одно",
        );
    }
    if target_mode && bundle_arg.is_some() {
        conflict(
            "--target (авто-режим) несовместим с --bundle (ручной режим): уберите --bundle для авто-выбора или используйте ручной режим --platform <версия> --bundle <file>",
        );
    }
    if target_mode {
        let env_names: Vec<&str> = ["ONEC_FORM_BUNDLE", "EPF_TOOL_BUNDLE"]
            .into_iter()
            .filter(|name| env_bundle_value(name).is_some())
            .collect();
        if !env_names.is_empty() {
            conflict(format!(
                "--target (авто-режим) несовместим с непустыми переменными окружения {} (смешение авто/ручного режимов): уберите env или используйте --platform <версия> --bundle <file>",
                env_names.join(", ")
            ));
        }
    }
    if !target_mode {
        let auto_flags = [
            ("--bundle-url", bundle_url_arg.is_some()),
            ("--cache-dir", cache_dir_arg.is_some()),
            ("--offline", offline),
            ("--refresh", refresh),
        ];
        let used: Vec<&str> = auto_flags
            .into_iter()
            .filter(|(_, used)| *used)
            .map(|(name, _)| name)
            .collect();
        if !used.is_empty() {
            conflict(format!(
                "флаги авто-режима {} допустимы только с --target; ручной режим (--bundle/ONEC_FORM_BUNDLE/EPF_TOOL_BUNDLE) сеть не использует",
                used.join(", ")
            ));
        }
    }
    if target_mode && offline && refresh {
        conflict(
            "несовместимые флаги --offline и --refresh: --offline запрещает сеть, --refresh требует перекачать манифест и бандл",
        );
    }

    let source = resolve_source(source_arg);
    let stem = source
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(source_arg);
    let output = match output_arg {
        Some(p) => PathBuf::from(p),
        None => Path::new("build").join(format!("{stem}.epf")),
    };

    let (selector_platform, bundle_path) = if let Some(target_raw) = target_arg {
        let cache_dir = match cache_dir_arg {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    fail("пустой путь в --cache-dir");
                }
                PathBuf::from(trimmed)
            }
            None => match auto_bundle::default_cache_dir() {
                Ok(dir) => dir,
                Err(e) => fail(e),
            },
        };
        let (bundle_url, bundle_url_explicit) = match bundle_url_arg {
            Some(raw) => {
                let trimmed = raw.trim();
                // В --offline URL не разбирается и не используется (кроме
                // текста ошибки при отсутствии кэша), поэтому пустое значение
                // допустимо; вне --offline это ошибка.
                if trimmed.is_empty() && !offline {
                    fail("пустой --bundle-url");
                }
                (trimmed, true)
            }
            None => (DEFAULT_BUNDLE_URL, false),
        };
        let options = AutoOptions {
            target: target_raw,
            bundle_url,
            bundle_url_explicit,
            cache_dir: &cache_dir,
            offline,
            refresh,
        };
        let path = match auto_bundle::ensure_bundle(&options) {
            Ok(path) => path,
            Err(e) => fail(e),
        };
        (Some(target_raw.trim().to_string()), path)
    } else {
        let path = match resolve_manual_bundle(bundle_arg) {
            Ok(path) => path,
            Err(e) => fail(e),
        };
        (platform_arg.map(str::to_string), path)
    };

    let bundle = match bundle::load_process(&bundle_path) {
        Ok(b) => b,
        Err(e) => fail(e),
    };
    let selector = ProfileSelector {
        platform: selector_platform,
        format: format_arg.map(str::to_string),
        xml_schema: xml_arg.map(str::to_string),
        compat: compat_arg.map(str::to_string),
    };
    let profile = match bundle.resolve(&selector) {
        Ok(p) => p,
        Err(e) => fail(e),
    };
    if let Err(e) = epf::build_epf_with_config(&source, &output, config_arg.map(Path::new), profile)
    {
        fail(e);
    }
    println!("onec-form-tool: собрано {}", output.display());
}

fn resolve_manual_bundle(bundle_arg: Option<&str>) -> Result<PathBuf, String> {
    if let Some(raw) = bundle_arg {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(
                "пустой путь в --bundle: значение флага не может быть пустым (env-переменные при явно заданном --bundle не подставляются)"
                    .into(),
            );
        }
        let path = PathBuf::from(trimmed);
        validate_bundle_extension(&path)?;
        return Ok(path);
    }
    if let Some(path) = bundle_from_env() {
        validate_bundle_extension(&path)?;
        return Ok(path);
    }
    Err(
        "не задан бандл платформы: укажите --bundle <file.v8fb> или переменную окружения ONEC_FORM_BUNDLE (устаревшая EPF_TOOL_BUNDLE поддерживается как fallback), либо используйте --target <версия> для авто-загрузки; встроенных данных платформы нет"
            .into(),
    )
}

fn validate_bundle_extension(path: &Path) -> Result<(), String> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    if !ext.eq_ignore_ascii_case("v8fb") {
        return Err(format!(
            "бандл '{}': ожидалось расширение .v8fb (формат V8FB)",
            path.display()
        ));
    }
    Ok(())
}

/// Непустое (после trim) значение env как путь; пустое/пробельное — незадано.
fn env_bundle_value(name: &str) -> Option<PathBuf> {
    let raw = std::env::var_os(name)?;
    match raw.to_str() {
        Some(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(PathBuf::from(trimmed))
            }
        }
        None => Some(PathBuf::from(raw)),
    }
}

/// Приоритет ONEC_FORM_BUNDLE > EPF_TOOL_BUNDLE. Невалидный непустой
/// ONEC_FORM_BUNDLE не откатывается на старую переменную (fail-closed).
fn bundle_from_env() -> Option<PathBuf> {
    ["ONEC_FORM_BUNDLE", "EPF_TOOL_BUNDLE"]
        .into_iter()
        .find_map(env_bundle_value)
}

fn resolve_source(arg: &str) -> PathBuf {
    let direct = PathBuf::from(arg);
    if direct.is_file() || arg.ends_with(".xml") || arg.contains(['/', '\\']) {
        return direct;
    }
    let candidate = Path::new("src").join("epf").join(format!("{arg}.xml"));
    if candidate.is_file() {
        candidate
    } else {
        direct
    }
}
