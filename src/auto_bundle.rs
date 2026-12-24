//! Авто-режим `--target`: манифест `bundles.json`, кэш и загрузка `.v8fb`.
//!
//! Источник бандлов задаётся `--bundle-url`: `http(s)://`, `file://` или
//! локальный каталог. Манифест лежит в `<base>/bundles.json`, файлы — в
//! `<base>/<file>`. В кэше (`<cache>/bundles.json`, `<cache>/<file>` и
//! служебный `<cache>/.source` с ключом источника) хранятся только проверенные
//! данные: бандл записывается во временный файл, сверяются размер и SHA-256 и
//! только затем файл атомарно переименовывается.

use crate::bundle::{
    PlatformRange, find_overlapping_platform_ranges, platform_version_in_range, sha256_hex,
    validate_platform_version,
};
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const DEFAULT_BUNDLE_URL: &str =
    "https://github.com/OniVe/onec-form-tool/releases/latest/download";
pub const MANIFEST_FILE: &str = "bundles.json";
/// Служебный файл кэша с ключом источника, из которого наполнен кэш.
pub const SOURCE_FILE: &str = ".source";
/// Лимит размера манифеста `bundles.json` (скачиваемого, локального и кэша).
pub const MANIFEST_MAX_BYTES: u64 = 1024 * 1024;
/// Лимит числа записей `bundles` в манифесте: защитный предел против
/// враждебных/разросшихся манифестов (в релизе 2 записи — диапазон 8.3 и
/// 8.5.4; 512 — с большим запасом и ограничивает объём работы/памяти).
pub const MANIFEST_MAX_BUNDLES: usize = 512;
/// Лимит размера бандла `.v8fb` (скачиваемого, локального и кэша).
pub const BUNDLE_MAX_BYTES: u64 = 256 * 1024 * 1024;
/// Возраст, после которого временные файлы `.tmp-*` считаются устаревшими
/// и удаляются best-effort при работе с кэшем.
pub const TEMP_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestEntry {
    pub file: String,
    pub sha256: String,
    pub size: Option<u64>,
    pub platform_range: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub version: u64,
    pub bundles: Vec<ManifestEntry>,
}

impl Manifest {
    /// Строгий разбор `bundles.json` версии 1.
    pub fn parse(text: &str) -> Result<Self, String> {
        let value: Value = serde_json::from_str(text)
            .map_err(|e| format!("манифест {MANIFEST_FILE}: некорректный JSON: {e}"))?;
        let object = value
            .as_object()
            .ok_or_else(|| format!("манифест {MANIFEST_FILE}: ожидался JSON-объект"))?;
        let version = object
            .get("version")
            .and_then(Value::as_u64)
            .ok_or_else(|| {
                format!("манифест {MANIFEST_FILE}: поле 'version' (число) обязательно")
            })?;
        if version != 1 {
            return Err(format!(
                "манифест {MANIFEST_FILE}: неподдерживаемая версия {version} (ожидалась 1)"
            ));
        }
        let array = object
            .get("bundles")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                format!("манифест {MANIFEST_FILE}: поле 'bundles' (массив) обязательно")
            })?;
        if array.is_empty() {
            return Err(format!("манифест {MANIFEST_FILE}: список 'bundles' пуст"));
        }
        if array.len() > MANIFEST_MAX_BUNDLES {
            return Err(format!(
                "манифест {MANIFEST_FILE}: слишком много записей 'bundles' ({}), допустимо не более {MANIFEST_MAX_BUNDLES}",
                array.len()
            ));
        }
        let mut bundles = Vec::with_capacity(array.len());
        let mut parsed_ranges = Vec::with_capacity(array.len());
        let mut seen_files: HashSet<String> = HashSet::new();
        for (index, item) in array.iter().enumerate() {
            let what = format!("манифест {MANIFEST_FILE}: bundles[{index}]");
            let entry = item
                .as_object()
                .ok_or_else(|| format!("{what}: ожидался объект"))?;
            let file = entry
                .get("file")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{what}: поле 'file' (строка) обязательно"))?;
            validate_file_name(file).map_err(|e| format!("{what}: {e}"))?;
            if !seen_files.insert(file.to_ascii_lowercase()) {
                return Err(format!(
                    "{what}: дубликат file '{}' (имена файлов в манифесте должны быть уникальными)",
                    safe_text(file)
                ));
            }
            let sha256 = entry
                .get("sha256")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{what}: поле 'sha256' (строка) обязательно"))?;
            if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(format!(
                    "{what}: 'sha256' должен быть 64 шестнадцатеричными символами, получено '{}'",
                    safe_text(sha256)
                ));
            }
            let size = match entry.get("size") {
                None => None,
                Some(value) => Some(value.as_u64().ok_or_else(|| {
                    format!("{what}: поле 'size' должно быть целым неотрицательным числом")
                })?),
            };
            let platform_range = entry
                .get("platform_range")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{what}: поле 'platform_range' (строка) обязательно"))?;
            let parsed_range = PlatformRange::parse(platform_range).map_err(|e| {
                format!(
                    "{what}: platform_range '{}': {}",
                    safe_text(platform_range),
                    safe_text(&e)
                )
            })?;
            parsed_ranges.push(parsed_range);
            bundles.push(ManifestEntry {
                file: file.to_string(),
                sha256: sha256.to_ascii_lowercase(),
                size,
                platform_range: platform_range.to_string(),
            });
        }
        if let Some((i, j)) = find_overlapping_platform_ranges(&parsed_ranges) {
            return Err(format!(
                "манифест {MANIFEST_FILE}: пересекающиеся диапазоны platform_range у bundles[{i}] '{}' ({}) и bundles[{j}] '{}' ({}): диапазоны бандлов не должны пересекаться (включая одинаковые и вложенные)",
                safe_text(&bundles[i].file),
                safe_text(&bundles[i].platform_range),
                safe_text(&bundles[j].file),
                safe_text(&bundles[j].platform_range)
            ));
        }
        Ok(Self { version, bundles })
    }

    /// Единственная запись манифеста, чей `platform_range` содержит целевую
    /// версию. Пересечения диапазонов отвергаются уже в `parse`; здесь
    /// неоднозначность также является ошибкой (без скрытого приоритета).
    pub fn select(&self, target: &str) -> Result<&ManifestEntry, String> {
        let target = validate_platform_version(target)
            .map_err(|e| format!("некорректная целевая версия '{}': {e}", safe_text(target)))?;
        let mut matched: Vec<&ManifestEntry> = Vec::new();
        let mut available = Vec::new();
        for entry in &self.bundles {
            if platform_version_in_range(&target, &entry.platform_range).map_err(|e| {
                format!(
                    "манифест {MANIFEST_FILE}: {} ({}): {e}",
                    safe_text(&entry.file),
                    safe_text(&entry.platform_range)
                )
            })? {
                matched.push(entry);
            }
            available.push(format!(
                "{} ({})",
                safe_text(&entry.file),
                safe_text(&entry.platform_range)
            ));
        }
        match matched.as_slice() {
            [entry] => Ok(entry),
            [] => Err(format!(
                "целевая версия '{target}' не покрыта ни одним бандлом манифеста {MANIFEST_FILE} (нет бандла, покрывающего цель); доступны: {}",
                available.join(", ")
            )),
            many => Err(format!(
                "целевая версия '{target}' подходит нескольким бандлам манифеста {MANIFEST_FILE} (диапазоны не должны пересекаться): {}",
                many.iter()
                    .map(|entry| format!(
                        "{} ({})",
                        safe_text(&entry.file),
                        safe_text(&entry.platform_range)
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        }
    }
}

/// Безопасное представление строки из манифеста для сообщений об ошибках:
/// управляющие и не-ASCII символы экранируются (`\u{1b}`), длина ограничена.
fn safe_text(text: &str) -> String {
    const MAX_CHARS: usize = 120;
    let mut out = String::new();
    for (index, ch) in text.chars().enumerate() {
        if index >= MAX_CHARS {
            out.push('…');
            break;
        }
        match ch {
            ' '..='~' => out.push(ch),
            _ => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{{{:x}}}", ch as u32);
            }
        }
    }
    out
}

fn validate_file_name(file: &str) -> Result<(), String> {
    let safe = safe_text(file);
    if file.is_empty() {
        return Err(format!(
            "некорректное имя файла '{safe}': имя не может быть пустым"
        ));
    }
    if !file
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(format!(
            "некорректное имя файла '{safe}': допустимы только латинские буквы, цифры, '.', '_' и '-' (без пробелов, управляющих символов, не-ASCII и разделителей каталогов)"
        ));
    }
    if file == "." || file == ".." || file.starts_with('.') || file.ends_with('.') {
        return Err(format!(
            "некорректное имя файла '{safe}': имя не может начинаться или заканчиваться точкой"
        ));
    }
    let stem = file.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'));
    if reserved {
        return Err(format!(
            "некорректное имя файла '{safe}': зарезервированное имя Windows"
        ));
    }
    if !file.to_ascii_lowercase().ends_with(".v8fb") {
        return Err(format!(
            "некорректное имя файла '{safe}': ожидалось расширение .v8fb (формат V8FB)"
        ));
    }
    Ok(())
}

/// Каталог кэша по умолчанию: Windows `%LOCALAPPDATA%\onec-form-tool\bundles`,
/// Unix `$XDG_CACHE_HOME/onec-form-tool/bundles` или
/// `$HOME/.cache/onec-form-tool/bundles`.
pub fn default_cache_dir() -> Result<PathBuf, String> {
    if cfg!(windows) {
        if let Some(local) = nonempty_env("LOCALAPPDATA") {
            return Ok(PathBuf::from(local).join("onec-form-tool").join("bundles"));
        }
        return Err(
            "не удалось определить каталог кэша: переменная LOCALAPPDATA не задана; укажите --cache-dir <dir>"
                .into(),
        );
    }
    if let Some(xdg) = nonempty_env("XDG_CACHE_HOME") {
        return Ok(PathBuf::from(xdg).join("onec-form-tool").join("bundles"));
    }
    if let Some(home) = nonempty_env("HOME") {
        return Ok(PathBuf::from(home)
            .join(".cache")
            .join("onec-form-tool")
            .join("bundles"));
    }
    Err("не удалось определить каталог кэша: не заданы XDG_CACHE_HOME и HOME; укажите --cache-dir <dir>".into())
}

fn nonempty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// Параметры авто-режима.
#[derive(Debug, Clone)]
pub struct AutoOptions<'a> {
    pub target: &'a str,
    pub bundle_url: &'a str,
    /// Был ли `--bundle-url` задан явно (а не взят дефолтный URL).
    /// Кэш теперь сверяется с источником всегда (см. `source_mismatch`);
    /// поле сохранено для совместимости структуры параметров.
    pub bundle_url_explicit: bool,
    pub cache_dir: &'a Path,
    pub offline: bool,
    pub refresh: bool,
}

/// Кэш привязан к источнику: сохранённый `.source` должен совпадать с
/// ключом текущего источника (включая дефолтный URL); отсутствие или
/// нечитаемость `.source` — несовпадение.
fn source_mismatch(source: &Source, stored_source: Option<&str>, source_key: &str) -> bool {
    match stored_source {
        Some(stored) => !source.matches_stored_key(stored, source_key),
        None => true,
    }
}

/// Вернуть путь к проверенному `.v8fb` в кэше, при необходимости скачав
/// манифест и бандл. Сеть используется только при `offline == false`.
pub fn ensure_bundle(options: &AutoOptions<'_>) -> Result<PathBuf, String> {
    let target = validate_platform_version(options.target)
        .map_err(|e| format!("некорректная версия --target '{}': {e}", options.target))?;
    let cache_dir = options.cache_dir;
    sweep_stale_temp_files(cache_dir);
    let manifest_path = cache_dir.join(MANIFEST_FILE);

    let (cached_manifest, cached_manifest_error) = load_cached_manifest(&manifest_path);

    if options.offline {
        // В --offline URL источника не разбирается и не используется: сеть
        // запрещена, кэш берётся как есть (включая кэшированный источник).
        return use_offline(
            options,
            &target,
            &manifest_path,
            cached_manifest,
            cached_manifest_error,
        );
    }

    let source = Source::parse(options.bundle_url)?;
    let source_key = source.key();
    let stored_source = load_stored_source(cache_dir);
    // Кэш привязан к источнику: смена источника (в т.ч. mirror -> default URL)
    // инвалидирует кэш и перекачивает манифест, обновляя `.source`. --offline
    // обработан выше и URL не разбирает.
    let mismatch = source_mismatch(&source, stored_source.as_deref(), &source_key);

    // 1. Полностью валидный кэш (манифест + файл + sha256/размер) — без сети,
    //    даже если сервер недоступен. Отличие текущего источника от
    //    сохранённого в `.source` делает кэш недействительным для запуска.
    if !options.refresh
        && !mismatch
        && let Some(manifest) = &cached_manifest
        && let Ok(entry) = manifest.select(&target)
    {
        let path = cache_dir.join(&entry.file);
        if matches!(check_cache_entry(&path, entry)?, CacheCheck::Valid) {
            return Ok(path);
        }
    }

    // 2. Нужен свежий манифест: кэш-манифеста нет, он не покрывает target,
    //    повреждён/неполон, файл кэша отсутствует или не сошёлся с кэш-манифестом,
    //    запрошен --refresh или сменился источник (`.source`).
    let manifest_desc = source.describe(MANIFEST_FILE);
    let bytes = source
        .read(MANIFEST_FILE, MANIFEST_MAX_BYTES)
        .map_err(|e| format!("не удалось получить манифест {manifest_desc}: {e}"))?;
    let text = String::from_utf8(bytes.clone())
        .map_err(|e| format!("манифест {manifest_desc}: не UTF-8: {e}"))?;
    let manifest = Manifest::parse(&text)?;
    let entry = manifest
        .select(&target)
        .map_err(|e| format!("{e} (источник: {manifest_desc})"))?;
    let bundle_path = cache_dir.join(&entry.file);

    // 3. Файл уже есть в кэше и валиден по sha256/размеру относительно свежего
    //    манифеста — использовать без скачивания.
    if !options.refresh && matches!(check_cache_entry(&bundle_path, entry)?, CacheCheck::Valid) {
        save_cache_file(cache_dir, MANIFEST_FILE, &bytes, None, &manifest_desc)?;
        save_source_file(cache_dir, &source_key)?;
        return Ok(bundle_path);
    }

    // 4. Скачать во временный файл, проверить размер и sha256, атомарно
    //    переименовать. Манифест и источник сохраняем только после успешной
    //    проверки бандла, чтобы ошибка загрузки/битый sha не портили кэш.
    let file_desc = source.describe(&entry.file);
    let bundle_bytes = source.read(&entry.file, BUNDLE_MAX_BYTES).map_err(|e| {
        format!(
            "не удалось скачать бандл '{}' из {file_desc}: {e}",
            safe_text(&entry.file)
        )
    })?;
    let actual_sha = sha256_hex(&bundle_bytes);
    if !actual_sha.eq_ignore_ascii_case(&entry.sha256) {
        return Err(format!(
            "sha256 бандла '{}' не совпал: ожидался {}, получен {} (источник: {file_desc}); кэш {} не изменён; проверьте манифест/источник и повторите с --refresh",
            safe_text(&entry.file),
            entry.sha256,
            actual_sha,
            cache_dir.display()
        ));
    }
    if let Some(expected_size) = entry.size
        && bundle_bytes.len() as u64 != expected_size
    {
        return Err(format!(
            "размер бандла '{}' не совпал: ожидался {expected_size} байт, получен {} байт (источник: {file_desc}); кэш {} не изменён; проверьте манифест/источник и повторите с --refresh",
            safe_text(&entry.file),
            bundle_bytes.len(),
            cache_dir.display()
        ));
    }
    save_cache_file(
        cache_dir,
        &entry.file,
        &bundle_bytes,
        Some(&entry.sha256),
        &file_desc,
    )?;
    save_cache_file(cache_dir, MANIFEST_FILE, &bytes, None, &manifest_desc)?;
    save_source_file(cache_dir, &source_key)?;
    Ok(bundle_path)
}

fn load_cached_manifest(path: &Path) -> (Option<Manifest>, Option<String>) {
    match fs::metadata(path) {
        Ok(meta) if meta.len() > MANIFEST_MAX_BYTES => (
            None,
            Some(format!(
                "манифест кэша {} превышает лимит {} байт ({} байт)",
                path.display(),
                MANIFEST_MAX_BYTES,
                meta.len()
            )),
        ),
        Ok(_) => match read_file_limited(path, MANIFEST_MAX_BYTES) {
            Ok(bytes) => match String::from_utf8(bytes)
                .map_err(|e| format!("не UTF-8: {e}"))
                .and_then(|text| Manifest::parse(&text))
            {
                Ok(manifest) => (Some(manifest), None),
                Err(e) => (None, Some(e)),
            },
            Err(_) if !path.exists() => (None, None),
            Err(e) => (None, Some(e)),
        },
        Err(e) if e.kind() == ErrorKind::NotFound => (None, None),
        Err(e) => (
            None,
            Some(format!("не удалось прочитать {}: {e}", path.display())),
        ),
    }
}

enum CacheCheck {
    Valid,
    Invalid,
}

fn check_cache_entry(path: &Path, entry: &ManifestEntry) -> Result<CacheCheck, String> {
    match fs::metadata(path) {
        Ok(meta) if meta.len() > BUNDLE_MAX_BYTES => return Ok(CacheCheck::Invalid),
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(CacheCheck::Invalid),
        Err(e) => {
            return Err(format!(
                "не удалось прочитать файл кэша {}: {e}",
                path.display()
            ));
        }
    }
    let bytes = match read_file_limited(path, BUNDLE_MAX_BYTES) {
        Ok(bytes) => bytes,
        Err(e) if !path.exists() || e.contains("превышает лимит") => {
            return Ok(CacheCheck::Invalid);
        }
        Err(e) => {
            return Err(format!(
                "не удалось прочитать файл кэша {}: {e}",
                path.display()
            ));
        }
    };
    if !sha256_hex(&bytes).eq_ignore_ascii_case(&entry.sha256) {
        return Ok(CacheCheck::Invalid);
    }
    if let Some(expected_size) = entry.size
        && bytes.len() as u64 != expected_size
    {
        return Ok(CacheCheck::Invalid);
    }
    Ok(CacheCheck::Valid)
}

fn load_stored_source(cache_dir: &Path) -> Option<String> {
    let path = cache_dir.join(SOURCE_FILE);
    let meta = fs::metadata(&path).ok()?;
    if meta.len() > 4096 {
        return None;
    }
    let text = fs::read_to_string(&path).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn save_source_file(cache_dir: &Path, source_key: &str) -> Result<PathBuf, String> {
    save_cache_file(
        cache_dir,
        SOURCE_FILE,
        source_key.as_bytes(),
        None,
        "источник",
    )
}

fn use_offline(
    options: &AutoOptions<'_>,
    target: &str,
    manifest_path: &Path,
    cached_manifest: Option<Manifest>,
    cached_manifest_error: Option<String>,
) -> Result<PathBuf, String> {
    let cache_dir = options.cache_dir;
    let source_base = safe_text(options.bundle_url.trim().trim_end_matches('/'));
    let source_desc = |relative: &str| {
        if source_base.is_empty() {
            relative.to_string()
        } else {
            format!("{source_base}/{relative}")
        }
    };
    let Some(manifest) = cached_manifest else {
        let detail = cached_manifest_error
            .map(|e| format!(" ({e})"))
            .unwrap_or_default();
        return Err(format!(
            "авто-режим: --offline, в кэше нет валидного манифеста {}{detail} (каталог кэша: {}; источник: {}); выполните сборку без --offline для загрузки кэша или укажите --cache-dir/--bundle-url",
            manifest_path.display(),
            cache_dir.display(),
            source_desc(MANIFEST_FILE),
        ));
    };
    let entry = manifest.select(target).map_err(|e| {
        format!(
            "авто-режим: --offline, манифест кэша {} не подходит для --target '{}': {e}; выполните сборку без --offline для обновления манифеста или укажите --cache-dir",
            manifest_path.display(),
            target
        )
    })?;
    let bundle_path = cache_dir.join(&entry.file);
    let meta = match fs::metadata(&bundle_path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Err(format!(
                "авто-режим: --offline, бандл '{}' отсутствует в кэше {} (ожидался sha256 {}); выполните сборку без --offline для загрузки из {} или укажите --cache-dir/--bundle-url",
                safe_text(&entry.file),
                bundle_path.display(),
                entry.sha256,
                source_desc(&entry.file)
            ));
        }
        Err(e) => {
            return Err(format!(
                "не удалось прочитать файл кэша {}: {e}",
                bundle_path.display()
            ));
        }
    };
    if meta.len() > BUNDLE_MAX_BYTES {
        return Err(format!(
            "авто-режим: --offline, бандл '{}' в кэше {} превышает лимит {} байт ({} байт); пересоберите без --offline или укажите другой --cache-dir",
            safe_text(&entry.file),
            bundle_path.display(),
            BUNDLE_MAX_BYTES,
            meta.len()
        ));
    }
    let bytes = match read_file_limited(&bundle_path, BUNDLE_MAX_BYTES) {
        Ok(bytes) => bytes,
        Err(e) if e.contains("превышает лимит") => {
            return Err(format!(
                "авто-режим: --offline, бандл '{}' в кэше {} превышает лимит {} байт; пересоберите без --offline или укажите другой --cache-dir",
                safe_text(&entry.file),
                bundle_path.display(),
                BUNDLE_MAX_BYTES
            ));
        }
        Err(_) if !bundle_path.exists() => {
            return Err(format!(
                "авто-режим: --offline, бандл '{}' отсутствует в кэше {} (ожидался sha256 {}); выполните сборку без --offline для загрузки из {} или укажите --cache-dir/--bundle-url",
                safe_text(&entry.file),
                bundle_path.display(),
                entry.sha256,
                source_desc(&entry.file)
            ));
        }
        Err(e) => {
            return Err(format!(
                "не удалось прочитать файл кэша {}: {e}",
                bundle_path.display()
            ));
        }
    };
    let actual = sha256_hex(&bytes);
    if !actual.eq_ignore_ascii_case(&entry.sha256) {
        return Err(format!(
            "авто-режим: --offline, бандл '{}' в кэше {} повреждён: ожидался sha256 {}, получен {}; пересоберите без --offline (или с --refresh) либо укажите --cache-dir/--bundle-url",
            safe_text(&entry.file),
            bundle_path.display(),
            entry.sha256,
            actual
        ));
    }
    if let Some(expected_size) = entry.size
        && bytes.len() as u64 != expected_size
    {
        return Err(format!(
            "авто-режим: --offline, бандл '{}' в кэше {} имеет размер {} байт, ожидался {expected_size} байт (sha256 совпал); пересоберите без --offline (или с --refresh) либо укажите --cache-dir",
            safe_text(&entry.file),
            bundle_path.display(),
            bytes.len()
        ));
    }
    Ok(bundle_path)
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Признак временного файла кэша: `.<file>.tmp-<pid>-<nanos>-<n>`
/// (строго: ведущая точка, непустое имя, три числовых поля). Обычные файлы
/// (в т.ч. `foo.tmp-bar.v8fb` и `user-notes.tmp-old`) временными не считаются.
fn is_temp_file_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix('.') else {
        return false;
    };
    let Some((file, suffix)) = rest.rsplit_once(".tmp-") else {
        return false;
    };
    if file.is_empty() {
        return false;
    }
    let mut parts = suffix.split('-');
    let mut count = 0;
    for part in parts.by_ref() {
        count += 1;
        if count > 3 || part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
    }
    count == 3
}

/// Best-effort удаление устаревших временных файлов `.tmp-*` в каталоге кэша
/// (старше `TEMP_MAX_AGE`); свежие временные файлы и остальные файлы не трогаются.
pub fn sweep_stale_temp_files(cache_dir: &Path) {
    let Ok(entries) = fs::read_dir(cache_dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !is_temp_file_name(name_str) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let Ok(modified) = meta.modified() else {
            continue;
        };
        let Ok(age) = now.duration_since(modified) else {
            continue;
        };
        if age > TEMP_MAX_AGE {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn save_cache_file(
    cache_dir: &Path,
    file: &str,
    bytes: &[u8],
    expected_sha256: Option<&str>,
    source_desc: &str,
) -> Result<PathBuf, String> {
    fs::create_dir_all(cache_dir).map_err(|e| {
        format!(
            "не удалось создать каталог кэша {}: {e}",
            cache_dir.display()
        )
    })?;
    let final_path = cache_dir.join(file);
    let n = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let temp_path = cache_dir.join(format!(".{file}.tmp-{}-{nanos}-{n}", std::process::id()));
    if let Err(e) = fs::write(&temp_path, bytes) {
        let _ = fs::remove_file(&temp_path);
        return Err(format!(
            "не удалось записать временный файл {}: {e}",
            temp_path.display()
        ));
    }
    if let Some(expected) = expected_sha256 {
        let actual = match fs::read(&temp_path) {
            Ok(written) => sha256_hex(&written),
            Err(e) => {
                let _ = fs::remove_file(&temp_path);
                return Err(format!(
                    "не удалось перечитать временный файл {}: {e}",
                    temp_path.display()
                ));
            }
        };
        if !actual.eq_ignore_ascii_case(expected) {
            let _ = fs::remove_file(&temp_path);
            return Err(format!(
                "sha256 бандла '{file}' не совпал: ожидался {expected}, получен {actual} (источник: {source_desc}); временный файл удалён, кэш {} не изменён; проверьте манифест/источник и повторите с --refresh",
                cache_dir.display()
            ));
        }
    }
    if let Err(e) = fs::rename(&temp_path, &final_path) {
        let _ = fs::remove_file(&temp_path);
        return Err(format!(
            "не удалось атомарно переименовать {} в {}: {e}",
            temp_path.display(),
            final_path.display()
        ));
    }
    Ok(final_path)
}

#[derive(Debug)]
enum Source {
    Http(String),
    Local(PathBuf),
}

impl Source {
    fn parse(input: &str) -> Result<Self, String> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err("пустой --bundle-url".into());
        }
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            Ok(Source::Http(trimmed.trim_end_matches('/').to_string()))
        } else if let Some(rest) = trimmed.strip_prefix("file://") {
            Ok(Source::Local(file_url_to_path(rest)?))
        } else if trimmed.contains("://") {
            Err(format!(
                "--bundle-url: неподдерживаемая схема в '{}' (допустимы http://, https://, file:// или локальный каталог)",
                safe_text(trimmed)
            ))
        } else {
            Ok(Source::Local(PathBuf::from(trimmed)))
        }
    }

    /// Ключ источника для служебного файла кэша `<cache>/.source`.
    /// Для локального каталога ключ стабилен и не зависит от существования
    /// каталога: canonicalize ближайшего существующего предка с лексическим
    /// добавлением остатка (без verbatim-префикса Windows).
    fn key(&self) -> String {
        match self {
            Source::Http(base) => base.clone(),
            Source::Local(dir) => local_source_key(dir),
        }
    }

    /// Совпадает ли сохранённый в `.source` ключ с ключом этого источника.
    /// На Windows локальные пути сравниваются регистронезависимо; HTTP URL —
    /// строково (регистр пути URL значим).
    fn matches_stored_key(&self, stored: &str, key: &str) -> bool {
        let stored = normalize_stored_source_key(stored);
        match self {
            Source::Http(_) => stored == key,
            Source::Local(_) => {
                #[cfg(windows)]
                {
                    stored.to_lowercase() == key.to_lowercase()
                }
                #[cfg(not(windows))]
                {
                    stored == key
                }
            }
        }
    }

    fn describe(&self, relative: &str) -> String {
        match self {
            Source::Http(base) => format!("{}/{}", base.trim_end_matches('/'), relative),
            Source::Local(dir) => dir.join(relative).display().to_string(),
        }
    }

    fn read(&self, relative: &str, limit: u64) -> Result<Vec<u8>, String> {
        match self {
            Source::Http(_) => {
                let url = self.describe(relative);
                http_get(&url, limit)
            }
            Source::Local(dir) => {
                let path = dir.join(relative);
                read_file_limited(&path, limit)
            }
        }
    }
}

pub(crate) fn strip_verbatim_prefix(text: &str) -> String {
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        text.to_string()
    }
}

/// Лексическая нормализация пути: абсолютный путь + удаление `.` и `..`.
pub(crate) fn lexical_normalize_path(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let mut out = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                let can_pop = matches!(out.components().next_back(), Some(Component::Normal(_)));
                if can_pop {
                    out.pop();
                } else if !out.has_root() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Нормализация пути для сравнения/ключа: canonicalize существующего пути,
/// иначе лексическая нормализация + подъём по предкам до ближайшего
/// канонизируемого, добавление оставшихся компонентов и повторная лексическая
/// нормализация (устойчиво к short 8.3-путям Windows). Для относительных
/// путей без существующих предков — лексический fallback.
pub(crate) fn normalize_path_for_compare(path: &Path) -> PathBuf {
    if let Ok(canonical) = fs::canonicalize(path) {
        return canonical;
    }
    let lexical = lexical_normalize_path(path);
    let mut suffix: Vec<std::ffi::OsString> = Vec::new();
    let mut current = lexical.as_path();
    loop {
        if let Ok(canonical) = fs::canonicalize(current) {
            let mut out = canonical;
            for name in suffix.iter().rev() {
                out.push(name);
            }
            return lexical_normalize_path(&out);
        }
        match (current.parent(), current.file_name()) {
            (Some(parent), Some(name)) if !parent.as_os_str().is_empty() => {
                suffix.push(name.to_os_string());
                current = parent;
            }
            _ => break,
        }
    }
    lexical
}

fn local_source_key(dir: &Path) -> String {
    let normalized = normalize_path_for_compare(dir);
    strip_verbatim_prefix(&normalized.to_string_lossy())
}

/// Нормализация уже сохранённого ключа для сравнения (legacy `.source` мог
/// быть записан в canonical-виде Windows `\\?\C:\...`).
fn normalize_stored_source_key(stored: &str) -> String {
    strip_verbatim_prefix(stored.trim())
}

/// Прочитать локальный файл с лимитом размера (проверка метаданных и
/// фактически прочитанных байт); при превышении — ошибка с лимитом.
pub(crate) fn read_file_limited(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let file = fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let meta = file
        .metadata()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.len() > limit {
        return Err(format!(
            "{}: размер {} байт превышает лимит {} байт",
            path.display(),
            meta.len(),
            limit
        ));
    }
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.len() as u64 > limit {
        return Err(format!(
            "{}: размер {} байт превышает лимит {} байт",
            path.display(),
            bytes.len(),
            limit
        ));
    }
    Ok(bytes)
}

fn http_get(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(120)))
        .build();
    let agent: ureq::Agent = config.into();
    let mut response = agent.get(url).call().map_err(|e| match e {
        ureq::Error::StatusCode(code) => format!("HTTP {code} для {url}"),
        other => format!("{other} ({url})"),
    })?;
    if let Some(length) = response
        .headers()
        .get("content-length")
        .and_then(|value| value.to_str().ok())
        .and_then(|text| text.trim().parse::<u64>().ok())
        && length > limit
    {
        return Err(format!(
            "размер ответа {url} ({length} байт) превышает лимит {limit} байт"
        ));
    }
    let bytes = response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|e| format!("ошибка чтения ответа {url} (лимит {limit} байт): {e}"))?;
    if bytes.len() as u64 > limit {
        return Err(format!(
            "размер ответа {url} ({}) превышает лимит {limit} байт",
            bytes.len()
        ));
    }
    Ok(bytes)
}

fn file_url_to_path(rest: &str) -> Result<PathBuf, String> {
    let (host, path) = match rest.find('/') {
        Some(pos) => (&rest[..pos], &rest[pos..]),
        None => (rest, ""),
    };
    if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
        return Err(format!(
            "--bundle-url: file:// URL с хостом '{}' не поддерживается (допустим только пустой host или localhost; для сетевого расположения используйте локальный путь UNC)",
            safe_text(host)
        ));
    }
    let decoded = percent_decode(path)?;
    if decoded.is_empty() {
        return Err("--bundle-url: пустой путь в file:// URL".into());
    }
    #[cfg(windows)]
    {
        let bytes = decoded.as_bytes();
        if bytes.len() >= 3
            && bytes[0] == b'/'
            && bytes[1].is_ascii_alphabetic()
            && bytes[2] == b':'
        {
            return Ok(PathBuf::from(&decoded[1..]));
        }
    }
    Ok(PathBuf::from(decoded))
}

fn percent_decode(text: &str) -> Result<String, String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let Some(hex) = bytes.get(i + 1..i + 3) else {
                return Err(format!(
                    "--bundle-url: неполное percent-кодирование в file:// URL '{}'",
                    safe_text(text)
                ));
            };
            let hi = hex[0] as char;
            let lo = hex[1] as char;
            let (Some(hi), Some(lo)) = (hi.to_digit(16), lo.to_digit(16)) else {
                return Err(format!(
                    "--bundle-url: некорректное percent-кодирование в file:// URL '{}'",
                    safe_text(text)
                ));
            };
            out.push((hi * 16 + lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|e| format!("--bundle-url: file:// URL не в UTF-8: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_manifest() -> &'static str {
        r#"{"version":1,"bundles":[
            {"file":"a.v8fb","sha256":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA","platform_range":">=8.3.20,<8.3.28"},
            {"file":"b.v8fb","sha256":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","platform_range":">=8.5.4,<8.6"}
        ]}"#
    }

    fn manifest_with(entry: &str) -> String {
        format!(r#"{{"version":1,"bundles":[{entry}]}}"#)
    }

    fn entry(file_json: &str, size: &str, range: &str) -> String {
        let size_field = if size.is_empty() {
            String::new()
        } else {
            format!(",\"size\":{size}")
        };
        format!(
            r#"{{"file":{file_json},"sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"{size_field},"platform_range":"{range}"}}"#
        )
    }

    #[test]
    fn manifest_selects_single_matching_entry_by_target() {
        let manifest = Manifest::parse(sample_manifest()).unwrap();
        assert_eq!(manifest.bundles[0].sha256, "a".repeat(64));
        assert_eq!(manifest.bundles[0].size, None);
        assert_eq!(manifest.select("8.3.23").unwrap().file, "a.v8fb");
        assert_eq!(manifest.select("8.5.4.2072").unwrap().file, "b.v8fb");
        assert_eq!(manifest.select("8.3.20").unwrap().file, "a.v8fb");
        let err = manifest.select("8.6").unwrap_err();
        assert!(err.contains("8.6") && err.contains("не покрыта"), "{err}");
        assert!(err.contains("нет бандла"), "{err}");
        let err = manifest.select("8.3.28").unwrap_err();
        assert!(err.contains("не покрыта"), "{err}");
        let err = manifest.select("8.4").unwrap_err();
        assert!(err.contains("не покрыта"), "{err}");
        let err = manifest.select("8.5.3").unwrap_err();
        assert!(err.contains("не покрыта"), "{err}");
        let err = manifest.select("8.03.20").unwrap_err();
        assert!(err.contains("некорректная"), "{err}");
        let err = manifest.select("").unwrap_err();
        assert!(err.contains("некорректная"), "{err}");
    }

    #[test]
    fn manifest_rejects_overlapping_platform_ranges() {
        // Пересечение: 8.3-range + >=8.3.20,<8.6.
        let overlap = format!(
            r#"{{"version":1,"bundles":[{},{}]}}"#,
            entry(r#""a.v8fb""#, "", ">=8.3.20,<8.3.28"),
            entry(r#""b.v8fb""#, "", ">=8.3.20,<8.6")
        );
        let err = Manifest::parse(&overlap).unwrap_err();
        assert!(
            err.contains("пересека") && err.contains("a.v8fb") && err.contains("b.v8fb"),
            "{err}"
        );
        // Одинаковые диапазоны.
        let same = format!(
            r#"{{"version":1,"bundles":[{},{}]}}"#,
            entry(r#""a.v8fb""#, "", ">=8.5.4,<8.6"),
            entry(r#""b.v8fb""#, "", ">=8.5.4,<8.6")
        );
        let err = Manifest::parse(&same).unwrap_err();
        assert!(err.contains("пересека"), "{err}");
        // Вложенный диапазон.
        let nested = format!(
            r#"{{"version":1,"bundles":[{},{}]}}"#,
            entry(r#""a.v8fb""#, "", ">=8.3.20,<8.6"),
            entry(r#""b.v8fb""#, "", ">=8.5.4,<8.6")
        );
        let err = Manifest::parse(&nested).unwrap_err();
        assert!(err.contains("пересека"), "{err}");
        // Общая точка: <=8.3.28 и >=8.3.28.
        let touching_point = format!(
            r#"{{"version":1,"bundles":[{},{}]}}"#,
            entry(r#""a.v8fb""#, "", ">=8.3.20,<=8.3.28"),
            entry(r#""b.v8fb""#, "", ">=8.3.28,<8.6")
        );
        let err = Manifest::parse(&touching_point).unwrap_err();
        assert!(err.contains("пересека"), "{err}");
        // Соседние полуоткрытые диапазоны (<8.3.28 и >=8.3.28) допустимы.
        let adjacent = format!(
            r#"{{"version":1,"bundles":[{},{}]}}"#,
            entry(r#""a.v8fb""#, "", ">=8.3.20,<8.3.28"),
            entry(r#""b.v8fb""#, "", ">=8.3.28,<8.6")
        );
        let manifest = Manifest::parse(&adjacent).unwrap();
        assert_eq!(manifest.select("8.3.27").unwrap().file, "a.v8fb");
        assert_eq!(manifest.select("8.3.28").unwrap().file, "b.v8fb");
    }

    #[test]
    fn manifest_overlap_junctions_one_sided_equals_and_order() {
        let overlapping = [
            (">=8.3.20,<=8.3.28", ">=8.3.28,<8.4"),
            (">=8.3.20,<8.3.28", ">8.3.27,<8.4"),
            ("=8.3.28", ">=8.3.28,<8.4"),
            ("=8.3.20", ">=8.3.20,<8.4"),
            ("<8.4", ">=8.3.20,<8.3.28"),
            (">=8.3.20", ">=8.3.21,<8.4"),
            (">8.3.20", "=8.3.20.1"),
            ("<=8.3.28", "=8.3.28"),
            (">=8.3.20,<8.6", ">=8.3.23,<8.3.27"),
        ];
        for (a, b) in overlapping {
            for (entries, order) in [
                (
                    format!(
                        "{},{}",
                        entry(r#""a.v8fb""#, "", a),
                        entry(r#""b.v8fb""#, "", b)
                    ),
                    "direct",
                ),
                (
                    format!(
                        "{},{}",
                        entry(r#""b.v8fb""#, "", b),
                        entry(r#""a.v8fb""#, "", a)
                    ),
                    "reversed",
                ),
            ] {
                let text = format!(r#"{{"version":1,"bundles":[{entries}]}}"#);
                let err = Manifest::parse(&text).unwrap_err();
                assert!(
                    err.contains("пересека") && err.contains("a.v8fb") && err.contains("b.v8fb"),
                    "{a} vs {b} ({order}): {err}"
                );
            }
        }
        let adjacent = [
            (">=8.3.20,<8.3.28", ">=8.3.28,<8.4"),
            (">=8.3.20,<=8.3.28", ">8.3.28,<8.4"),
            (">=8.3.20,<8.3.28", "=8.3.28"),
            ("<8.3.20", ">=8.3.20,<8.4"),
            (">8.3.20", "<=8.3.20"),
            ("=8.3.27", ">8.3.27,<8.4"),
        ];
        for (a, b) in adjacent {
            for (entries, order) in [
                (
                    format!(
                        "{},{}",
                        entry(r#""a.v8fb""#, "", a),
                        entry(r#""b.v8fb""#, "", b)
                    ),
                    "direct",
                ),
                (
                    format!(
                        "{},{}",
                        entry(r#""b.v8fb""#, "", b),
                        entry(r#""a.v8fb""#, "", a)
                    ),
                    "reversed",
                ),
            ] {
                let text = format!(r#"{{"version":1,"bundles":[{entries}]}}"#);
                assert!(
                    Manifest::parse(&text).is_ok(),
                    "{a} vs {b} ({order}): соседние диапазоны должны быть допустимы"
                );
            }
        }
        // Sweep с обновлением «лидера» по верхней границе: пересечение
        // обнаруживается не только с первым диапазоном цепочки.
        let chain = format!(
            r#"{{"version":1,"bundles":[{},{},{},{}]}}"#,
            entry(r#""a.v8fb""#, "", ">=8.3.20,<8.3.21"),
            entry(r#""b.v8fb""#, "", ">=8.3.21,<8.3.22"),
            entry(r#""c.v8fb""#, "", ">=8.3.22,<8.3.25"),
            entry(r#""d.v8fb""#, "", "=8.3.24")
        );
        let err = Manifest::parse(&chain).unwrap_err();
        assert!(
            err.contains("пересека") && err.contains("c.v8fb") && err.contains("d.v8fb"),
            "{err}"
        );
        let chain_reversed = format!(
            r#"{{"version":1,"bundles":[{},{},{},{}]}}"#,
            entry(r#""d.v8fb""#, "", "=8.3.24"),
            entry(r#""c.v8fb""#, "", ">=8.3.22,<8.3.25"),
            entry(r#""b.v8fb""#, "", ">=8.3.21,<8.3.22"),
            entry(r#""a.v8fb""#, "", ">=8.3.20,<8.3.21")
        );
        let err = Manifest::parse(&chain_reversed).unwrap_err();
        assert!(
            err.contains("пересека") && err.contains("c.v8fb") && err.contains("d.v8fb"),
            "{err}"
        );
    }

    #[test]
    fn manifest_select_is_order_independent() {
        let forward = format!(
            r#"{{"version":1,"bundles":[{},{}]}}"#,
            entry(r#""a.v8fb""#, "", ">=8.3.20,<8.3.28"),
            entry(r#""b.v8fb""#, "", ">=8.5.4,<8.6")
        );
        let reversed = format!(
            r#"{{"version":1,"bundles":[{},{}]}}"#,
            entry(r#""b.v8fb""#, "", ">=8.5.4,<8.6"),
            entry(r#""a.v8fb""#, "", ">=8.3.20,<8.3.28")
        );
        let mf = Manifest::parse(&forward).unwrap();
        let mr = Manifest::parse(&reversed).unwrap();
        // Порядок записей сохраняется как задан в манифесте.
        assert_eq!(mf.bundles[0].file, "a.v8fb");
        assert_eq!(mf.bundles[1].file, "b.v8fb");
        assert_eq!(mr.bundles[0].file, "b.v8fb");
        assert_eq!(mr.bundles[1].file, "a.v8fb");
        for target in ["8.3.20", "8.3.27", "8.3.28", "8.5.4", "8.5.4.2072"] {
            assert_eq!(
                mf.select(target).map(|e| e.file.as_str()).ok(),
                mr.select(target).map(|e| e.file.as_str()).ok(),
                "target {target}"
            );
        }
        assert_eq!(mf.select("8.3.23").unwrap().file, "a.v8fb");
        assert_eq!(mr.select("8.3.23").unwrap().file, "a.v8fb");
        // Неоднозначный constructed-манифест в обратном порядке — ошибка.
        let ambiguous = Manifest {
            version: 1,
            bundles: vec![
                ManifestEntry {
                    file: "b.v8fb".into(),
                    sha256: "b".repeat(64),
                    size: None,
                    platform_range: ">=8.3.20,<8.6".into(),
                },
                ManifestEntry {
                    file: "a.v8fb".into(),
                    sha256: "a".repeat(64),
                    size: None,
                    platform_range: ">=8.3.20,<8.3.28".into(),
                },
            ],
        };
        let err = ambiguous.select("8.3.23").unwrap_err();
        assert!(
            err.contains("нескольким") && err.contains("a.v8fb") && err.contains("b.v8fb"),
            "{err}"
        );
    }

    #[test]
    fn manifest_entry_limit_and_large_non_overlapping_manifest_is_fast() {
        fn file_stem(index: usize) -> String {
            // 26^3 = 17576 > 8000: короткие уникальные имена по 3 символа.
            let mut x = index;
            let mut stem = [b'a'; 3];
            for slot in (0..3).rev() {
                stem[slot] = b'a' + (x % 26) as u8;
                x /= 26;
            }
            String::from_utf8(stem.to_vec()).unwrap()
        }
        fn bulk_manifest(count: usize) -> String {
            let mut out = String::from(r#"{"version":1,"bundles":["#);
            for index in 0..count {
                if index > 0 {
                    out.push(',');
                }
                let stem = file_stem(index);
                out.push_str(&format!(
                    r#"{{"file":"{stem}.v8fb","sha256":"{}","platform_range":"=8.3.{index}"}}"#,
                    "a".repeat(64)
                ));
            }
            out.push_str("]}");
            out
        }
        // Контрольная граница: ровно лимит записей с непересекающимися
        // диапазонами принимается и разбирается быстро.
        let at_limit = bulk_manifest(MANIFEST_MAX_BUNDLES);
        let started = std::time::Instant::now();
        let manifest = Manifest::parse(&at_limit).unwrap();
        let elapsed = started.elapsed();
        assert_eq!(manifest.bundles.len(), MANIFEST_MAX_BUNDLES);
        assert_eq!(manifest.bundles[0].file, "aaa.v8fb");
        assert_eq!(
            manifest.bundles[MANIFEST_MAX_BUNDLES - 1].file,
            format!("{}.v8fb", file_stem(MANIFEST_MAX_BUNDLES - 1))
        );
        assert_eq!(manifest.select("8.3.0").unwrap().file, "aaa.v8fb");
        assert!(
            elapsed < std::time::Duration::from_secs(2),
            "разбор {MANIFEST_MAX_BUNDLES} записей занял {elapsed:?}"
        );
        // Превышение лимита — понятная ошибка (до перебора записей).
        let over_limit = bulk_manifest(MANIFEST_MAX_BUNDLES + 1);
        let err = Manifest::parse(&over_limit).unwrap_err();
        assert!(
            err.contains("слишком много")
                && err.contains(&MANIFEST_MAX_BUNDLES.to_string())
                && err.contains(&(MANIFEST_MAX_BUNDLES + 1).to_string()),
            "{err}"
        );
        // Враждебный манифест ~1 MiB / 8000 непересекающихся записей:
        // быстрый отказ по лимиту, не O(n²).
        let large = bulk_manifest(8000);
        assert!(
            large.len() as u64 <= MANIFEST_MAX_BYTES,
            "тестовый манифест {} байт должен укладываться в лимит {MANIFEST_MAX_BYTES}",
            large.len()
        );
        let started = std::time::Instant::now();
        let err = Manifest::parse(&large).unwrap_err();
        let elapsed = started.elapsed();
        assert!(
            err.contains("слишком много") && err.contains("8000"),
            "{err}"
        );
        assert!(
            elapsed < std::time::Duration::from_secs(2),
            "8000 записей должны отвергаться быстро, заняло {elapsed:?}"
        );
    }

    #[test]
    fn manifest_select_rejects_ambiguous_constructed_manifest() {
        let manifest = Manifest {
            version: 1,
            bundles: vec![
                ManifestEntry {
                    file: "a.v8fb".into(),
                    sha256: "a".repeat(64),
                    size: None,
                    platform_range: ">=8.3.20,<8.3.28".into(),
                },
                ManifestEntry {
                    file: "b.v8fb".into(),
                    sha256: "b".repeat(64),
                    size: None,
                    platform_range: ">=8.3.20,<8.6".into(),
                },
            ],
        };
        let err = manifest.select("8.3.23").unwrap_err();
        assert!(
            err.contains("нескольким") && err.contains("a.v8fb") && err.contains("b.v8fb"),
            "{err}"
        );
    }

    #[test]
    fn manifest_rejects_bad_json_version_and_unsafe_names() {
        let cases: Vec<(String, &str)> = vec![
            ("not json".into(), "некорректный JSON"),
            ("[]".into(), "ожидался JSON-объект"),
            (
                r#"{"version":2,"bundles":[]}"#.into(),
                "неподдерживаемая версия",
            ),
            (r#"{"version":1,"bundles":[]}"#.into(), "пуст"),
            (
                manifest_with(&entry(r#""../a.v8fb""#, "", ">=8.3.20")),
                "имя файла",
            ),
            (
                manifest_with(&entry(r#""CON.v8fb""#, "", ">=8.3.20")),
                "зарезервированное имя Windows",
            ),
            (
                manifest_with(&entry(r#""con""#, "", ">=8.3.20")),
                "зарезервированное имя Windows",
            ),
            (
                manifest_with(&entry(r#""name.""#, "", ">=8.3.20")),
                "точкой",
            ),
            (
                manifest_with(&entry(r#""a b.v8fb""#, "", ">=8.3.20")),
                "имя файла",
            ),
            (
                manifest_with(&entry(r#""a.v8fb""#, r#""bad""#, ">=8.3.20")),
                "size",
            ),
            (
                manifest_with(&entry(r#""a.epf""#, "", ">=8.3.20")),
                "ожидалось расширение .v8fb",
            ),
            (
                manifest_with(&entry(r#""bundle.bin""#, "", ">=8.3.20")),
                "ожидалось расширение .v8fb",
            ),
            (
                r#"{"version":1,"bundles":[{"file":"a.v8fb","sha256":"xyz","platform_range":">=8.3.20"}]}"#.into(),
                "sha256",
            ),
            (
                r#"{"version":1,"bundles":[{"file":"a.v8fb","sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","platform_range":"8.3.20"}]}"#.into(),
                "platform_range",
            ),
        ];
        for (text, needle) in cases {
            let err = Manifest::parse(&text).unwrap_err();
            assert!(err.contains(needle), "{text}: {err}");
        }
    }

    #[test]
    fn manifest_name_whitelist_and_escaping() {
        for good in [
            "a.v8fb",
            "platform-range-8.3.20-8.3.27.v8fb",
            "my_bundle-1.2.v8fb",
        ] {
            let text = manifest_with(&entry(&format!("\"{good}\""), "123", ">=8.3.20,<8.3.28"));
            let manifest = Manifest::parse(&text).unwrap();
            assert_eq!(manifest.bundles[0].file, good);
            assert_eq!(manifest.bundles[0].size, Some(123));
        }
        for bad in [
            "",
            ".",
            "..",
            ".hidden",
            "name.",
            "CON",
            "PRN.x",
            "aux",
            "NUL",
            "COM1.v8fb",
            "lpt9",
            "a/b",
            "a b",
            "имя.v8fb",
        ] {
            let text = manifest_with(&entry(&format!("\"{bad}\""), "", ">=8.3.20,<8.3.28"));
            assert!(
                Manifest::parse(&text).is_err(),
                "должно быть отвергнуто: {bad:?}"
            );
        }
        // Управляющий символ (ESC) в имени: ошибка без сырого ESC.
        let text = manifest_with(&entry(r#""evil\u001b[2J.v8fb""#, "", ">=8.3.20,<8.3.28"));
        let err = Manifest::parse(&text).unwrap_err();
        assert!(err.contains("имя файла"), "{err}");
        assert!(!err.contains('\u{1b}'), "сырой ESC в ошибке: {err:?}");
        assert!(err.contains("\\u{1b}"), "{err}");
        // Дубликаты file (в т.ч. с другим регистром) отвергаются.
        let dup = format!(
            r#"{{"version":1,"bundles":[{},{}]}}"#,
            entry(r#""a.v8fb""#, "", ">=8.3.20,<8.3.28"),
            entry(r#""A.V8FB""#, "", ">=8.5.4,<8.6")
        );
        let err = Manifest::parse(&dup).unwrap_err();
        assert!(
            err.contains("дубликат") && err.to_ascii_lowercase().contains("a.v8fb"),
            "{err}"
        );
        // Дубликат file с конфликтующим sha256 тоже отвергается.
        let dup_conflict = format!(
            r#"{{"version":1,"bundles":[{},{}]}}"#,
            entry(r#""a.v8fb""#, "", ">=8.3.20,<8.3.28"),
            r#"{"file":"a.v8fb","sha256":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","platform_range":">=8.5.4,<8.6"}"#
        );
        let err = Manifest::parse(&dup_conflict).unwrap_err();
        assert!(err.contains("дубликат") && err.contains("a.v8fb"), "{err}");
    }

    #[test]
    fn file_url_decoding_host_and_source_join() {
        assert_eq!(
            Source::parse("https://example.test/base/")
                .unwrap()
                .describe("bundles.json"),
            "https://example.test/base/bundles.json"
        );
        assert_eq!(
            Source::parse("file:///tmp/a%20b")
                .unwrap()
                .describe("bundles.json"),
            PathBuf::from("/tmp/a b")
                .join("bundles.json")
                .display()
                .to_string()
        );
        assert_eq!(
            Source::parse("file://localhost/tmp/a%20b")
                .unwrap()
                .describe("bundles.json"),
            PathBuf::from("/tmp/a b")
                .join("bundles.json")
                .display()
                .to_string()
        );
        for bad in [
            "file://server/share",
            "file://localhostfoo/bar",
            "file://localhostfoo",
            "file://localhost",
            "file://",
            "ftp://example.test/x",
        ] {
            let err = Source::parse(bad).unwrap_err();
            if bad.starts_with("file://") && bad != "file://" && bad != "file://localhost" {
                assert!(err.contains("хост"), "{bad}: {err}");
            }
        }
        assert!(Source::parse("   ").is_err());
        #[cfg(windows)]
        {
            assert_eq!(
                Source::parse("file:///C:/data/bundles")
                    .unwrap()
                    .describe("bundles.json"),
                PathBuf::from("C:/data/bundles")
                    .join("bundles.json")
                    .display()
                    .to_string()
            );
            assert_eq!(
                Source::parse("file://localhost/C:/data/bundles")
                    .unwrap()
                    .describe("bundles.json"),
                PathBuf::from("C:/data/bundles")
                    .join("bundles.json")
                    .display()
                    .to_string()
            );
        }
    }

    #[test]
    fn read_file_limited_enforces_limit() {
        let dir = std::env::temp_dir().join(format!(
            "onec-form-tool-limit-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("data.bin");
        fs::write(&path, b"0123456789X").unwrap();
        let err = read_file_limited(&path, 10).unwrap_err();
        assert!(err.contains("лимит"), "{err}");
        assert_eq!(read_file_limited(&path, 11).unwrap(), b"0123456789X");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn normalize_path_for_compare_is_stable_without_existing_leaf() {
        let dir = std::env::temp_dir().join(format!(
            "onec-form-tool-path-normalize-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let cache = dir.join("cache");
        fs::create_dir_all(&cache).unwrap();
        let expected_cache = normalize_path_for_compare(&cache);
        let nested = cache.join("out").join("x.epf");
        assert_eq!(
            normalize_path_for_compare(&nested),
            expected_cache.join("out").join("x.epf")
        );
        let future = dir.join("future-cache");
        assert_eq!(
            normalize_path_for_compare(&future.join("x.epf")),
            normalize_path_for_compare(&future).join("x.epf")
        );
        // Ключ локального источника стабилен после удаления каталога и при
        // смене регистра на Windows.
        let publish = dir.join("publish-gone");
        fs::create_dir_all(&publish).unwrap();
        let before = local_source_key(&publish);
        fs::remove_dir_all(&publish).unwrap();
        let after = local_source_key(&publish);
        assert_eq!(before, after);
        assert!(!after.starts_with(r"\\?\"));
        assert!(!Source::Local(publish.clone()).matches_stored_key(r"C:\other\path", &after));
        let other = dir.join("publish-other-missing");
        assert!(
            !Source::Local(other.clone()).matches_stored_key(&after, &local_source_key(&other))
        );
        #[cfg(windows)]
        {
            let upper = dir.join("PUBLISH-GONE");
            let upper_key = local_source_key(&upper);
            assert!(Source::Local(upper).matches_stored_key(&after, &upper_key));
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sweep_removes_only_stale_temp_files() {
        let dir = std::env::temp_dir().join(format!(
            "onec-form-tool-sweep-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let old_temp = dir.join(".a.v8fb.tmp-1-1-0");
        let new_temp = dir.join(".b.v8fb.tmp-2-2-0");
        let old_file = dir.join("regular.v8fb");
        let old_tmp_like = dir.join("foo.tmp-bar.v8fb");
        let old_notes = dir.join("user-notes.tmp-old");
        fs::write(&old_temp, b"old").unwrap();
        fs::write(&new_temp, b"new").unwrap();
        fs::write(&old_file, b"keep").unwrap();
        fs::write(&old_tmp_like, b"keep").unwrap();
        fs::write(&old_notes, b"keep").unwrap();
        let old_time = SystemTime::now() - Duration::from_secs(25 * 60 * 60);
        for p in [&old_temp, &old_file, &old_tmp_like, &old_notes] {
            let f = fs::OpenOptions::new().write(true).open(p).unwrap();
            f.set_modified(old_time).unwrap();
        }
        sweep_stale_temp_files(&dir);
        assert!(!old_temp.exists());
        assert!(new_temp.exists());
        assert!(old_file.exists());
        assert!(old_tmp_like.exists());
        assert!(old_notes.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn source_mismatch_checks_stored_source_for_default_url_too() {
        let default = Source::parse(DEFAULT_BUNDLE_URL).unwrap();
        let key = default.key();
        assert!(!source_mismatch(&default, Some(DEFAULT_BUNDLE_URL), &key));
        assert!(source_mismatch(
            &default,
            Some("http://mirror.example/base"),
            &key
        ));
        assert!(source_mismatch(&default, None, &key));
    }

    fn seed_cache(cache: &Path) {
        fs::create_dir_all(cache).unwrap();
        let bundle = b"bundle-payload";
        fs::write(cache.join("a.v8fb"), bundle).unwrap();
        let manifest = format!(
            r#"{{"version":1,"bundles":[{{"file":"a.v8fb","sha256":"{}","size":{},"platform_range":">=8.3.20,<8.3.28"}}]}}"#,
            sha256_hex(bundle),
            bundle.len()
        );
        fs::write(cache.join(MANIFEST_FILE), manifest).unwrap();
        fs::write(cache.join(SOURCE_FILE), DEFAULT_BUNDLE_URL).unwrap();
    }

    #[test]
    fn non_explicit_source_change_invalidates_cache_and_rewrites_source() {
        let dir = std::env::temp_dir().join(format!(
            "onec-form-tool-source-switch-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let cache = dir.join("cache");
        let publish_a = dir.join("publish-a");
        let publish_b = dir.join("publish-b");
        fs::create_dir_all(&publish_a).unwrap();
        fs::create_dir_all(&publish_b).unwrap();
        let bundle_bytes = b"bundle-payload";
        let manifest_a = format!(
            r#"{{"version":1,"bundles":[{{"file":"a.v8fb","sha256":"{}","size":{},"platform_range":">=8.3.20,<8.3.28"}}]}}"#,
            sha256_hex(bundle_bytes),
            bundle_bytes.len()
        );
        let manifest_b = format!("{manifest_a}\n");
        for (publish, manifest) in [(&publish_a, &manifest_a), (&publish_b, &manifest_b)] {
            fs::write(publish.join("a.v8fb"), bundle_bytes).unwrap();
            fs::write(publish.join(MANIFEST_FILE), manifest).unwrap();
        }

        let opts_a = AutoOptions {
            target: "8.3.23",
            bundle_url: publish_a.to_str().unwrap(),
            bundle_url_explicit: false,
            cache_dir: &cache,
            offline: false,
            refresh: false,
        };
        assert_eq!(ensure_bundle(&opts_a).unwrap(), cache.join("a.v8fb"));
        let source_a = load_stored_source(&cache).unwrap();
        assert_eq!(
            fs::read_to_string(cache.join(MANIFEST_FILE)).unwrap(),
            manifest_a
        );

        // Смена источника без --bundle-url (как mirror -> default): манифест
        // перекачивается из нового источника, .source обновляется.
        let opts_b = AutoOptions {
            target: "8.3.23",
            bundle_url: publish_b.to_str().unwrap(),
            bundle_url_explicit: false,
            cache_dir: &cache,
            offline: false,
            refresh: false,
        };
        assert_eq!(ensure_bundle(&opts_b).unwrap(), cache.join("a.v8fb"));
        let source_b = load_stored_source(&cache).unwrap();
        assert_ne!(source_a, source_b, ".source должен обновиться");
        assert_eq!(
            fs::read_to_string(cache.join(MANIFEST_FILE)).unwrap(),
            manifest_b,
            "манифест должен быть перечитан из нового источника"
        );

        // Тот же источник: cache-hit без чтения манифеста (файл удалён).
        fs::remove_file(publish_b.join(MANIFEST_FILE)).unwrap();
        assert_eq!(ensure_bundle(&opts_b).unwrap(), cache.join("a.v8fb"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn default_url_cache_hit_is_offline_and_offline_ignores_url() {
        let dir = std::env::temp_dir().join(format!(
            "onec-form-tool-default-cache-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let cache = dir.join("cache");
        seed_cache(&cache);

        // default -> default: .source совпадает, валидный кэш — без сети.
        let online = AutoOptions {
            target: "8.3.23",
            bundle_url: DEFAULT_BUNDLE_URL,
            bundle_url_explicit: false,
            cache_dir: &cache,
            offline: false,
            refresh: false,
        };
        assert_eq!(ensure_bundle(&online).unwrap(), cache.join("a.v8fb"));

        // --offline по-прежнему берёт кэш без разбора URL.
        let offline = AutoOptions {
            target: "8.3.23",
            bundle_url: "ftp://example.invalid/unsupported",
            bundle_url_explicit: false,
            cache_dir: &cache,
            offline: true,
            refresh: false,
        };
        assert_eq!(ensure_bundle(&offline).unwrap(), cache.join("a.v8fb"));
        let _ = fs::remove_dir_all(&dir);
    }
}
