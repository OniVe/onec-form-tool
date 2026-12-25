use onec_form_tool::auto_bundle::DEFAULT_BUNDLE_URL;
use onec_form_tool::build_api::{self, BuildErrorKind, BuildRequest};

fn print_usage() {
    eprintln!(
        "onec-form-tool — сборка внешних обработок (.epf) и отчётов (.erf) 1С из исходников Designer XML."
    );
    eprintln!(
        "Использование: onec-form-tool build <src/epf/Имя.xml | Имя> [--target <версия>] [--bundle <platform.v8fb>] [--platform <версия>] [--format <4/49|4/50|4/59>] [--xml <2.13|2.14|2.15|2.16|2.20|2.21|2.22>] [--compat <версия>] [-o|--output <build/Имя.epf>] [--config <src/cf>] [--bundle-url <URL>] [--cache-dir <dir>] [--offline] [--refresh]"
    );
    eprintln!(
        "  onec-form-tool mcp [--help] — запустить MCP-сервер по stdio (JSON-RPC; stdout — только протокол, диагностика в stderr)."
    );
    eprintln!(
        "    Инструменты MCP: build (сборка .epf/.erf, параметры как у команды build), platforms (поддерживаемые платформы, бандлы, форматы и умолчания), inspect_bundle (профили локального .v8fb)."
    );
    eprintln!("Режимы:");
    eprintln!(
        "  --target <версия> — авто-режим: сам выбирает единственный подходящий .v8fb под целевую платформу по манифесту bundles.json (например 8.3.23 → platform-range-8.3.20-8.3.27.v8fb, 8.5.1 → platform-8.5.1.v8fb, 8.5.4 → platform-8.5.4.v8fb), проверяет sha256 в кэше и при необходимости скачивает бандл."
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
        "    Дефолтный URL — {DEFAULT_BUNDLE_URL}; для локального источника используйте --bundle-url (без --offline), --offline — только с уже наполненным кэшем."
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
        "Уточнение профиля (в обоих режимах): --format <4/49|4/50|4/59> --xml <2.13|2.14|2.15|2.16|2.20|2.21|2.22> --compat <версия>."
    );
    eprintln!(
        "По умолчанию результат пишется в build/<Имя>.epf (-o/--output <файл> переопределяет)."
    );
    eprintln!(
        "  -o/--output не должен совпадать с исходником, бандлом или файлом --config и находиться внутри каталога --config или каталога кэша авто-режима (bundles.json, .source, .v8fb): такая команда отклоняется до записи (код 1)."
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
    if cmd == "mcp" {
        if let Some(arg) = rest.iter().next() {
            match arg.as_str() {
                "-h" | "--help" => {
                    print_usage();
                    return;
                }
                _ => usage(),
            }
        }
        let runtime = match tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime,
            Err(e) => fail(format!("не удалось запустить runtime MCP: {e}")),
        };
        if let Err(e) = runtime.block_on(onec_form_tool::mcp::run_stdio()) {
            fail(e);
        }
        return;
    }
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

    let request = BuildRequest {
        source: source_arg.to_string(),
        target: target_arg.map(str::to_string),
        platform: platform_arg.map(str::to_string),
        bundle: bundle_arg.map(str::to_string),
        bundle_url: bundle_url_arg.map(str::to_string),
        cache_dir: cache_dir_arg.map(str::to_string),
        offline,
        refresh,
        format: format_arg.map(str::to_string),
        xml: xml_arg.map(str::to_string),
        compat: compat_arg.map(str::to_string),
        output: output_arg.map(str::to_string),
        config: config_arg.map(str::to_string),
    };
    match build_api::execute(&request) {
        Ok(result) => println!("onec-form-tool: собрано {}", result.output.display()),
        Err(error) => match error.kind {
            BuildErrorKind::Conflict => conflict(error.message),
            BuildErrorKind::Failure => fail(error.message),
        },
    }
}
