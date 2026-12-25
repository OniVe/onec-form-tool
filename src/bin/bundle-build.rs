//! Компилятор бинарного бандла платформы `.v8fb` v2 из `data/*`.
//!
//! Использование:
//!   bundle-build [--data data] [--catalog tools/platform_logform_catalog.json]
//!                [--out tests/fixtures/platform-8.3.20.v8fb]

use onec_form_tool::bundle::{self, CompiledBundle, ProfileSelector};
use std::path::PathBuf;

fn print_usage() {
    eprintln!(
        "Использование: bundle-build [--data <dir>] [--catalog <json>] [--out <file>] [--range | --range-85 | --only-85 | --only-851]"
    );
    eprintln!(
        "По умолчанию: --data data --catalog tools/platform_logform_catalog.json --out tests/fixtures/platform-8.3.20.v8fb"
    );
    eprintln!(
        "--range собирает диапазонный бандл >=8.3.20,<8.3.28 (8.3.20/4/49 + 8.3.21/4/49 + overlay 8.3.22 + 8.3.23/4/50 + overlay 8.3.27); по умолчанию --out profiles/platform-range-8.3.20-8.3.27.v8fb"
    );
    eprintln!(
        "--only-85 собирает отдельный бандл 8.5.4: >=8.5.4,<8.6, профиль 8.5.4/4/59/XML 2.22 (69/2939); по умолчанию --out profiles/platform-8.5.4.v8fb"
    );
    eprintln!(
        "--only-851 собирает отдельный бандл 8.5.1: >=8.5.1,<8.5.4, профиль 8.5.1/4/59/XML 2.21 (68/2859); по умолчанию --out profiles/platform-8.5.1.v8fb"
    );
    eprintln!(
        "--range-85 собирает combined-бандл >=8.3.20,<8.6 с профилями 8.5.1/4/59/XML 2.21 и 8.5.4/4/59/XML 2.22 (только тестовая фикстура); по умолчанию --out tests/fixtures/platform-range-8.3.20-8.5.v8fb"
    );
}

fn usage() -> ! {
    print_usage();
    std::process::exit(2);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if matches!(
        args.first().map(String::as_str),
        Some("-h" | "--help" | "help")
    ) {
        print_usage();
        return;
    }
    let mut data_dir = PathBuf::from("data");
    let mut catalog = PathBuf::from("tools/platform_logform_catalog.json");
    let mut out: Option<PathBuf> = None;
    let mut range_mode = false;
    let mut range_85_mode = false;
    let mut only_85_mode = false;
    let mut only_851_mode = false;
    let mut i = 0;
    while i < args.len() {
        let value = |i: &mut usize, flag: &str| -> String {
            *i += 1;
            args.get(*i).cloned().unwrap_or_else(|| {
                eprintln!("bundle-build: {flag}: нет значения");
                std::process::exit(2);
            })
        };
        match args[i].as_str() {
            "-h" | "--help" | "help" => {
                print_usage();
                return;
            }
            "--data" => data_dir = PathBuf::from(value(&mut i, "--data")),
            "--catalog" => catalog = PathBuf::from(value(&mut i, "--catalog")),
            "--out" => out = Some(PathBuf::from(value(&mut i, "--out"))),
            "--range" => range_mode = true,
            "--range-85" => range_85_mode = true,
            "--only-85" => only_85_mode = true,
            "--only-851" => only_851_mode = true,
            other => {
                eprintln!("bundle-build: неизвестный аргумент: {other}");
                usage();
            }
        }
        i += 1;
    }
    let out = out.unwrap_or_else(|| {
        if only_851_mode {
            PathBuf::from("profiles/platform-8.5.1.v8fb")
        } else if only_85_mode {
            PathBuf::from("profiles/platform-8.5.4.v8fb")
        } else if range_85_mode {
            PathBuf::from("tests/fixtures/platform-range-8.3.20-8.5.v8fb")
        } else if range_mode {
            PathBuf::from("profiles/platform-range-8.3.20-8.3.27.v8fb")
        } else {
            PathBuf::from("tests/fixtures/platform-8.3.20.v8fb")
        }
    });
    let modes = [range_mode, range_85_mode, only_85_mode, only_851_mode]
        .into_iter()
        .filter(|x| *x)
        .count();
    if modes > 1 {
        eprintln!("bundle-build: --range, --range-85, --only-85 и --only-851 взаимоисключающие");
        std::process::exit(2);
    }
    if let Err(e) = run(
        &data_dir,
        &catalog,
        &out,
        range_mode,
        range_85_mode,
        only_85_mode,
        only_851_mode,
    ) {
        eprintln!("bundle-build: {e}");
        std::process::exit(1);
    }
}

fn run(
    data_dir: &std::path::Path,
    catalog: &std::path::Path,
    out: &std::path::Path,
    range_mode: bool,
    range_85_mode: bool,
    only_85_mode: bool,
    only_851_mode: bool,
) -> Result<(), String> {
    let (bytes, coverage_text) = if only_85_mode {
        let catalog_dir = catalog
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."));
        let c85 = catalog_dir.join("platform_logform_catalog_85.json");
        let (bytes, cov) = bundle::compile_bundle_85_from_data(data_dir, &c85)?;
        (
            bytes,
            format!(
                "профиль 8.5.4: {} object_types / {} свойств",
                cov.object_types, cov.properties
            ),
        )
    } else if only_851_mode {
        let catalog_dir = catalog
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."));
        let c851 = catalog_dir.join("platform_logform_catalog_851.json");
        let (bytes, cov) = bundle::compile_bundle_851_from_data(data_dir, &c851)?;
        (
            bytes,
            format!(
                "профиль 8.5.1: {} object_types / {} свойств",
                cov.object_types, cov.properties
            ),
        )
    } else if range_85_mode {
        let catalog_dir = catalog
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."));
        let c8321 = catalog_dir.join("platform_logform_catalog_8321.json");
        let c8322 = catalog_dir.join("platform_logform_catalog_8322.json");
        let c8323 = catalog_dir.join("platform_logform_catalog_8323.json");
        let c8327 = catalog_dir.join("platform_logform_catalog_8327.json");
        let c851 = catalog_dir.join("platform_logform_catalog_851.json");
        let c85 = catalog_dir.join("platform_logform_catalog_85.json");
        let (bytes, cov) = bundle::compile_range_bundle_85_from_data(
            data_dir, catalog, &c8321, &c8322, &c8323, &c8327, &c851, &c85,
        )?;
        (
            bytes,
            format!(
                "диапазон 8.5: профилей {}, overlays {}; 8.3.20: {} / {}; 8.3.21: {} / {}; 8.3.22: {} / {}; 8.3.23: {} / {}; 8.3.27: {} / {}; 8.5.1: {} / {}; 8.5.4: {} / {}",
                cov.profiles,
                cov.overlays,
                cov.coverage_8320.object_types,
                cov.coverage_8320.properties,
                cov.coverage_8321.object_types,
                cov.coverage_8321.properties,
                cov.coverage_8322.object_types,
                cov.coverage_8322.properties,
                cov.coverage_8323.object_types,
                cov.coverage_8323.properties,
                cov.coverage_8327.object_types,
                cov.coverage_8327.properties,
                cov.coverage_851.object_types,
                cov.coverage_851.properties,
                cov.coverage_854.object_types,
                cov.coverage_854.properties
            ),
        )
    } else if range_mode {
        let catalog_dir = catalog
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."));
        let c8321 = catalog_dir.join("platform_logform_catalog_8321.json");
        let c8322 = catalog_dir.join("platform_logform_catalog_8322.json");
        let c8323 = catalog_dir.join("platform_logform_catalog_8323.json");
        let c8327 = catalog_dir.join("platform_logform_catalog_8327.json");
        let (bytes, cov) = bundle::compile_range_bundle_from_data(
            data_dir, catalog, &c8321, &c8322, &c8323, &c8327,
        )?;
        (
            bytes,
            format!(
                "диапазон: профилей {}, overlays {}; 8.3.20: {} object_types / {} свойств; 8.3.21: {} / {}; 8.3.22: {} / {}; 8.3.23: {} / {}; 8.3.27: {} / {}",
                cov.profiles,
                cov.overlays,
                cov.coverage_8320.object_types,
                cov.coverage_8320.properties,
                cov.coverage_8321.object_types,
                cov.coverage_8321.properties,
                cov.coverage_8322.object_types,
                cov.coverage_8322.properties,
                cov.coverage_8323.object_types,
                cov.coverage_8323.properties,
                cov.coverage_8327.object_types,
                cov.coverage_8327.properties
            ),
        )
    } else {
        let (bytes, coverage) = bundle::compile_bundle_from_data(data_dir, catalog)?;
        (
            bytes,
            format!(
                "каталог покрыт: {} object_types, {} свойств",
                coverage.object_types, coverage.properties
            ),
        )
    };
    let parent = out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;

    // Пишем во временный файл в том же каталоге и атомарно переименовываем
    // только после проверки SHA-256 и полного декодирования. Ошибка не портит
    // существующий выходной файл.
    let file_name = out
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("bundle.v8fb");
    let pid = std::process::id();
    let mut attempt = 0u32;
    let tmp_path = loop {
        let candidate = parent.join(format!(".{file_name}.tmp-{pid}-{attempt}"));
        if !candidate.exists() {
            break candidate;
        }
        attempt += 1;
        if attempt > 1000 {
            return Err(format!(
                "{}: не удалось подобрать временное имя файла",
                out.display()
            ));
        }
    };

    let verified = (|| -> Result<(CompiledBundle, usize, String), String> {
        std::fs::write(&tmp_path, &bytes).map_err(|e| format!("{}: {e}", tmp_path.display()))?;
        let written =
            std::fs::read(&tmp_path).map_err(|e| format!("{}: {e}", tmp_path.display()))?;
        let file_sha = bundle::sha256_hex(&written);
        if file_sha != bundle::sha256_hex(&bytes) {
            return Err(format!(
                "{}: SHA-256 записанного файла не совпадает",
                tmp_path.display()
            ));
        }
        let loaded = CompiledBundle::load_file(&tmp_path)?;
        if only_85_mode {
            for platform in ["8.5.4", "8.5.4.2072"] {
                let profile = loaded.resolve(&ProfileSelector::new().platform(platform))?;
                if profile.id != "platform-8.5.4" {
                    return Err(
                        "bundle-build: бандл --only-85 разрешился не в platform-8.5.4".into(),
                    );
                }
            }
            for platform in ["8.3.20", "8.3.27", "8.5.1", "8.6"] {
                if loaded
                    .resolve(&ProfileSelector::new().platform(platform))
                    .is_ok()
                {
                    return Err(format!(
                        "bundle-build: бандл --only-85 не должен содержать профиль {platform}"
                    ));
                }
            }
        } else if only_851_mode {
            for platform in ["8.5.1", "8.5.2", "8.5.3"] {
                let profile = loaded.resolve(&ProfileSelector::new().platform(platform))?;
                if profile.id != "platform-8.5.1" {
                    return Err(
                        "bundle-build: бандл --only-851 разрешился не в platform-8.5.1".into(),
                    );
                }
            }
            for platform in ["8.3.20", "8.3.27", "8.5", "8.5.4", "8.6"] {
                if loaded
                    .resolve(&ProfileSelector::new().platform(platform))
                    .is_ok()
                {
                    return Err(format!(
                        "bundle-build: бандл --only-851 не должен содержать профиль {platform}"
                    ));
                }
            }
        } else if range_85_mode || range_mode {
            for platform in ["8.3.20", "8.3.21", "8.3.22", "8.3.23", "8.3.27"] {
                loaded.resolve(&ProfileSelector::new().platform(platform))?;
            }
            if range_85_mode {
                loaded.resolve(&ProfileSelector::new().platform("8.5.1"))?;
                loaded.resolve(&ProfileSelector::new().platform("8.5.4.2072"))?;
            }
        } else {
            loaded.resolve(&ProfileSelector::default())?;
        }
        let len = written.len();
        Ok((loaded, len, file_sha))
    })();

    let (loaded, written_len, file_sha) = match verified {
        Ok(v) => v,
        Err(e) => {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(e);
        }
    };
    if let Err(e) = std::fs::rename(&tmp_path, out) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!(
            "{}: не удалось атомарно переименовать {}: {e}",
            out.display(),
            tmp_path.display()
        ));
    }

    println!("bundle-build: {coverage_text}");
    if only_85_mode || only_851_mode {
        let platform = if only_851_mode { "8.5.1" } else { "8.5.4" };
        let profile = loaded.resolve(&ProfileSelector::new().platform(platform))?;
        println!(
            "bundle-build: профиль {} (platform {}, format {}, XML {}, версия {}, overlays {:?})",
            profile.id,
            profile.platform,
            profile.format,
            profile.xml_schema,
            profile.layout.platform_version,
            profile.overlays
        );
    } else if range_85_mode || range_mode {
        let platforms: &[&str] = if range_85_mode {
            &[
                "8.3.20", "8.3.21", "8.3.22", "8.3.23", "8.3.27", "8.5.1", "8.5.4",
            ]
        } else {
            &["8.3.20", "8.3.21", "8.3.22", "8.3.23", "8.3.27"]
        };
        for platform in platforms {
            let profile = loaded.resolve(&ProfileSelector::new().platform(*platform))?;
            println!(
                "bundle-build: профиль {} (platform {}, format {}, XML {}, версия {}, overlays {:?})",
                profile.id,
                profile.platform,
                profile.format,
                profile.xml_schema,
                profile.layout.platform_version,
                profile.overlays
            );
        }
    } else {
        let profile = loaded.resolve(&ProfileSelector::default())?;
        println!(
            "bundle-build: профиль {} (platform {}, format {}, XML {}, версия {})",
            profile.id,
            profile.platform,
            profile.format,
            profile.xml_schema,
            profile.layout.platform_version
        );
    }
    println!(
        "bundle-build: секций {}, overlays {}, payload sha256 {}",
        loaded.section_count(),
        loaded.overlay_count(),
        loaded.payload_sha256_hex()
    );
    println!("bundle-build: file sha256 {file_sha}");
    println!(
        "bundle-build: записано {} ({} байт)",
        out.display(),
        written_len
    );
    Ok(())
}
