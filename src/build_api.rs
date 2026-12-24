//! Общая логика сборки EPF/ERF для CLI и MCP-сервера.
//!
//! Здесь сосредоточены выбор режима (авто `target` / ручной `bundle`/env),
//! проверки конфликтов, загрузка бандла, выбор профиля и собственно сборка.
//! Ошибки разделены на конфликты режимов/аргументов и ошибки сборки, чтобы
//! CLI мог сохранить коды возврата 2/1, а MCP — вернуть tool error.

use crate::auto_bundle::{self, AutoOptions, DEFAULT_BUNDLE_URL};
use crate::bundle::{self, PlatformProfile, ProfileSelector};
use crate::epf;

use std::path::{Path, PathBuf};

/// Параметры сборки (общие для CLI и MCP).
#[derive(Debug, Clone, Default)]
pub struct BuildRequest {
    pub source: String,
    pub target: Option<String>,
    pub platform: Option<String>,
    pub bundle: Option<String>,
    pub bundle_url: Option<String>,
    pub cache_dir: Option<String>,
    pub offline: bool,
    pub refresh: bool,
    pub format: Option<String>,
    pub xml: Option<String>,
    pub compat: Option<String>,
    pub output: Option<String>,
    pub config: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildErrorKind {
    /// Несовместимые режимы/флаги (в CLI — код 2).
    Conflict,
    /// Ошибка сборки, ввода-вывода или селектора (в CLI — код 1).
    Failure,
}

#[derive(Debug, Clone)]
pub struct BuildError {
    pub kind: BuildErrorKind,
    pub message: String,
}

impl BuildError {
    fn conflict(message: impl Into<String>) -> Self {
        Self {
            kind: BuildErrorKind::Conflict,
            message: message.into(),
        }
    }

    fn failure(message: impl Into<String>) -> Self {
        Self {
            kind: BuildErrorKind::Failure,
            message: message.into(),
        }
    }
}

/// Краткая сводка выбранного профиля (без тяжёлых таблиц).
#[derive(Debug, Clone)]
pub struct ProfileSummary {
    pub id: String,
    pub platform: String,
    pub platform_range: String,
    pub format: String,
    pub xml_schema: String,
    pub compat: Vec<String>,
    pub overlays: Vec<String>,
    pub binary_version_major: i64,
    pub binary_version_minor: i64,
    pub platform_version: String,
    pub platform_version_patch: String,
    pub form_format: u32,
    pub form_layout: u32,
}

impl ProfileSummary {
    pub fn from_profile(profile: &PlatformProfile) -> Self {
        Self {
            id: profile.id.clone(),
            platform: profile.platform.clone(),
            platform_range: profile.platform_range.clone(),
            format: profile.format.clone(),
            xml_schema: profile.xml_schema.clone(),
            compat: profile.compat.clone(),
            overlays: profile.overlays.clone(),
            binary_version_major: profile.layout.binary_version_major,
            binary_version_minor: profile.layout.binary_version_minor,
            platform_version: profile.layout.platform_version.clone(),
            platform_version_patch: profile.layout.platform_version_patch.clone(),
            form_format: profile.layout.form_format,
            form_layout: profile.layout.form_layout,
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "id": self.id,
            "platform": self.platform,
            "platform_range": self.platform_range,
            "format": self.format,
            "xml_schema": self.xml_schema,
            "compat": self.compat,
            "overlays": self.overlays,
            "layout": {
                "binary_version_major": self.binary_version_major,
                "binary_version_minor": self.binary_version_minor,
                "platform_version": self.platform_version,
                "platform_version_patch": self.platform_version_patch,
                "form_format": self.form_format,
                "form_layout": self.form_layout,
            },
        })
    }
}

/// Результат успешной сборки.
#[derive(Debug, Clone)]
pub struct BuildResult {
    pub source: PathBuf,
    pub output: PathBuf,
    pub bytes: u64,
    pub bundle: PathBuf,
    pub profile: ProfileSummary,
}

/// Выполняет сборку по запросу. Не печатает в stdout/stderr и не завершает
/// процесс: все ошибки возвращаются как `BuildError`.
pub fn execute(request: &BuildRequest) -> Result<BuildResult, BuildError> {
    let target_mode = request.target.is_some();
    if target_mode && request.platform.is_some() {
        return Err(BuildError::conflict(
            "флаги --target и --platform — несовместимые (взаимоисключающие) режимы: --target — авто-режим, --platform — ручной режим; используйте что-то одно",
        ));
    }
    if target_mode && request.bundle.is_some() {
        return Err(BuildError::conflict(
            "--target (авто-режим) несовместим с --bundle (ручной режим): уберите --bundle для авто-выбора или используйте ручной режим --platform <версия> --bundle <file>",
        ));
    }
    if target_mode {
        let env_names: Vec<&str> = ["ONEC_FORM_BUNDLE", "EPF_TOOL_BUNDLE"]
            .into_iter()
            .filter(|name| env_bundle_value(name).is_some())
            .collect();
        if !env_names.is_empty() {
            return Err(BuildError::conflict(format!(
                "--target (авто-режим) несовместим с непустыми переменными окружения {} (смешение авто/ручного режимов): уберите env или используйте --platform <версия> --bundle <file>",
                env_names.join(", ")
            )));
        }
    }
    if !target_mode {
        let auto_flags = [
            ("--bundle-url", request.bundle_url.is_some()),
            ("--cache-dir", request.cache_dir.is_some()),
            ("--offline", request.offline),
            ("--refresh", request.refresh),
        ];
        let used: Vec<&str> = auto_flags
            .into_iter()
            .filter(|(_, used)| *used)
            .map(|(name, _)| name)
            .collect();
        if !used.is_empty() {
            return Err(BuildError::conflict(format!(
                "флаги авто-режима {} допустимы только с --target; ручной режим (--bundle/ONEC_FORM_BUNDLE/EPF_TOOL_BUNDLE) сеть не использует",
                used.join(", ")
            )));
        }
    }
    if target_mode && request.offline && request.refresh {
        return Err(BuildError::conflict(
            "несовместимые флаги --offline и --refresh: --offline запрещает сеть, --refresh требует перекачать манифест и бандл",
        ));
    }

    let source = resolve_source(&request.source);
    let stem = source
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&request.source);
    let output = match &request.output {
        Some(p) => PathBuf::from(p),
        None => Path::new("build").join(format!("{stem}.epf")),
    };
    if same_path(&source, &output) {
        return Err(BuildError::failure(format!(
            "output '{}' совпадает с исходником '{}': перезапись исходного файла запрещена",
            output.display(),
            source.display()
        )));
    }
    let source_dir = source_base_dir(&source, stem);
    if same_or_inside_path(&output, &source_dir) {
        return Err(BuildError::failure(format!(
            "output '{}' находится внутри каталога исходника '{}' (Forms/.../Form.xml, Form.xml, Module.bsl, Ext/ObjectModule.bsl): запись результата в каталог исходника запрещена",
            output.display(),
            source_dir.display()
        )));
    }
    if let Some(config_raw) = request.config.as_deref()
        && !config_raw.trim().is_empty()
    {
        let config_path = Path::new(config_raw);
        if config_path.is_dir() {
            if same_or_inside_path(&output, config_path) {
                return Err(BuildError::failure(format!(
                    "output '{}' находится внутри каталога конфигурации '{}': запись результата в каталог --config запрещена",
                    output.display(),
                    config_path.display()
                )));
            }
        } else if same_path(&output, config_path) {
            return Err(BuildError::failure(format!(
                "output '{}' совпадает с файлом конфигурации '{}': перезапись запрещена",
                output.display(),
                config_path.display()
            )));
        }
    }

    let (selector_platform, bundle_path) = if let Some(target_raw) = request.target.as_deref() {
        let cache_dir = match &request.cache_dir {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err(BuildError::failure("пустой путь в --cache-dir"));
                }
                PathBuf::from(trimmed)
            }
            None => auto_bundle::default_cache_dir().map_err(BuildError::failure)?,
        };
        if same_or_inside_path(&output, &cache_dir) {
            return Err(BuildError::failure(format!(
                "output '{}' находится внутри каталога кэша авто-режима '{}' (или совпадает с ним): запись результата в кэш запрещена (там хранятся bundles.json, .source и .v8fb)",
                output.display(),
                cache_dir.display()
            )));
        }
        let (bundle_url, bundle_url_explicit) = match &request.bundle_url {
            Some(raw) => {
                let trimmed = raw.trim();
                // В --offline URL не разбирается и не используется (кроме
                // текста ошибки при отсутствии кэша), поэтому пустое значение
                // допустимо; вне --offline это ошибка.
                if trimmed.is_empty() && !request.offline {
                    return Err(BuildError::failure("пустой --bundle-url"));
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
            offline: request.offline,
            refresh: request.refresh,
        };
        let path = auto_bundle::ensure_bundle(&options).map_err(BuildError::failure)?;
        (Some(target_raw.trim().to_string()), path)
    } else {
        let path = resolve_manual_bundle(request.bundle.as_deref()).map_err(BuildError::failure)?;
        (request.platform.clone(), path)
    };
    if same_path(&output, &bundle_path) {
        return Err(BuildError::failure(format!(
            "output '{}' совпадает с файлом бандла '{}': перезапись бандла запрещена",
            output.display(),
            bundle_path.display()
        )));
    }

    let bundle = bundle::load_process(&bundle_path).map_err(BuildError::failure)?;
    let selector = ProfileSelector {
        platform: selector_platform,
        format: request.format.clone(),
        xml_schema: request.xml.clone(),
        compat: request.compat.clone(),
    };
    let profile = bundle.resolve(&selector).map_err(BuildError::failure)?;
    epf::build_epf_with_config(
        &source,
        &output,
        request.config.as_deref().map(Path::new),
        profile,
    )
    .map_err(BuildError::failure)?;
    let bytes = std::fs::metadata(&output)
        .map_err(|e| BuildError::failure(format!("{}: {e}", output.display())))?
        .len();
    let profile = ProfileSummary::from_profile(profile);
    Ok(BuildResult {
        source,
        output,
        bytes,
        bundle: bundle_path,
        profile,
    })
}

/// Ручной бандл: явный путь > `ONEC_FORM_BUNDLE` > `EPF_TOOL_BUNDLE`
/// (устаревшее имя, fallback). Невалидный непустой `ONEC_FORM_BUNDLE` не
/// откатывается на старую переменную (fail-closed).
pub fn resolve_manual_bundle(bundle_arg: Option<&str>) -> Result<PathBuf, String> {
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

pub fn validate_bundle_extension(path: &Path) -> Result<(), String> {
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

/// Приоритет ONEC_FORM_BUNDLE > EPF_TOOL_BUNDLE.
fn bundle_from_env() -> Option<PathBuf> {
    ["ONEC_FORM_BUNDLE", "EPF_TOOL_BUNDLE"]
        .into_iter()
        .find_map(env_bundle_value)
}

pub fn resolve_source(arg: &str) -> PathBuf {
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

/// Каталог исходника `<source parent>/<stem>/` (Forms/*.xml, Form.xml,
/// Module.bsl, Ext/ObjectModule.bsl) — его содержимое перезаписывать нельзя.
fn source_base_dir(source: &Path, stem: &str) -> PathBuf {
    match source.parent() {
        Some(parent) => parent.join(stem),
        None => PathBuf::from(stem),
    }
}

fn normalize_path_for_compare(path: &Path) -> PathBuf {
    auto_bundle::normalize_path_for_compare(path)
}

/// Сравнение путей с канонизацией/лексической нормализацией и
/// регистронезависимостью Windows (output vs source/bundle/config/кэш).
fn same_path(a: &Path, b: &Path) -> bool {
    let na = auto_bundle::strip_verbatim_prefix(&normalize_path_for_compare(a).to_string_lossy());
    let nb = auto_bundle::strip_verbatim_prefix(&normalize_path_for_compare(b).to_string_lossy());
    #[cfg(windows)]
    {
        na.to_lowercase() == nb.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        na == nb
    }
}

/// Нормализованная строка пути для сравнения вложенности: канонизация или
/// лексическая нормализация, без verbatim-префикса Windows, без хвостового
/// разделителя, регистронезависимо на Windows.
fn normalized_compare_path(path: &Path) -> String {
    let normalized = normalize_path_for_compare(path);
    let text = auto_bundle::strip_verbatim_prefix(&normalized.to_string_lossy());
    #[cfg(windows)]
    let text = text.to_lowercase();
    let trimmed = text.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        text
    } else {
        trimmed.to_string()
    }
}

/// `child` равен `dir` или находится внутри `dir` (нормализованные пути,
/// Windows case-insensitive). Сравнение компонентное, поэтому соседний
/// каталог `cache2` не считается лежащим внутри `cache`.
fn same_or_inside_path(child: &Path, dir: &Path) -> bool {
    let child = normalized_compare_path(child);
    let dir = normalized_compare_path(dir);
    Path::new(&child).starts_with(Path::new(&dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_path_handles_lexical_absolute_and_windows_case() {
        let dir = std::env::temp_dir().join(format!(
            "onec-form-tool-same-path-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("Source.xml");
        std::fs::write(&source, b"<x/>").unwrap();
        assert!(same_path(&source, &source));
        assert!(same_path(
            &source,
            &dir.join("missing").join("..").join("Source.xml")
        ));
        assert!(same_path(&source, &Path::new(".").join(&source)));
        assert!(!same_path(&source, &dir.join("Other.xml")));
        #[cfg(windows)]
        assert!(same_path(&source, &dir.join("SOURCE.XML")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn same_or_inside_path_is_component_wise_and_canonical() {
        let dir = std::env::temp_dir().join(format!(
            "onec-form-tool-inside-path-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let cache = dir.join("cache");
        std::fs::create_dir_all(&cache).unwrap();
        let nested = cache.join("bundles.json");
        assert!(same_or_inside_path(&nested, &cache));
        assert!(same_or_inside_path(&cache, &cache));
        assert!(same_or_inside_path(
            &cache.join("out").join("x.epf"),
            &cache
        ));
        // Нормализация несуществующего вложенного пути согласована с
        // нормализацией ближайшего существующего предка.
        assert_eq!(
            normalize_path_for_compare(&cache.join("out").join("x.epf")),
            normalize_path_for_compare(&cache).join("out").join("x.epf")
        );
        assert_eq!(
            normalize_path_for_compare(&cache.join("a").join("b").join("x.epf")),
            normalize_path_for_compare(&cache)
                .join("a")
                .join("b")
                .join("x.epf")
        );
        assert!(same_or_inside_path(
            &dir.join("cache").join("missing").join("..").join("x.epf"),
            &cache
        ));
        // Сосед с общим строковым префиксом — не внутри.
        assert!(!same_or_inside_path(
            &dir.join("cache2").join("x.epf"),
            &cache
        ));
        assert!(!same_or_inside_path(&dir.join("other.epf"), &cache));
        // Несуществующий каталог кэша: лексическая нормализация.
        let future = dir.join("future-cache");
        assert!(same_or_inside_path(&future.join("x.epf"), &future));
        assert!(!same_or_inside_path(
            &dir.join("future-cache2").join("x.epf"),
            &future
        ));
        #[cfg(windows)]
        {
            assert!(same_or_inside_path(
                &dir.join("CACHE").join("BUNDLES.JSON"),
                &cache
            ));
            assert!(same_or_inside_path(
                &cache.join("X.epf"),
                &dir.join("CACHE")
            ));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn output_guard_rejects_source_base_dir_and_allows_neighbours() {
        let source = Path::new("src/epf/Demo.xml");
        let base = source_base_dir(source, "Demo");
        assert_eq!(base, Path::new("src/epf/Demo"));
        assert!(same_or_inside_path(
            Path::new("src/epf/Demo/Forms/Форма/Ext/Form.xml"),
            &base
        ));
        assert!(same_or_inside_path(
            Path::new("src/epf/Demo/Ext/ObjectModule.bsl"),
            &base
        ));
        assert!(same_or_inside_path(&base, &base));
        assert!(!same_or_inside_path(Path::new("src/epf/Demo.epf"), &base));
        assert!(!same_or_inside_path(
            Path::new("src/epf/Demo2/Forms/Form.xml"),
            &base
        ));
        assert!(!same_or_inside_path(Path::new("build/Demo.epf"), &base));
    }
}
