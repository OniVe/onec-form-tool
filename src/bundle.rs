//! Скомпилированный бинарный бандл платформы `.v8fb` (формат v2, чтение v1/v2).
//!
//! Бандл содержит один или несколько профилей платформы (например,
//! `8.3.20` / форма `4/49`), предкомпилированные шаблоны в виде AST `Node`
//! и таблицы свойств/кодеков. В процессе бандл кэшируется по каноническому
//! пути и отпечатку файла (длина + mtime + SHA-256 первых 4 КиБ); при замене
//! файла перечитывается.
//! JSON и скобочный формат в рантайме не разбираются.
//!
//! Раскладка файла:
//! - заголовок (46 байт): `V8FB`, версия формата, длина manifest, длина
//!   payload, SHA-256 payload;
//! - manifest: метаданные бандла/профилей/overlays и таблица секций
//!   (владелец, имя, смещение, длина, SHA-256; в v2 также encoding и
//!   raw_len), в конце SHA-256 manifest;
//! - payload: последовательность бинарных секций (в v2 каждая секция
//!   независимо сжата raw-deflate либо хранится как есть; SHA-256 секции
//!   считается по сохранённым байтам payload).
//!
//! Компилятор (`compile_bundle_from_data`) читает исходные `data/*` и
//! используется утилитой `bundle-build`; рантайм-загрузчик (`from_bytes`,
//! `load_file`) работает только с бинарным форматом.

use crate::brace::{self, Node};
use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

pub const MAGIC: [u8; 4] = *b"V8FB";
/// Текущая (записываемая) версия формата `.v8fb`.
pub const FORMAT_VERSION: u16 = 2;
/// Версия формата v1 (только чтение; `to_bytes` сохранённого v1 остаётся v1).
pub const FORMAT_VERSION_V1: u16 = 1;
pub const MANIFEST_VERSION: u16 = 2;
pub const MANIFEST_VERSION_V1: u16 = 1;
pub const HEADER_LEN: usize = 4 + 2 + 4 + 4 + 32;
/// Предел распакованного размера одной секции (защита от zip-bomb).
pub const MAX_SECTION_RAW_LEN: usize = 64 * 1024 * 1024;
/// Агрегатный предел суммы `raw_len` всех секций manifest (защита от
/// zip-bomb: 10 секций по 64 MiB дают пик ~640 MiB из файла ~0.65 МБ).
pub const MAX_TOTAL_RAW_LEN: usize = 64 * 1024 * 1024;
const SECTION_ENCODING_RAW: u8 = 0;
const SECTION_ENCODING_DEFLATE: u8 = 1;
const MAX_NODE_DEPTH: usize = 512;
/// Верхняя граница предварительного резервирования по count из входа:
/// count непроверен, поэтому реальная память растёт только по мере разбора
/// фактически присутствующих элементов (через fallible `try_reserve`).
const MAX_PREALLOC: usize = 64;

const SECTION_TEMPLATES: &str = "templates";
const SECTION_ITEM_META: &str = "item_meta";
const SECTION_CONTEXTS: &str = "contexts";
const SECTION_ORACLE_PROPS: &str = "oracle_props";
const SECTION_COLOR_MAPS: &str = "color_maps";
const SECTION_EVENTS: &str = "events";
const SECTION_STD_PICTURES: &str = "std_pictures";
const SECTION_STD_COMMANDS: &str = "std_commands";
const SECTION_ATTRS_SETTINGS: &str = "attrs_settings";
const SECTION_LAYOUT: &str = "profile_layout";
/// Зарезервированный владелец shared-секций в manifest v2: пустая строка.
const SHARED_OWNER: &str = "";

const REQUIRED_SECTIONS: &[&str] = &[
    SECTION_TEMPLATES,
    SECTION_ITEM_META,
    SECTION_CONTEXTS,
    SECTION_ORACLE_PROPS,
    SECTION_COLOR_MAPS,
    SECTION_EVENTS,
    SECTION_STD_PICTURES,
    SECTION_STD_COMMANDS,
    SECTION_ATTRS_SETTINGS,
    SECTION_LAYOUT,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathSeg {
    Idx(usize),
    Key(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropSpec {
    pub path: Option<Vec<PathSeg>>,
    pub codec: String,
    pub default: Option<String>,
    pub used: bool,
    pub map: HashMap<String, String>,
    pub default_key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormPath {
    Head(usize),
    Tail(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OracleProp {
    pub kind: String,
    pub codec: String,
    pub catalog_type: Option<String>,
    pub paths: Vec<Vec<usize>>,
    pub effects: HashMap<String, Vec<(Vec<usize>, Node)>>,
    pub bag: HashMap<String, Vec<(String, Node)>>,
    pub insert_at: Option<usize>,
    pub event_paths: HashMap<String, Vec<usize>>,
    pub event_guids: HashMap<String, String>,
    pub form_paths: Vec<FormPath>,
    pub form_effects: HashMap<String, Vec<(FormPath, Node)>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemMeta {
    pub class_uuid: String,
    pub name_idx: usize,
    pub children_at: Option<usize>,
    pub nested: Vec<(usize, String)>,
}

/// Кодек раскладки управляемой формы. Текущее ядро поддерживает только 4/49;
/// будущая 4/50 добавляется новым вариантом сюда и отдельной веткой в `form.rs`
/// (загрузчик/селектор/валидация при этом уже общие).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormLayoutCodec {
    V4_49,
    V4_50,
    V4_59,
}

impl FormLayoutCodec {
    /// Единая точка расширения: проверка согласованности `profile.format` и
    /// `profile.layout`, отказ для нереализованных раскладок.
    pub fn from_spec(format: &str, layout: &ProfileFormat) -> Result<Self, String> {
        let (fmt_major, fmt_minor) = parse_form_format(format)?;
        if fmt_major != layout.form_format || fmt_minor != layout.form_layout {
            return Err(format!(
                "V8FB: рассогласование format '{format}' и layout {}/{} профиля",
                layout.form_format, layout.form_layout
            ));
        }
        match (layout.form_format, layout.form_layout) {
            (4, 49) => {
                let (expected_major, expected_minor) = (216i64, 0i64);
                if layout.binary_version_major != expected_major
                    || layout.binary_version_minor != expected_minor
                {
                    return Err(format!(
                        "V8FB: неподдерживаемая версия контейнера {}/{} для раскладки формы 4/49 (ожидалось {expected_major}/{expected_minor})",
                        layout.binary_version_major, layout.binary_version_minor
                    ));
                }
                Ok(Self::V4_49)
            }
            (4, 50) => {
                let (expected_major, expected_minor) = (216i64, 0i64);
                if layout.binary_version_major != expected_major
                    || layout.binary_version_minor != expected_minor
                {
                    return Err(format!(
                        "V8FB: неподдерживаемая версия контейнера {}/{} для раскладки формы 4/50 (ожидалось {expected_major}/{expected_minor})",
                        layout.binary_version_major, layout.binary_version_minor
                    ));
                }
                let platform_code = layout.platform_version.parse::<u32>().map_err(|_| {
                    format!(
                        "V8FB: раскладка формы 4/50: некорректный код платформы '{}'",
                        layout.platform_version
                    )
                })?;
                if platform_code < 80323 {
                    return Err(format!(
                        "V8FB: раскладка формы 4/50 требует платформу >= 8.3.23 (получено '{}')",
                        layout.platform_version
                    ));
                }
                Ok(Self::V4_50)
            }
            (4, 59) => {
                let (expected_major, expected_minor) = (216i64, 0i64);
                if layout.binary_version_major != expected_major
                    || layout.binary_version_minor != expected_minor
                {
                    return Err(format!(
                        "V8FB: неподдерживаемая версия контейнера {}/{} для раскладки формы 4/59 (ожидалось {expected_major}/{expected_minor})",
                        layout.binary_version_major, layout.binary_version_minor
                    ));
                }
                let platform_code = layout.platform_version.parse::<u32>().map_err(|_| {
                    format!(
                        "V8FB: раскладка формы 4/59: некорректный код платформы '{}'",
                        layout.platform_version
                    )
                })?;
                if platform_code < 80501 {
                    return Err(format!(
                        "V8FB: раскладка формы 4/59 требует платформу >= 8.5.1 (получено '{}')",
                        layout.platform_version
                    ));
                }
                Ok(Self::V4_59)
            }
            (form_format, form_layout) => Err(format!(
                "V8FB: неподдерживаемая раскладка формы {form_format}/{form_layout} (поддерживаются 4/49, 4/50 и 4/59)"
            )),
        }
    }

    pub fn from_profile(profile: &PlatformProfile) -> Result<Self, String> {
        Self::from_spec(&profile.format, &profile.layout)
    }

    pub fn form_format(self) -> u32 {
        match self {
            Self::V4_49 | Self::V4_50 | Self::V4_59 => 4,
        }
    }

    pub fn form_layout(self) -> u32 {
        match self {
            Self::V4_49 => 49,
            Self::V4_50 => 50,
            Self::V4_59 => 59,
        }
    }

    pub fn form_tail_len(self) -> usize {
        match self {
            Self::V4_49 => 23,
            Self::V4_50 => 24,
            Self::V4_59 => 36,
        }
    }
}

fn parse_form_format(format: &str) -> Result<(u32, u32), String> {
    let (major, minor) = format.split_once('/').ok_or_else(|| {
        format!("V8FB: формат профиля '{format}' должен иметь вид <form_format>/<form_layout>")
    })?;
    let parse = |part: &str, what: &str| -> Result<u32, String> {
        if part.is_empty() || !part.chars().all(|c| c.is_ascii_digit()) {
            return Err(format!(
                "V8FB: {what}: ожидалось число в формате '{format}'"
            ));
        }
        let n = part
            .parse::<u32>()
            .map_err(|_| format!("V8FB: {what}: число вне диапазона в формате '{format}'"))?;
        if n.to_string() != part {
            return Err(format!(
                "V8FB: {what}: неканоническая запись '{part}' в формате '{format}'"
            ));
        }
        Ok(n)
    };
    Ok((parse(major, "form_format")?, parse(minor, "form_layout")?))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Version(Vec<u64>);

impl Version {
    fn parse(text: &str) -> Result<Self, String> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err("пустая версия".into());
        }
        let mut parts = Vec::new();
        for part in trimmed.split('.') {
            if part.is_empty() || !part.chars().all(|c| c.is_ascii_digit()) {
                return Err(format!("некорректная версия '{text}'"));
            }
            if part.len() > 1 && part.starts_with('0') {
                return Err(format!(
                    "неканоническая версия '{text}': компонент '{part}' с ведущим нулём"
                ));
            }
            let n = part
                .parse::<u64>()
                .map_err(|_| format!("некорректная версия '{text}'"))?;
            parts.push(n);
        }
        Ok(Self(parts))
    }

    fn cmp_padded(&self, other: &Self) -> std::cmp::Ordering {
        let len = self.0.len().max(other.0.len());
        for i in 0..len {
            let a = self.0.get(i).copied().unwrap_or(0);
            let b = other.0.get(i).copied().unwrap_or(0);
            match a.cmp(&b) {
                std::cmp::Ordering::Equal => {}
                ord => return ord,
            }
        }
        std::cmp::Ordering::Equal
    }

    fn canonical(&self) -> String {
        self.0
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(".")
    }
}

/// Диапазон версий платформы: список сравнений через запятую
/// (`>=8.3.20,<8.3.21`). Поддерживаются `>=`, `>`, `<=`, `<`, `=`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlatformRange {
    lower: Option<(Version, bool)>,
    upper: Option<(Version, bool)>,
}

impl PlatformRange {
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err("пустой platform_range".into());
        }
        let mut lower: Option<(Version, bool)> = None;
        let mut upper: Option<(Version, bool)> = None;
        for raw in trimmed.split(',') {
            let part = raw.trim();
            let (op, rest) = if let Some(r) = part.strip_prefix(">=") {
                (">=", r)
            } else if let Some(r) = part.strip_prefix("<=") {
                ("<=", r)
            } else if let Some(r) = part.strip_prefix('>') {
                (">", r)
            } else if let Some(r) = part.strip_prefix('<') {
                ("<", r)
            } else if let Some(r) = part.strip_prefix('=') {
                ("=", r)
            } else {
                return Err(format!(
                    "platform_range '{text}': ожидался оператор >=, >, <=, <, = в '{part}'"
                ));
            };
            let ver =
                Version::parse(rest.trim()).map_err(|e| format!("platform_range '{text}': {e}"))?;
            match op {
                ">=" => tighten_lower(&mut lower, ver, true),
                ">" => tighten_lower(&mut lower, ver, false),
                "<=" => tighten_upper(&mut upper, ver, true),
                "<" => tighten_upper(&mut upper, ver, false),
                "=" => {
                    tighten_lower(&mut lower, ver.clone(), true);
                    tighten_upper(&mut upper, ver, true);
                }
                _ => unreachable!(),
            }
        }
        if let (Some((lo, lo_inc)), Some((hi, hi_inc))) = (&lower, &upper) {
            match lo.cmp_padded(hi) {
                std::cmp::Ordering::Greater => {
                    return Err(format!(
                        "platform_range '{text}': нижняя граница больше верхней"
                    ));
                }
                std::cmp::Ordering::Equal if !*lo_inc || !*hi_inc => {
                    return Err(format!("platform_range '{text}': пустой диапазон"));
                }
                _ => {}
            }
        }
        Ok(Self { lower, upper })
    }

    fn contains(&self, v: &Version) -> bool {
        if let Some((lo, inc)) = &self.lower {
            match v.cmp_padded(lo) {
                std::cmp::Ordering::Less => return false,
                std::cmp::Ordering::Equal if !inc => return false,
                _ => {}
            }
        }
        if let Some((hi, inc)) = &self.upper {
            match v.cmp_padded(hi) {
                std::cmp::Ordering::Greater => return false,
                std::cmp::Ordering::Equal if !inc => return false,
                _ => {}
            }
        }
        true
    }

    fn is_subset_of(&self, outer: &Self) -> bool {
        if let Some((olo, oi)) = &outer.lower {
            match &self.lower {
                None => return false,
                Some((ilo, ii)) => {
                    let ord = ilo.cmp_padded(olo);
                    let ok = ord == std::cmp::Ordering::Greater
                        || (ord == std::cmp::Ordering::Equal && (!*ii || *oi));
                    if !ok {
                        return false;
                    }
                }
            }
        }
        if let Some((ohi, oi)) = &outer.upper {
            match &self.upper {
                None => return false,
                Some((ihi, ii)) => {
                    let ord = ihi.cmp_padded(ohi);
                    let ok = ord == std::cmp::Ordering::Less
                        || (ord == std::cmp::Ordering::Equal && (!*ii || *oi));
                    if !ok {
                        return false;
                    }
                }
            }
        }
        true
    }

    pub(crate) fn overlaps(&self, other: &Self) -> bool {
        !(upper_before_lower(&self.upper, &other.lower)
            || upper_before_lower(&other.upper, &self.lower))
    }
}

/// Проверить и нормализовать версию платформы из CLI или манифеста.
/// Неканонические версии (ведущие нули, пустые компоненты) отвергаются.
pub fn validate_platform_version(text: &str) -> Result<String, String> {
    Version::parse(text).map(|v| v.canonical())
}

/// Проверить синтаксис `platform_range` (список сравнений через запятую).
pub fn validate_platform_range_text(text: &str) -> Result<(), String> {
    PlatformRange::parse(text).map(|_| ())
}

/// Входит ли версия платформы в диапазон `platform_range`.
pub fn platform_version_in_range(version: &str, range: &str) -> Result<bool, String> {
    let version = Version::parse(version)?;
    let range = PlatformRange::parse(range)?;
    Ok(range.contains(&version))
}

/// Пересекаются ли два диапазона `platform_range` (включая одинаковые и
/// вложенные диапазоны). Касание границы `<X` и `>=X` пересечением не является,
/// а `<=X` и `>=X` — является (общая точка X).
pub fn platform_ranges_overlap(a: &str, b: &str) -> Result<bool, String> {
    let a = PlatformRange::parse(a)?;
    let b = PlatformRange::parse(b)?;
    Ok(a.overlaps(&b))
}

/// Проверить попарную непересекаемость уже разобранных диапазонов за
/// O(n log n): сортировка по нижней границе (с учётом -∞ и закрытости) и
/// sweep с хранением диапазона с максимальной верхней границей.
///
/// Возвращает индексы первой найденной пересекающейся пары в порядке
/// возрастания индексов исходного среза; порядок записей на результат
/// проверки не влияет.
pub(crate) fn find_overlapping_platform_ranges(ranges: &[PlatformRange]) -> Option<(usize, usize)> {
    let mut order: Vec<usize> = (0..ranges.len()).collect();
    order.sort_by(|&a, &b| {
        compare_lower_bounds(&ranges[a].lower, &ranges[b].lower).then_with(|| a.cmp(&b))
    });
    let mut best: Option<usize> = None;
    for index in order {
        match best {
            None => best = Some(index),
            Some(best_index) => {
                if ranges[best_index].overlaps(&ranges[index]) {
                    return Some(if best_index < index {
                        (best_index, index)
                    } else {
                        (index, best_index)
                    });
                }
                if compare_upper_reach(&ranges[index].upper, &ranges[best_index].upper)
                    == std::cmp::Ordering::Greater
                {
                    best = Some(index);
                }
            }
        }
    }
    None
}

/// Порядок нижних границ: отсутствие границы (-∞) раньше всего; при равной
/// версии закрытая граница (`>=`) раньше открытой (`>`).
fn compare_lower_bounds(
    a: &Option<(Version, bool)>,
    b: &Option<(Version, bool)>,
) -> std::cmp::Ordering {
    match (a, b) {
        (None, None) => std::cmp::Ordering::Equal,
        (None, Some(_)) => std::cmp::Ordering::Less,
        (Some(_), None) => std::cmp::Ordering::Greater,
        (Some((av, a_inc)), Some((bv, b_inc))) => av.cmp_padded(bv).then_with(|| b_inc.cmp(a_inc)),
    }
}

/// Порядок верхних границ «дальше вправо»: отсутствие границы (+∞) позже
/// всего; при равной версии закрытая граница (`<=`) позже открытой (`<`).
fn compare_upper_reach(
    a: &Option<(Version, bool)>,
    b: &Option<(Version, bool)>,
) -> std::cmp::Ordering {
    match (a, b) {
        (None, None) => std::cmp::Ordering::Equal,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (Some(_), None) => std::cmp::Ordering::Less,
        (Some((av, a_inc)), Some((bv, b_inc))) => av.cmp_padded(bv).then_with(|| a_inc.cmp(b_inc)),
    }
}

fn upper_before_lower(upper: &Option<(Version, bool)>, lower: &Option<(Version, bool)>) -> bool {
    match (upper, lower) {
        (Some((u, u_inc)), Some((l, l_inc))) => match u.cmp_padded(l) {
            std::cmp::Ordering::Less => true,
            std::cmp::Ordering::Equal => !(*u_inc && *l_inc),
            std::cmp::Ordering::Greater => false,
        },
        _ => false,
    }
}

fn tighten_lower(slot: &mut Option<(Version, bool)>, ver: Version, inclusive: bool) {
    let replace = match slot {
        None => true,
        Some((cur, cur_inc)) => match ver.cmp_padded(cur) {
            std::cmp::Ordering::Greater => true,
            std::cmp::Ordering::Equal => !inclusive && *cur_inc,
            std::cmp::Ordering::Less => false,
        },
    };
    if replace {
        *slot = Some((ver, inclusive));
    }
}

fn tighten_upper(slot: &mut Option<(Version, bool)>, ver: Version, inclusive: bool) {
    let replace = match slot {
        None => true,
        Some((cur, cur_inc)) => match ver.cmp_padded(cur) {
            std::cmp::Ordering::Less => true,
            std::cmp::Ordering::Equal => !inclusive && *cur_inc,
            std::cmp::Ordering::Greater => false,
        },
    };
    if replace {
        *slot = Some((ver, inclusive));
    }
}

fn platform_version_code(platform: &str) -> Result<String, String> {
    let parts: Vec<&str> = platform.split('.').collect();
    if parts.len() < 2 || parts.len() > 4 {
        return Err(format!(
            "V8FB: платформа '{platform}' должна быть в виде <major>.<minor>[.<build>[.<patch>]]"
        ));
    }
    let nums: Vec<u32> = parts
        .iter()
        .enumerate()
        .map(|(i, p)| {
            if p.is_empty() || !p.chars().all(|c| c.is_ascii_digit()) {
                return Err(format!("V8FB: некорректная версия платформы '{platform}'"));
            }
            let n = p
                .parse::<u32>()
                .map_err(|_| format!("V8FB: некорректная версия платформы '{platform}'"))?;
            if n.to_string() != *p {
                return Err(format!(
                    "V8FB: неканоническая версия платформы '{platform}' (компонент {i}: '{p}')"
                ));
            }
            Ok(n)
        })
        .collect::<Result<_, _>>()?;
    let major = nums[0];
    let minor = nums[1];
    let build = nums.get(2).copied().unwrap_or(0);
    if minor > 99 || build > 99 {
        return Err(format!(
            "V8FB: платформа '{platform}': minor/build должны быть <= 99 для кода версии"
        ));
    }
    Ok(format!("{major}{minor:02}{build:02}"))
}

fn validate_xml_schema(xml: &str) -> Result<(), String> {
    let version =
        Version::parse(xml).map_err(|e| format!("V8FB: некорректная XML-схема '{xml}': {e}"))?;
    if version.canonical() != xml {
        return Err(format!(
            "V8FB: неканоническая XML-схема '{xml}' (ожидалось '{}')",
            version.canonical()
        ));
    }
    Ok(())
}

/// Ожидаемая XML-схема для известного кода версии платформы (таблица
/// поддерживаемых пар platform <-> xml_schema). Для неизвестных кодов
/// конкретная пара не задана — принимается любая каноническая схема.
fn expected_xml_schema_for_platform_code(code: &str) -> Option<&'static str> {
    match code {
        "80320" => Some("2.13"),
        "80321" => Some("2.14"),
        "80322" => Some("2.15"),
        "80323" => Some("2.16"),
        "80327" => Some("2.20"),
        "80501" => Some("2.21"),
        "80504" => Some("2.22"),
        _ => None,
    }
}

/// Fail-closed проверка пары platform <-> xml_schema для известных платформ.
fn validate_platform_xml_pair(platform: &str, xml_schema: &str, what: &str) -> Result<(), String> {
    let code = platform_version_code(platform)?;
    if let Some(expected) = expected_xml_schema_for_platform_code(&code)
        && xml_schema != expected
    {
        return Err(format!(
            "V8FB: {what}: рассогласование platform '{platform}' и xml_schema '{xml_schema}' (ожидалось '{expected}')"
        ));
    }
    Ok(())
}

fn validate_compat(compat: &[String], what: &str) -> Result<(), String> {
    if compat.is_empty() {
        return Err(format!(
            "V8FB: {what}: compat пуст (пустой список не является wildcard; укажите версии или '*')"
        ));
    }
    for item in compat {
        if item.trim().is_empty() {
            return Err(format!("V8FB: {what}: пустая запись compat"));
        }
        if item == "*" {
            continue;
        }
        let version = Version::parse(item).map_err(|e| {
            format!(
                "V8FB: {what}: некорректная запись compat '{item}' (ожидается версия или '*'): {e}"
            )
        })?;
        if version.canonical() != *item {
            return Err(format!(
                "V8FB: {what}: неканоническая запись compat '{item}' (ожидалось '{}')",
                version.canonical()
            ));
        }
    }
    Ok(())
}

fn validate_platform_range(
    range_text: &str,
    platform: &str,
    what: &str,
) -> Result<PlatformRange, String> {
    let range = PlatformRange::parse(range_text).map_err(|e| format!("V8FB: {what}: {e}"))?;
    let ver = Version::parse(platform).map_err(|e| format!("V8FB: {what}: platform: {e}"))?;
    if !range.contains(&ver) {
        return Err(format!(
            "V8FB: {what}: платформа '{platform}' не входит в platform_range '{range_text}'"
        ));
    }
    Ok(range)
}

/// Версии/формат/layout конкретного профиля платформы.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileFormat {
    /// Версия контейнера EPF: `version[0]`.
    pub binary_version_major: i64,
    /// Версия контейнера EPF: `version[1]`.
    pub binary_version_minor: i64,
    /// Код версии платформы в `version` (например `80320`).
    pub platform_version: String,
    /// Дополнительный код версии платформы в `version` (обычно `0`).
    pub platform_version_patch: String,
    /// Поколение бинарной формы (первый элемент form0, например `4`).
    pub form_format: u32,
    /// Раскладка бинарной формы (например `49` для 4/49).
    pub form_layout: u32,
}

/// Полностью предкомпилированный профиль платформы.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlatformProfile {
    pub id: String,
    pub platform: String,
    pub platform_range: String,
    pub format: String,
    pub xml_schema: String,
    pub compat: Vec<String>,
    /// Фактически применённые overlay этого resolved-варианта
    /// (для базового варианта без overlay — пусто).
    pub overlays: Vec<String>,
    pub layout: ProfileFormat,
    pub templates: HashMap<String, Node>,
    pub item_meta: HashMap<String, ItemMeta>,
    pub oracle_props: HashMap<String, HashMap<String, OracleProp>>,
    pub color_maps: HashMap<String, HashMap<String, i64>>,
    pub contexts: HashMap<String, HashMap<String, PropSpec>>,
    pub events: HashMap<String, String>,
    pub std_pictures: HashMap<String, String>,
    pub std_commands: HashMap<String, HashMap<String, String>>,
    pub attrs_settings: Node,
}

impl PlatformProfile {
    /// Проверяет метаданные и раскладку профиля. Возвращает кодек раскладки,
    /// которым должно собираться ядро (сейчас только `V4_49`).
    pub fn validate(&self) -> Result<FormLayoutCodec, String> {
        if self.id.trim().is_empty() {
            return Err("V8FB: пустой id профиля".into());
        }
        let codec = FormLayoutCodec::from_spec(&self.format, &self.layout)?;
        let expected_code = platform_version_code(&self.platform)?;
        if self.layout.platform_version != expected_code {
            return Err(format!(
                "V8FB: рассогласование platform '{}' и layout.platform_version '{}' (ожидалось '{expected_code}')",
                self.platform, self.layout.platform_version
            ));
        }
        if self.layout.platform_version_patch.is_empty()
            || !self
                .layout
                .platform_version_patch
                .chars()
                .all(|c| c.is_ascii_digit())
        {
            return Err(format!(
                "V8FB: некорректный platform_version_patch '{}'",
                self.layout.platform_version_patch
            ));
        }
        let parts: Vec<&str> = self.platform.split('.').collect();
        if parts.len() == 4 {
            if parts[3] != self.layout.platform_version_patch {
                return Err(format!(
                    "V8FB: рассогласование platform '{}' и platform_version_patch '{}'",
                    self.platform, self.layout.platform_version_patch
                ));
            }
        } else if self.layout.platform_version_patch != "0" {
            return Err(format!(
                "V8FB: рассогласование platform '{}' и platform_version_patch '{}' (для {}-компонентной версии ожидалось '0')",
                self.platform,
                self.layout.platform_version_patch,
                parts.len()
            ));
        }
        validate_xml_schema(&self.xml_schema)?;
        validate_platform_xml_pair(
            &self.platform,
            &self.xml_schema,
            &format!("профиль '{}'", self.id),
        )?;
        validate_compat(&self.compat, &format!("профиль '{}'", self.id))?;
        validate_platform_range(
            &self.platform_range,
            &self.platform,
            &format!("профиль '{}'", self.id),
        )?;
        let head = self
            .templates
            .get("FormHead")
            .ok_or_else(|| format!("V8FB: профиль '{}': нет шаблона FormHead", self.id))?;
        let head_list = head
            .as_list()
            .ok_or_else(|| format!("V8FB: профиль '{}': FormHead не список", self.id))?;
        let head_layout = match head_list.first() {
            Some(Node::Atom(s)) => s.parse::<u32>().ok(),
            _ => None,
        }
        .ok_or_else(|| {
            format!(
                "V8FB: профиль '{}': FormHead[0] не является номером раскладки",
                self.id
            )
        })?;
        if head_layout != self.layout.form_layout {
            return Err(format!(
                "V8FB: профиль '{}': FormHead[0]={} не совпадает с layout.form_layout={}",
                self.id, head_layout, self.layout.form_layout
            ));
        }
        let tail = self
            .templates
            .get("FormTail")
            .ok_or_else(|| format!("V8FB: профиль '{}': нет шаблона FormTail", self.id))?;
        let tail_len = tail
            .as_list()
            .map(|l| l.len())
            .ok_or_else(|| format!("V8FB: профиль '{}': FormTail не список", self.id))?;
        if tail_len != codec.form_tail_len() {
            return Err(format!(
                "V8FB: профиль '{}': длина FormTail {} не совпадает с кодеком раскладки {} (ожидалось {})",
                self.id,
                tail_len,
                self.format,
                codec.form_tail_len()
            ));
        }
        Ok(codec)
    }
}

/// Проверка версии XML-схемы исходника относительно профиля.
///
/// Политика: если у корня исходника есть атрибут `version`, то схема новее
/// профильной (`profile.xml_schema`) запрещена; равная или более старая —
/// разрешена (платформа 8.5 принимает старые XML, а старые исходники
/// собираются более новыми профилями).
pub fn validate_source_xml_version(
    source_version: Option<&str>,
    profile: &PlatformProfile,
    what: &str,
) -> Result<(), String> {
    let Some(source_version) = source_version else {
        return Ok(());
    };
    let source_version = source_version.trim();
    if source_version.is_empty() {
        return Ok(());
    }
    let source = Version::parse(source_version).map_err(|e| {
        format!("{what}: некорректная версия XML-схемы исходника '{source_version}': {e}")
    })?;
    let profile_version = Version::parse(&profile.xml_schema).map_err(|e| {
        format!(
            "{what}: некорректная xml_schema профиля '{}': {e}",
            profile.id
        )
    })?;
    if source.cmp_padded(&profile_version) == std::cmp::Ordering::Greater {
        return Err(format!(
            "{what}: версия XML-схемы исходника '{source_version}' новее профильной '{}' (профиль '{}', {}); сборка более новой схемы старым профилем запрещена",
            profile.xml_schema, profile.id, profile.platform
        ));
    }
    Ok(())
}

/// Селектор профиля по платформе/формату/XML-схеме/совместимости.
#[derive(Debug, Clone, Default)]
pub struct ProfileSelector {
    pub platform: Option<String>,
    pub format: Option<String>,
    pub xml_schema: Option<String>,
    pub compat: Option<String>,
}

impl ProfileSelector {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn platform(mut self, value: impl Into<String>) -> Self {
        self.platform = Some(value.into());
        self
    }

    pub fn format(mut self, value: impl Into<String>) -> Self {
        self.format = Some(value.into());
        self
    }

    pub fn xml_schema(mut self, value: impl Into<String>) -> Self {
        self.xml_schema = Some(value.into());
        self
    }

    pub fn compat(mut self, value: impl Into<String>) -> Self {
        self.compat = Some(value.into());
        self
    }

    pub fn matches(&self, profile: &PlatformProfile) -> bool {
        if let Some(platform) = &self.platform {
            let req = platform.trim();
            let Ok(version) = Version::parse(req) else {
                return false;
            };
            let Ok(range) = PlatformRange::parse(&profile.platform_range) else {
                return false;
            };
            if !range.contains(&version) {
                return false;
            }
        }
        self.matches_effective(&profile.format, &profile.xml_schema, &profile.compat)
    }

    /// Сверка селектора с effective-полями конкретного варианта профиля
    /// (format/xml_schema/compat; platform проверяется отдельно).
    fn matches_effective(&self, format: &str, xml_schema: &str, compat: &[String]) -> bool {
        if let Some(format_req) = &self.format {
            let req = format_req.trim();
            if req.is_empty() {
                return false;
            }
            let major = format.split('/').next().unwrap_or("");
            if !(format == req || req == major) {
                return false;
            }
        }
        if let Some(xml_req) = &self.xml_schema
            && xml_schema != xml_req.trim()
        {
            return false;
        }
        if let Some(compat_req) = &self.compat {
            let req = compat_req.trim();
            if !compat.iter().any(|item| item == "*" || item == req) {
                return false;
            }
        }
        true
    }
}

/// Слот ленивого декодирования: базовый профиль и overlay-варианты по маске.
#[derive(Debug, Clone)]
struct ProfileSlot {
    base: OnceLock<Result<PlatformProfile, String>>,
    variants: Vec<OnceLock<Result<PlatformProfile, String>>>,
}

impl ProfileSlot {
    fn new(n_overlays: usize) -> Self {
        Self {
            base: OnceLock::new(),
            variants: (0..(1usize << n_overlays))
                .map(|_| OnceLock::new())
                .collect(),
        }
    }
}

/// Эффективные метаданные варианта профиля (база или база+overlay).
struct VariantMeta<'a> {
    platform: &'a str,
    platform_range: &'a str,
    format: &'a str,
    xml_schema: &'a str,
    compat: &'a [String],
}

fn variant_meta<'a>(
    entry: &'a ManifestProfile,
    last_overlay: Option<&'a ManifestOverlay>,
) -> VariantMeta<'a> {
    match last_overlay {
        Some(o) => VariantMeta {
            platform: &o.platform,
            platform_range: &o.platform_range,
            format: &o.format,
            xml_schema: &o.xml_schema,
            compat: &o.compat,
        },
        None => VariantMeta {
            platform: &entry.platform,
            platform_range: &entry.platform_range,
            format: &entry.format,
            xml_schema: &entry.xml_schema,
            compat: &entry.compat,
        },
    }
}

fn effective_variant_id(entry: &ManifestProfile, active_ids: &[String]) -> String {
    if active_ids.is_empty() {
        entry.id.clone()
    } else {
        format!("{}+{}", entry.id, active_ids.join("+"))
    }
}

/// Активные overlay для маски в порядке объявления профиля и метаданные
/// последнего активного overlay (как при строгой сборке варианта).
fn active_variant_overlay<'a>(
    entry: &ManifestProfile,
    overlays: &'a [ManifestOverlay],
    mask: u32,
) -> Result<(Vec<String>, Option<&'a ManifestOverlay>), String> {
    let mut active_ids = Vec::new();
    let mut last = None;
    for (bit, overlay_id) in entry.overlays.iter().enumerate() {
        if mask & (1u32 << bit) == 0 {
            continue;
        }
        active_ids.push(overlay_id.clone());
        let overlay = overlays
            .iter()
            .find(|o| &o.id == overlay_id)
            .ok_or_else(|| format!("V8FB: overlay '{overlay_id}' не найден в manifest"))?;
        last = Some(overlay);
    }
    Ok((active_ids, last))
}

fn decode_templates_section(data: &[u8]) -> Result<HashMap<String, Node>, String> {
    let mut r = Reader::new(data);
    let value = decode_templates(&mut r)?;
    r.finish("templates")?;
    Ok(value)
}

fn decode_item_meta_section(data: &[u8]) -> Result<HashMap<String, ItemMeta>, String> {
    let mut r = Reader::new(data);
    let value = decode_item_meta(&mut r)?;
    r.finish("item_meta")?;
    Ok(value)
}

fn decode_contexts_section(
    data: &[u8],
) -> Result<HashMap<String, HashMap<String, PropSpec>>, String> {
    let mut r = Reader::new(data);
    let value = decode_contexts(&mut r)?;
    r.finish("contexts")?;
    Ok(value)
}

fn decode_oracle_props_section(
    data: &[u8],
) -> Result<HashMap<String, HashMap<String, OracleProp>>, String> {
    let mut r = Reader::new(data);
    let value = decode_oracle_props(&mut r)?;
    r.finish("oracle_props")?;
    Ok(value)
}

fn decode_color_maps_section(data: &[u8]) -> Result<HashMap<String, HashMap<String, i64>>, String> {
    let mut r = Reader::new(data);
    let value = decode_color_maps(&mut r)?;
    r.finish("color_maps")?;
    Ok(value)
}

fn decode_string_map_section(data: &[u8], what: &str) -> Result<HashMap<String, String>, String> {
    let mut r = Reader::new(data);
    let value = decode_string_map(&mut r)?;
    r.finish(what)?;
    Ok(value)
}

fn decode_nested_string_map_section(
    data: &[u8],
) -> Result<HashMap<String, HashMap<String, String>>, String> {
    let mut r = Reader::new(data);
    let value = decode_nested_string_map(&mut r)?;
    r.finish("std_commands")?;
    Ok(value)
}

fn decode_attrs_settings_section(data: &[u8]) -> Result<Node, String> {
    let mut r = Reader::new(data);
    let value = read_node(&mut r, 0)?;
    r.finish("attrs_settings")?;
    Ok(value)
}

fn decode_layout_section(data: &[u8]) -> Result<ProfileFormat, String> {
    let mut r = Reader::new(data);
    let value = decode_layout(&mut r)?;
    r.finish("profile_layout")?;
    Ok(value)
}

fn decode_profile_from_sections(
    entry: &ManifestProfile,
    sections: &HashMap<&str, Cow<'_, [u8]>>,
) -> Result<PlatformProfile, String> {
    for required in REQUIRED_SECTIONS {
        if !sections.contains_key(*required) {
            return Err(format!(
                "V8FB: у профиля '{}' нет секции '{required}'",
                entry.id
            ));
        }
    }
    let get = |name: &str| -> Result<&[u8], String> {
        sections
            .get(name)
            .map(|data| data.as_ref())
            .ok_or_else(|| format!("V8FB: у профиля '{}' нет секции '{name}'", entry.id))
    };
    let templates = decode_templates_section(get(SECTION_TEMPLATES)?)?;
    let item_meta = decode_item_meta_section(get(SECTION_ITEM_META)?)?;
    let contexts = decode_contexts_section(get(SECTION_CONTEXTS)?)?;
    let oracle_props = decode_oracle_props_section(get(SECTION_ORACLE_PROPS)?)?;
    let color_maps = decode_color_maps_section(get(SECTION_COLOR_MAPS)?)?;
    let events = decode_string_map_section(get(SECTION_EVENTS)?, "events")?;
    let std_pictures = decode_string_map_section(get(SECTION_STD_PICTURES)?, "std_pictures")?;
    let std_commands = decode_nested_string_map_section(get(SECTION_STD_COMMANDS)?)?;
    let attrs_settings = decode_attrs_settings_section(get(SECTION_ATTRS_SETTINGS)?)?;
    let layout = decode_layout_section(get(SECTION_LAYOUT)?)?;
    Ok(PlatformProfile {
        id: entry.id.clone(),
        platform: entry.platform.clone(),
        platform_range: entry.platform_range.clone(),
        format: entry.format.clone(),
        xml_schema: entry.xml_schema.clone(),
        compat: entry.compat.clone(),
        overlays: Vec::new(),
        layout,
        templates,
        item_meta,
        oracle_props,
        color_maps,
        contexts,
        events,
        std_pictures,
        std_commands,
        attrs_settings,
    })
}

/// Загруженный `.v8fb` бандл: метаданные manifest проверены при загрузке,
/// профили и overlay-варианты декодируются лениво при выборе селектором.
#[derive(Clone)]
pub struct CompiledBundle {
    bundle_id: String,
    platform_range: String,
    format_version: u16,
    slots: Vec<ProfileSlot>,
    payload_sha256: [u8; 32],
    overlay_count: usize,
    section_count: usize,
    manifest_profiles: Vec<ManifestProfile>,
    manifest_overlays: Vec<ManifestOverlay>,
    manifest_sections: Vec<ManifestSection>,
    raw_payload: Arc<[u8]>,
}

impl std::fmt::Debug for CompiledBundle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompiledBundle")
            .field("bundle_id", &self.bundle_id)
            .field("platform_range", &self.platform_range)
            .field("format_version", &self.format_version)
            .field("profiles", &self.manifest_profiles.len())
            .field("overlays", &self.overlay_count)
            .field("sections", &self.section_count)
            .field("payload_sha256", &hex(&self.payload_sha256))
            .finish_non_exhaustive()
    }
}

impl CompiledBundle {
    /// Строгая загрузка: проверяет структуру и полностью декодирует/валидирует
    /// все базовые профили и все overlay-варианты.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let bundle = Self::from_bytes_lazy(bytes)?;
        bundle.validate_all()?;
        Ok(bundle)
    }

    /// Ленивая загрузка: проверяет заголовок, manifest, SHA-256 и секции
    /// (fail-closed), но декодирует только выбранный селектором вариант при
    /// `resolve`; `validate_all` выполняет полную проверку.
    pub fn from_bytes_lazy(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < HEADER_LEN {
            return Err(format!(
                "V8FB: файл короче заголовка ({}, нужно минимум {HEADER_LEN})",
                bytes.len()
            ));
        }
        if bytes[0..4] != MAGIC {
            return Err("V8FB: неверный magic (ожидался V8FB — файл формата .v8fb)".into());
        }
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version != FORMAT_VERSION && version != FORMAT_VERSION_V1 {
            return Err(format!(
                "V8FB: неподдерживаемая версия формата {version} (поддерживаются {FORMAT_VERSION_V1} и {FORMAT_VERSION})"
            ));
        }
        let manifest_len = u32::from_le_bytes(bytes[6..10].try_into().expect("4 байта")) as usize;
        let payload_len = u32::from_le_bytes(bytes[10..14].try_into().expect("4 байта")) as usize;
        let mut payload_sha256 = [0u8; 32];
        payload_sha256.copy_from_slice(&bytes[14..46]);
        let total = HEADER_LEN
            .checked_add(manifest_len)
            .and_then(|n| n.checked_add(payload_len))
            .ok_or("V8FB: переполнение размеров заголовка")?;
        if total != bytes.len() {
            return Err(format!(
                "V8FB: размер файла {} не совпадает с заголовком ({total})",
                bytes.len()
            ));
        }
        let manifest_raw = &bytes[HEADER_LEN..HEADER_LEN + manifest_len];
        let payload = &bytes[HEADER_LEN + manifest_len..];
        if hash32(payload) != payload_sha256 {
            return Err("V8FB: SHA-256 payload не совпадает с заголовком".into());
        }
        if manifest_raw.len() < 32 {
            return Err("V8FB: manifest короче контрольной суммы".into());
        }
        let (manifest_body, manifest_checksum) = manifest_raw.split_at(manifest_raw.len() - 32);
        if hash32(manifest_body).as_slice() != manifest_checksum {
            return Err("V8FB: SHA-256 manifest не совпадает".into());
        }
        let manifest = decode_manifest(manifest_body, version)?;

        if manifest.bundle_id.trim().is_empty() {
            return Err("V8FB: пустой bundle_id в manifest".into());
        }
        if manifest.platform_range.trim().is_empty() {
            return Err("V8FB: пустой platform_range в manifest".into());
        }
        let bundle_range = PlatformRange::parse(&manifest.platform_range)
            .map_err(|e| format!("V8FB: platform_range бандла: {e}"))?;
        if manifest.profiles.is_empty() {
            return Err("V8FB: бандл не содержит ни одного профиля".into());
        }

        let mut profile_ids: HashMap<&str, &ManifestProfile> = HashMap::new();
        let mut profile_ranges: HashMap<&str, PlatformRange> = HashMap::new();
        for p in &manifest.profiles {
            if p.id.trim().is_empty() {
                return Err("V8FB: пустой profile_id в manifest".into());
            }
            if profile_ids.insert(p.id.as_str(), p).is_some() {
                return Err(format!("V8FB: дублирующийся profile_id '{}'", p.id));
            }
            let range = validate_manifest_profile_meta(p, &bundle_range)?;
            profile_ranges.insert(p.id.as_str(), range);
        }
        let mut overlay_ids: HashMap<&str, &ManifestOverlay> = HashMap::new();
        for o in &manifest.overlays {
            if o.id.trim().is_empty() {
                return Err("V8FB: пустой overlay_id в manifest".into());
            }
            if profile_ids.contains_key(o.id.as_str()) {
                return Err(format!(
                    "V8FB: id '{}' занят одновременно профилем и overlay (id профилей и overlays должны быть уникальны глобально)",
                    o.id
                ));
            }
            if overlay_ids.insert(o.id.as_str(), o).is_some() {
                return Err(format!("V8FB: дублирующийся overlay_id '{}'", o.id));
            }
            let Some(target) = profile_ids.get(o.profile_id.as_str()) else {
                return Err(format!(
                    "V8FB: overlay '{}' ссылается на неизвестный профиль '{}'",
                    o.id, o.profile_id
                ));
            };
            validate_overlay_meta(o, target, &profile_ranges[target.id.as_str()])?;
        }
        for p in &manifest.profiles {
            let mut seen = std::collections::HashSet::new();
            for overlay_id in &p.overlays {
                if !seen.insert(overlay_id.as_str()) {
                    return Err(format!(
                        "V8FB: профиль '{}': дублирующийся overlay_id '{}'",
                        p.id, overlay_id
                    ));
                }
                let Some(overlay) = overlay_ids.get(overlay_id.as_str()) else {
                    return Err(format!(
                        "V8FB: профиль '{}' ссылается на неизвестный overlay '{overlay_id}'",
                        p.id
                    ));
                };
                if overlay.profile_id != p.id {
                    return Err(format!(
                        "V8FB: overlay '{overlay_id}' принадлежит профилю '{}', а указан у '{}'",
                        overlay.profile_id, p.id
                    ));
                }
            }
        }
        for o in &manifest.overlays {
            let target = profile_ids[o.profile_id.as_str()];
            if !target.overlays.iter().any(|id| id == &o.id) {
                return Err(format!(
                    "V8FB: overlay '{}' не указан в overlays профиля '{}'",
                    o.id, target.id
                ));
            }
        }

        let mut section_data: HashMap<(&str, &str), &[u8]> = HashMap::new();
        let mut section_ranges: Vec<(usize, usize)> = Vec::new();
        let mut overlay_section_counts: HashMap<&str, usize> = HashMap::new();
        for section in &manifest.sections {
            let owner = section.owner.as_str();
            let is_shared = owner.is_empty();
            if is_shared {
                // owner="" зарезервирован под shared-секции только в v2;
                // в v1 пустой владелец запрещён.
                if version != FORMAT_VERSION {
                    return Err(format!(
                        "V8FB: секция '{}': owner=\"\" (shared) недопустим в формате v1",
                        section.name
                    ));
                }
            } else if !profile_ids.contains_key(owner) && !overlay_ids.contains_key(owner) {
                return Err(format!(
                    "V8FB: секция '{}' ссылается на неизвестного владельца '{}'",
                    section.name, section.owner
                ));
            }
            if !REQUIRED_SECTIONS.contains(&section.name.as_str()) {
                return Err(format!(
                    "V8FB: неизвестная секция '{}' у '{}'",
                    section.name, section.owner
                ));
            }
            let start = section.offset as usize;
            let end = start
                .checked_add(section.len as usize)
                .ok_or("V8FB: переполнение смещения секции")?;
            if end > payload.len() {
                return Err(format!(
                    "V8FB: секция {}:{} выходит за payload ({start}..{end} > {})",
                    section.owner,
                    section.name,
                    payload.len()
                ));
            }
            let data = &payload[start..end];
            if hash32(data) != section.sha256 {
                return Err(format!(
                    "V8FB: SHA-256 секции {}:{} не совпадает",
                    section.owner, section.name
                ));
            }
            section_ranges.push((start, end));
            if overlay_ids.contains_key(owner) {
                *overlay_section_counts.entry(owner).or_default() += 1;
            }
            if section_data
                .insert((owner, section.name.as_str()), data)
                .is_some()
            {
                if is_shared {
                    return Err(format!(
                        "V8FB: дублирующаяся shared-секция '{}' (owner=\"\")",
                        section.name
                    ));
                }
                return Err(format!(
                    "V8FB: дублирующаяся секция {}:{}",
                    section.owner, section.name
                ));
            }
        }
        section_ranges.sort_unstable();
        let mut cursor = 0usize;
        for (start, end) in section_ranges {
            if start < cursor {
                return Err("V8FB: секции payload перекрываются".into());
            }
            if start > cursor {
                return Err(format!(
                    "V8FB: в payload есть неиспользуемые байты {cursor}..{start}"
                ));
            }
            cursor = end;
        }
        if cursor != payload.len() {
            return Err(format!(
                "V8FB: в payload есть неиспользуемые байты в конце {cursor}..{}",
                payload.len()
            ));
        }
        for o in &manifest.overlays {
            if !overlay_section_counts.contains_key(o.id.as_str()) {
                return Err(format!("V8FB: overlay '{}' не содержит секций", o.id));
            }
        }

        for entry in &manifest.profiles {
            for required in REQUIRED_SECTIONS {
                let has_owner_section = section_data.contains_key(&(entry.id.as_str(), *required));
                let has_shared_section = section_data.contains_key(&(SHARED_OWNER, *required));
                if !has_owner_section && !has_shared_section {
                    return Err(format!(
                        "V8FB: у профиля '{}' нет секции '{required}'",
                        entry.id
                    ));
                }
            }
            let n_overlays = entry.overlays.len();
            if n_overlays > 8 {
                return Err(format!(
                    "V8FB: профиль '{}': слишком много overlays ({n_overlays})",
                    entry.id
                ));
            }
        }

        let slots = manifest
            .profiles
            .iter()
            .map(|entry| ProfileSlot::new(entry.overlays.len()))
            .collect();
        let overlay_count = manifest.overlays.len();
        let section_count = manifest.sections.len();
        Ok(Self {
            bundle_id: manifest.bundle_id,
            platform_range: manifest.platform_range,
            format_version: version,
            slots,
            payload_sha256,
            overlay_count,
            section_count,
            manifest_profiles: manifest.profiles,
            manifest_overlays: manifest.overlays,
            manifest_sections: manifest.sections,
            raw_payload: Arc::from(payload),
        })
    }

    pub fn load_file(path: impl AsRef<Path>) -> Result<Self, String> {
        Self::load_file_limited(path.as_ref(), crate::auto_bundle::BUNDLE_MAX_BYTES)
    }

    /// Загрузка с явным лимитом размера файла (для тестов и защиты от OOM).
    fn load_file_limited(path: &Path, limit: u64) -> Result<Self, String> {
        let bytes = crate::auto_bundle::read_file_limited(path, limit)?;
        Self::from_bytes(&bytes).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Ленивая загрузка файла: структурные проверки выполняются сразу,
    /// декодирование профиля — при `resolve`/`validate_all`.
    pub fn load_file_lazy(path: impl AsRef<Path>) -> Result<Self, String> {
        Self::load_file_limited_lazy(path.as_ref(), crate::auto_bundle::BUNDLE_MAX_BYTES)
    }

    fn load_file_limited_lazy(path: &Path, limit: u64) -> Result<Self, String> {
        let bytes = crate::auto_bundle::read_file_limited(path, limit)?;
        Self::from_bytes_lazy(&bytes).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        if self.manifest_profiles.is_empty() {
            return Err("V8FB: нельзя собрать бандл без профилей".into());
        }
        self.validate_all()?;
        let manifest = Manifest {
            bundle_id: self.bundle_id.clone(),
            platform_range: self.platform_range.clone(),
            profiles: self.manifest_profiles.clone(),
            overlays: self.manifest_overlays.clone(),
            sections: self.manifest_sections.clone(),
        };
        match self.format_version {
            FORMAT_VERSION => assemble_bundle(&manifest, &self.raw_payload[..]),
            FORMAT_VERSION_V1 => assemble_bundle_v1(&manifest, &self.raw_payload[..]),
            other => Err(format!(
                "V8FB: неподдерживаемая версия формата {other} для to_bytes"
            )),
        }
    }

    pub fn bundle_id(&self) -> &str {
        &self.bundle_id
    }

    pub fn platform_range(&self) -> &str {
        &self.platform_range
    }

    /// Число базовых профилей в manifest.
    pub fn profile_count(&self) -> usize {
        self.manifest_profiles.len()
    }

    /// Число resolved-вариантов (база и комбинации `база+overlay`).
    pub fn resolved_variant_count(&self) -> usize {
        self.manifest_profiles
            .iter()
            .map(|entry| 1usize << entry.overlays.len())
            .sum()
    }

    /// Все базовые профили (декодирует и валидирует их при необходимости).
    pub fn profiles(&self) -> Result<Vec<&PlatformProfile>, String> {
        (0..self.manifest_profiles.len())
            .map(|idx| self.base_profile(idx))
            .collect()
    }

    /// Все resolved-варианты профилей (база и комбинации `база+overlay`)
    /// в порядке объявления профилей и масок overlay.
    pub fn resolved_variants(&self) -> Result<Vec<&PlatformProfile>, String> {
        let mut out = Vec::with_capacity(self.resolved_variant_count());
        for idx in 0..self.manifest_profiles.len() {
            let variants = self.slots[idx].variants.len();
            for mask in 0..variants {
                out.push(self.variant_profile(idx, mask as u32)?);
            }
        }
        Ok(out)
    }

    pub fn payload_sha256(&self) -> [u8; 32] {
        self.payload_sha256
    }

    pub fn payload_sha256_hex(&self) -> String {
        hex(&self.payload_sha256)
    }

    pub fn overlay_count(&self) -> usize {
        self.overlay_count
    }

    pub fn section_count(&self) -> usize {
        self.section_count
    }

    /// Выбор resolved-варианта профиля.
    ///
    /// Варианты = база + комбинации `база+overlay`. При заданном `platform`
    /// активные overlay выбираются по их `platform_range` (затем вариант
    /// сверяется с format/xml_schema/compat по своим effective-полям).
    /// Без `platform`, но с хотя бы одним из `format`/`xml_schema`/`compat`
    /// перебираются все варианты и каждый матчится по своим effective-полям
    /// (база 8.3.23/2.16 и overlay 8.3.27/2.20 различимы по XML-схеме).
    /// Полностью пустой селектор (`resolve_default`) для совместимости
    /// применяет все объявленные overlay профиля.
    pub fn resolve(&self, selector: &ProfileSelector) -> Result<&PlatformProfile, String> {
        let platform_version = selector
            .platform
            .as_ref()
            .and_then(|raw| Version::parse(raw.trim()).ok());
        let mut selector_errors: Vec<String> = Vec::new();
        if let Some(raw) = &selector.platform
            && let Err(e) = Version::parse(raw.trim())
        {
            selector_errors.push(format!("platform: {e}"));
        }
        if let Some(raw) = &selector.xml_schema
            && let Err(e) = Version::parse(raw.trim())
        {
            selector_errors.push(format!("xml_schema: {e}"));
        }
        if let Some(raw) = &selector.compat {
            let trimmed = raw.trim();
            if trimmed != "*"
                && !trimmed.is_empty()
                && let Err(e) = Version::parse(trimmed)
            {
                selector_errors.push(format!("compat: {e}"));
            }
        }
        let has_effective_fields =
            selector.format.is_some() || selector.xml_schema.is_some() || selector.compat.is_some();
        let mut matched: Vec<(usize, u32)> = Vec::new();
        for (idx, entry) in self.manifest_profiles.iter().enumerate() {
            if selector.platform.is_some() {
                let Some(version) = &platform_version else {
                    continue;
                };
                let Ok(base_range) = PlatformRange::parse(&entry.platform_range) else {
                    continue;
                };
                if !base_range.contains(version) {
                    continue;
                }
                let mut mask = 0u32;
                let mut last_overlay = None;
                for (bit, overlay_id) in entry.overlays.iter().enumerate() {
                    let Some(o) = self.manifest_overlays.iter().find(|o| &o.id == overlay_id)
                    else {
                        continue;
                    };
                    if let Ok(range) = PlatformRange::parse(&o.platform_range)
                        && range.contains(version)
                    {
                        mask |= 1u32 << bit;
                        last_overlay = Some(o);
                    }
                }
                let meta = variant_meta(entry, last_overlay);
                if selector.matches_effective(meta.format, meta.xml_schema, meta.compat) {
                    matched.push((idx, mask));
                }
            } else if !has_effective_fields {
                // resolve_default без полей селектора: совместимое поведение —
                // применить все объявленные overlay профиля.
                let mask = (1u32 << entry.overlays.len()) - 1;
                matched.push((idx, mask));
            } else {
                for mask in 0..(1u32 << entry.overlays.len()) {
                    let (_, last_overlay) =
                        active_variant_overlay(entry, &self.manifest_overlays, mask)?;
                    let meta = variant_meta(entry, last_overlay);
                    if selector.matches_effective(meta.format, meta.xml_schema, meta.compat) {
                        matched.push((idx, mask));
                    }
                }
            }
        }
        if let [(idx, mask)] = matched.as_slice() {
            return self.variant_profile(*idx, *mask);
        }
        if matched.is_empty() {
            let mut available = Vec::new();
            for entry in &self.manifest_profiles {
                for mask in 0..(1u32 << entry.overlays.len()) {
                    let (active_ids, last_overlay) =
                        active_variant_overlay(entry, &self.manifest_overlays, mask)?;
                    let meta = variant_meta(entry, last_overlay);
                    let id = effective_variant_id(entry, &active_ids);
                    let active = if active_ids.is_empty() {
                        String::new()
                    } else {
                        format!(", active_overlays={active_ids:?}")
                    };
                    available.push(format!(
                        "{id} (platform={}, range={}, format={}, xml={}, compat={:?}, overlays={:?}{active})",
                        meta.platform,
                        meta.platform_range,
                        meta.format,
                        meta.xml_schema,
                        meta.compat,
                        active_ids
                    ));
                }
            }
            let reason = if selector_errors.is_empty() {
                String::new()
            } else {
                format!("; {}", selector_errors.join("; "))
            };
            return Err(format!(
                "V8FB '{}': нет профиля под селектор platform={:?}, format={:?}, xml={:?}, compat={:?}{reason}; доступны: {}",
                self.bundle_id,
                selector.platform,
                selector.format,
                selector.xml_schema,
                selector.compat,
                available.join("; ")
            ));
        }
        let mut ids: Vec<String> = Vec::with_capacity(matched.len());
        for &(idx, mask) in &matched {
            let entry = &self.manifest_profiles[idx];
            let (active_ids, _) = active_variant_overlay(entry, &self.manifest_overlays, mask)?;
            ids.push(effective_variant_id(entry, &active_ids));
        }
        Err(format!(
            "V8FB '{}': селектор неоднозначен, подходят профили: {}",
            self.bundle_id,
            ids.join(", ")
        ))
    }

    pub fn resolve_default(&self) -> Result<&PlatformProfile, String> {
        self.resolve(&ProfileSelector::default())
    }

    /// Полная проверка lazy-бандла: декодирует и валидирует все базовые
    /// профили и все overlay-варианты, а также все секции manifest, включая
    /// shared и неиспользуемые/перекрытые секции (ошибки кэшируются в слотах).
    pub fn validate_all(&self) -> Result<(), String> {
        for idx in 0..self.manifest_profiles.len() {
            self.base_profile(idx)?;
            let variants = self.slots[idx].variants.len();
            for mask in 1..variants {
                self.variant_profile(idx, mask as u32)?;
            }
        }
        for section in &self.manifest_sections {
            self.decode_section_slice(section)?;
        }
        Ok(())
    }

    fn decode_section_slice(&self, section: &ManifestSection) -> Result<Cow<'_, [u8]>, String> {
        let start = section.offset as usize;
        let end = start
            .checked_add(section.len as usize)
            .ok_or("V8FB: переполнение смещения секции")?;
        let stored = self.raw_payload.get(start..end).ok_or_else(|| {
            format!(
                "V8FB: секция {}:{} выходит за payload ({start}..{end})",
                section.owner, section.name
            )
        })?;
        decode_section_payload(section, stored)
    }

    fn decode_section_by_owner(&self, owner: &str, name: &str) -> Result<Cow<'_, [u8]>, String> {
        self.manifest_sections
            .iter()
            .find(|section| section.owner == owner && section.name == name)
            .ok_or_else(|| format!("V8FB: нет секции '{name}' у '{owner}'"))
            .and_then(|section| self.decode_section_slice(section))
    }

    fn base_sections(&self, idx: usize) -> Result<HashMap<&str, Cow<'_, [u8]>>, String> {
        let entry = &self.manifest_profiles[idx];
        let mut sections = HashMap::new();
        // Сначала секции конкретного профиля (они перекрывают shared), затем
        // shared-секции для имён, не перекрытых владельцем. Распаковка shared
        // остаётся ленивой: перекрытая shared-секция не декодируется.
        for section in &self.manifest_sections {
            if section.owner == entry.id {
                sections.insert(section.name.as_str(), self.decode_section_slice(section)?);
            }
        }
        for section in &self.manifest_sections {
            if section.owner == SHARED_OWNER && !sections.contains_key(section.name.as_str()) {
                sections.insert(section.name.as_str(), self.decode_section_slice(section)?);
            }
        }
        Ok(sections)
    }

    fn compute_base_profile(&self, idx: usize) -> Result<PlatformProfile, String> {
        let entry = &self.manifest_profiles[idx];
        let sections = self.base_sections(idx)?;
        let profile = decode_profile_from_sections(entry, &sections)?;
        profile
            .validate()
            .map_err(|e| format!("{e} (профиль '{}')", entry.id))?;
        Ok(profile)
    }

    fn compute_variant_profile(
        &self,
        idx: usize,
        mask: u32,
        base: &PlatformProfile,
    ) -> Result<PlatformProfile, String> {
        let entry = &self.manifest_profiles[idx];
        let (active_ids, last_overlay) =
            active_variant_overlay(entry, &self.manifest_overlays, mask)?;
        // Для каждого имени секции последний активный overlay, содержащий её,
        // перекрывает базу (как при сборке merged-карты в строгом пути).
        let mut override_provider: HashMap<&str, &str> = HashMap::new();
        for overlay_id in &active_ids {
            for section in &self.manifest_sections {
                if section.owner == *overlay_id {
                    override_provider.insert(section.name.as_str(), overlay_id.as_str());
                }
            }
        }
        let mut templates = None;
        let mut item_meta = None;
        let mut contexts = None;
        let mut oracle_props = None;
        let mut color_maps = None;
        let mut events = None;
        let mut std_pictures = None;
        let mut std_commands = None;
        let mut attrs_settings = None;
        let mut layout = None;
        for name in REQUIRED_SECTIONS {
            let Some(provider) = override_provider.get(*name) else {
                continue;
            };
            let data = self.decode_section_by_owner(provider, name).map_err(|e| {
                if e.contains("нет секции") {
                    format!("V8FB: у профиля '{}' нет секции '{name}'", entry.id)
                } else {
                    e
                }
            })?;
            let data = data.as_ref();
            match *name {
                SECTION_TEMPLATES => templates = Some(decode_templates_section(data)?),
                SECTION_ITEM_META => item_meta = Some(decode_item_meta_section(data)?),
                SECTION_CONTEXTS => contexts = Some(decode_contexts_section(data)?),
                SECTION_ORACLE_PROPS => oracle_props = Some(decode_oracle_props_section(data)?),
                SECTION_COLOR_MAPS => color_maps = Some(decode_color_maps_section(data)?),
                SECTION_EVENTS => events = Some(decode_string_map_section(data, "events")?),
                SECTION_STD_PICTURES => {
                    std_pictures = Some(decode_string_map_section(data, "std_pictures")?)
                }
                SECTION_STD_COMMANDS => {
                    std_commands = Some(decode_nested_string_map_section(data)?)
                }
                SECTION_ATTRS_SETTINGS => {
                    attrs_settings = Some(decode_attrs_settings_section(data)?)
                }
                SECTION_LAYOUT => layout = Some(decode_layout_section(data)?),
                _ => {}
            }
        }
        let mut layout = match layout {
            Some(layout) => layout,
            None => base.layout.clone(),
        };
        if let Some(o) = last_overlay {
            layout.platform_version = platform_version_code(&o.platform)?;
            let parts: Vec<&str> = o.platform.split('.').collect();
            layout.platform_version_patch = if parts.len() == 4 {
                parts[3].to_string()
            } else {
                "0".to_string()
            };
        }
        let meta = variant_meta(entry, last_overlay);
        let profile = PlatformProfile {
            id: effective_variant_id(entry, &active_ids),
            platform: meta.platform.to_string(),
            platform_range: meta.platform_range.to_string(),
            format: meta.format.to_string(),
            xml_schema: meta.xml_schema.to_string(),
            compat: meta.compat.to_vec(),
            overlays: active_ids.clone(),
            layout,
            templates: match templates {
                Some(value) => value,
                None => base.templates.clone(),
            },
            item_meta: match item_meta {
                Some(value) => value,
                None => base.item_meta.clone(),
            },
            contexts: match contexts {
                Some(value) => value,
                None => base.contexts.clone(),
            },
            oracle_props: match oracle_props {
                Some(value) => value,
                None => base.oracle_props.clone(),
            },
            color_maps: match color_maps {
                Some(value) => value,
                None => base.color_maps.clone(),
            },
            events: match events {
                Some(value) => value,
                None => base.events.clone(),
            },
            std_pictures: match std_pictures {
                Some(value) => value,
                None => base.std_pictures.clone(),
            },
            std_commands: match std_commands {
                Some(value) => value,
                None => base.std_commands.clone(),
            },
            attrs_settings: match attrs_settings {
                Some(value) => value,
                None => base.attrs_settings.clone(),
            },
        };
        profile
            .validate()
            .map_err(|e| format!("{e} (профиль '{}', overlay {:?})", entry.id, active_ids))?;
        validate_overlay_monotonic(base, &profile)
            .map_err(|e| format!("{e} (профиль '{}', overlay {:?})", entry.id, active_ids))?;
        Ok(profile)
    }

    fn base_profile(&self, idx: usize) -> Result<&PlatformProfile, String> {
        let slot = &self.slots[idx].base;
        match slot.get_or_init(|| self.compute_base_profile(idx)) {
            Ok(profile) => Ok(profile),
            Err(error) => Err(error.clone()),
        }
    }

    fn variant_profile(&self, idx: usize, mask: u32) -> Result<&PlatformProfile, String> {
        if mask == 0 {
            return self.base_profile(idx);
        }
        let slot = &self.slots[idx].variants[mask as usize];
        match slot.get_or_init(|| {
            let base = self.base_profile(idx)?;
            self.compute_variant_profile(idx, mask, base)
        }) {
            Ok(profile) => Ok(profile),
            Err(error) => Err(error.clone()),
        }
    }
}

/// Максимум записей process-кэша бандлов (вытеснение произвольной записи).
const PROCESS_BUNDLE_CACHE_MAX: usize = 8;

struct CachedBundle {
    len: u64,
    modified: Option<SystemTime>,
    prefix_sha256: [u8; 32],
    bundle: Arc<CompiledBundle>,
}

static PROCESS_BUNDLES: OnceLock<Mutex<HashMap<PathBuf, CachedBundle>>> = OnceLock::new();

/// Сколько байт с начала файла входит в отпечаток кэша бандла.
const FINGERPRINT_PREFIX_BYTES: u64 = 4096;

type BundleFingerprint = (u64, Option<SystemTime>, [u8; 32]);

/// Отпечаток файла: длина + mtime + SHA-256 первых `FINGERPRINT_PREFIX_BYTES`
/// байт (заголовок и начало manifest). Хэш префикса обнаруживает замену файла
/// той же длины с тем же mtime, если изменился заголовок/magic/начало manifest;
/// изменение только в хвосте при неизменных длине и mtime не обнаруживается
/// (осознанный компромисс, см. docs/development.md).
fn file_fingerprint(path: &Path) -> Result<BundleFingerprint, String> {
    use std::io::Read as _;
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let metadata = file
        .metadata()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let len = metadata.len();
    let modified = metadata.modified().ok();
    let mut prefix = Vec::with_capacity(FINGERPRINT_PREFIX_BYTES as usize);
    (&file)
        .take(FINGERPRINT_PREFIX_BYTES)
        .read_to_end(&mut prefix)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    hasher.update(&prefix);
    let prefix_sha256: [u8; 32] = hasher.finalize().into();
    Ok((len, modified, prefix_sha256))
}

fn insert_cached_bundle(
    cache: &mut HashMap<PathBuf, CachedBundle>,
    key: PathBuf,
    entry: CachedBundle,
) -> Arc<CompiledBundle> {
    if !cache.contains_key(&key) {
        while cache.len() >= PROCESS_BUNDLE_CACHE_MAX {
            let Some(victim) = cache.keys().next().cloned() else {
                break;
            };
            cache.remove(&victim);
        }
    }
    let bundle = entry.bundle.clone();
    cache.insert(key, entry);
    bundle
}

/// Загрузка бандла с кэшем за процессом по каноническому пути и отпечатку
/// файла (длина + mtime + SHA-256 первых 4 КиБ). При замене файла по тому же
/// пути (включая `--refresh` авто-режима) кэш перечитывает бандл; размер кэша
/// ограничен.
pub fn load_process(path: impl AsRef<Path>) -> Result<Arc<CompiledBundle>, String> {
    let path = path.as_ref();
    let key = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let fingerprint = file_fingerprint(&key)?;
    let cache = PROCESS_BUNDLES.get_or_init(|| Mutex::new(HashMap::new()));
    {
        let guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cached) = guard.get(&key)
            && (cached.len, cached.modified, cached.prefix_sha256) == fingerprint
        {
            return Ok(cached.bundle.clone());
        }
    }
    let loaded = Arc::new(CompiledBundle::load_file_lazy(&key)?);
    // Кэшируем, только если файл не изменился за время чтения.
    let stable = file_fingerprint(&key).is_ok_and(|after| after == fingerprint);
    if !stable {
        return Ok(loaded);
    }
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    Ok(insert_cached_bundle(
        &mut guard,
        key,
        CachedBundle {
            len: fingerprint.0,
            modified: fingerprint.1,
            prefix_sha256: fingerprint.2,
            bundle: loaded,
        },
    ))
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex(&hash32(data))
}

fn hash32(data: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize().into()
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

// ---------------------------------------------------------------------------
// Бинарный кодек.
// ---------------------------------------------------------------------------

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn take(&mut self, n: usize, what: &str) -> Result<&'a [u8], String> {
        if n > self.remaining() {
            return Err(format!(
                "V8FB: неожиданный конец данных ({what}, нужно {n} байт, осталось {})",
                self.remaining()
            ));
        }
        let out = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(out)
    }

    fn u8(&mut self, what: &str) -> Result<u8, String> {
        Ok(self.take(1, what)?[0])
    }

    fn bool(&mut self, what: &str) -> Result<bool, String> {
        match self.u8(what)? {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(format!("V8FB: {what}: неверный bool {other}")),
        }
    }

    fn u16(&mut self, what: &str) -> Result<u16, String> {
        let b = self.take(2, what)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self, what: &str) -> Result<u32, String> {
        let b = self.take(4, what)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn u64(&mut self, what: &str) -> Result<u64, String> {
        let b = self.take(8, what)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn i64(&mut self, what: &str) -> Result<i64, String> {
        Ok(self.u64(what)? as i64)
    }

    fn count(&mut self, what: &str) -> Result<usize, String> {
        let n = self.u32(what)? as usize;
        if n > self.remaining() {
            return Err(format!(
                "V8FB: {what}: заявлено {n} элементов, а осталось {} байт",
                self.remaining()
            ));
        }
        Ok(n)
    }

    fn string(&mut self, what: &str) -> Result<String, String> {
        let len = self.u32(what)? as usize;
        if len > self.remaining() {
            return Err(format!(
                "V8FB: {what}: заявлена строка длины {len}, а осталось {} байт",
                self.remaining()
            ));
        }
        let bytes = self.take(len, what)?;
        let mut buf = Vec::new();
        buf.try_reserve_exact(len)
            .map_err(|_| format!("V8FB: {what}: не удалось выделить память под строку"))?;
        buf.extend_from_slice(bytes);
        String::from_utf8(buf).map_err(|e| format!("V8FB: {what}: строка не UTF-8: {e}"))
    }

    fn opt_string(&mut self, what: &str) -> Result<Option<String>, String> {
        if self.bool(what)? {
            Ok(Some(self.string(what)?))
        } else {
            Ok(None)
        }
    }

    fn opt_u32(&mut self, what: &str) -> Result<Option<u32>, String> {
        if self.bool(what)? {
            Ok(Some(self.u32(what)?))
        } else {
            Ok(None)
        }
    }

    fn finish(&self, what: &str) -> Result<(), String> {
        if self.remaining() != 0 {
            return Err(format!(
                "V8FB: {what}: лишние {} байт в конце секции",
                self.remaining()
            ));
        }
        Ok(())
    }
}

fn bounded_capacity(count: usize, remaining: usize, min_item_bytes: usize) -> usize {
    count
        .min(remaining / min_item_bytes.max(1))
        .min(MAX_PREALLOC)
}

fn vec_with_bounded_capacity<T>(
    count: usize,
    remaining: usize,
    min_item_bytes: usize,
    what: &str,
) -> Result<Vec<T>, String> {
    let mut out = Vec::new();
    let cap = bounded_capacity(count, remaining, min_item_bytes);
    if cap > 0 {
        out.try_reserve_exact(cap)
            .map_err(|_| format!("V8FB: {what}: не удалось выделить память"))?;
    }
    Ok(out)
}

fn map_with_bounded_capacity<K: Eq + std::hash::Hash, V>(
    count: usize,
    remaining: usize,
    min_item_bytes: usize,
    what: &str,
) -> Result<HashMap<K, V>, String> {
    let mut out = HashMap::new();
    let cap = bounded_capacity(count, remaining, min_item_bytes);
    if cap > 0 {
        out.try_reserve(cap)
            .map_err(|_| format!("V8FB: {what}: не удалось выделить память"))?;
    }
    Ok(out)
}

fn try_push<T>(vec: &mut Vec<T>, value: T, what: &str) -> Result<(), String> {
    if vec.len() == vec.capacity() {
        vec.try_reserve(1)
            .map_err(|_| format!("V8FB: {what}: не удалось выделить память"))?;
    }
    vec.push(value);
    Ok(())
}

fn try_insert<K: Eq + std::hash::Hash, V>(
    map: &mut HashMap<K, V>,
    key: K,
    value: V,
    what: &str,
) -> Result<(), String> {
    map.try_reserve(1)
        .map_err(|_| format!("V8FB: {what}: не удалось выделить память"))?;
    map.insert(key, value);
    Ok(())
}

fn insert_unique<K: Eq + std::hash::Hash + std::fmt::Debug, V>(
    map: &mut HashMap<K, V>,
    key: K,
    value: V,
    what: &str,
) -> Result<(), String> {
    if map.contains_key(&key) {
        return Err(format!("V8FB: {what}: дублирующийся ключ {key:?}"));
    }
    try_insert(map, key, value, what)
}

fn put_u8(out: &mut Vec<u8>, v: u8) {
    out.push(v);
}

fn put_bool(out: &mut Vec<u8>, v: bool) {
    out.push(u8::from(v));
}

fn put_u16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_usize(out: &mut Vec<u8>, v: usize, what: &str) -> Result<(), String> {
    let n = u32::try_from(v).map_err(|_| format!("V8FB: {what}: значение {v} не влезает в u32"))?;
    put_u32(out, n);
    Ok(())
}

fn put_u64(out: &mut Vec<u8>, v: u64) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_i64(out: &mut Vec<u8>, v: i64) {
    put_u64(out, v as u64);
}

fn put_str(out: &mut Vec<u8>, s: &str) -> Result<(), String> {
    put_usize(out, s.len(), "string length")?;
    out.extend_from_slice(s.as_bytes());
    Ok(())
}

fn put_opt_str(out: &mut Vec<u8>, s: Option<&str>) -> Result<(), String> {
    match s {
        Some(v) => {
            put_bool(out, true);
            put_str(out, v)?;
        }
        None => put_bool(out, false),
    }
    Ok(())
}

fn put_node(out: &mut Vec<u8>, node: &Node) -> Result<(), String> {
    match node {
        Node::List(items) => {
            put_u8(out, 0);
            put_usize(out, items.len(), "node list len")?;
            for item in items {
                put_node(out, item)?;
            }
        }
        Node::Str(s) => {
            put_u8(out, 1);
            put_str(out, s)?;
        }
        Node::Atom(s) => {
            put_u8(out, 2);
            put_str(out, s)?;
        }
    }
    Ok(())
}

fn read_node(r: &mut Reader<'_>, depth: usize) -> Result<Node, String> {
    if depth > MAX_NODE_DEPTH {
        return Err("V8FB: превышена максимальная глубина AST".into());
    }
    match r.u8("node tag")? {
        0 => {
            let count = r.count("node list")?;
            // Глубоко вложенные списки: не резервируем по заявленному count,
            // память выделяется только под фактически разобранные элементы.
            let mut items = Vec::new();
            for _ in 0..count {
                let item = read_node(r, depth + 1)?;
                try_push(&mut items, item, "node list")?;
            }
            Ok(Node::List(items))
        }
        1 => Ok(Node::Str(r.string("node str")?)),
        2 => Ok(Node::Atom(r.string("node atom")?)),
        other => Err(format!("V8FB: неизвестный тег узла AST {other}")),
    }
}

fn sorted_keys<V>(map: &HashMap<String, V>) -> Vec<&String> {
    let mut keys: Vec<&String> = map.keys().collect();
    keys.sort();
    keys
}

fn put_path(out: &mut Vec<u8>, path: &[usize]) -> Result<(), String> {
    put_usize(out, path.len(), "path len")?;
    for &idx in path {
        put_usize(out, idx, "path index")?;
    }
    Ok(())
}

fn read_path(r: &mut Reader<'_>) -> Result<Vec<usize>, String> {
    let count = r.count("path len")?;
    let mut out = vec_with_bounded_capacity(count, r.remaining(), 4, "path len")?;
    for _ in 0..count {
        let idx = r.u32("path index")? as usize;
        try_push(&mut out, idx, "path len")?;
    }
    Ok(out)
}

fn put_paths(out: &mut Vec<u8>, paths: &[Vec<usize>]) -> Result<(), String> {
    put_usize(out, paths.len(), "paths count")?;
    for path in paths {
        put_path(out, path)?;
    }
    Ok(())
}

fn read_paths(r: &mut Reader<'_>) -> Result<Vec<Vec<usize>>, String> {
    let count = r.count("paths count")?;
    let mut out = vec_with_bounded_capacity(count, r.remaining(), 4, "paths count")?;
    for _ in 0..count {
        let path = read_path(r)?;
        try_push(&mut out, path, "paths count")?;
    }
    Ok(out)
}

fn put_form_path(out: &mut Vec<u8>, path: &FormPath) -> Result<(), String> {
    match path {
        FormPath::Head(idx) => {
            put_u8(out, 0);
            put_usize(out, *idx, "form path head")?;
        }
        FormPath::Tail(idx) => {
            put_u8(out, 1);
            put_usize(out, *idx, "form path tail")?;
        }
    }
    Ok(())
}

fn read_form_path(r: &mut Reader<'_>) -> Result<FormPath, String> {
    match r.u8("form path tag")? {
        0 => Ok(FormPath::Head(r.u32("form path head")? as usize)),
        1 => Ok(FormPath::Tail(r.u32("form path tail")? as usize)),
        other => Err(format!("V8FB: неизвестный тег FormPath {other}")),
    }
}

fn encode_templates(map: &HashMap<String, Node>) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    put_usize(&mut out, map.len(), "templates count")?;
    for key in sorted_keys(map) {
        put_str(&mut out, key)?;
        put_node(&mut out, &map[key])?;
    }
    Ok(out)
}

fn decode_templates(r: &mut Reader<'_>) -> Result<HashMap<String, Node>, String> {
    let count = r.count("templates count")?;
    let mut out = map_with_bounded_capacity(count, r.remaining(), 5, "templates count")?;
    for _ in 0..count {
        let key = r.string("template key")?;
        let node = read_node(r, 0)?;
        insert_unique(&mut out, key, node, "templates")?;
    }
    Ok(out)
}

fn encode_item_meta(map: &HashMap<String, ItemMeta>) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    put_usize(&mut out, map.len(), "item_meta count")?;
    for tag in sorted_keys(map) {
        let meta = &map[tag];
        put_str(&mut out, tag)?;
        put_str(&mut out, &meta.class_uuid)?;
        put_usize(&mut out, meta.name_idx, "item_meta name_idx")?;
        match meta.children_at {
            Some(v) => {
                put_bool(&mut out, true);
                put_usize(&mut out, v, "item_meta children_at")?;
            }
            None => put_bool(&mut out, false),
        }
        put_usize(&mut out, meta.nested.len(), "item_meta nested count")?;
        for (pos, tag) in &meta.nested {
            put_usize(&mut out, *pos, "item_meta nested pos")?;
            put_str(&mut out, tag)?;
        }
    }
    Ok(out)
}

fn decode_item_meta(r: &mut Reader<'_>) -> Result<HashMap<String, ItemMeta>, String> {
    let count = r.count("item_meta count")?;
    let mut out = map_with_bounded_capacity(count, r.remaining(), 8, "item_meta count")?;
    for _ in 0..count {
        let tag = r.string("item_meta tag")?;
        let class_uuid = r.string("item_meta class_uuid")?;
        let name_idx = r.u32("item_meta name_idx")? as usize;
        let children_at = r.opt_u32("item_meta children_at")?.map(|x| x as usize);
        let nested_count = r.count("item_meta nested count")?;
        let mut nested =
            vec_with_bounded_capacity(nested_count, r.remaining(), 8, "item_meta nested count")?;
        for _ in 0..nested_count {
            let pos = r.u32("item_meta nested pos")? as usize;
            let tag = r.string("item_meta nested tag")?;
            try_push(&mut nested, (pos, tag), "item_meta nested")?;
        }
        insert_unique(
            &mut out,
            tag,
            ItemMeta {
                class_uuid,
                name_idx,
                children_at,
                nested,
            },
            "item_meta",
        )?;
    }
    Ok(out)
}

fn encode_contexts(map: &HashMap<String, HashMap<String, PropSpec>>) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    put_usize(&mut out, map.len(), "contexts count")?;
    for ctx in sorted_keys(map) {
        put_str(&mut out, ctx)?;
        let props = &map[ctx];
        put_usize(&mut out, props.len(), "props count")?;
        for name in sorted_keys(props) {
            let spec = &props[name];
            put_str(&mut out, name)?;
            match &spec.path {
                Some(path) => {
                    put_bool(&mut out, true);
                    put_usize(&mut out, path.len(), "prop path len")?;
                    for seg in path {
                        match seg {
                            PathSeg::Idx(idx) => {
                                put_u8(&mut out, 0);
                                put_usize(&mut out, *idx, "prop path idx")?;
                            }
                            PathSeg::Key(key) => {
                                put_u8(&mut out, 1);
                                put_str(&mut out, key)?;
                            }
                        }
                    }
                }
                None => put_bool(&mut out, false),
            }
            put_str(&mut out, &spec.codec)?;
            put_opt_str(&mut out, spec.default.as_deref())?;
            put_bool(&mut out, spec.used);
            put_usize(&mut out, spec.map.len(), "prop map count")?;
            for key in sorted_keys(&spec.map) {
                put_str(&mut out, key)?;
                put_str(&mut out, &spec.map[key])?;
            }
            put_opt_str(&mut out, spec.default_key.as_deref())?;
        }
    }
    Ok(out)
}

fn decode_contexts(
    r: &mut Reader<'_>,
) -> Result<HashMap<String, HashMap<String, PropSpec>>, String> {
    let ctx_count = r.count("contexts count")?;
    let mut out = map_with_bounded_capacity(ctx_count, r.remaining(), 8, "contexts count")?;
    for _ in 0..ctx_count {
        let ctx = r.string("context name")?;
        let prop_count = r.count("props count")?;
        let mut props = map_with_bounded_capacity(prop_count, r.remaining(), 8, "props count")?;
        for _ in 0..prop_count {
            let name = r.string("prop name")?;
            let path = if r.bool("prop has path")? {
                let seg_count = r.count("prop path len")?;
                let mut path =
                    vec_with_bounded_capacity(seg_count, r.remaining(), 5, "prop path len")?;
                for _ in 0..seg_count {
                    let seg = match r.u8("prop path tag")? {
                        0 => PathSeg::Idx(r.u32("prop path idx")? as usize),
                        1 => PathSeg::Key(r.string("prop path key")?),
                        other => return Err(format!("V8FB: неизвестный сегмент пути {other}")),
                    };
                    try_push(&mut path, seg, "prop path")?;
                }
                Some(path)
            } else {
                None
            };
            let codec = r.string("prop codec")?;
            let default = r.opt_string("prop default")?;
            let used = r.bool("prop used")?;
            let map_count = r.count("prop map count")?;
            let mut map = map_with_bounded_capacity(map_count, r.remaining(), 8, "prop map count")?;
            for _ in 0..map_count {
                let key = r.string("prop map key")?;
                let value = r.string("prop map value")?;
                insert_unique(&mut map, key, value, "prop map")?;
            }
            let default_key = r.opt_string("prop default_key")?;
            insert_unique(
                &mut props,
                name,
                PropSpec {
                    path,
                    codec,
                    default,
                    used,
                    map,
                    default_key,
                },
                "props",
            )?;
        }
        insert_unique(&mut out, ctx, props, "contexts")?;
    }
    Ok(out)
}

fn encode_oracle_props(
    map: &HashMap<String, HashMap<String, OracleProp>>,
) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    put_usize(&mut out, map.len(), "oracle_props contexts count")?;
    for ctx in sorted_keys(map) {
        put_str(&mut out, ctx)?;
        let props = &map[ctx];
        put_usize(&mut out, props.len(), "oracle_props props count")?;
        for name in sorted_keys(props) {
            let op = &props[name];
            put_str(&mut out, name)?;
            put_str(&mut out, &op.kind)?;
            put_str(&mut out, &op.codec)?;
            put_opt_str(&mut out, op.catalog_type.as_deref())?;
            put_paths(&mut out, &op.paths)?;

            put_usize(&mut out, op.effects.len(), "effects count")?;
            for value in sorted_keys(&op.effects) {
                put_str(&mut out, value)?;
                let changes = &op.effects[value];
                put_usize(&mut out, changes.len(), "effect changes count")?;
                for (path, node) in changes {
                    put_path(&mut out, path)?;
                    put_node(&mut out, node)?;
                }
            }

            put_usize(&mut out, op.bag.len(), "bag count")?;
            for value in sorted_keys(&op.bag) {
                put_str(&mut out, value)?;
                let pairs = &op.bag[value];
                put_usize(&mut out, pairs.len(), "bag pairs count")?;
                for (key, node) in pairs {
                    put_str(&mut out, key)?;
                    put_node(&mut out, node)?;
                }
            }

            match op.insert_at {
                Some(idx) => {
                    put_bool(&mut out, true);
                    put_usize(&mut out, idx, "insert_at")?;
                }
                None => put_bool(&mut out, false),
            }

            put_usize(&mut out, op.event_paths.len(), "event_paths count")?;
            for ev in sorted_keys(&op.event_paths) {
                put_str(&mut out, ev)?;
                put_path(&mut out, &op.event_paths[ev])?;
            }

            put_usize(&mut out, op.event_guids.len(), "event_guids count")?;
            for ev in sorted_keys(&op.event_guids) {
                put_str(&mut out, ev)?;
                put_str(&mut out, &op.event_guids[ev])?;
            }

            put_usize(&mut out, op.form_paths.len(), "form_paths count")?;
            for path in &op.form_paths {
                put_form_path(&mut out, path)?;
            }

            put_usize(&mut out, op.form_effects.len(), "form_effects count")?;
            for value in sorted_keys(&op.form_effects) {
                put_str(&mut out, value)?;
                let changes = &op.form_effects[value];
                put_usize(&mut out, changes.len(), "form_effect changes count")?;
                for (path, node) in changes {
                    put_form_path(&mut out, path)?;
                    put_node(&mut out, node)?;
                }
            }
        }
    }
    Ok(out)
}

fn decode_oracle_props(
    r: &mut Reader<'_>,
) -> Result<HashMap<String, HashMap<String, OracleProp>>, String> {
    let ctx_count = r.count("oracle_props contexts count")?;
    let mut out =
        map_with_bounded_capacity(ctx_count, r.remaining(), 8, "oracle_props contexts count")?;
    for _ in 0..ctx_count {
        let ctx = r.string("oracle context")?;
        let prop_count = r.count("oracle_props props count")?;
        let mut props =
            map_with_bounded_capacity(prop_count, r.remaining(), 8, "oracle_props props count")?;
        for _ in 0..prop_count {
            let name = r.string("oracle prop name")?;
            let kind = r.string("oracle kind")?;
            let codec = r.string("oracle codec")?;
            let catalog_type = r.opt_string("oracle catalog_type")?;
            let paths = read_paths(r)?;

            let effect_count = r.count("effects count")?;
            let mut effects =
                map_with_bounded_capacity(effect_count, r.remaining(), 8, "effects count")?;
            for _ in 0..effect_count {
                let value = r.string("effect value")?;
                let change_count = r.count("effect changes count")?;
                let mut changes = vec_with_bounded_capacity(
                    change_count,
                    r.remaining(),
                    5,
                    "effect changes count",
                )?;
                for _ in 0..change_count {
                    let path = read_path(r)?;
                    let node = read_node(r, 0)?;
                    try_push(&mut changes, (path, node), "effect changes")?;
                }
                insert_unique(&mut effects, value, changes, "effects")?;
            }

            let bag_count = r.count("bag count")?;
            let mut bag = map_with_bounded_capacity(bag_count, r.remaining(), 8, "bag count")?;
            for _ in 0..bag_count {
                let value = r.string("bag value")?;
                let pair_count = r.count("bag pairs count")?;
                let mut pairs =
                    vec_with_bounded_capacity(pair_count, r.remaining(), 5, "bag pairs count")?;
                for _ in 0..pair_count {
                    let key = r.string("bag key")?;
                    let node = read_node(r, 0)?;
                    try_push(&mut pairs, (key, node), "bag pairs")?;
                }
                insert_unique(&mut bag, value, pairs, "bag")?;
            }

            let insert_at = r.opt_u32("insert_at")?.map(|x| x as usize);

            let ev_path_count = r.count("event_paths count")?;
            let mut event_paths =
                map_with_bounded_capacity(ev_path_count, r.remaining(), 8, "event_paths count")?;
            for _ in 0..ev_path_count {
                let ev = r.string("event path name")?;
                let path = read_path(r)?;
                insert_unique(&mut event_paths, ev, path, "event_paths")?;
            }

            let ev_guid_count = r.count("event_guids count")?;
            let mut event_guids =
                map_with_bounded_capacity(ev_guid_count, r.remaining(), 8, "event_guids count")?;
            for _ in 0..ev_guid_count {
                let ev = r.string("event guid name")?;
                let guid = r.string("event guid")?;
                insert_unique(&mut event_guids, ev, guid, "event_guids")?;
            }

            let form_path_count = r.count("form_paths count")?;
            let mut form_paths =
                vec_with_bounded_capacity(form_path_count, r.remaining(), 5, "form_paths count")?;
            for _ in 0..form_path_count {
                let fp = read_form_path(r)?;
                try_push(&mut form_paths, fp, "form_paths")?;
            }

            let form_effect_count = r.count("form_effects count")?;
            let mut form_effects = map_with_bounded_capacity(
                form_effect_count,
                r.remaining(),
                8,
                "form_effects count",
            )?;
            for _ in 0..form_effect_count {
                let value = r.string("form effect value")?;
                let change_count = r.count("form_effect changes count")?;
                let mut changes = vec_with_bounded_capacity(
                    change_count,
                    r.remaining(),
                    5,
                    "form_effect changes count",
                )?;
                for _ in 0..change_count {
                    let path = read_form_path(r)?;
                    let node = read_node(r, 0)?;
                    try_push(&mut changes, (path, node), "form_effect changes")?;
                }
                insert_unique(&mut form_effects, value, changes, "form_effects")?;
            }

            insert_unique(
                &mut props,
                name,
                OracleProp {
                    kind,
                    codec,
                    catalog_type,
                    paths,
                    effects,
                    bag,
                    insert_at,
                    event_paths,
                    event_guids,
                    form_paths,
                    form_effects,
                },
                "oracle_props",
            )?;
        }
        insert_unique(&mut out, ctx, props, "oracle_props")?;
    }
    Ok(out)
}

fn encode_color_maps(map: &HashMap<String, HashMap<String, i64>>) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    put_usize(&mut out, map.len(), "color_maps kinds count")?;
    for kind in sorted_keys(map) {
        put_str(&mut out, kind)?;
        let values = &map[kind];
        put_usize(&mut out, values.len(), "color_maps values count")?;
        for name in sorted_keys(values) {
            put_str(&mut out, name)?;
            put_i64(&mut out, values[name]);
        }
    }
    Ok(out)
}

fn decode_color_maps(r: &mut Reader<'_>) -> Result<HashMap<String, HashMap<String, i64>>, String> {
    let kind_count = r.count("color_maps kinds count")?;
    let mut out =
        map_with_bounded_capacity(kind_count, r.remaining(), 8, "color_maps kinds count")?;
    for _ in 0..kind_count {
        let kind = r.string("color map kind")?;
        let value_count = r.count("color_maps values count")?;
        let mut values =
            map_with_bounded_capacity(value_count, r.remaining(), 12, "color_maps values count")?;
        for _ in 0..value_count {
            let name = r.string("color name")?;
            let value = r.i64("color value")?;
            insert_unique(&mut values, name, value, "color_maps values")?;
        }
        insert_unique(&mut out, kind, values, "color_maps")?;
    }
    Ok(out)
}

fn encode_string_map(map: &HashMap<String, String>) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    put_usize(&mut out, map.len(), "string map count")?;
    for key in sorted_keys(map) {
        put_str(&mut out, key)?;
        put_str(&mut out, &map[key])?;
    }
    Ok(out)
}

fn decode_string_map(r: &mut Reader<'_>) -> Result<HashMap<String, String>, String> {
    let count = r.count("string map count")?;
    let mut out = map_with_bounded_capacity(count, r.remaining(), 8, "string map count")?;
    for _ in 0..count {
        let key = r.string("string map key")?;
        let value = r.string("string map value")?;
        insert_unique(&mut out, key, value, "string map")?;
    }
    Ok(out)
}

fn encode_nested_string_map(
    map: &HashMap<String, HashMap<String, String>>,
) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    put_usize(&mut out, map.len(), "nested map count")?;
    for ctx in sorted_keys(map) {
        put_str(&mut out, ctx)?;
        out.extend_from_slice(&encode_string_map(&map[ctx])?);
    }
    Ok(out)
}

fn decode_nested_string_map(
    r: &mut Reader<'_>,
) -> Result<HashMap<String, HashMap<String, String>>, String> {
    let count = r.count("nested map count")?;
    let mut out = map_with_bounded_capacity(count, r.remaining(), 8, "nested map count")?;
    for _ in 0..count {
        let ctx = r.string("nested map key")?;
        let value = decode_string_map(r)?;
        insert_unique(&mut out, ctx, value, "nested map")?;
    }
    Ok(out)
}

fn encode_layout(layout: &ProfileFormat) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    put_str(&mut out, &layout.platform_version)?;
    put_str(&mut out, &layout.platform_version_patch)?;
    put_i64(&mut out, layout.binary_version_major);
    put_i64(&mut out, layout.binary_version_minor);
    put_u32(&mut out, layout.form_format);
    put_u32(&mut out, layout.form_layout);
    Ok(out)
}

fn decode_layout(r: &mut Reader<'_>) -> Result<ProfileFormat, String> {
    Ok(ProfileFormat {
        platform_version: r.string("layout platform_version")?,
        platform_version_patch: r.string("layout platform_version_patch")?,
        binary_version_major: r.i64("layout binary_version_major")?,
        binary_version_minor: r.i64("layout binary_version_minor")?,
        form_format: r.u32("layout form_format")?,
        form_layout: r.u32("layout form_layout")?,
    })
}

// ---------------------------------------------------------------------------
// Manifest и сборка файла.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct ManifestProfile {
    id: String,
    platform: String,
    platform_range: String,
    format: String,
    xml_schema: String,
    compat: Vec<String>,
    overlays: Vec<String>,
}

#[derive(Debug, Clone)]
struct ManifestOverlay {
    id: String,
    profile_id: String,
    platform: String,
    platform_range: String,
    format: String,
    xml_schema: String,
    compat: Vec<String>,
}

#[derive(Debug, Clone)]
struct ManifestSection {
    owner: String,
    name: String,
    offset: u32,
    len: u32,
    sha256: [u8; 32],
    encoding: u8,
    raw_len: u32,
}

#[derive(Debug, Clone)]
struct Manifest {
    bundle_id: String,
    platform_range: String,
    profiles: Vec<ManifestProfile>,
    overlays: Vec<ManifestOverlay>,
    sections: Vec<ManifestSection>,
}

fn validate_manifest_profile_meta(
    p: &ManifestProfile,
    bundle_range: &PlatformRange,
) -> Result<PlatformRange, String> {
    if p.id.trim().is_empty() {
        return Err("V8FB: пустой profile_id в manifest".into());
    }
    let _ = platform_version_code(&p.platform)?;
    let _ = parse_form_format(&p.format)?;
    validate_xml_schema(&p.xml_schema)?;
    validate_platform_xml_pair(&p.platform, &p.xml_schema, &format!("профиль '{}'", p.id))?;
    validate_compat(&p.compat, &format!("профиль '{}'", p.id))?;
    let range = validate_platform_range(
        &p.platform_range,
        &p.platform,
        &format!("профиль '{}'", p.id),
    )?;
    if !range.is_subset_of(bundle_range) {
        return Err(format!(
            "V8FB: platform_range профиля '{}' ('{}') выходит за platform_range бандла",
            p.id, p.platform_range
        ));
    }
    Ok(range)
}

fn validate_overlay_meta(
    o: &ManifestOverlay,
    target: &ManifestProfile,
    target_range: &PlatformRange,
) -> Result<(), String> {
    let what = format!("overlay '{}'", o.id);
    if o.platform != target.platform {
        let ov_ver =
            Version::parse(&o.platform).map_err(|e| format!("V8FB: {what}: platform: {e}"))?;
        let target_ver = Version::parse(&target.platform)
            .map_err(|e| format!("V8FB: {what}: platform профиля: {e}"))?;
        if ov_ver.cmp_padded(&target_ver) != std::cmp::Ordering::Greater
            || !target_range.contains(&ov_ver)
        {
            return Err(format!(
                "V8FB: {what}: platform '{}' не совпадает с профилем '{}' ('{}') и не входит в его диапазон",
                o.platform, target.id, target.platform
            ));
        }
    }
    if o.format != target.format {
        return Err(format!(
            "V8FB: {what}: format '{}' не совпадает с профилем '{}' ('{}')",
            o.format, target.id, target.format
        ));
    }
    let xml_upgrade_ok = matches!(
        (target.xml_schema.as_str(), o.xml_schema.as_str()),
        ("2.14", "2.15") | ("2.16", "2.20")
    );
    if o.xml_schema != target.xml_schema && !xml_upgrade_ok {
        return Err(format!(
            "V8FB: {what}: xml_schema '{}' не совпадает с профилем '{}' ('{}')",
            o.xml_schema, target.id, target.xml_schema
        ));
    }
    validate_xml_schema(&o.xml_schema)?;
    validate_platform_xml_pair(&o.platform, &o.xml_schema, &what)?;
    validate_compat(&o.compat, &what)?;
    for item in &o.compat {
        if item == "*" && !target.compat.iter().any(|c| c == "*") {
            return Err(format!(
                "V8FB: {what}: compat '*' шире compat профиля '{}'",
                target.id
            ));
        }
        if !target.compat.iter().any(|c| c == "*" || c == item) {
            return Err(format!(
                "V8FB: {what}: compat '{item}' несовместим с профилем '{}' (compat: {:?})",
                target.id, target.compat
            ));
        }
    }
    let range = PlatformRange::parse(&o.platform_range)
        .map_err(|e| format!("V8FB: {what}: platform_range: {e}"))?;
    let ver = Version::parse(&o.platform).map_err(|e| format!("V8FB: {what}: platform: {e}"))?;
    if !range.contains(&ver) {
        return Err(format!(
            "V8FB: {what}: платформа '{}' не входит в platform_range '{}'",
            o.platform, o.platform_range
        ));
    }
    if !range.is_subset_of(target_range) {
        return Err(format!(
            "V8FB: {what}: platform_range '{}' выходит за platform_range профиля '{}' ('{}')",
            o.platform_range, target.id, target.platform_range
        ));
    }
    Ok(())
}

/// Монотонность overlay: overlay не может удалять или незаметно отключать
/// события/свойства базы. Проверяются глобальная карта `events` (имя и GUID),
/// контексты/свойства `oracle_props` (kind/codec/catalog_type/пути/effects/
/// bag/insert_at/form_paths/form_effects) и `event_data` (`event_guids`/
/// `event_paths` — GUID и путь каждого события базы). Добавлять новые
/// свойства/события/значения overlay может, но менять или удалять базовые —
/// нет (в частности, запрещён downgrade codec вроде `effects` -> `noop`).
fn validate_overlay_monotonic(
    base: &PlatformProfile,
    variant: &PlatformProfile,
) -> Result<(), String> {
    for (name, base_guid) in &base.events {
        match variant.events.get(name) {
            None => {
                return Err(format!(
                    "V8FB: overlay удаляет событие '{name}' из events базы"
                ));
            }
            Some(var_guid) if var_guid != base_guid => {
                return Err(format!(
                    "V8FB: overlay меняет GUID события '{name}' в events базы ('{base_guid}' -> '{var_guid}')"
                ));
            }
            Some(_) => {}
        }
    }
    for (ctx, base_props) in &base.oracle_props {
        let Some(var_props) = variant.oracle_props.get(ctx) else {
            return Err(format!(
                "V8FB: overlay удаляет контекст oracle_props '{ctx}'"
            ));
        };
        for (prop, base_spec) in base_props {
            let Some(var_spec) = var_props.get(prop) else {
                return Err(format!(
                    "V8FB: overlay удаляет свойство oracle_props {ctx}.{prop}"
                ));
            };
            if var_spec.kind != base_spec.kind {
                return Err(format!(
                    "V8FB: overlay меняет kind свойства oracle_props {ctx}.{prop} ('{}' -> '{}')",
                    base_spec.kind, var_spec.kind
                ));
            }
            if var_spec.codec != base_spec.codec {
                return Err(format!(
                    "V8FB: overlay меняет codec свойства oracle_props {ctx}.{prop} ('{}' -> '{}')",
                    base_spec.codec, var_spec.codec
                ));
            }
            if var_spec.catalog_type != base_spec.catalog_type {
                return Err(format!(
                    "V8FB: overlay меняет catalog_type свойства oracle_props {ctx}.{prop}"
                ));
            }
            if var_spec.paths != base_spec.paths {
                return Err(format!(
                    "V8FB: overlay меняет пути свойства oracle_props {ctx}.{prop}"
                ));
            }
            if var_spec.effects != base_spec.effects {
                return Err(format!(
                    "V8FB: overlay меняет effects свойства oracle_props {ctx}.{prop}"
                ));
            }
            if var_spec.bag != base_spec.bag {
                return Err(format!(
                    "V8FB: overlay меняет bag свойства oracle_props {ctx}.{prop}"
                ));
            }
            if var_spec.insert_at != base_spec.insert_at {
                return Err(format!(
                    "V8FB: overlay меняет insert_at свойства oracle_props {ctx}.{prop}"
                ));
            }
            if var_spec.form_paths != base_spec.form_paths {
                return Err(format!(
                    "V8FB: overlay меняет form_paths свойства oracle_props {ctx}.{prop}"
                ));
            }
            if var_spec.form_effects != base_spec.form_effects {
                return Err(format!(
                    "V8FB: overlay меняет form_effects свойства oracle_props {ctx}.{prop}"
                ));
            }
            for (ev, base_guid) in &base_spec.event_guids {
                match var_spec.event_guids.get(ev) {
                    None => {
                        return Err(format!(
                            "V8FB: overlay удаляет событие {ctx}.{prop}.{ev} (event_data базы)"
                        ));
                    }
                    Some(var_guid) if var_guid != base_guid => {
                        return Err(format!(
                            "V8FB: overlay меняет GUID события {ctx}.{prop}.{ev} (event_data базы)"
                        ));
                    }
                    Some(_) => {}
                }
            }
            for (ev, base_path) in &base_spec.event_paths {
                match var_spec.event_paths.get(ev) {
                    None => {
                        return Err(format!(
                            "V8FB: overlay удаляет событие {ctx}.{prop}.{ev} (event_data базы)"
                        ));
                    }
                    Some(var_path) if var_path != base_path => {
                        return Err(format!(
                            "V8FB: overlay меняет путь события {ctx}.{prop}.{ev} (event_data базы)"
                        ));
                    }
                    Some(_) => {}
                }
            }
        }
    }
    Ok(())
}

fn encode_string_vec(out: &mut Vec<u8>, values: &[String]) -> Result<(), String> {
    put_usize(out, values.len(), "string vec count")?;
    for value in values {
        put_str(out, value)?;
    }
    Ok(())
}

fn decode_string_vec(r: &mut Reader<'_>) -> Result<Vec<String>, String> {
    let count = r.count("string vec count")?;
    let mut out = vec_with_bounded_capacity(count, r.remaining(), 4, "string vec count")?;
    for _ in 0..count {
        let item = r.string("string vec item")?;
        try_push(&mut out, item, "string vec")?;
    }
    Ok(out)
}

fn encode_section_payload(data: &[u8]) -> Result<(Vec<u8>, u8, u32), String> {
    let raw_len =
        u32::try_from(data.len()).map_err(|_| "V8FB: секция превышает 4 ГиБ".to_string())?;
    let mut enc = DeflateEncoder::new(Vec::new(), Compression::best());
    enc.write_all(data)
        .map_err(|e| format!("V8FB: deflate секции: {e}"))?;
    let compressed = enc
        .finish()
        .map_err(|e| format!("V8FB: deflate секции: {e}"))?;
    if compressed.len() < data.len() {
        Ok((compressed, SECTION_ENCODING_DEFLATE, raw_len))
    } else {
        Ok((data.to_vec(), SECTION_ENCODING_RAW, raw_len))
    }
}

fn decode_section_payload<'a>(
    section: &ManifestSection,
    stored: &'a [u8],
) -> Result<Cow<'a, [u8]>, String> {
    if stored.len() != section.len as usize {
        return Err(format!(
            "V8FB: секция {}:{}: длина {} не совпадает с manifest len {}",
            section.owner,
            section.name,
            stored.len(),
            section.len
        ));
    }
    let raw_len = section.raw_len as usize;
    if raw_len > MAX_SECTION_RAW_LEN {
        return Err(format!(
            "V8FB: секция {}:{}: raw_len {raw_len} превышает лимит {MAX_SECTION_RAW_LEN}",
            section.owner, section.name
        ));
    }
    match section.encoding {
        SECTION_ENCODING_RAW => {
            if raw_len != stored.len() {
                return Err(format!(
                    "V8FB: секция {}:{}: encoding=raw, но raw_len {raw_len} != len {}",
                    section.owner,
                    section.name,
                    stored.len()
                ));
            }
            Ok(Cow::Borrowed(stored))
        }
        SECTION_ENCODING_DEFLATE => {
            let mut dec = DeflateDecoder::new(stored).take(raw_len as u64 + 1);
            let mut out = Vec::new();
            dec.read_to_end(&mut out).map_err(|e| {
                format!(
                    "V8FB: секция {}:{}: ошибка deflate: {e}",
                    section.owner, section.name
                )
            })?;
            if out.len() != raw_len {
                return Err(format!(
                    "V8FB: секция {}:{}: распаковано {} байт вместо raw_len {raw_len}",
                    section.owner,
                    section.name,
                    out.len()
                ));
            }
            let consumed = dec.into_inner().total_in();
            if consumed != stored.len() as u64 {
                return Err(format!(
                    "V8FB: секция {}:{}: лишние байты после конца deflate-потока (потреблено {consumed} из {})",
                    section.owner,
                    section.name,
                    stored.len()
                ));
            }
            Ok(Cow::Owned(out))
        }
        other => Err(format!(
            "V8FB: секция {}:{}: неизвестный encoding {other} (ожидалось 0 или 1)",
            section.owner, section.name
        )),
    }
}

fn encode_manifest(manifest: &Manifest, version: u16) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    put_u16(&mut body, version);
    put_str(&mut body, &manifest.bundle_id)?;
    put_str(&mut body, &manifest.platform_range)?;
    put_usize(&mut body, manifest.profiles.len(), "profiles count")?;
    for profile in &manifest.profiles {
        put_str(&mut body, &profile.id)?;
        put_str(&mut body, &profile.platform)?;
        put_str(&mut body, &profile.platform_range)?;
        put_str(&mut body, &profile.format)?;
        put_str(&mut body, &profile.xml_schema)?;
        encode_string_vec(&mut body, &profile.compat)?;
        encode_string_vec(&mut body, &profile.overlays)?;
    }
    put_usize(&mut body, manifest.overlays.len(), "overlays count")?;
    for overlay in &manifest.overlays {
        put_str(&mut body, &overlay.id)?;
        put_str(&mut body, &overlay.profile_id)?;
        put_str(&mut body, &overlay.platform)?;
        put_str(&mut body, &overlay.platform_range)?;
        put_str(&mut body, &overlay.format)?;
        put_str(&mut body, &overlay.xml_schema)?;
        encode_string_vec(&mut body, &overlay.compat)?;
    }
    put_usize(&mut body, manifest.sections.len(), "sections count")?;
    for section in &manifest.sections {
        put_str(&mut body, &section.owner)?;
        put_str(&mut body, &section.name)?;
        put_u32(&mut body, section.offset);
        put_u32(&mut body, section.len);
        body.extend_from_slice(&section.sha256);
        if version == MANIFEST_VERSION {
            put_u8(&mut body, section.encoding);
            put_u32(&mut body, section.raw_len);
        }
    }
    body.extend_from_slice(&hash32(&body));
    Ok(body)
}

fn decode_manifest(body: &[u8], format_version: u16) -> Result<Manifest, String> {
    let mut r = Reader::new(body);
    let version = r.u16("manifest version")?;
    if version != MANIFEST_VERSION_V1 && version != MANIFEST_VERSION {
        return Err(format!(
            "V8FB: неподдерживаемая версия manifest {version} (поддерживаются {MANIFEST_VERSION_V1} и {MANIFEST_VERSION})"
        ));
    }
    if version != format_version {
        return Err(format!(
            "V8FB: версия manifest {version} не совпадает с версией формата {format_version}"
        ));
    }
    let bundle_id = r.string("manifest bundle_id")?;
    let platform_range = r.string("manifest platform_range")?;
    let profile_count = r.count("manifest profiles count")?;
    let mut profiles =
        vec_with_bounded_capacity(profile_count, r.remaining(), 32, "manifest profiles count")?;
    for _ in 0..profile_count {
        let profile = ManifestProfile {
            id: r.string("profile id")?,
            platform: r.string("profile platform")?,
            platform_range: r.string("profile platform_range")?,
            format: r.string("profile format")?,
            xml_schema: r.string("profile xml_schema")?,
            compat: decode_string_vec(&mut r)?,
            overlays: decode_string_vec(&mut r)?,
        };
        try_push(&mut profiles, profile, "manifest profiles")?;
    }
    let overlay_count = r.count("manifest overlays count")?;
    let mut overlays =
        vec_with_bounded_capacity(overlay_count, r.remaining(), 32, "manifest overlays count")?;
    for _ in 0..overlay_count {
        let overlay = ManifestOverlay {
            id: r.string("overlay id")?,
            profile_id: r.string("overlay profile_id")?,
            platform: r.string("overlay platform")?,
            platform_range: r.string("overlay platform_range")?,
            format: r.string("overlay format")?,
            xml_schema: r.string("overlay xml_schema")?,
            compat: decode_string_vec(&mut r)?,
        };
        try_push(&mut overlays, overlay, "manifest overlays")?;
    }
    let section_count = r.count("manifest sections count")?;
    let mut sections =
        vec_with_bounded_capacity(section_count, r.remaining(), 48, "manifest sections count")?;
    let mut total_raw_len: u64 = 0;
    for _ in 0..section_count {
        let owner = r.string("section owner")?;
        let name = r.string("section name")?;
        let offset = r.u32("section offset")?;
        let len = r.u32("section len")?;
        let raw = r.take(32, "section sha256")?;
        let mut sha256 = [0u8; 32];
        sha256.copy_from_slice(raw);
        let (encoding, raw_len) = if version == MANIFEST_VERSION {
            let encoding = r.u8("section encoding")?;
            let raw_len = r.u32("section raw_len")?;
            if raw_len as usize > MAX_SECTION_RAW_LEN {
                return Err(format!(
                    "V8FB: секция {owner}:{name}: raw_len {raw_len} превышает лимит {MAX_SECTION_RAW_LEN} (защита от zip-bomb)"
                ));
            }
            match encoding {
                SECTION_ENCODING_RAW => {
                    if raw_len != len {
                        return Err(format!(
                            "V8FB: секция {owner}:{name}: encoding=raw, но raw_len {raw_len} != len {len}"
                        ));
                    }
                }
                SECTION_ENCODING_DEFLATE => {}
                other => {
                    return Err(format!(
                        "V8FB: секция {owner}:{name}: неизвестный encoding {other} (ожидалось 0 или 1)"
                    ));
                }
            }
            (encoding, raw_len)
        } else {
            (SECTION_ENCODING_RAW, len)
        };
        total_raw_len = total_raw_len
            .checked_add(u64::from(raw_len))
            .ok_or("V8FB: переполнение суммарного raw_len секций manifest")?;
        if total_raw_len > MAX_TOTAL_RAW_LEN as u64 {
            return Err(format!(
                "V8FB: суммарный raw_len секций manifest {total_raw_len} превышает лимит {MAX_TOTAL_RAW_LEN} (защита от zip-bomb)"
            ));
        }
        let section = ManifestSection {
            owner,
            name,
            offset,
            len,
            sha256,
            encoding,
            raw_len,
        };
        try_push(&mut sections, section, "manifest sections")?;
    }
    r.finish("manifest")?;
    Ok(Manifest {
        bundle_id,
        platform_range,
        profiles,
        overlays,
        sections,
    })
}

fn encode_profile_sections(
    profile: &PlatformProfile,
) -> Result<Vec<(&'static str, Vec<u8>)>, String> {
    Ok(vec![
        (SECTION_TEMPLATES, encode_templates(&profile.templates)?),
        (SECTION_ITEM_META, encode_item_meta(&profile.item_meta)?),
        (SECTION_CONTEXTS, encode_contexts(&profile.contexts)?),
        (
            SECTION_ORACLE_PROPS,
            encode_oracle_props(&profile.oracle_props)?,
        ),
        (SECTION_COLOR_MAPS, encode_color_maps(&profile.color_maps)?),
        (SECTION_EVENTS, encode_string_map(&profile.events)?),
        (
            SECTION_STD_PICTURES,
            encode_string_map(&profile.std_pictures)?,
        ),
        (
            SECTION_STD_COMMANDS,
            encode_nested_string_map(&profile.std_commands)?,
        ),
        (SECTION_ATTRS_SETTINGS, {
            let mut out = Vec::new();
            put_node(&mut out, &profile.attrs_settings)?;
            out
        }),
        (SECTION_LAYOUT, encode_layout(&profile.layout)?),
    ])
}

fn assemble_bundle_with_version(
    manifest: &Manifest,
    payload: &[u8],
    version: u16,
) -> Result<Vec<u8>, String> {
    let manifest_bytes = encode_manifest(manifest, version)?;
    let payload_len =
        u32::try_from(payload.len()).map_err(|_| "V8FB: payload превышает 4 ГиБ".to_string())?;
    let manifest_len = u32::try_from(manifest_bytes.len())
        .map_err(|_| "V8FB: manifest превышает 4 ГиБ".to_string())?;
    let mut out = Vec::new();
    out.try_reserve(
        HEADER_LEN
            .checked_add(manifest_bytes.len())
            .and_then(|n| n.checked_add(payload.len()))
            .ok_or("V8FB: переполнение размера бандла")?,
    )
    .map_err(|_| "V8FB: не удалось выделить память под бандл".to_string())?;
    out.extend_from_slice(&MAGIC);
    put_u16(&mut out, version);
    put_u32(&mut out, manifest_len);
    put_u32(&mut out, payload_len);
    out.extend_from_slice(&hash32(payload));
    out.extend_from_slice(&manifest_bytes);
    out.extend_from_slice(payload);
    Ok(out)
}

fn assemble_bundle(manifest: &Manifest, payload: &[u8]) -> Result<Vec<u8>, String> {
    assemble_bundle_with_version(manifest, payload, FORMAT_VERSION)
}

fn assemble_bundle_v1(manifest: &Manifest, payload: &[u8]) -> Result<Vec<u8>, String> {
    assemble_bundle_with_version(manifest, payload, FORMAT_VERSION_V1)
}

fn push_section(
    payload: &mut Vec<u8>,
    sections: &mut Vec<ManifestSection>,
    owner: &str,
    name: &str,
    data: &[u8],
) -> Result<(), String> {
    let (stored, encoding, raw_len) = encode_section_payload(data)?;
    let offset =
        u32::try_from(payload.len()).map_err(|_| "V8FB: payload превышает 4 ГиБ".to_string())?;
    let len =
        u32::try_from(stored.len()).map_err(|_| "V8FB: секция превышает 4 ГиБ".to_string())?;
    let sha256 = hash32(&stored);
    payload.extend_from_slice(&stored);
    sections.push(ManifestSection {
        owner: owner.to_string(),
        name: name.to_string(),
        offset,
        len,
        sha256,
        encoding,
        raw_len,
    });
    Ok(())
}

type EncodedProfilesLayout = (
    Vec<ManifestProfile>,
    Vec<ManifestOverlay>,
    Vec<ManifestSection>,
    Vec<u8>,
);

struct LogicalSectionGroup {
    owner: String,
    is_overlay: bool,
    sections: Vec<(&'static str, Vec<u8>)>,
}

impl LogicalSectionGroup {
    fn base(owner: &str, sections: Vec<(&'static str, Vec<u8>)>) -> Self {
        Self {
            owner: owner.to_string(),
            is_overlay: false,
            sections,
        }
    }

    fn overlay(owner: &str, sections: Vec<(&'static str, Vec<u8>)>) -> Self {
        Self {
            owner: owner.to_string(),
            is_overlay: true,
            sections,
        }
    }
}

/// Собирает payload и таблицу секций из логических секций владельцев.
///
/// Одинаковые по `(name, raw bytes)` секции, встречающиеся у двух и более
/// базовых профилей, выносятся в одну shared-секцию с `owner = ""`
/// (сжимается один раз, дубликаты в payload не попадают). Shared-имя
/// уникально: при нескольких разных вариантах одного имени shared выбирается
/// первый встретившийся вариант с повторами, остальные остаются у владельцев.
/// Overlay-секции в shared не переносятся. Порядок обхода групп и секций
/// детерминирован; при отсутствии дубликатов результат совпадает с
/// последовательной записью секций владельцев.
fn assemble_logical_sections(
    groups: &[LogicalSectionGroup],
) -> Result<(Vec<ManifestSection>, Vec<u8>), String> {
    let mut base_variants: HashMap<&'static str, Vec<(Vec<u8>, usize)>> = HashMap::new();
    for group in groups.iter().filter(|group| !group.is_overlay) {
        for (name, data) in &group.sections {
            let variants = base_variants.entry(*name).or_default();
            match variants.iter_mut().find(|(bytes, _)| bytes == data) {
                Some((_, count)) => *count += 1,
                None => variants.push((data.clone(), 1)),
            }
        }
    }
    let mut shared_by_name: HashMap<&'static str, Vec<u8>> = HashMap::new();
    for group in groups.iter().filter(|group| !group.is_overlay) {
        for (name, data) in &group.sections {
            if shared_by_name.contains_key(name) {
                continue;
            }
            let repeated = base_variants.get(name).is_some_and(|variants| {
                variants
                    .iter()
                    .any(|(bytes, count)| bytes == data && *count >= 2)
            });
            if repeated {
                shared_by_name.insert(*name, data.clone());
            }
        }
    }

    let mut payload = Vec::new();
    let mut sections = Vec::new();
    let mut emitted_shared: HashSet<&'static str> = HashSet::new();
    for group in groups {
        for (name, data) in &group.sections {
            let use_shared = !group.is_overlay
                && shared_by_name
                    .get(name)
                    .is_some_and(|shared| shared.as_slice() == data.as_slice());
            if use_shared {
                if !emitted_shared.insert(name) {
                    continue;
                }
                push_section(&mut payload, &mut sections, SHARED_OWNER, name, data)?;
            } else {
                push_section(&mut payload, &mut sections, &group.owner, name, data)?;
            }
        }
    }
    Ok((sections, payload))
}

fn encode_profiles_layout(
    profiles: &[PlatformProfile],
    bundle_range: &PlatformRange,
) -> Result<EncodedProfilesLayout, String> {
    if profiles.is_empty() {
        return Err("V8FB: нельзя собрать бандл без профилей".into());
    }
    let mut manifest_profiles = Vec::with_capacity(profiles.len());
    let mut groups = Vec::with_capacity(profiles.len());
    for profile in profiles {
        profile.validate()?;
        if !profile.overlays.is_empty() {
            return Err(format!(
                "V8FB: профиль '{}' ссылается на overlays {:?}, но сериализация из профилей возможна только без overlays",
                profile.id, profile.overlays
            ));
        }
        let range = validate_platform_range(
            &profile.platform_range,
            &profile.platform,
            &format!("профиль '{}'", profile.id),
        )?;
        if !range.is_subset_of(bundle_range) {
            return Err(format!(
                "V8FB: platform_range профиля '{}' ('{}') выходит за platform_range бандла",
                profile.id, profile.platform_range
            ));
        }
        validate_compat(&profile.compat, &format!("профиль '{}'", profile.id))?;
        manifest_profiles.push(ManifestProfile {
            id: profile.id.clone(),
            platform: profile.platform.clone(),
            platform_range: profile.platform_range.clone(),
            format: profile.format.clone(),
            xml_schema: profile.xml_schema.clone(),
            compat: profile.compat.clone(),
            overlays: Vec::new(),
        });
        groups.push(LogicalSectionGroup::base(
            &profile.id,
            encode_profile_sections(profile)?,
        ));
    }
    let (sections, payload) = assemble_logical_sections(&groups)?;
    Ok((manifest_profiles, Vec::new(), sections, payload))
}

// ---------------------------------------------------------------------------
// Компилятор из исходных data/* (используется bundle-build, не рантаймом).
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogCoverage {
    pub object_types: usize,
    pub properties: usize,
}

fn read_data_file(data_dir: &Path, name: &str) -> Result<String, String> {
    let path = data_dir.join(name);
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(text.strip_prefix('\u{feff}').unwrap_or(&text).to_string())
}

fn load_json(data_dir: &Path, name: &str) -> Result<Value, String> {
    let text = read_data_file(data_dir, name)?;
    serde_json::from_str(&text).map_err(|e| format!("{name}: {e}"))
}

fn parse_string_map(data_dir: &Path, name: &str) -> Result<HashMap<String, String>, String> {
    let vals = load_json(data_dir, name)?;
    let mut out = HashMap::new();
    for (k, v) in vals
        .as_object()
        .ok_or_else(|| format!("{name}: ожидался объект"))?
    {
        if let Some(s) = v.as_str() {
            out.insert(k.clone(), s.to_string());
        }
    }
    Ok(out)
}

#[derive(Clone, Copy)]
struct ProfileDataFiles {
    templates: &'static str,
    templates_oracle: &'static str,
    item_meta: &'static str,
    props: &'static str,
    events: &'static str,
    std_pictures: &'static str,
    std_pictures_extra: &'static str,
    color_maps: &'static str,
    std_commands: &'static str,
    oracle_props: &'static str,
    attrs_settings: &'static str,
}

#[derive(Clone)]
struct ProfileMeta {
    id: &'static str,
    platform: &'static str,
    platform_range: &'static str,
    format: &'static str,
    xml_schema: &'static str,
    compat: Vec<&'static str>,
    binary_version_major: i64,
    binary_version_minor: i64,
    platform_version: &'static str,
    platform_version_patch: &'static str,
    form_format: u32,
    form_layout: u32,
}

const FILES_449: ProfileDataFiles = ProfileDataFiles {
    templates: "templates_449.json",
    templates_oracle: "templates_oracle_449.json",
    item_meta: "item_meta_449.json",
    props: "props_449.json",
    events: "events.json",
    std_pictures: "std_pictures.json",
    std_pictures_extra: "std_pictures_449.json",
    color_maps: "color_maps_449.json",
    std_commands: "std_commands_449.json",
    oracle_props: "oracle_props_449.json",
    attrs_settings: "attrs_settings_base64.txt",
};

/// Данные 4/49 платформы 8.3.21/8.3.22: шаблоны/метаданные элементов
/// совпадают у 8.3.21 и 8.3.22 (Field 59, PDFDocumentField, Gantt raw39=12),
/// а `oracle_props` 8.3.22 отличается дополнительными событиями `Table.Events`
/// (`URLGetProcessing`, `URLListGetProcessing`) и сохраняется отдельно.
const FILES_449_8321: ProfileDataFiles = ProfileDataFiles {
    templates: "templates_449_8321.json",
    templates_oracle: "templates_oracle_449_8321.json",
    item_meta: "item_meta_449_8321.json",
    props: "props_449.json",
    events: "events.json",
    std_pictures: "std_pictures.json",
    std_pictures_extra: "std_pictures_449.json",
    color_maps: "color_maps_449.json",
    std_commands: "std_commands_449.json",
    oracle_props: "oracle_props_449_8321.json",
    attrs_settings: "attrs_settings_base64.txt",
};

const FILES_449_8322: ProfileDataFiles = ProfileDataFiles {
    templates: "templates_449_8321.json",
    templates_oracle: "templates_oracle_449_8321.json",
    item_meta: "item_meta_449_8321.json",
    props: "props_449.json",
    events: "events.json",
    std_pictures: "std_pictures.json",
    std_pictures_extra: "std_pictures_449.json",
    color_maps: "color_maps_449.json",
    std_commands: "std_commands_449.json",
    oracle_props: "oracle_props_449_8322.json",
    attrs_settings: "attrs_settings_base64.txt",
};

const FILES_450_8323: ProfileDataFiles = ProfileDataFiles {
    templates: "templates_450.json",
    templates_oracle: "templates_oracle_450.json",
    item_meta: "item_meta_450.json",
    props: "props_450.json",
    events: "events.json",
    std_pictures: "std_pictures.json",
    std_pictures_extra: "std_pictures_450.json",
    color_maps: "color_maps_450.json",
    std_commands: "std_commands_450.json",
    oracle_props: "oracle_props_450.json",
    attrs_settings: "attrs_settings_base64.txt",
};

const FILES_450_8327: ProfileDataFiles = ProfileDataFiles {
    templates: "templates_450_8327.json",
    templates_oracle: "templates_oracle_450_8327.json",
    item_meta: "item_meta_450_8327.json",
    props: "props_450.json",
    events: "events.json",
    std_pictures: "std_pictures.json",
    std_pictures_extra: "std_pictures_450.json",
    color_maps: "color_maps_450.json",
    std_commands: "std_commands_450.json",
    oracle_props: "oracle_props_450_8327.json",
    attrs_settings: "attrs_settings_base64.txt",
};

const FILES_459_854: ProfileDataFiles = ProfileDataFiles {
    templates: "templates_459.json",
    templates_oracle: "templates_oracle_459.json",
    item_meta: "item_meta_459.json",
    props: "props_459.json",
    events: "events.json",
    std_pictures: "std_pictures.json",
    std_pictures_extra: "std_pictures_459.json",
    color_maps: "color_maps_459.json",
    std_commands: "std_commands_459.json",
    oracle_props: "oracle_props_459.json",
    attrs_settings: "attrs_settings_459.txt",
};

const FILES_851: ProfileDataFiles = ProfileDataFiles {
    templates: "templates_851.json",
    templates_oracle: "templates_oracle_851.json",
    item_meta: "item_meta_851.json",
    props: "props_459.json",
    events: "events.json",
    std_pictures: "std_pictures.json",
    std_pictures_extra: "std_pictures_459.json",
    color_maps: "color_maps_459.json",
    std_commands: "std_commands_459.json",
    oracle_props: "oracle_props_851.json",
    attrs_settings: "attrs_settings_459.txt",
};

/// Разбор всех исходных `data/*` в один профиль `8.3.20 / 4/49 / XML 2.13`.
pub fn compile_profile_from_data_dir(data_dir: &Path) -> Result<PlatformProfile, String> {
    let meta = ProfileMeta {
        id: "platform-8.3.20",
        platform: "8.3.20",
        platform_range: ">=8.3.20,<8.3.21",
        format: "4/49",
        xml_schema: "2.13",
        compat: vec!["8.3.20"],
        binary_version_major: 216,
        binary_version_minor: 0,
        platform_version: "80320",
        platform_version_patch: "0",
        form_format: 4,
        form_layout: 49,
    };
    compile_profile_named(data_dir, &FILES_449, &meta)
}

/// Разбор данных профиля 8.3.21/4/49 (`variant22=false`) либо overlay
/// 8.3.22/4/49 (`variant22=true`). База 8.3.21 покрывает диапазон
/// `[8.3.21,8.3.23)`, а overlay 8.3.22 активируется на `[8.3.22,8.3.23)`.
pub fn compile_profile_449_8321_from_data_dir(
    data_dir: &Path,
    variant22: bool,
) -> Result<PlatformProfile, String> {
    if variant22 {
        let meta = ProfileMeta {
            id: "platform-8.3.22-overlay",
            platform: "8.3.22",
            platform_range: ">=8.3.22,<8.3.23",
            format: "4/49",
            xml_schema: "2.15",
            compat: vec!["8.3.22"],
            binary_version_major: 216,
            binary_version_minor: 0,
            platform_version: "80322",
            platform_version_patch: "0",
            form_format: 4,
            form_layout: 49,
        };
        compile_profile_named(data_dir, &FILES_449_8322, &meta)
    } else {
        let meta = ProfileMeta {
            id: "platform-8.3.21",
            platform: "8.3.21",
            platform_range: ">=8.3.21,<8.3.23",
            format: "4/49",
            xml_schema: "2.14",
            compat: vec!["8.3.21", "8.3.22"],
            binary_version_major: 216,
            binary_version_minor: 0,
            platform_version: "80321",
            platform_version_patch: "0",
            form_format: 4,
            form_layout: 49,
        };
        compile_profile_named(data_dir, &FILES_449_8321, &meta)
    }
}

/// Разбор данных профиля 8.3.23/4/50 (`variant27=false`) либо полного
/// набора данных 8.3.27 для overlay (`variant27=true`).
pub fn compile_profile_450_from_data_dir(
    data_dir: &Path,
    variant27: bool,
) -> Result<PlatformProfile, String> {
    if variant27 {
        let meta = ProfileMeta {
            id: "platform-8.3.27-overlay",
            platform: "8.3.27",
            platform_range: ">=8.3.27,<8.3.28",
            format: "4/50",
            xml_schema: "2.20",
            compat: vec!["8.3.27"],
            binary_version_major: 216,
            binary_version_minor: 0,
            platform_version: "80327",
            platform_version_patch: "0",
            form_format: 4,
            form_layout: 50,
        };
        compile_profile_named(data_dir, &FILES_450_8327, &meta)
    } else {
        let meta = ProfileMeta {
            id: "platform-8.3.23",
            platform: "8.3.23",
            platform_range: ">=8.3.23,<8.3.28",
            format: "4/50",
            xml_schema: "2.16",
            compat: vec!["8.3.23", "8.3.27"],
            binary_version_major: 216,
            binary_version_minor: 0,
            platform_version: "80323",
            platform_version_patch: "0",
            form_format: 4,
            form_layout: 50,
        };
        compile_profile_named(data_dir, &FILES_450_8323, &meta)
    }
}

/// Разбор данных профиля 8.5.4 / 4/59 / XML 2.22.
pub fn compile_profile_459_from_data_dir(data_dir: &Path) -> Result<PlatformProfile, String> {
    let meta = ProfileMeta {
        id: "platform-8.5.4",
        platform: "8.5.4",
        platform_range: ">=8.5.4,<8.6",
        format: "4/59",
        xml_schema: "2.22",
        compat: vec!["8.5.4"],
        binary_version_major: 216,
        binary_version_minor: 0,
        platform_version: "80504",
        platform_version_patch: "0",
        form_format: 4,
        form_layout: 59,
    };
    compile_profile_named(data_dir, &FILES_459_854, &meta)
}

/// Разбор данных профиля 8.5.1 / 4/59 / XML 2.21.
pub fn compile_profile_851_from_data_dir(data_dir: &Path) -> Result<PlatformProfile, String> {
    let meta = ProfileMeta {
        id: "platform-8.5.1",
        platform: "8.5.1",
        platform_range: ">=8.5.1,<8.5.4",
        format: "4/59",
        xml_schema: "2.21",
        compat: vec!["8.5.1"],
        binary_version_major: 216,
        binary_version_minor: 0,
        platform_version: "80501",
        platform_version_patch: "0",
        form_format: 4,
        form_layout: 59,
    };
    compile_profile_named(data_dir, &FILES_851, &meta)
}

fn compile_profile_named(
    data_dir: &Path,
    names: &ProfileDataFiles,
    meta: &ProfileMeta,
) -> Result<PlatformProfile, String> {
    let tvals = load_json(data_dir, names.templates)?;
    let mut templates = HashMap::new();
    for (k, v) in tvals.as_object().ok_or("templates: ожидался объект")? {
        let s = v
            .as_str()
            .ok_or_else(|| format!("templates[{k}]: не строка"))?;
        let node = brace::parse(s).map_err(|e| format!("templates[{k}]: {e}"))?;
        if node.as_list().is_none() {
            return Err(format!("templates[{k}]: ожидался список"));
        }
        templates.insert(k.clone(), node);
    }
    let tvals = load_json(data_dir, names.templates_oracle)?;
    for (k, v) in tvals
        .as_object()
        .ok_or("templates_oracle: ожидался объект")?
    {
        let s = v
            .as_str()
            .ok_or_else(|| format!("templates_oracle[{k}]: не строка"))?;
        let node = brace::parse(s).map_err(|e| format!("templates_oracle[{k}]: {e}"))?;
        templates.insert(k.clone(), node);
    }

    let mvals = load_json(data_dir, names.item_meta)?;
    let mut item_meta = HashMap::new();
    for (tag, v) in mvals.as_object().ok_or("item_meta: ожидался объект")? {
        let class_uuid = v
            .get("class_uuid")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("item_meta.{tag}: нет class_uuid"))?
            .to_string();
        let name_idx =
            v.get("name_idx")
                .and_then(Value::as_u64)
                .ok_or_else(|| format!("item_meta.{tag}: нет name_idx"))? as usize;
        let children_at = v
            .get("children_at")
            .and_then(Value::as_u64)
            .map(|x| x as usize);
        let mut nested = Vec::new();
        if let Some(arr) = v.get("nested").and_then(Value::as_array) {
            for pair in arr {
                let p = pair.get(0).and_then(Value::as_u64).unwrap_or(0) as usize;
                let t = pair
                    .get(1)
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                nested.push((p, t));
            }
        }
        item_meta.insert(
            tag.clone(),
            ItemMeta {
                class_uuid,
                name_idx,
                children_at,
                nested,
            },
        );
    }

    let pvals = load_json(data_dir, names.props)?;
    let mut contexts: HashMap<String, HashMap<String, PropSpec>> = HashMap::new();
    let cobj = pvals
        .get("contexts")
        .and_then(Value::as_object)
        .ok_or("props: нет contexts")?;
    for (ctx, cval) in cobj {
        let mut props = HashMap::new();
        let Some(pobj) = cval.get("props").and_then(Value::as_object) else {
            continue;
        };
        for (name, s) in pobj {
            let path = match s.get("path") {
                Some(Value::Array(a)) => {
                    let mut out = Vec::new();
                    for seg in a {
                        if let Some(n) = seg.as_u64() {
                            out.push(PathSeg::Idx(n as usize));
                        } else if let Some(t) = seg.as_str() {
                            out.push(PathSeg::Key(t.to_string()));
                        } else {
                            return Err(format!("props: плохой сегмент пути {ctx}.{name}"));
                        }
                    }
                    Some(out)
                }
                _ => None,
            };
            let mut map = HashMap::new();
            if let Some(m) = s.get("map").and_then(Value::as_object) {
                for (k, v) in m {
                    if let Some(vs) = v.as_str() {
                        map.insert(k.clone(), vs.to_string());
                    }
                }
            }
            props.insert(
                name.clone(),
                PropSpec {
                    path,
                    codec: s
                        .get("codec")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    default: s.get("default").and_then(Value::as_str).map(str::to_string),
                    used: s.get("used").and_then(Value::as_bool).unwrap_or(false),
                    map,
                    default_key: s
                        .get("default_key")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                },
            );
        }
        contexts.insert(ctx.clone(), props);
    }

    let evals = load_json(data_dir, names.events)?;
    let mut events = HashMap::new();
    for (k, v) in evals.as_object().ok_or("events: ожидался объект")? {
        if let Some(s) = v.as_str() {
            events.insert(k.clone(), s.to_string());
        }
    }
    let mut std_pictures = parse_string_map(data_dir, names.std_pictures)?;
    for (k, v) in parse_string_map(data_dir, names.std_pictures_extra)? {
        std_pictures.insert(k, v);
    }

    let cmaps = load_json(data_dir, names.color_maps)?;
    let mut color_maps = HashMap::new();
    for (kind, obj) in cmaps.as_object().ok_or("color_maps: ожидался объект")? {
        let mut m = HashMap::new();
        for (name, v) in obj.as_object().into_iter().flatten() {
            if let Some(n) = v.as_i64() {
                m.insert(name.clone(), n);
            }
        }
        color_maps.insert(kind.clone(), m);
    }

    let scommands = load_json(data_dir, names.std_commands)?;
    let mut std_commands = HashMap::new();
    for (ctx, obj) in scommands
        .as_object()
        .ok_or("std_commands_449: ожидался объект")?
    {
        let mut m = HashMap::new();
        for (name, guid) in obj.as_object().into_iter().flatten() {
            if let Some(g) = guid.as_str() {
                m.insert(name.clone(), g.to_string());
            }
        }
        std_commands.insert(ctx.clone(), m);
    }

    let ovals = load_json(data_dir, names.oracle_props)?;
    if let Some(evs) = ovals.get("events").and_then(Value::as_object) {
        for (name, guid) in evs {
            if let Some(guid) = guid.as_str() {
                events.insert(name.clone(), guid.to_string());
            }
        }
    }
    let mut oracle_props = HashMap::new();
    for (ctx, cobj) in ovals
        .get("contexts")
        .and_then(Value::as_object)
        .ok_or("oracle_props: нет contexts")?
    {
        let mut ctx_props = HashMap::new();
        for (name, entry) in cobj.as_object().ok_or("oracle_props: контекст не объект")?
        {
            let kind = entry
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("elem")
                .to_string();
            let codec = entry
                .get("codec")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let catalog_type = entry
                .get("catalog_type")
                .and_then(Value::as_str)
                .map(str::to_string);
            let mut paths = Vec::new();
            if let Some(arr) = entry.get("paths").and_then(Value::as_array) {
                for p in arr {
                    let path: Vec<usize> = p
                        .as_array()
                        .unwrap_or(&Vec::new())
                        .iter()
                        .filter_map(Value::as_u64)
                        .map(|x| x as usize)
                        .collect();
                    paths.push(path);
                }
            }
            let mut effects = HashMap::new();
            if let Some(eff) = entry.get("effects").and_then(Value::as_object) {
                for (val, changes) in eff {
                    let mut list = Vec::new();
                    for ch in changes.as_array().into_iter().flatten() {
                        let Some(pair) = ch.as_array() else { continue };
                        let path: Vec<usize> = pair
                            .first()
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_u64)
                            .map(|x| x as usize)
                            .collect();
                        let raw = pair.get(1).and_then(Value::as_str).unwrap_or("");
                        let node = brace::parse(raw)
                            .map_err(|e| format!("oracle_props.{ctx}.{name}: {e}"))?;
                        list.push((path, node));
                    }
                    effects.insert(val.clone(), list);
                }
            }
            let mut bag = HashMap::new();
            if let Some(bags) = entry.get("bag").and_then(Value::as_object) {
                for (val, pairs) in bags {
                    let mut list = Vec::new();
                    for pair in pairs.as_array().into_iter().flatten() {
                        let Some(pair) = pair.as_array() else {
                            continue;
                        };
                        let key = pair
                            .first()
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let raw = pair.get(1).and_then(Value::as_str).unwrap_or("");
                        let node = brace::parse(raw)
                            .map_err(|e| format!("oracle_props.{ctx}.{name}.bag: {e}"))?;
                        list.push((key, node));
                    }
                    bag.insert(val.clone(), list);
                }
            }
            let mut event_paths = HashMap::new();
            let mut event_guids = HashMap::new();
            if let Some(evs) = entry.get("event_data").and_then(Value::as_object) {
                for (ev, info) in evs {
                    let path: Vec<usize> = info
                        .get("path")
                        .and_then(Value::as_array)
                        .unwrap_or(&Vec::new())
                        .iter()
                        .filter_map(Value::as_u64)
                        .map(|x| x as usize)
                        .collect();
                    event_paths.insert(ev.clone(), path);
                    if let Some(g) = info.get("guid").and_then(Value::as_str) {
                        event_guids.insert(ev.clone(), g.to_string());
                    }
                }
            }
            let parse_form_path = |s: &str| -> Option<FormPath> {
                let (kind, num) = s.split_once(':')?;
                let idx = num.parse::<usize>().ok()?;
                match kind {
                    "h" => Some(FormPath::Head(idx)),
                    "t" => Some(FormPath::Tail(idx)),
                    _ => None,
                }
            };
            let mut form_paths = Vec::new();
            if let Some(arr) = entry.get("form_paths").and_then(Value::as_array) {
                for p in arr {
                    if let Some(fp) = p.as_str().and_then(parse_form_path) {
                        form_paths.push(fp);
                    }
                }
            }
            let mut form_effects = HashMap::new();
            if let Some(eff) = entry.get("form_effects").and_then(Value::as_object) {
                for (val, changes) in eff {
                    let mut list = Vec::new();
                    for ch in changes.as_array().into_iter().flatten() {
                        let Some(pair) = ch.as_array() else { continue };
                        let Some(path) = pair
                            .first()
                            .and_then(Value::as_str)
                            .and_then(parse_form_path)
                        else {
                            continue;
                        };
                        let raw = pair.get(1).and_then(Value::as_str).unwrap_or("");
                        let node = brace::parse(raw)
                            .map_err(|e| format!("oracle_props.{ctx}.{name}.form: {e}"))?;
                        list.push((path, node));
                    }
                    form_effects.insert(val.clone(), list);
                }
            }
            ctx_props.insert(
                name.clone(),
                OracleProp {
                    kind,
                    codec,
                    catalog_type,
                    paths,
                    effects,
                    bag,
                    insert_at: entry
                        .get("insert_at")
                        .and_then(Value::as_u64)
                        .map(|x| x as usize),
                    event_paths,
                    event_guids,
                    form_paths,
                    form_effects,
                },
            );
        }
        oracle_props.insert(ctx.clone(), ctx_props);
    }

    let settings_text = read_data_file(data_dir, names.attrs_settings)?;
    let attrs_settings = Node::List(vec![Node::atom(settings_text.trim())]);

    Ok(PlatformProfile {
        id: meta.id.to_string(),
        platform: meta.platform.to_string(),
        platform_range: meta.platform_range.to_string(),
        format: meta.format.to_string(),
        xml_schema: meta.xml_schema.to_string(),
        compat: meta.compat.iter().map(|s| s.to_string()).collect(),
        overlays: Vec::new(),
        layout: ProfileFormat {
            binary_version_major: meta.binary_version_major,
            binary_version_minor: meta.binary_version_minor,
            platform_version: meta.platform_version.to_string(),
            platform_version_patch: meta.platform_version_patch.to_string(),
            form_format: meta.form_format,
            form_layout: meta.form_layout,
        },
        templates,
        item_meta,
        oracle_props,
        color_maps,
        contexts,
        events,
        std_pictures,
        std_commands,
        attrs_settings,
    })
}

/// Проверка полного покрытия каталога `platform_logform_catalog.json`
/// профилем (65 objectTypes, 2272 свойства, кодеки и особые пометки).
pub fn validate_catalog_coverage(
    profile: &PlatformProfile,
    catalog_path: &Path,
) -> Result<CatalogCoverage, String> {
    let text = std::fs::read_to_string(catalog_path)
        .map_err(|e| format!("{}: {e}", catalog_path.display()))?;
    let catalog: Value =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", catalog_path.display()))?;
    let cat_types = catalog["object_types"]
        .as_object()
        .ok_or("каталог: нет object_types")?;
    let ora_contexts = &profile.oracle_props;
    if ora_contexts.len() != cat_types.len() {
        return Err(format!(
            "oracle_props: {} контекстов, в каталоге {}",
            ora_contexts.len(),
            cat_types.len()
        ));
    }
    let mut catalog_prop_count = 0usize;
    let mut oracle_prop_count = 0usize;
    for (ctx, info) in cat_types {
        let cat_props = info["properties"]
            .as_object()
            .ok_or_else(|| format!("каталог: у {ctx} нет properties"))?;
        let ora_props = ora_contexts
            .get(ctx)
            .ok_or_else(|| format!("в oracle_props нет контекста {ctx}"))?;
        let cat_names: BTreeSet<&str> = cat_props.keys().map(String::as_str).collect();
        let ora_names: BTreeSet<&str> = ora_props.keys().map(String::as_str).collect();
        if cat_names != ora_names {
            return Err(format!(
                "набор свойств {ctx} не совпадает с platform_logform_catalog.json"
            ));
        }
        for (prop, spec) in ora_props {
            if spec.codec.is_empty() {
                return Err(format!("у {ctx}.{prop} пустой codec"));
            }
            let cat_type = cat_props[prop].get("type").and_then(Value::as_str);
            if let Some(cat_type) = cat_type
                && spec.catalog_type.as_deref() != Some(cat_type)
            {
                return Err(format!(
                    "у {ctx}.{prop} catalog_type не совпадает с каталогом"
                ));
            }
        }
        catalog_prop_count += cat_names.len();
        oracle_prop_count += ora_names.len();
    }
    if oracle_prop_count != catalog_prop_count {
        return Err(format!(
            "покрытие свойств: каталог {catalog_prop_count}, oracle {oracle_prop_count}"
        ));
    }

    let get_prop = |ctx: &str, prop: &str| -> Result<&OracleProp, String> {
        ora_contexts
            .get(ctx)
            .and_then(|m| m.get(prop))
            .ok_or_else(|| format!("в oracle_props нет свойства {ctx}.{prop}"))
    };
    for prop in [
        "ContextMenu",
        "ExtendedTooltip",
        "SearchStringAddition",
        "SearchControlAddition",
        "ViewStatusAddition",
    ] {
        if get_prop("Form", prop)?.codec != "platform_rejected" {
            return Err(format!("Form.{prop} должен быть помечен platform_rejected"));
        }
    }
    for ctx in [
        "SearchStringAddition",
        "ViewStatusAddition",
        "SearchControlAddition",
    ] {
        if get_prop(ctx, "Source")?.codec != "platform_rejected" {
            return Err(format!(
                "{ctx}.Source должен быть помечен platform_rejected"
            ));
        }
    }
    let parameter = get_prop("Button", "Parameter")?;
    if parameter.codec != "typed_str" || parameter.paths != vec![vec![33usize]] {
        return Err("Button.Parameter: ожидался typed_str с путём [[33]]".into());
    }
    if get_prop("Button", "CommandName")?.codec != "command_ref" {
        return Err("Button.CommandName: ожидался codec command_ref".into());
    }

    Ok(CatalogCoverage {
        object_types: cat_types.len(),
        properties: oracle_prop_count,
    })
}

/// Компиляция `data/*` в `.v8fb` v2 с проверкой покрытия каталога и
/// контрольным round-trip декодированием.
pub fn compile_bundle_from_data(
    data_dir: &Path,
    catalog_path: &Path,
) -> Result<(Vec<u8>, CatalogCoverage), String> {
    let profile = compile_profile_from_data_dir(data_dir)?;
    let coverage = validate_catalog_coverage(&profile, catalog_path)?;
    profile.validate()?;
    let bundle_id = profile.id.clone();
    let platform_range = profile.platform_range.clone();
    let bundle_range = PlatformRange::parse(&platform_range)
        .map_err(|e| format!("V8FB: platform_range бандла: {e}"))?;
    let profiles = vec![profile];
    let (manifest_profiles, manifest_overlays, manifest_sections, raw_payload) =
        encode_profiles_layout(&profiles, &bundle_range)?;
    let manifest = Manifest {
        bundle_id,
        platform_range,
        profiles: manifest_profiles,
        overlays: manifest_overlays,
        sections: manifest_sections,
    };
    let bytes = assemble_bundle(&manifest, &raw_payload)?;
    let decoded = CompiledBundle::from_bytes(&bytes)?;
    if decoded.profiles()?.len() != 1 {
        return Err("V8FB: после компиляции ожидался один профиль".into());
    }
    if decoded.to_bytes()? != bytes {
        return Err("V8FB: round-trip собранного бандла не совпадает побайтно".into());
    }
    Ok((bytes, coverage))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RangeCoverage {
    pub profiles: usize,
    pub overlays: usize,
    pub coverage_8320: CatalogCoverage,
    pub coverage_8321: CatalogCoverage,
    pub coverage_8322: CatalogCoverage,
    pub coverage_8323: CatalogCoverage,
    pub coverage_8327: CatalogCoverage,
}

/// Компиляция диапазонного `.v8fb`: 8.3.20/4/49 (XML 2.13),
/// 8.3.21/4/49 (XML 2.14) + overlay 8.3.22/4/49 (XML 2.15),
/// 8.3.23/4/50 (XML 2.16) + overlay 8.3.27/4/50 (XML 2.20).
pub fn compile_range_bundle_from_data(
    data_dir: &Path,
    catalog_449: &Path,
    catalog_8321: &Path,
    catalog_8322: &Path,
    catalog_8323: &Path,
    catalog_8327: &Path,
) -> Result<(Vec<u8>, RangeCoverage), String> {
    let profile_8320 = compile_profile_from_data_dir(data_dir)?;
    let coverage_8320 = validate_catalog_coverage(&profile_8320, catalog_449)?;
    profile_8320.validate()?;

    let profile_8321 = compile_profile_449_8321_from_data_dir(data_dir, false)?;
    let coverage_8321 = validate_catalog_coverage(&profile_8321, catalog_8321)?;
    profile_8321.validate()?;

    let profile_8322 = compile_profile_449_8321_from_data_dir(data_dir, true)?;
    let coverage_8322 = validate_catalog_coverage(&profile_8322, catalog_8322)?;
    profile_8322.validate()?;
    validate_overlay_monotonic(&profile_8321, &profile_8322)
        .map_err(|e| format!("V8FB: диапазонный бандл (8.3.22 overlay): {e}"))?;

    let profile_8323 = compile_profile_450_from_data_dir(data_dir, false)?;
    let coverage_8323 = validate_catalog_coverage(&profile_8323, catalog_8323)?;
    profile_8323.validate()?;

    let profile_8327 = compile_profile_450_from_data_dir(data_dir, true)?;
    let coverage_8327 = validate_catalog_coverage(&profile_8327, catalog_8327)?;
    profile_8327.validate()?;
    validate_overlay_monotonic(&profile_8323, &profile_8327)
        .map_err(|e| format!("V8FB: диапазонный бандл (8.3.27 overlay): {e}"))?;

    let overlay_id_22 = "platform-8.3.22-overlay";
    let overlay_id_27 = "platform-8.3.27-overlay";
    let range_8320 = ManifestProfile {
        id: profile_8320.id.clone(),
        platform: profile_8320.platform.clone(),
        platform_range: profile_8320.platform_range.clone(),
        format: profile_8320.format.clone(),
        xml_schema: profile_8320.xml_schema.clone(),
        compat: profile_8320.compat.clone(),
        overlays: Vec::new(),
    };
    if profile_8321.id == overlay_id_22 || profile_8321.id == overlay_id_27 {
        return Err("V8FB: id профиля 8.3.21 совпал с id overlay".into());
    }
    let range_8321 = ManifestProfile {
        id: profile_8321.id.clone(),
        platform: profile_8321.platform.clone(),
        platform_range: profile_8321.platform_range.clone(),
        format: profile_8321.format.clone(),
        xml_schema: profile_8321.xml_schema.clone(),
        compat: profile_8321.compat.clone(),
        overlays: vec![overlay_id_22.to_string()],
    };
    let overlay_22 = ManifestOverlay {
        id: overlay_id_22.to_string(),
        profile_id: range_8321.id.clone(),
        platform: profile_8322.platform.clone(),
        platform_range: profile_8322.platform_range.clone(),
        format: profile_8322.format.clone(),
        xml_schema: profile_8322.xml_schema.clone(),
        compat: profile_8322.compat.clone(),
    };
    if profile_8323.id == overlay_id_22 || profile_8323.id == overlay_id_27 {
        return Err("V8FB: id профиля 8.3.23 совпал с id overlay".into());
    }
    let mut range_8323 = ManifestProfile {
        id: profile_8323.id.clone(),
        platform: profile_8323.platform.clone(),
        platform_range: profile_8323.platform_range.clone(),
        format: profile_8323.format.clone(),
        xml_schema: profile_8323.xml_schema.clone(),
        compat: profile_8323.compat.clone(),
        overlays: vec![overlay_id_27.to_string()],
    };
    let _ = &mut range_8323;
    let overlay_27 = ManifestOverlay {
        id: overlay_id_27.to_string(),
        profile_id: range_8323.id.clone(),
        platform: profile_8327.platform.clone(),
        platform_range: profile_8327.platform_range.clone(),
        format: profile_8327.format.clone(),
        xml_schema: profile_8327.xml_schema.clone(),
        compat: profile_8327.compat.clone(),
    };

    let bundle_range =
        PlatformRange::parse(">=8.3.20,<8.3.28").map_err(|e| format!("V8FB: {e}"))?;
    validate_manifest_profile_meta(&range_8320, &bundle_range)?;
    let target_range_21 = validate_manifest_profile_meta(&range_8321, &bundle_range)?;
    validate_overlay_meta(&overlay_22, &range_8321, &target_range_21)?;
    let target_range_23 = validate_manifest_profile_meta(&range_8323, &bundle_range)?;
    validate_overlay_meta(&overlay_27, &range_8323, &target_range_23)?;

    if !profile_8320.overlays.is_empty()
        || !profile_8321.overlays.is_empty()
        || !profile_8322.overlays.is_empty()
        || !profile_8323.overlays.is_empty()
        || !profile_8327.overlays.is_empty()
    {
        return Err(
            "V8FB: исходные профили для диапазонной сборки не должны иметь overlays".into(),
        );
    }
    let sections_8320 = encode_profile_sections(&profile_8320)?;
    let base_sections_21 = encode_profile_sections(&profile_8321)?;
    let diff_sections = |base: &[(&'static str, Vec<u8>)],
                         full: Vec<(&'static str, Vec<u8>)>|
     -> Vec<(&'static str, Vec<u8>)> {
        let mut out = Vec::new();
        for (name, data) in full {
            let differs = base
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, d)| *d != data)
                .unwrap_or(true);
            if differs {
                out.push((name, data));
            }
        }
        out
    };
    let full_sections_22 = encode_profile_sections(&profile_8322)?;
    let overlay_sections_22 = diff_sections(&base_sections_21, full_sections_22);
    if overlay_sections_22.is_empty() {
        return Err("V8FB: overlay 8.3.22 не содержит отличий от базы 8.3.21".into());
    }
    let base_sections_23 = encode_profile_sections(&profile_8323)?;
    let full_sections_27 = encode_profile_sections(&profile_8327)?;
    let overlay_sections_27 = diff_sections(&base_sections_23, full_sections_27);
    if overlay_sections_27.is_empty() {
        return Err("V8FB: overlay 8.3.27 не содержит отличий от базы 8.3.23".into());
    }
    let groups = [
        LogicalSectionGroup::base(&profile_8320.id, sections_8320),
        LogicalSectionGroup::base(&profile_8321.id, base_sections_21),
        LogicalSectionGroup::overlay(overlay_id_22, overlay_sections_22),
        LogicalSectionGroup::base(&profile_8323.id, base_sections_23),
        LogicalSectionGroup::overlay(overlay_id_27, overlay_sections_27),
    ];
    let (sections, payload) = assemble_logical_sections(&groups)?;

    let manifest = Manifest {
        bundle_id: "platform-range-8.3.20-8.3.28".to_string(),
        platform_range: ">=8.3.20,<8.3.28".to_string(),
        profiles: vec![range_8320, range_8321, range_8323],
        overlays: vec![overlay_22, overlay_27],
        sections,
    };
    let bytes = assemble_bundle(&manifest, &payload)?;
    let decoded = CompiledBundle::from_bytes(&bytes)?;
    if decoded.profiles()?.len() != 3 || decoded.overlay_count() != 2 {
        return Err("V8FB: после диапазонной сборки ожидалось 3 профиля и 2 overlay".into());
    }
    let p20 = decoded.resolve(&ProfileSelector::new().platform("8.3.20"))?;
    if p20.format != "4/49" || p20.xml_schema != "2.13" {
        return Err("V8FB: диапазонный бандл: профиль 8.3.20 разрешился неверно".into());
    }
    let p21 = decoded.resolve(
        &ProfileSelector::new()
            .platform("8.3.21.1895")
            .format("4/49")
            .xml_schema("2.14"),
    )?;
    if p21.layout.platform_version != "80321"
        || p21
            .oracle_props
            .get("PDFDocumentField")
            .and_then(|m| m.get("Title"))
            .is_none()
        || p21.oracle_props["InputField"].contains_key("MultipleValuesBackColor")
    {
        return Err("V8FB: диапазонный бандл: профиль 8.3.21 разрешился неверно".into());
    }
    let p22 = decoded.resolve(
        &ProfileSelector::new()
            .platform("8.3.22.2557")
            .format("4/49")
            .xml_schema("2.15"),
    )?;
    if p22.layout.platform_version != "80322"
        || !p22
            .oracle_props
            .get("Table")
            .and_then(|m| m.get("Events"))
            .is_some_and(|e| e.event_guids.contains_key("URLGetProcessing"))
        || p22.overlays != vec![overlay_id_22.to_string()]
    {
        return Err("V8FB: диапазонный бандл: overlay 8.3.22 не применился".into());
    }
    let p23 = decoded.resolve(
        &ProfileSelector::new()
            .platform("8.3.23")
            .format("4/50")
            .xml_schema("2.16"),
    )?;
    if p23.layout.platform_version != "80323" {
        return Err("V8FB: диапазонный бандл: профиль 8.3.23 разрешился неверно".into());
    }
    let p27 = decoded.resolve(
        &ProfileSelector::new()
            .platform("8.3.27")
            .format("4/50")
            .xml_schema("2.20"),
    )?;
    if p27.layout.platform_version != "80327"
        || p27
            .oracle_props
            .get("PDFDocumentField")
            .and_then(|m| m.get("ViewStatusLocation"))
            .is_none()
    {
        return Err("V8FB: диапазонный бандл: overlay 8.3.27 не применился".into());
    }
    if decoded.to_bytes()? != bytes {
        return Err("V8FB: round-trip диапазонного бандла не совпадает побайтно".into());
    }
    Ok((
        bytes,
        RangeCoverage {
            profiles: 3,
            overlays: 2,
            coverage_8320,
            coverage_8321,
            coverage_8322,
            coverage_8323,
            coverage_8327,
        },
    ))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RangeCoverage85 {
    pub profiles: usize,
    pub overlays: usize,
    pub coverage_8320: CatalogCoverage,
    pub coverage_8321: CatalogCoverage,
    pub coverage_8322: CatalogCoverage,
    pub coverage_8323: CatalogCoverage,
    pub coverage_8327: CatalogCoverage,
    pub coverage_851: CatalogCoverage,
    pub coverage_854: CatalogCoverage,
}

/// Диапазонный бандл `>=8.3.20,<8.6` с профилями 8.5.1/4/59/XML 2.21 и
/// 8.5.4/4/59/XML 2.22.
#[allow(clippy::too_many_arguments)]
pub fn compile_range_bundle_85_from_data(
    data_dir: &Path,
    catalog_449: &Path,
    catalog_8321: &Path,
    catalog_8322: &Path,
    catalog_8323: &Path,
    catalog_8327: &Path,
    catalog_851: &Path,
    catalog_85: &Path,
) -> Result<(Vec<u8>, RangeCoverage85), String> {
    let p20 = compile_profile_from_data_dir(data_dir)?;
    let c20 = validate_catalog_coverage(&p20, catalog_449)?;
    p20.validate()?;
    let p21 = compile_profile_449_8321_from_data_dir(data_dir, false)?;
    let c21 = validate_catalog_coverage(&p21, catalog_8321)?;
    p21.validate()?;
    let p22 = compile_profile_449_8321_from_data_dir(data_dir, true)?;
    let c22 = validate_catalog_coverage(&p22, catalog_8322)?;
    p22.validate()?;
    validate_overlay_monotonic(&p21, &p22)
        .map_err(|e| format!("V8FB: диапазонный бандл (8.3.22 overlay): {e}"))?;
    let p23 = compile_profile_450_from_data_dir(data_dir, false)?;
    let c23 = validate_catalog_coverage(&p23, catalog_8323)?;
    p23.validate()?;
    let p27 = compile_profile_450_from_data_dir(data_dir, true)?;
    let c27 = validate_catalog_coverage(&p27, catalog_8327)?;
    p27.validate()?;
    validate_overlay_monotonic(&p23, &p27)
        .map_err(|e| format!("V8FB: диапазонный бандл (8.3.27 overlay): {e}"))?;
    let p851 = compile_profile_851_from_data_dir(data_dir)?;
    let c851 = validate_catalog_coverage(&p851, catalog_851)?;
    p851.validate()?;
    let p85 = compile_profile_459_from_data_dir(data_dir)?;
    let c85 = validate_catalog_coverage(&p85, catalog_85)?;
    p85.validate()?;
    if !p20.overlays.is_empty()
        || !p21.overlays.is_empty()
        || !p22.overlays.is_empty()
        || !p23.overlays.is_empty()
        || !p27.overlays.is_empty()
        || !p851.overlays.is_empty()
        || !p85.overlays.is_empty()
    {
        return Err(
            "V8FB: исходные профили для диапазонной сборки не должны иметь overlays".into(),
        );
    }

    let oid22 = "platform-8.3.22-overlay";
    let oid27 = "platform-8.3.27-overlay";
    let mp = |p: &PlatformProfile, overlays: Vec<String>| ManifestProfile {
        id: p.id.clone(),
        platform: p.platform.clone(),
        platform_range: p.platform_range.clone(),
        format: p.format.clone(),
        xml_schema: p.xml_schema.clone(),
        compat: p.compat.clone(),
        overlays,
    };
    let m20 = mp(&p20, vec![]);
    let m21 = mp(&p21, vec![oid22.to_string()]);
    let m23 = mp(&p23, vec![oid27.to_string()]);
    let m851 = mp(&p851, vec![]);
    let m85 = mp(&p85, vec![]);
    let ov22 = ManifestOverlay {
        id: oid22.to_string(),
        profile_id: m21.id.clone(),
        platform: p22.platform.clone(),
        platform_range: p22.platform_range.clone(),
        format: p22.format.clone(),
        xml_schema: p22.xml_schema.clone(),
        compat: p22.compat.clone(),
    };
    let ov27 = ManifestOverlay {
        id: oid27.to_string(),
        profile_id: m23.id.clone(),
        platform: p27.platform.clone(),
        platform_range: p27.platform_range.clone(),
        format: p27.format.clone(),
        xml_schema: p27.xml_schema.clone(),
        compat: p27.compat.clone(),
    };
    let bundle_range = PlatformRange::parse(">=8.3.20,<8.6").map_err(|e| format!("V8FB: {e}"))?;
    for m in [&m20, &m21, &m23, &m851, &m85] {
        validate_manifest_profile_meta(m, &bundle_range)?;
    }
    let r21 = validate_manifest_profile_meta(&m21, &bundle_range)?;
    validate_overlay_meta(&ov22, &m21, &r21)?;
    let r23 = validate_manifest_profile_meta(&m23, &bundle_range)?;
    validate_overlay_meta(&ov27, &m23, &r23)?;

    let s20 = encode_profile_sections(&p20)?;
    let s21 = encode_profile_sections(&p21)?;
    let s22 = encode_profile_sections(&p22)?;
    let diff = |base: &[(&'static str, Vec<u8>)], full: Vec<(&'static str, Vec<u8>)>| {
        full.into_iter()
            .filter(|(n, d)| {
                base.iter()
                    .find(|(bn, _)| bn == n)
                    .map(|(_, bd)| bd != d)
                    .unwrap_or(true)
            })
            .collect::<Vec<_>>()
    };
    let o22 = diff(&s21, s22);
    if o22.is_empty() {
        return Err("V8FB: overlay 8.3.22 не содержит отличий от базы 8.3.21".into());
    }
    let s23 = encode_profile_sections(&p23)?;
    let o27 = diff(&s23, encode_profile_sections(&p27)?);
    if o27.is_empty() {
        return Err("V8FB: overlay 8.3.27 не содержит отличий от базы 8.3.23".into());
    }
    let s851 = encode_profile_sections(&p851)?;
    let s85 = encode_profile_sections(&p85)?;
    let groups = [
        LogicalSectionGroup::base(&p20.id, s20),
        LogicalSectionGroup::base(&p21.id, s21),
        LogicalSectionGroup::overlay(oid22, o22),
        LogicalSectionGroup::base(&p23.id, s23),
        LogicalSectionGroup::overlay(oid27, o27),
        LogicalSectionGroup::base(&p851.id, s851),
        LogicalSectionGroup::base(&p85.id, s85),
    ];
    let (sections, payload) = assemble_logical_sections(&groups)?;
    let manifest = Manifest {
        bundle_id: "platform-range-8.3.20-8.5".to_string(),
        platform_range: ">=8.3.20,<8.6".to_string(),
        profiles: vec![m20, m21, m23, m851, m85],
        overlays: vec![ov22, ov27],
        sections,
    };
    let bytes = assemble_bundle(&manifest, &payload)?;
    let decoded = CompiledBundle::from_bytes(&bytes)?;
    if decoded.profiles()?.len() != 5 || decoded.overlay_count() != 2 {
        return Err("V8FB: после диапазонной сборки 8.5 ожидалось 5 профилей и 2 overlay".into());
    }
    for sel in [
        ProfileSelector::new().platform("8.5.1"),
        ProfileSelector::new().platform("8.5.1.1664"),
        ProfileSelector::new().platform("8.5.2"),
        ProfileSelector::new().platform("8.5.3"),
        ProfileSelector::new()
            .platform("8.5.1")
            .format("4/59")
            .xml_schema("2.21")
            .compat("8.5.1"),
    ] {
        let p = decoded.resolve(&sel)?;
        if p.id != "platform-8.5.1" || p.layout.platform_version != "80501" {
            return Err("V8FB: диапазонный бандл 8.5: профиль 8.5.1 разрешился неверно".into());
        }
    }
    for sel in [
        ProfileSelector::new().platform("8.5.4"),
        ProfileSelector::new().platform("8.5.4.2072"),
        ProfileSelector::new()
            .platform("8.5.4")
            .format("4/59")
            .xml_schema("2.22")
            .compat("8.5.4"),
    ] {
        let p = decoded.resolve(&sel)?;
        if p.id != "platform-8.5.4" || p.layout.platform_version != "80504" {
            return Err("V8FB: диапазонный бандл 8.5: профиль разрешился неверно".into());
        }
    }
    for sel in [
        ProfileSelector::new().platform("8.5"),
        ProfileSelector::new().platform("8.5.0"),
        ProfileSelector::new().platform("8.5.4").compat("8.5"),
        ProfileSelector::new().platform("8.6"),
        ProfileSelector::new().platform("8.3.28"),
        ProfileSelector::new().platform("8.4"),
    ] {
        if decoded.resolve(&sel).is_ok() {
            return Err(format!(
                "V8FB: диапазонный бандл 8.5: селектор {sel:?} должен отвергаться"
            ));
        }
    }
    if decoded.to_bytes()? != bytes {
        return Err("V8FB: round-trip диапазонного бандла 8.5 не совпадает побайтно".into());
    }
    Ok((
        bytes,
        RangeCoverage85 {
            profiles: 5,
            overlays: 2,
            coverage_8320: c20,
            coverage_8321: c21,
            coverage_8322: c22,
            coverage_8323: c23,
            coverage_8327: c27,
            coverage_851: c851,
            coverage_854: c85,
        },
    ))
}

/// Компиляция отдельного бандла только с профилем 8.5.1 (`platform-8.5.1`,
/// `platform_range >=8.5.1,<8.5.4`, формат 4/59, XML 2.21, покрытие 68/2859).
pub fn compile_bundle_851_from_data(
    data_dir: &Path,
    catalog_851: &Path,
) -> Result<(Vec<u8>, CatalogCoverage), String> {
    let profile = compile_profile_851_from_data_dir(data_dir)?;
    let coverage = validate_catalog_coverage(&profile, catalog_851)?;
    profile.validate()?;
    if !profile.overlays.is_empty() {
        return Err("V8FB: исходный профиль 8.5.1 не должен иметь overlays".into());
    }
    let bundle_id = profile.id.clone();
    let platform_range = profile.platform_range.clone();
    let bundle_range = PlatformRange::parse(&platform_range)
        .map_err(|e| format!("V8FB: platform_range бандла: {e}"))?;
    let profiles = vec![profile];
    let (manifest_profiles, manifest_overlays, manifest_sections, raw_payload) =
        encode_profiles_layout(&profiles, &bundle_range)?;
    let manifest = Manifest {
        bundle_id,
        platform_range,
        profiles: manifest_profiles,
        overlays: manifest_overlays,
        sections: manifest_sections,
    };
    let bytes = assemble_bundle(&manifest, &raw_payload)?;
    let decoded = CompiledBundle::from_bytes(&bytes)?;
    if decoded.profiles()?.len() != 1 || decoded.overlay_count() != 0 {
        return Err("V8FB: после сборки бандла 8.5.1 ожидался 1 профиль без overlays".into());
    }
    if decoded.platform_range() != ">=8.5.1,<8.5.4" {
        return Err("V8FB: у бандла 8.5.1 неожиданный platform_range".into());
    }
    for sel in [
        ProfileSelector::new().platform("8.5.1"),
        ProfileSelector::new().platform("8.5.1.1664"),
        ProfileSelector::new().platform("8.5.2"),
        ProfileSelector::new().platform("8.5.3"),
        ProfileSelector::new()
            .platform("8.5.1")
            .format("4/59")
            .xml_schema("2.21")
            .compat("8.5.1"),
    ] {
        let p = decoded.resolve(&sel)?;
        if p.id != "platform-8.5.1" || p.layout.platform_version != "80501" {
            return Err("V8FB: бандл 8.5.1: профиль разрешился неверно".into());
        }
    }
    for sel in [
        ProfileSelector::new().platform("8.3.27"),
        ProfileSelector::new().platform("8.5"),
        ProfileSelector::new().platform("8.5.0"),
        ProfileSelector::new().platform("8.5.4"),
        ProfileSelector::new().platform("8.6"),
    ] {
        if decoded.resolve(&sel).is_ok() {
            return Err(format!(
                "V8FB: бандл 8.5.1: селектор {sel:?} должен отвергаться"
            ));
        }
    }
    if decoded.to_bytes()? != bytes {
        return Err("V8FB: round-trip бандла 8.5.1 не совпадает побайтно".into());
    }
    Ok((bytes, coverage))
}

/// Компиляция отдельного бандла только с профилем 8.5.4 (`platform-8.5.4`,
/// `platform_range >=8.5.4,<8.6`, формат 4/59, XML 2.22, покрытие 69/2939).
pub fn compile_bundle_85_from_data(
    data_dir: &Path,
    catalog_85: &Path,
) -> Result<(Vec<u8>, CatalogCoverage), String> {
    let profile = compile_profile_459_from_data_dir(data_dir)?;
    let coverage = validate_catalog_coverage(&profile, catalog_85)?;
    profile.validate()?;
    if !profile.overlays.is_empty() {
        return Err("V8FB: исходный профиль 8.5.4 не должен иметь overlays".into());
    }
    let bundle_id = profile.id.clone();
    let platform_range = profile.platform_range.clone();
    let bundle_range = PlatformRange::parse(&platform_range)
        .map_err(|e| format!("V8FB: platform_range бандла: {e}"))?;
    let profiles = vec![profile];
    let (manifest_profiles, manifest_overlays, manifest_sections, raw_payload) =
        encode_profiles_layout(&profiles, &bundle_range)?;
    let manifest = Manifest {
        bundle_id,
        platform_range,
        profiles: manifest_profiles,
        overlays: manifest_overlays,
        sections: manifest_sections,
    };
    let bytes = assemble_bundle(&manifest, &raw_payload)?;
    let decoded = CompiledBundle::from_bytes(&bytes)?;
    if decoded.profiles()?.len() != 1 || decoded.overlay_count() != 0 {
        return Err("V8FB: после сборки бандла 8.5.4 ожидался 1 профиль без overlays".into());
    }
    if decoded.platform_range() != ">=8.5.4,<8.6" {
        return Err("V8FB: у бандла 8.5.4 неожиданный platform_range".into());
    }
    for sel in [
        ProfileSelector::new().platform("8.5.4"),
        ProfileSelector::new().platform("8.5.4.2072"),
        ProfileSelector::new()
            .platform("8.5.4")
            .format("4/59")
            .xml_schema("2.22")
            .compat("8.5.4"),
    ] {
        let p = decoded.resolve(&sel)?;
        if p.id != "platform-8.5.4" || p.layout.platform_version != "80504" {
            return Err("V8FB: бандл 8.5.4: профиль разрешился неверно".into());
        }
    }
    for sel in [
        ProfileSelector::new().platform("8.3.27"),
        ProfileSelector::new().platform("8.5"),
        ProfileSelector::new().platform("8.5.1"),
        ProfileSelector::new().platform("8.6"),
    ] {
        if decoded.resolve(&sel).is_ok() {
            return Err(format!(
                "V8FB: бандл 8.5.4: селектор {sel:?} должен отвергаться"
            ));
        }
    }
    if decoded.to_bytes()? != bytes {
        return Err("V8FB: round-trip бандла 8.5.4 не совпадает побайтно".into());
    }
    Ok((bytes, coverage))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_path() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("platform-8.3.20.v8fb")
    }

    fn fixture_bytes() -> Vec<u8> {
        std::fs::read(fixture_path()).unwrap()
    }

    fn fixture_bundle() -> CompiledBundle {
        CompiledBundle::load_file(fixture_path()).unwrap()
    }

    fn fixture_profile() -> PlatformProfile {
        fixture_bundle().profiles().unwrap()[0].clone()
    }

    fn manifest_profile(profile: &PlatformProfile) -> ManifestProfile {
        ManifestProfile {
            id: profile.id.clone(),
            platform: profile.platform.clone(),
            platform_range: profile.platform_range.clone(),
            format: profile.format.clone(),
            xml_schema: profile.xml_schema.clone(),
            compat: profile.compat.clone(),
            overlays: profile.overlays.clone(),
        }
    }

    fn bundle_from_sections(
        profile: &PlatformProfile,
        sections_data: Vec<(&'static str, Vec<u8>)>,
        overlays: Vec<ManifestOverlay>,
        profile_overlays: Vec<String>,
    ) -> Vec<u8> {
        let mut payload = Vec::new();
        let mut sections = Vec::new();
        for (name, data) in sections_data {
            push_section(&mut payload, &mut sections, &profile.id, name, &data).unwrap();
        }
        let mut mp = manifest_profile(profile);
        mp.overlays = profile_overlays;
        let manifest = Manifest {
            bundle_id: profile.id.clone(),
            platform_range: profile.platform_range.clone(),
            profiles: vec![mp],
            overlays,
            sections,
        };
        assemble_bundle(&manifest, &payload).unwrap()
    }

    fn bundle_with_override(
        profile: &PlatformProfile,
        override_name: &str,
        override_data: Vec<u8>,
    ) -> Vec<u8> {
        let sections = encode_profile_sections(profile)
            .unwrap()
            .into_iter()
            .map(|(name, data)| {
                if name == override_name {
                    (name, override_data.clone())
                } else {
                    (name, data)
                }
            })
            .collect();
        bundle_from_sections(profile, sections, Vec::new(), Vec::new())
    }

    fn overlay_bundle_with(
        configure: impl FnOnce(&mut ManifestProfile, &mut ManifestOverlay),
    ) -> Vec<u8> {
        let base = fixture_bundle();
        let profile = base.profiles().unwrap()[0].clone();
        let mut payload = base.raw_payload.to_vec();
        let mut sections = base.manifest_sections.clone();
        let mut events = profile.events.clone();
        assert!(!events.contains_key("OverlayAddedEvent"));
        events.insert(
            "OverlayAddedEvent".into(),
            "11111111-2222-3333-4444-555555555555".into(),
        );
        let data = encode_string_map(&events).unwrap();
        let overlay_id = "overlay-8.3.20-extra".to_string();
        push_section(
            &mut payload,
            &mut sections,
            &overlay_id,
            SECTION_EVENTS,
            &data,
        )
        .unwrap();
        let mut mp = base.manifest_profiles[0].clone();
        mp.overlays = vec![overlay_id.clone()];
        let mut ov = ManifestOverlay {
            id: overlay_id,
            profile_id: mp.id.clone(),
            platform: profile.platform.clone(),
            platform_range: profile.platform_range.clone(),
            format: profile.format.clone(),
            xml_schema: profile.xml_schema.clone(),
            compat: profile.compat.clone(),
        };
        configure(&mut mp, &mut ov);
        let manifest = Manifest {
            bundle_id: base.bundle_id.clone(),
            platform_range: base.platform_range.clone(),
            profiles: vec![mp],
            overlays: vec![ov],
            sections,
        };
        assemble_bundle(&manifest, &payload).unwrap()
    }

    fn bundle_with_oracle_overlay(
        base_profile: &PlatformProfile,
        overlay_oracle: Vec<u8>,
        overlay_id: &str,
    ) -> Vec<u8> {
        let mut payload = Vec::new();
        let mut sections = Vec::new();
        for (name, data) in encode_profile_sections(base_profile).unwrap() {
            push_section(&mut payload, &mut sections, &base_profile.id, name, &data).unwrap();
        }
        push_section(
            &mut payload,
            &mut sections,
            overlay_id,
            SECTION_ORACLE_PROPS,
            &overlay_oracle,
        )
        .unwrap();
        let mut mp = manifest_profile(base_profile);
        mp.overlays = vec![overlay_id.to_string()];
        let ov = ManifestOverlay {
            id: overlay_id.to_string(),
            profile_id: base_profile.id.clone(),
            platform: base_profile.platform.clone(),
            platform_range: base_profile.platform_range.clone(),
            format: base_profile.format.clone(),
            xml_schema: base_profile.xml_schema.clone(),
            compat: base_profile.compat.clone(),
        };
        let manifest = Manifest {
            bundle_id: base_profile.id.clone(),
            platform_range: base_profile.platform_range.clone(),
            profiles: vec![mp],
            overlays: vec![ov],
            sections,
        };
        assemble_bundle(&manifest, &payload).unwrap()
    }

    fn bundle_with_events_overlay(
        base_profile: &PlatformProfile,
        overlay_events: &HashMap<String, String>,
        overlay_id: &str,
    ) -> Vec<u8> {
        let mut payload = Vec::new();
        let mut sections = Vec::new();
        for (name, data) in encode_profile_sections(base_profile).unwrap() {
            push_section(&mut payload, &mut sections, &base_profile.id, name, &data).unwrap();
        }
        let events_data = encode_string_map(overlay_events).unwrap();
        push_section(
            &mut payload,
            &mut sections,
            overlay_id,
            SECTION_EVENTS,
            &events_data,
        )
        .unwrap();
        let mut mp = manifest_profile(base_profile);
        mp.overlays = vec![overlay_id.to_string()];
        let ov = ManifestOverlay {
            id: overlay_id.to_string(),
            profile_id: base_profile.id.clone(),
            platform: base_profile.platform.clone(),
            platform_range: base_profile.platform_range.clone(),
            format: base_profile.format.clone(),
            xml_schema: base_profile.xml_schema.clone(),
            compat: base_profile.compat.clone(),
        };
        let manifest = Manifest {
            bundle_id: base_profile.id.clone(),
            platform_range: base_profile.platform_range.clone(),
            profiles: vec![mp],
            overlays: vec![ov],
            sections,
        };
        assemble_bundle(&manifest, &payload).unwrap()
    }

    #[test]
    fn loads_fixture_bundle_and_resolves_profile() {
        let bundle = CompiledBundle::load_file(fixture_path()).unwrap();
        assert_eq!(bundle.bundle_id(), "platform-8.3.20");
        assert_eq!(bundle.profiles().unwrap().len(), 1);
        let profile = bundle
            .resolve(
                &ProfileSelector::new()
                    .platform("8.3.20")
                    .format("4/49")
                    .xml_schema("2.13")
                    .compat("8.3.20"),
            )
            .unwrap();
        assert_eq!(profile.platform, "8.3.20");
        assert_eq!(profile.format, "4/49");
        assert_eq!(profile.layout.platform_version, "80320");
        assert_eq!(profile.layout.form_format, 4);
        assert_eq!(profile.layout.form_layout, 49);
        assert_eq!(profile.oracle_props.len(), 65);
        assert_eq!(
            profile
                .oracle_props
                .values()
                .map(HashMap::len)
                .sum::<usize>(),
            2272
        );
        assert!(
            bundle
                .resolve(&ProfileSelector::new().platform("8.3.23"))
                .is_err()
        );
        assert!(
            bundle
                .resolve(&ProfileSelector::new().format("4/50"))
                .is_err()
        );
    }

    #[test]
    fn rejects_bad_magic_and_corrupt_payload() {
        let bytes = std::fs::read(fixture_path()).unwrap();
        let mut bad_magic = bytes.clone();
        bad_magic[..4].copy_from_slice(b"XXXX");
        let err = CompiledBundle::from_bytes(&bad_magic).unwrap_err();
        assert!(
            err.contains("неверный magic")
                && err.contains("ожидался V8FB")
                && err.contains(".v8fb"),
            "{err}"
        );

        let mut bad_payload = bytes.clone();
        let last = bad_payload.len() - 1;
        bad_payload[last] ^= 0xff;
        assert!(CompiledBundle::from_bytes(&bad_payload).is_err());

        let mut bad_version = bytes;
        bad_version[4..6].copy_from_slice(&3u16.to_le_bytes());
        let err = CompiledBundle::from_bytes(&bad_version).unwrap_err();
        assert!(err.contains("версия формата"), "{err}");
    }

    #[test]
    fn roundtrips_bundle_bytes() {
        let bytes = fixture_bytes();
        let bundle = CompiledBundle::from_bytes(&bytes).unwrap();
        let reencoded = bundle.to_bytes().unwrap();
        assert_eq!(reencoded, bytes, "to_bytes должен сохранять полные байты");
        let second = CompiledBundle::from_bytes(&reencoded).unwrap();
        assert_eq!(bundle.bundle_id(), second.bundle_id());
        assert_eq!(
            bundle.profiles().unwrap().len(),
            second.profiles().unwrap().len()
        );
        assert_eq!(
            bundle.profiles().unwrap(),
            second.profiles().unwrap(),
            "профили должны совпадать полностью"
        );
        assert_eq!(bundle.payload_sha256(), second.payload_sha256());
    }

    #[test]
    fn overlay_roundtrip_preserves_bytes_sections_and_fields() {
        let (bytes, _, _) = {
            let bytes = overlay_bundle_with(|_, _| {});
            (bytes, (), ())
        };
        let bundle = CompiledBundle::from_bytes(&bytes).unwrap();
        assert_eq!(bundle.overlay_count(), 1);
        assert_eq!(bundle.section_count(), 11);
        let profile = bundle.resolve_default().unwrap();
        assert_eq!(profile.overlays, vec!["overlay-8.3.20-extra".to_string()]);
        assert_eq!(
            profile.events.get("OverlayAddedEvent").map(String::as_str),
            Some("11111111-2222-3333-4444-555555555555")
        );

        let reencoded = bundle.to_bytes().unwrap();
        assert_eq!(
            reencoded, bytes,
            "overlay-бандл должен сохраняться побайтно"
        );
        let second = CompiledBundle::from_bytes(&reencoded).unwrap();
        assert_eq!(second.overlay_count(), 1);
        assert_eq!(second.section_count(), bundle.section_count());
        assert_eq!(second.profiles().unwrap(), bundle.profiles().unwrap());
        assert_eq!(second.bundle_id(), bundle.bundle_id());
    }

    #[test]
    fn overlay_metadata_is_validated_and_applied() {
        let valid = overlay_bundle_with(|_, _| {});
        assert!(CompiledBundle::from_bytes(&valid).is_ok());

        let bad_platform = overlay_bundle_with(|_, ov| ov.platform = "8.3.21".into());
        let err = CompiledBundle::from_bytes(&bad_platform).unwrap_err();
        assert!(err.contains("platform"), "{err}");

        let bad_format = overlay_bundle_with(|_, ov| ov.format = "4/50".into());
        let err = CompiledBundle::from_bytes(&bad_format).unwrap_err();
        assert!(err.contains("format"), "{err}");

        let bad_xml = overlay_bundle_with(|_, ov| ov.xml_schema = "2.14".into());
        let err = CompiledBundle::from_bytes(&bad_xml).unwrap_err();
        assert!(err.contains("xml_schema"), "{err}");

        let empty_compat = overlay_bundle_with(|_, ov| ov.compat = Vec::new());
        let err = CompiledBundle::from_bytes(&empty_compat).unwrap_err();
        assert!(err.contains("compat"), "{err}");

        let wide_compat = overlay_bundle_with(|_, ov| ov.compat = vec!["8.3.21".into()]);
        let err = CompiledBundle::from_bytes(&wide_compat).unwrap_err();
        assert!(err.contains("compat"), "{err}");

        let wide_range = overlay_bundle_with(|_, ov| ov.platform_range = ">=8.3.20,<8.3.22".into());
        let err = CompiledBundle::from_bytes(&wide_range).unwrap_err();
        assert!(err.contains("platform_range"), "{err}");

        let orphan = overlay_bundle_with(|mp, _| mp.overlays.clear());
        let err = CompiledBundle::from_bytes(&orphan).unwrap_err();
        assert!(err.contains("не указан в overlays"), "{err}");

        let duplicate_ref =
            overlay_bundle_with(|mp, _| mp.overlays.push("overlay-8.3.20-extra".into()));
        let err = CompiledBundle::from_bytes(&duplicate_ref).unwrap_err();
        assert!(err.contains("дублирующийся overlay_id"), "{err}");
    }

    #[test]
    fn overlay_cannot_drop_base_events_or_properties() {
        let base = fixture_profile();
        assert_eq!(base.oracle_props["Table"]["Events"].event_guids.len(), 28);

        let mut dropped = base.clone();
        let events = dropped
            .oracle_props
            .get_mut("Table")
            .unwrap()
            .get_mut("Events")
            .unwrap();
        assert!(events.event_guids.remove("OnActivateRow").is_some());
        assert!(events.event_paths.remove("OnActivateRow").is_some());
        let overlay_data = encode_oracle_props(&dropped.oracle_props).unwrap();
        let bytes = bundle_with_oracle_overlay(&base, overlay_data, "overlay-drop-event");
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(
            err.contains("удаляет событие") && err.contains("OnActivateRow"),
            "{err}"
        );

        // Контрольный случай: overlay без удаления событий/свойств проходит.
        let keep_data = encode_oracle_props(&base.oracle_props).unwrap();
        let keep_bytes = bundle_with_oracle_overlay(&base, keep_data, "overlay-keep-events");
        let bundle = CompiledBundle::from_bytes(&keep_bytes).unwrap();
        let resolved = bundle
            .resolve(&ProfileSelector::new().platform("8.3.20"))
            .unwrap();
        assert_eq!(resolved.overlays, vec!["overlay-keep-events".to_string()]);
        assert_eq!(
            resolved.oracle_props["Table"]["Events"].event_guids.len(),
            28
        );

        let mut dropped_prop = base.clone();
        assert!(
            dropped_prop
                .oracle_props
                .get_mut("InputField")
                .unwrap()
                .remove("ChoiceParameterLinks")
                .is_some()
        );
        let overlay_data = encode_oracle_props(&dropped_prop.oracle_props).unwrap();
        let bytes = bundle_with_oracle_overlay(&base, overlay_data, "overlay-drop-prop");
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(
            err.contains("удаляет свойство oracle_props InputField.ChoiceParameterLinks"),
            "{err}"
        );
    }

    #[test]
    fn overlay_cannot_downgrade_codec_effects_paths_or_event_data() {
        let base = fixture_profile();

        // codec: effects/choice/... -> noop (старый дефект M6: имя то же, но
        // свойство молча отключается).
        let mut bad = base.clone();
        bad.oracle_props
            .get_mut("InputField")
            .unwrap()
            .get_mut("ChoiceParameterLinks")
            .unwrap()
            .codec = "noop".into();
        let data = encode_oracle_props(&bad.oracle_props).unwrap();
        let bytes = bundle_with_oracle_overlay(&base, data, "overlay-codec-downgrade");
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(
            err.contains("меняет codec") && err.contains("InputField.ChoiceParameterLinks"),
            "{err}"
        );

        // effects очищены при том же codec.
        let mut bad = base.clone();
        let (ctx, prop) = base
            .oracle_props
            .iter()
            .find_map(|(ctx, props)| {
                props
                    .iter()
                    .find(|(_, spec)| spec.codec == "effects" && !spec.effects.is_empty())
                    .map(|(prop, _)| (ctx.clone(), prop.clone()))
            })
            .expect("в профиле есть effects-свойство");
        bad.oracle_props
            .get_mut(&ctx)
            .unwrap()
            .get_mut(&prop)
            .unwrap()
            .effects
            .clear();
        let data = encode_oracle_props(&bad.oracle_props).unwrap();
        let bytes = bundle_with_oracle_overlay(&base, data, "overlay-effects-cleared");
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(
            err.contains("меняет effects") && err.contains(&format!("{ctx}.{prop}")),
            "{err}"
        );

        // paths изменены/потеряны.
        let mut bad = base.clone();
        bad.oracle_props
            .get_mut("InputField")
            .unwrap()
            .get_mut("ChoiceParameterLinks")
            .unwrap()
            .paths = vec![vec![39usize, 24]];
        let data = encode_oracle_props(&bad.oracle_props).unwrap();
        let bytes = bundle_with_oracle_overlay(&base, data, "overlay-paths-changed");
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(
            err.contains("меняет пути") && err.contains("InputField.ChoiceParameterLinks"),
            "{err}"
        );

        // event GUID в event_data.
        let mut bad = base.clone();
        bad.oracle_props
            .get_mut("Table")
            .unwrap()
            .get_mut("Events")
            .unwrap()
            .event_guids
            .insert(
                "OnActivateRow".into(),
                "11111111-2222-3333-4444-555555555555".into(),
            );
        let data = encode_oracle_props(&bad.oracle_props).unwrap();
        let bytes = bundle_with_oracle_overlay(&base, data, "overlay-event-guid-changed");
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(
            err.contains("меняет GUID события Table.Events.OnActivateRow"),
            "{err}"
        );

        // event path в event_data.
        let mut bad = base.clone();
        bad.oracle_props
            .get_mut("Table")
            .unwrap()
            .get_mut("Events")
            .unwrap()
            .event_paths
            .insert("OnActivateRow".into(), vec![56usize]);
        let data = encode_oracle_props(&bad.oracle_props).unwrap();
        let bytes = bundle_with_oracle_overlay(&base, data, "overlay-event-path-changed");
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(
            err.contains("меняет путь события Table.Events.OnActivateRow"),
            "{err}"
        );

        // глобальная карта events: GUID base-события изменён.
        let mut bad = base.clone();
        let (name, guid) = bad.events.iter_mut().next().expect("events непуст");
        *guid = "11111111-2222-3333-4444-555555555555".into();
        let name = name.clone();
        // Глобальная карта events лежит в отдельной секции `events`; собираем
        // overlay только с этой секцией поверх base.
        let mut payload = Vec::new();
        let mut sections = Vec::new();
        for (section_name, section_data) in encode_profile_sections(&base).unwrap() {
            push_section(
                &mut payload,
                &mut sections,
                &base.id,
                section_name,
                &section_data,
            )
            .unwrap();
        }
        let events_data = encode_string_map(&bad.events).unwrap();
        push_section(
            &mut payload,
            &mut sections,
            "overlay-events-changed",
            SECTION_EVENTS,
            &events_data,
        )
        .unwrap();
        let mut mp = manifest_profile(&base);
        mp.overlays = vec!["overlay-events-changed".into()];
        let manifest = Manifest {
            bundle_id: base.id.clone(),
            platform_range: base.platform_range.clone(),
            profiles: vec![mp],
            overlays: vec![ManifestOverlay {
                id: "overlay-events-changed".into(),
                profile_id: base.id.clone(),
                platform: base.platform.clone(),
                platform_range: base.platform_range.clone(),
                format: base.format.clone(),
                xml_schema: base.xml_schema.clone(),
                compat: base.compat.clone(),
            }],
            sections,
        };
        let bytes = assemble_bundle(&manifest, &payload).unwrap();
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(
            err.contains("меняет GUID события") && err.contains(&name),
            "{err}"
        );
    }

    #[test]
    fn overlay_cannot_change_remaining_m6_fields_or_drop_context_and_events() {
        let base = fixture_profile();

        // Удаление контекста oracle_props.
        let mut bad = base.clone();
        assert!(bad.oracle_props.remove("Table").is_some());
        let data = encode_oracle_props(&bad.oracle_props).unwrap();
        let bytes = bundle_with_oracle_overlay(&base, data, "overlay-drop-context");
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(
            err.contains("удаляет контекст oracle_props") && err.contains("Table"),
            "{err}"
        );

        // kind изменён.
        let mut bad = base.clone();
        bad.oracle_props
            .get_mut("InputField")
            .unwrap()
            .get_mut("ChoiceParameterLinks")
            .unwrap()
            .kind = "attr".into();
        let data = encode_oracle_props(&bad.oracle_props).unwrap();
        let bytes = bundle_with_oracle_overlay(&base, data, "overlay-kind-changed");
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(
            err.contains("меняет kind") && err.contains("InputField.ChoiceParameterLinks"),
            "{err}"
        );

        // catalog_type изменён.
        let mut bad = base.clone();
        bad.oracle_props
            .get_mut("InputField")
            .unwrap()
            .get_mut("ChoiceParameterLinks")
            .unwrap()
            .catalog_type = Some("xs:string".into());
        let data = encode_oracle_props(&bad.oracle_props).unwrap();
        let bytes = bundle_with_oracle_overlay(&base, data, "overlay-catalog-type-changed");
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(
            err.contains("меняет catalog_type") && err.contains("InputField.ChoiceParameterLinks"),
            "{err}"
        );

        // bag изменён (очищен у свойства с непустым bag).
        let (ctx, prop) = base
            .oracle_props
            .iter()
            .find_map(|(ctx, props)| {
                props
                    .iter()
                    .find(|(_, spec)| !spec.bag.is_empty())
                    .map(|(prop, _)| (ctx.clone(), prop.clone()))
            })
            .expect("в профиле есть bag-свойство");
        let mut bad = base.clone();
        bad.oracle_props
            .get_mut(&ctx)
            .unwrap()
            .get_mut(&prop)
            .unwrap()
            .bag
            .clear();
        let data = encode_oracle_props(&bad.oracle_props).unwrap();
        let bytes = bundle_with_oracle_overlay(&base, data, "overlay-bag-changed");
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(
            err.contains("меняет bag") && err.contains(&format!("{ctx}.{prop}")),
            "{err}"
        );

        // insert_at изменён.
        let (ctx, prop) = base
            .oracle_props
            .iter()
            .find_map(|(ctx, props)| {
                props
                    .iter()
                    .find(|(_, spec)| spec.insert_at.is_some())
                    .map(|(prop, _)| (ctx.clone(), prop.clone()))
            })
            .expect("в профиле есть свойство с insert_at");
        let mut bad = base.clone();
        bad.oracle_props
            .get_mut(&ctx)
            .unwrap()
            .get_mut(&prop)
            .unwrap()
            .insert_at = None;
        let data = encode_oracle_props(&bad.oracle_props).unwrap();
        let bytes = bundle_with_oracle_overlay(&base, data, "overlay-insert-at-changed");
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(
            err.contains("меняет insert_at") && err.contains(&format!("{ctx}.{prop}")),
            "{err}"
        );

        // form_paths изменены.
        let (ctx, prop) = base
            .oracle_props
            .iter()
            .find_map(|(ctx, props)| {
                props
                    .iter()
                    .find(|(_, spec)| !spec.form_paths.is_empty())
                    .map(|(prop, _)| (ctx.clone(), prop.clone()))
            })
            .expect("в профиле есть свойство с form_paths");
        let mut bad = base.clone();
        bad.oracle_props
            .get_mut(&ctx)
            .unwrap()
            .get_mut(&prop)
            .unwrap()
            .form_paths
            .clear();
        let data = encode_oracle_props(&bad.oracle_props).unwrap();
        let bytes = bundle_with_oracle_overlay(&base, data, "overlay-form-paths-changed");
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(
            err.contains("меняет form_paths") && err.contains(&format!("{ctx}.{prop}")),
            "{err}"
        );

        // form_effects изменены.
        let (ctx, prop) = base
            .oracle_props
            .iter()
            .find_map(|(ctx, props)| {
                props
                    .iter()
                    .find(|(_, spec)| !spec.form_effects.is_empty())
                    .map(|(prop, _)| (ctx.clone(), prop.clone()))
            })
            .expect("в профиле есть свойство с form_effects");
        let mut bad = base.clone();
        bad.oracle_props
            .get_mut(&ctx)
            .unwrap()
            .get_mut(&prop)
            .unwrap()
            .form_effects
            .clear();
        let data = encode_oracle_props(&bad.oracle_props).unwrap();
        let bytes = bundle_with_oracle_overlay(&base, data, "overlay-form-effects-changed");
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(
            err.contains("меняет form_effects") && err.contains(&format!("{ctx}.{prop}")),
            "{err}"
        );

        // event_paths удалён у события, GUID остался (вторая None-ветка event_data).
        let mut bad = base.clone();
        assert!(
            bad.oracle_props
                .get_mut("Table")
                .unwrap()
                .get_mut("Events")
                .unwrap()
                .event_paths
                .remove("OnActivateRow")
                .is_some()
        );
        let data = encode_oracle_props(&bad.oracle_props).unwrap();
        let bytes = bundle_with_oracle_overlay(&base, data, "overlay-event-path-dropped");
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(
            err.contains("удаляет событие Table.Events.OnActivateRow"),
            "{err}"
        );

        // event_guids удалён у события, путь сохранён (первая None-ветка event_data).
        let mut bad = base.clone();
        assert!(
            bad.oracle_props
                .get_mut("Table")
                .unwrap()
                .get_mut("Events")
                .unwrap()
                .event_guids
                .remove("OnActivateRow")
                .is_some()
        );
        let data = encode_oracle_props(&bad.oracle_props).unwrap();
        let bytes = bundle_with_oracle_overlay(&base, data, "overlay-event-guid-dropped");
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(
            err.contains("удаляет событие Table.Events.OnActivateRow"),
            "{err}"
        );

        // Глобальная карта events: base-событие удалено.
        let (name, _) = base.events.iter().next().expect("events непуст");
        let mut events = base.events.clone();
        assert!(events.remove(name).is_some());
        let bytes = bundle_with_events_overlay(&base, &events, "overlay-events-dropped");
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(
            err.contains("удаляет событие") && err.contains(&format!("'{name}'")),
            "{err}"
        );
        // Контроль: overlay с той же картой events проходит.
        let same = bundle_with_events_overlay(&base, &base.events, "overlay-events-same");
        assert!(CompiledBundle::from_bytes(&same).is_ok());
    }

    #[test]
    fn rejects_empty_profiles_and_global_id_collision() {
        let manifest = Manifest {
            bundle_id: "empty".into(),
            platform_range: ">=8.3.20,<8.3.21".into(),
            profiles: Vec::new(),
            overlays: Vec::new(),
            sections: Vec::new(),
        };
        let bytes = assemble_bundle(&manifest, &[]).unwrap();
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(err.contains("не содержит ни одного профиля"), "{err}");

        let collision = overlay_bundle_with(|mp, ov| {
            ov.id = mp.id.clone();
            mp.overlays = vec![mp.id.clone()];
        });
        let err = CompiledBundle::from_bytes(&collision).unwrap_err();
        assert!(err.contains("занят одновременно"), "{err}");
    }

    #[test]
    fn rejects_unsupported_or_mismatched_layout_and_platform() {
        let base = fixture_profile();
        let cases = [
            ("4/50", 4u32, 50u32, "4/50"),
            ("5/49", 5, 49, "5/49"),
            ("4/49", 4, 50, "рассогласование"),
        ];
        for (format, form_format, form_layout, expected) in cases {
            let mut profile = base.clone();
            profile.format = format.into();
            profile.layout.form_format = form_format;
            profile.layout.form_layout = form_layout;
            let sections = encode_profile_sections(&profile).unwrap();
            let bytes = bundle_from_sections(&profile, sections, Vec::new(), Vec::new());
            let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
            assert!(err.contains(expected), "format={format}: {err}");
        }

        let mut bad_platform = base.clone();
        bad_platform.layout.platform_version = "80321".into();
        let sections = encode_profile_sections(&bad_platform).unwrap();
        let bytes = bundle_from_sections(&bad_platform, sections, Vec::new(), Vec::new());
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(err.contains("platform"), "{err}");

        let mut bad_range = base.clone();
        bad_range.platform_range = ">=8.3.21,<8.3.22".into();
        let sections = encode_profile_sections(&bad_range).unwrap();
        let bytes = bundle_from_sections(&bad_range, sections, Vec::new(), Vec::new());
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(err.contains("platform_range"), "{err}");

        let mut invalid = base.clone();
        invalid.format = "4/50".into();
        invalid.layout.form_format = 4;
        invalid.layout.form_layout = 50;
        let sections = encode_profile_sections(&invalid).unwrap();
        let bytes = bundle_from_sections(&invalid, sections, Vec::new(), Vec::new());
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(err.contains("4/50"), "{err}");
        let lazy = CompiledBundle::from_bytes_lazy(&bytes).unwrap();
        let err = lazy.resolve_default().unwrap_err();
        assert!(err.contains("4/50"), "{err}");
    }

    #[test]
    fn rejects_duplicate_keys_in_sections() {
        let profile = fixture_profile();

        let tpl_node = profile.templates["FormHead"].clone();
        let mut duplicate_templates = Vec::new();
        put_usize(&mut duplicate_templates, 2, "count").unwrap();
        put_str(&mut duplicate_templates, "FormHead").unwrap();
        put_node(&mut duplicate_templates, &tpl_node).unwrap();
        put_str(&mut duplicate_templates, "FormHead").unwrap();
        put_node(&mut duplicate_templates, &tpl_node).unwrap();
        let bytes = bundle_with_override(&profile, SECTION_TEMPLATES, duplicate_templates);
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(err.contains("дублирующийся ключ"), "{err}");

        let mut duplicate_events = Vec::new();
        put_usize(&mut duplicate_events, 2, "count").unwrap();
        put_str(&mut duplicate_events, "OnOpen").unwrap();
        put_str(&mut duplicate_events, "a").unwrap();
        put_str(&mut duplicate_events, "OnOpen").unwrap();
        put_str(&mut duplicate_events, "b").unwrap();
        let bytes = bundle_with_override(&profile, SECTION_EVENTS, duplicate_events);
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(err.contains("дублирующийся ключ"), "{err}");
    }

    #[test]
    fn rejects_manifest_and_section_sha_mismatches_and_truncation() {
        let bytes = fixture_bytes();
        let version = u16::from_le_bytes(bytes[4..6].try_into().unwrap());
        let manifest_len = u32::from_le_bytes(bytes[6..10].try_into().unwrap()) as usize;
        let payload_start = HEADER_LEN + manifest_len;

        // Обрезанный заголовок / файл / лишний байт в хвосте файла.
        for cut in [0usize, 10, HEADER_LEN - 1, bytes.len() - 1] {
            let err = CompiledBundle::from_bytes(&bytes[..cut]).unwrap_err();
            assert!(!err.is_empty());
        }
        let mut trailing = bytes.clone();
        trailing.push(0);
        let err = CompiledBundle::from_bytes(&trailing).unwrap_err();
        assert!(err.contains("размер файла"), "{err}");

        // SHA-256 manifest.
        let mut bad_manifest_sha = bytes.clone();
        let last_manifest_byte = HEADER_LEN + manifest_len - 1;
        bad_manifest_sha[last_manifest_byte] ^= 0xff;
        let err = CompiledBundle::from_bytes(&bad_manifest_sha).unwrap_err();
        assert!(err.contains("manifest"), "{err}");

        // SHA-256 payload в заголовке.
        let mut bad_payload_sha = bytes.clone();
        bad_payload_sha[payload_start] ^= 0xff;
        let err = CompiledBundle::from_bytes(&bad_payload_sha).unwrap_err();
        assert!(err.contains("payload"), "{err}");

        // SHA-256 секции: обновляем SHA payload в заголовке, но не таблицу секций.
        let mut bad_section_sha = bytes.clone();
        bad_section_sha[payload_start] ^= 0xff;
        let new_payload_sha = hash32(&bad_section_sha[payload_start..]);
        bad_section_sha[14..46].copy_from_slice(&new_payload_sha);
        let err = CompiledBundle::from_bytes(&bad_section_sha).unwrap_err();
        assert!(err.contains("секции"), "{err}");

        // Хвост в payload: файл согласован по длине/SHA, но секции не покрывают байт.
        let mut trailing_payload = bytes.clone();
        trailing_payload.push(0);
        let new_payload_len = u32::from_le_bytes(trailing_payload[10..14].try_into().unwrap()) + 1;
        trailing_payload[10..14].copy_from_slice(&new_payload_len.to_le_bytes());
        let new_payload_sha = hash32(&trailing_payload[payload_start..]);
        trailing_payload[14..46].copy_from_slice(&new_payload_sha);
        let err = CompiledBundle::from_bytes(&trailing_payload).unwrap_err();
        assert!(err.contains("неиспользуемые байты"), "{err}");

        // Лишние байты внутри manifest (decode_manifest обязан отвергнуть).
        let manifest_raw = &bytes[HEADER_LEN..HEADER_LEN + manifest_len];
        let manifest_body = &manifest_raw[..manifest_raw.len() - 32];
        let mut body_with_tail = manifest_body.to_vec();
        body_with_tail.push(0);
        let err = decode_manifest(&body_with_tail, version).unwrap_err();
        assert!(err.contains("лишние"), "{err}");
    }

    #[test]
    fn rejects_overlapping_or_unknown_sections_and_manifest_version() {
        let bytes = fixture_bytes();
        let version = u16::from_le_bytes(bytes[4..6].try_into().unwrap());
        let manifest_len = u32::from_le_bytes(bytes[6..10].try_into().unwrap()) as usize;
        let manifest_raw = &bytes[HEADER_LEN..HEADER_LEN + manifest_len];
        let manifest_body = &manifest_raw[..manifest_raw.len() - 32];
        let payload = &bytes[HEADER_LEN + manifest_len..];
        let manifest = decode_manifest(manifest_body, version).unwrap();

        let events = manifest
            .sections
            .iter()
            .find(|s| s.name == SECTION_EVENTS)
            .unwrap()
            .clone();
        let mut overlap = manifest.clone();
        let std_pictures = overlap
            .sections
            .iter_mut()
            .find(|s| s.name == SECTION_STD_PICTURES)
            .unwrap();
        std_pictures.offset = events.offset;
        std_pictures.len = events.len;
        std_pictures.sha256 = events.sha256;
        std_pictures.encoding = events.encoding;
        std_pictures.raw_len = events.raw_len;
        let overlap_bytes = assemble_bundle(&overlap, payload).unwrap();
        let err = CompiledBundle::from_bytes(&overlap_bytes).unwrap_err();
        assert!(err.contains("перекрываются"), "{err}");

        let mut unknown = manifest.clone();
        unknown.sections.push(ManifestSection {
            owner: unknown.profiles[0].id.clone(),
            name: "unknown_section".into(),
            offset: payload.len() as u32,
            len: 0,
            sha256: hash32(&[]),
            encoding: SECTION_ENCODING_RAW,
            raw_len: 0,
        });
        let unknown_bytes = assemble_bundle(&unknown, payload).unwrap();
        let err = CompiledBundle::from_bytes(&unknown_bytes).unwrap_err();
        assert!(err.contains("неизвестная секция"), "{err}");

        // Неподдерживаемая версия manifest с корректной контрольной суммой.
        let mut bad_version_body = manifest_body.to_vec();
        bad_version_body[0..2].copy_from_slice(&3u16.to_le_bytes());
        let mut bad_manifest = bad_version_body.clone();
        bad_manifest.extend_from_slice(&hash32(&bad_version_body));
        let mut bad_bytes = bytes[..HEADER_LEN].to_vec();
        bad_bytes[6..10].copy_from_slice(&(bad_manifest.len() as u32).to_le_bytes());
        bad_bytes.extend_from_slice(&bad_manifest);
        bad_bytes.extend_from_slice(payload);
        let err = CompiledBundle::from_bytes(&bad_bytes).unwrap_err();
        assert!(err.contains("версия manifest"), "{err}");
    }

    #[test]
    fn platform_selector_accepts_exact_and_numeric_patch_only() {
        let bundle = fixture_bundle();
        for ok in ["8.3.20", "8.3.20.2257", "8.3.20.0", "8.3.20.1.2"] {
            assert!(
                bundle.resolve(&ProfileSelector::new().platform(ok)).is_ok(),
                "должен матчиться {ok}"
            );
        }
        for bad in [
            "8.3.20.zzz",
            "8.3.20.",
            "8.3.20..1",
            "8.3.20.2257x",
            "8.3.200",
            "8.3.21",
        ] {
            let err = bundle
                .resolve(&ProfileSelector::new().platform(bad))
                .unwrap_err();
            assert!(err.contains("нет профиля"), "{bad}: {err}");
        }
        assert!(bundle.resolve(&ProfileSelector::new().format("4")).is_ok());
        assert!(
            bundle
                .resolve(&ProfileSelector::new().format("4/49"))
                .is_ok()
        );
        assert!(
            bundle
                .resolve(&ProfileSelector::new().format("4/50"))
                .is_err()
        );
        assert!(
            bundle
                .resolve(&ProfileSelector::new().compat("8.3.20"))
                .is_ok()
        );
        assert!(
            bundle
                .resolve(&ProfileSelector::new().compat("8.3.21"))
                .is_err()
        );
        assert!(
            bundle
                .resolve(&ProfileSelector::new().xml_schema("2.13"))
                .is_ok()
        );
        assert!(
            bundle
                .resolve(&ProfileSelector::new().xml_schema("2.12"))
                .is_err()
        );
        assert!(
            bundle
                .resolve(
                    &ProfileSelector::new()
                        .platform("8.3.20.2257")
                        .format("4/49")
                        .xml_schema("2.13")
                        .compat("8.3.20")
                )
                .is_ok()
        );

        // Пустой compat профиля — не wildcard.
        let mut profile = fixture_profile();
        profile.compat = Vec::new();
        assert!(!ProfileSelector::new().compat("8.3.20").matches(&profile));
        assert!(ProfileSelector::new().matches(&profile));
    }

    #[test]
    fn rejects_noncanonical_selector_versions_and_ranges() {
        let bundle = fixture_bundle();
        for bad in ["8.03.20", "8.3.020", "8.3.20.0000", "08.3.20"] {
            let err = bundle
                .resolve(&ProfileSelector::new().platform(bad))
                .unwrap_err();
            assert!(
                err.contains("нет профиля") && err.contains("неканоническая"),
                "{bad}: {err}"
            );
        }
        for ok in ["8.3.20", "8.3.20.0", "8.3.20.2257"] {
            assert!(
                bundle.resolve(&ProfileSelector::new().platform(ok)).is_ok(),
                "{ok}"
            );
        }
        let err = PlatformRange::parse(">=8.03.20,<8.3.21").unwrap_err();
        assert!(err.contains("неканоническая"), "{err}");
        let err = PlatformRange::parse(">=8.3.20,<8.3.021").unwrap_err();
        assert!(err.contains("неканоническая"), "{err}");
        let mut profile = fixture_profile();
        profile.platform_range = ">=8.03.20,<8.3.21".into();
        let err = profile.validate().unwrap_err();
        assert!(
            err.contains("platform_range") && err.contains("неканоническая"),
            "{err}"
        );
        let range = PlatformRange::parse("=8.3.20.0").unwrap();
        assert!(range.contains(&Version::parse("8.3.20").unwrap()));
        assert!(range.contains(&Version::parse("8.3.20.0").unwrap()));
    }

    #[test]
    fn validates_container_version_and_platform_patch() {
        let base = fixture_profile();
        assert!(
            base.validate().is_ok(),
            "корректный профиль должен проходить"
        );
        let codec = base.validate().unwrap();
        assert_eq!(codec.form_format(), 4);
        assert_eq!(codec.form_layout(), 49);

        // Контрольный смежный валидный вариант: 4-компонентная платформа с patch.
        let mut ok = base.clone();
        ok.platform = "8.3.20.2257".into();
        ok.layout.platform_version_patch = "2257".into();
        assert!(
            ok.validate().is_ok(),
            "согласованный patch должен проходить"
        );

        let mut bad_major = base.clone();
        bad_major.layout.binary_version_major = 999;
        let err = bad_major.validate().unwrap_err();
        assert!(err.contains("версия контейнера"), "{err}");
        let sections = encode_profile_sections(&bad_major).unwrap();
        let bytes = bundle_from_sections(&bad_major, sections, Vec::new(), Vec::new());
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(err.contains("версия контейнера"), "{err}");

        let mut bad_minor = base.clone();
        bad_minor.layout.binary_version_minor = 1;
        let err = bad_minor.validate().unwrap_err();
        assert!(err.contains("версия контейнера"), "{err}");

        let mut bad_patch = base.clone();
        bad_patch.layout.platform_version_patch = "1".into();
        let err = bad_patch.validate().unwrap_err();
        assert!(err.contains("platform_version_patch"), "{err}");
        let sections = encode_profile_sections(&bad_patch).unwrap();
        let bytes = bundle_from_sections(&bad_patch, sections, Vec::new(), Vec::new());
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(err.contains("platform_version_patch"), "{err}");

        let sections = encode_profile_sections(&bad_major).unwrap();
        let bytes = bundle_from_sections(&bad_major, sections, Vec::new(), Vec::new());
        assert!(CompiledBundle::from_bytes(&bytes).is_err());
        let lazy = CompiledBundle::from_bytes_lazy(&bytes).unwrap();
        let err = lazy.resolve_default().unwrap_err();
        assert!(err.contains("версия контейнера"), "{err}");
    }

    #[test]
    fn rejects_noncanonical_metadata_and_matches_trimmed_selectors() {
        let base = fixture_profile();
        assert!(base.validate().is_ok());

        let mut bad_xml = base.clone();
        bad_xml.xml_schema = " 2.13".into();
        let err = bad_xml.validate().unwrap_err();
        assert!(err.contains("XML-схема"), "{err}");
        let sections = encode_profile_sections(&bad_xml).unwrap();
        let bytes = bundle_from_sections(&bad_xml, sections, Vec::new(), Vec::new());
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(err.contains("XML-схема"), "{err}");

        let mut bad_compat_space = base.clone();
        bad_compat_space.compat = vec![" 8.3.20".into()];
        let err = bad_compat_space.validate().unwrap_err();
        assert!(err.contains("compat"), "{err}");

        let mut bad_compat_zero = base.clone();
        bad_compat_zero.compat = vec!["8.03.20".into()];
        let err = bad_compat_zero.validate().unwrap_err();
        assert!(err.contains("неканоническая"), "{err}");

        for bad_format in ["004/049", "4/049"] {
            let mut profile = base.clone();
            profile.format = bad_format.into();
            let err = profile.validate().unwrap_err();
            assert!(err.contains("неканоническая"), "{bad_format}: {err}");
        }

        let mut bad_platform = base.clone();
        bad_platform.platform = "8.03.20".into();
        let err = bad_platform.validate().unwrap_err();
        assert!(err.contains("неканоническая версия платформы"), "{err}");

        // Селектор нормализует пробелы входа и матчит канонический профиль.
        let bundle = fixture_bundle();
        assert!(
            bundle
                .resolve(&ProfileSelector::new().xml_schema(" 2.13"))
                .is_ok()
        );
        assert!(
            bundle
                .resolve(&ProfileSelector::new().compat(" 8.3.20"))
                .is_ok()
        );
        assert!(
            bundle
                .resolve(&ProfileSelector::new().format(" 4/49"))
                .is_ok()
        );
        assert!(
            bundle
                .resolve(&ProfileSelector::new().platform(" 8.3.20.2257 "))
                .is_ok()
        );
        assert!(
            bundle
                .resolve(&ProfileSelector::new().format("004/049"))
                .is_err()
        );
    }

    #[test]
    fn platform_range_parser_and_matching_are_live() {
        let range = PlatformRange::parse(">=8.3.20,<8.3.21").unwrap();
        assert!(range.contains(&Version::parse("8.3.20").unwrap()));
        assert!(range.contains(&Version::parse("8.3.20.2257").unwrap()));
        assert!(!range.contains(&Version::parse("8.3.19.9999").unwrap()));
        assert!(!range.contains(&Version::parse("8.3.21").unwrap()));
        assert!(
            PlatformRange::parse(">=8.3.20.1000,<8.3.21")
                .unwrap()
                .is_subset_of(&range)
        );
        assert!(
            !PlatformRange::parse(">=8.3.19,<8.3.21")
                .unwrap()
                .is_subset_of(&range)
        );
        assert!(
            !PlatformRange::parse("<8.3.21")
                .unwrap()
                .is_subset_of(&range)
        );
        assert!(
            !PlatformRange::parse(">=8.3.20")
                .unwrap()
                .is_subset_of(&range)
        );
        assert!(
            PlatformRange::parse("=8.3.20")
                .unwrap()
                .contains(&Version::parse("8.3.20.0").unwrap())
        );
        assert!(PlatformRange::parse(">=8.3.20,").is_err());
        assert!(PlatformRange::parse(">=8.3.21,<8.3.20").is_err());
        assert!(PlatformRange::parse("8.3.20").is_err());

        // Селектор версии вне диапазона профиля не матчится, даже если префикс совпал.
        let mut profile = fixture_profile();
        profile.platform_range = ">=8.3.20.1000,<8.3.21".into();
        assert!(
            !ProfileSelector::new()
                .platform("8.3.20.500")
                .matches(&profile)
        );
        assert!(
            ProfileSelector::new()
                .platform("8.3.20.1500")
                .matches(&profile)
        );
    }

    #[test]
    fn platform_ranges_overlap_table_edges_and_invalid() {
        let cases: &[(&str, &str, bool)] = &[
            // Полуоткрытые соседние диапазоны не пересекаются.
            (">=8.3.20,<8.3.28", ">=8.3.28,<8.4", false),
            // Закрытая/открытая граница на одной точке.
            (">=8.3.20,<=8.3.28", ">=8.3.28,<8.4", true),
            (">=8.3.20,<=8.3.28", ">8.3.28,<8.4", false),
            ("<=8.3.28", ">8.3.28", false),
            // `>`/`<` и `>=`/`<=` стыки.
            (">=8.3.20,<8.3.28", ">8.3.27,<8.4", true),
            (">=8.3.20,<8.4", ">=8.3.28,<8.3.29", true),
            ("<8.3", ">=8.3.20,<8.4", false),
            ("<8.4", ">=8.3.20,<8.3.28", true),
            ("<8.3", "=8.2.99", true),
            ("<8.3", "=8.3", false),
            // `=`-диапазон внутри/на границе.
            ("=8.3.28", ">=8.3.20,<8.3.28", false),
            ("=8.3.28", ">=8.3.20,<=8.3.28", true),
            ("=8.3.28", ">8.3.28,<8.4", false),
            ("=8.3.28", ">=8.3.28,<8.4", true),
            ("=8.3.20", ">8.3.20", false),
            ("=8.3.20", ">=8.3.20", true),
            ("=8.3.20", "=8.3.20", true),
            ("=8.3.20", "=8.3.20.0", true),
            ("=8.3.20", "=8.3.21", false),
            // Односторонние диапазоны.
            (">=8.5.4", ">=8.3.20,<8.4", false),
            (">=8.5.4", ">=8.3.20,<=8.5.4", true),
            (">=8.5.4", ">8.5.4", true),
            ("<=8.3.20", ">=8.3.20,<8.4", true),
            ("<=8.3.20", ">8.3.20,<8.4", false),
            (">=8.3.20", ">=8.3.21,<8.4", true),
            (">8.3.20", "<=8.3.20", false),
            (">8.3.20", "=8.3.20.1", true),
            // Вложение/равенство/широкий диапазон.
            (">=8.3.20,<8.6", ">=8.3.23,<8.3.27", true),
            (">=8.5.4,<8.6", ">=8.5.4,<8.6", true),
        ];
        for (a, b, expected) in cases {
            assert_eq!(
                platform_ranges_overlap(a, b).unwrap(),
                *expected,
                "{a} vs {b}"
            );
            assert_eq!(
                platform_ranges_overlap(b, a).unwrap(),
                *expected,
                "{b} vs {a}"
            );
            let pa = PlatformRange::parse(a).unwrap();
            let pb = PlatformRange::parse(b).unwrap();
            assert_eq!(pa.overlaps(&pb), *expected, "{a} vs {b}");
            assert_eq!(pb.overlaps(&pa), *expected, "{b} vs {a}");
            assert_eq!(
                find_overlapping_platform_ranges(&[pa.clone(), pb.clone()]).is_some(),
                *expected,
                "{a} vs {b}"
            );
            assert_eq!(
                find_overlapping_platform_ranges(&[pb, pa]).is_some(),
                *expected,
                "{b} vs {a}"
            );
        }
        for bad in [
            "",
            "   ",
            "8.3.20",
            ">=8.3.20,",
            ">=8.3.21,<8.3.20",
            ">=8.3.20,<8.3.20",
            ">8.3.20,<=8.3.20",
            "=8.3.20,<8.3.20",
            ">=8.3.20,<=",
        ] {
            assert!(PlatformRange::parse(bad).is_err(), "{bad}");
            assert!(platform_ranges_overlap(bad, ">=8.3.20").is_err(), "{bad}");
            assert!(platform_ranges_overlap(">=8.3.20", bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn overlap_sweep_matches_bruteforce_for_all_orders() {
        let battery = [
            ">=8.3.20,<8.3.28",
            ">=8.3.28,<8.4",
            ">=8.3.20,<=8.3.28",
            ">8.3.28,<8.4",
            "=8.3.20",
            "=8.3.28",
            "<8.3.28",
            ">=8.3.28",
            ">8.3.20",
            "<=8.3.20",
            ">=8.5.4,<8.6",
            ">=8.3.23,<8.3.27",
        ];
        let parsed: Vec<PlatformRange> = battery
            .iter()
            .map(|r| PlatformRange::parse(r).unwrap())
            .collect();
        let brute = |ranges: &[PlatformRange]| -> bool {
            (0..ranges.len())
                .any(|i| ((i + 1)..ranges.len()).any(|j| ranges[i].overlaps(&ranges[j])))
        };
        for i in 0..parsed.len() {
            for j in 0..parsed.len() {
                let pair = vec![parsed[i].clone(), parsed[j].clone()];
                assert_eq!(
                    find_overlapping_platform_ranges(&pair).is_some(),
                    brute(&pair),
                    "{} vs {}",
                    battery[i],
                    battery[j]
                );
            }
        }
        let mut state: u64 = 0x5eed_1234_abcd_ef01;
        for _ in 0..512 {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let len = (state as usize % 9) + 1;
            let mut list = Vec::with_capacity(len);
            for _ in 0..len {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                let idx = (state as usize >> 16) % parsed.len();
                list.push(parsed[idx].clone());
            }
            let found = find_overlapping_platform_ranges(&list);
            assert_eq!(found.is_some(), brute(&list));
            if let Some((i, j)) = found {
                assert!(i < j && j < list.len());
                assert!(list[i].overlaps(&list[j]));
            }
        }
    }

    #[test]
    fn hostile_node_count_does_not_preallocate() {
        let depth = 400usize;
        let mut data = Vec::new();
        for _ in 0..depth {
            data.push(0u8);
            data.extend_from_slice(&0u32.to_le_bytes());
        }
        data.push(1);
        data.extend_from_slice(&0u32.to_le_bytes());
        for i in 0..depth {
            let pos = i * 5 + 1;
            let remaining_after = data.len() - (i * 5 + 5);
            data[pos..pos + 4].copy_from_slice(&(remaining_after as u32).to_le_bytes());
        }
        let mut r = Reader::new(&data);
        let err = read_node(&mut r, 0).unwrap_err();
        assert!(
            err.contains("конец данных") || err.contains("неожиданный"),
            "{err}"
        );
        assert!(bounded_capacity(1_000_000, 4096, 1) <= MAX_PREALLOC);
        assert!(bounded_capacity(1_000_000, 1, 1) <= 1);
    }

    fn load_process_temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "onec-form-tool-load-process-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn set_modified(path: &Path, time: SystemTime) {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(time).unwrap();
    }

    #[test]
    fn load_process_cache_reloads_when_file_fingerprint_changes() {
        let dir = load_process_temp_dir("reload");
        let path = dir.join("bundle.v8fb");
        std::fs::write(&path, fixture_bytes()).unwrap();
        let first = load_process(&path).unwrap();
        let second = load_process(&path).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(first.bundle_id(), "platform-8.3.20");

        // Та же длина, но другой mtime и битое содержимое: кэш обязан
        // перечитать файл и вернуть ошибку, а не старый бандл.
        let mut broken = fixture_bytes();
        broken[0] = b'X';
        std::fs::write(&path, &broken).unwrap();
        set_modified(&path, SystemTime::now() + std::time::Duration::from_secs(5));
        let err = load_process(&path).unwrap_err();
        assert!(err.contains("V8FB"), "{err}");

        // Замена файла на другой валидный бандл (другая длина): перезагрузка.
        let other_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("profiles")
            .join("platform-8.5.4.v8fb");
        let other = std::fs::read(&other_path).unwrap();
        std::fs::write(&path, &other).unwrap();
        set_modified(
            &path,
            SystemTime::now() + std::time::Duration::from_secs(10),
        );
        let third = load_process(&path).unwrap();
        assert!(!Arc::ptr_eq(&first, &third));
        assert_eq!(third.bundle_id(), "platform-8.5.4");

        // Возврат исходного файла: снова перезагрузка.
        std::fs::write(&path, fixture_bytes()).unwrap();
        set_modified(
            &path,
            SystemTime::now() + std::time::Duration::from_secs(15),
        );
        let fourth = load_process(&path).unwrap();
        assert_eq!(fourth.bundle_id(), "platform-8.3.20");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_process_cache_reloads_when_prefix_changes_with_same_len_and_mtime() {
        let dir = load_process_temp_dir("same-mtime");
        let path = dir.join("bundle.v8fb");
        let bytes = fixture_bytes();
        let fixed_mtime = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        std::fs::write(&path, &bytes).unwrap();
        set_modified(&path, fixed_mtime);
        let first = load_process(&path).unwrap();
        let second = load_process(&path).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(first.bundle_id(), "platform-8.3.20");

        // Та же длина и тот же mtime, но изменён заголовок в первых 4 КиБ:
        // отпечаток обязан измениться, кэш — перечитать файл и вернуть ошибку.
        let mut broken = bytes.clone();
        broken[0] = b'X';
        std::fs::write(&path, &broken).unwrap();
        set_modified(&path, fixed_mtime);
        let err = load_process(&path).unwrap_err();
        assert!(err.contains("V8FB") || err.contains("magic"), "{err}");

        // Контроль: восстановление исходного файла с тем же mtime снова валидно.
        std::fs::write(&path, &bytes).unwrap();
        set_modified(&path, fixed_mtime);
        let third = load_process(&path).unwrap();
        assert_eq!(third.bundle_id(), "platform-8.3.20");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn process_cache_evicts_entries_over_limit() {
        let fixture = Arc::new(fixture_bundle());
        let mut cache: HashMap<PathBuf, CachedBundle> = HashMap::new();
        for i in 0..(PROCESS_BUNDLE_CACHE_MAX + 3) {
            let key = PathBuf::from(format!("bundle-{i}.v8fb"));
            insert_cached_bundle(
                &mut cache,
                key,
                CachedBundle {
                    len: 1,
                    modified: None,
                    prefix_sha256: [0u8; 32],
                    bundle: fixture.clone(),
                },
            );
            assert!(cache.len() <= PROCESS_BUNDLE_CACHE_MAX);
        }
        assert_eq!(cache.len(), PROCESS_BUNDLE_CACHE_MAX);
        let last = format!("bundle-{}.v8fb", PROCESS_BUNDLE_CACHE_MAX + 2);
        assert!(cache.contains_key(Path::new(&last)));
    }

    #[test]
    fn load_file_enforces_size_limit() {
        assert_eq!(crate::auto_bundle::BUNDLE_MAX_BYTES, 256 * 1024 * 1024);
        let dir = load_process_temp_dir("limit");
        let path = dir.join("bundle.v8fb");
        let bytes = fixture_bytes();
        std::fs::write(&path, &bytes).unwrap();
        let err = CompiledBundle::load_file_limited(&path, 1024).unwrap_err();
        assert!(err.contains("лимит 1024"), "{err}");
        assert_eq!(
            CompiledBundle::load_file_limited(&path, bytes.len() as u64)
                .unwrap()
                .bundle_id(),
            "platform-8.3.20"
        );
        assert_eq!(
            CompiledBundle::load_file(&path).unwrap().bundle_id(),
            "platform-8.3.20"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn repo_path(rel: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)
    }

    fn duplicate_templates_section(profile: &PlatformProfile) -> Vec<u8> {
        let tpl_node = profile.templates["FormHead"].clone();
        let mut data = Vec::new();
        put_usize(&mut data, 2, "count").unwrap();
        put_str(&mut data, "FormHead").unwrap();
        put_node(&mut data, &tpl_node).unwrap();
        put_str(&mut data, "FormHead").unwrap();
        put_node(&mut data, &tpl_node).unwrap();
        data
    }

    #[test]
    fn lazy_resolve_matches_strict_for_range_and_combined_fixtures() {
        let cases: &[(&str, &[&str])] = &[
            (
                "profiles/platform-range-8.3.20-8.3.27.v8fb",
                &["8.3.20", "8.3.21", "8.3.22", "8.3.23", "8.3.27"],
            ),
            (
                "tests/fixtures/platform-range-8.3.20-8.5.v8fb",
                &[
                    "8.3.20", "8.3.21", "8.3.22", "8.3.23", "8.3.27", "8.5.1", "8.5.4",
                ],
            ),
        ];
        for (rel, platforms) in cases {
            let bytes = std::fs::read(repo_path(rel)).unwrap();
            let strict = CompiledBundle::from_bytes(&bytes).unwrap();
            let lazy = CompiledBundle::from_bytes_lazy(&bytes).unwrap();
            assert_eq!(lazy.profile_count(), strict.profile_count(), "{rel}");
            assert_eq!(
                lazy.resolved_variant_count(),
                strict.resolved_variant_count(),
                "{rel}"
            );
            for platform in *platforms {
                let selector = ProfileSelector::new().platform(*platform);
                let strict_profile = strict.resolve(&selector).unwrap();
                let lazy_profile = lazy.resolve(&selector).unwrap();
                assert_eq!(lazy_profile, strict_profile, "{rel} @ {platform}");
                let again = lazy.resolve(&selector).unwrap();
                assert!(
                    std::ptr::eq(lazy_profile, again),
                    "{rel} @ {platform}: resolve должен кэшировать профиль"
                );
            }
            assert_eq!(
                lazy.profiles().unwrap(),
                strict.profiles().unwrap(),
                "{rel}: базовые профили"
            );
            assert_eq!(
                lazy.resolved_variants().unwrap(),
                strict.resolved_variants().unwrap(),
                "{rel}: resolved-варианты"
            );
        }
    }

    #[test]
    fn lazy_load_defers_corrupt_content_until_selected_or_validated() {
        let first = fixture_profile();
        let mut second = first.clone();
        second.id = "platform-8.3.21".into();
        second.platform = "8.3.21".into();
        second.platform_range = ">=8.3.21,<8.3.22".into();
        second.xml_schema = "2.14".into();
        second.compat = vec!["8.3.21".into()];
        second.layout.platform_version = "80321".into();
        let mut second_sections = encode_profile_sections(&second).unwrap();
        let duplicate = duplicate_templates_section(&second);
        for (name, data) in &mut second_sections {
            if *name == SECTION_TEMPLATES {
                *data = duplicate.clone();
            }
        }
        let mut payload = Vec::new();
        let mut sections = Vec::new();
        for (owner, data_sections) in [
            (&first.id, encode_profile_sections(&first).unwrap()),
            (&second.id, second_sections),
        ] {
            for (name, data) in data_sections {
                push_section(&mut payload, &mut sections, owner, name, &data).unwrap();
            }
        }
        let manifest = Manifest {
            bundle_id: "lazy-corrupt-second".into(),
            platform_range: ">=8.3.20,<8.3.22".into(),
            profiles: vec![manifest_profile(&first), manifest_profile(&second)],
            overlays: Vec::new(),
            sections,
        };
        let bytes = assemble_bundle(&manifest, &payload).unwrap();

        // Строгий from_bytes ловит битое содержимое сразу.
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(err.contains("дублирующийся ключ"), "{err}");

        let lazy = CompiledBundle::from_bytes_lazy(&bytes).unwrap();
        // Невыбранный битый профиль не декодируется.
        let p20 = lazy
            .resolve(&ProfileSelector::new().platform("8.3.20"))
            .unwrap();
        assert_eq!(p20.id, "platform-8.3.20");
        // Ошибка проявляется при выборе битого профиля и в validate_all.
        let err = lazy
            .resolve(&ProfileSelector::new().platform("8.3.21"))
            .unwrap_err();
        assert!(err.contains("дублирующийся ключ"), "{err}");
        let err = lazy.validate_all().unwrap_err();
        assert!(err.contains("дублирующийся ключ"), "{err}");
        let err_again = lazy
            .resolve(&ProfileSelector::new().platform("8.3.21"))
            .unwrap_err();
        assert_eq!(err, err_again, "ошибка слота должна кэшироваться");

        // Битый overlay: lazy-загрузка проходит, ошибка — на resolve/validate_all.
        let base = fixture_profile();
        let (name, _) = base.events.iter().next().expect("events непуст");
        let mut events = base.events.clone();
        assert!(events.remove(name).is_some());
        let bytes = bundle_with_events_overlay(&base, &events, "overlay-events-dropped");
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(err.contains("удаляет событие"), "{err}");
        let lazy = CompiledBundle::from_bytes_lazy(&bytes).unwrap();
        let err = lazy.resolve_default().unwrap_err();
        assert!(err.contains("удаляет событие"), "{err}");
        let err = lazy.validate_all().unwrap_err();
        assert!(err.contains("удаляет событие"), "{err}");
    }

    #[test]
    fn lazy_load_rejects_structural_errors_immediately() {
        let bytes = fixture_bytes();

        let mut bad_magic = bytes.clone();
        bad_magic[..4].copy_from_slice(b"XXXX");
        let err = CompiledBundle::from_bytes_lazy(&bad_magic).unwrap_err();
        assert!(err.contains("неверный magic"), "{err}");

        let mut bad_payload = bytes;
        let last = bad_payload.len() - 1;
        bad_payload[last] ^= 0xff;
        let err = CompiledBundle::from_bytes_lazy(&bad_payload).unwrap_err();
        assert!(err.contains("payload"), "{err}");

        // Отсутствие обязательной секции проверяется уже при lazy-загрузке.
        let profile = fixture_profile();
        let sections: Vec<_> = encode_profile_sections(&profile)
            .unwrap()
            .into_iter()
            .filter(|(name, _)| *name != SECTION_EVENTS)
            .collect();
        let bytes = bundle_from_sections(&profile, sections, Vec::new(), Vec::new());
        let err = CompiledBundle::from_bytes_lazy(&bytes).unwrap_err();
        assert!(err.contains("нет секции 'events'"), "{err}");
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(err.contains("нет секции 'events'"), "{err}");
    }

    #[test]
    fn lazy_bundle_supports_clone_debug_and_load_file_lazy() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<CompiledBundle>();

        let path = repo_path("profiles/platform-range-8.3.20-8.3.27.v8fb");
        let lazy = CompiledBundle::load_file_lazy(&path).unwrap();
        let debug_before = format!("{lazy:?}");
        assert!(
            debug_before.contains("platform-range-8.3.20-8.3.28"),
            "{debug_before}"
        );
        let cloned_before = lazy.clone();
        let selector = ProfileSelector::new().platform("8.3.27");
        let resolved = lazy.resolve(&selector).unwrap();
        assert_eq!(resolved.id, "platform-8.3.23+platform-8.3.27-overlay");
        let cloned_after = lazy.clone();
        let debug_after = format!("{cloned_after:?}");
        assert!(
            debug_after.contains("platform-range-8.3.20-8.3.28"),
            "{debug_after}"
        );
        assert_eq!(cloned_before.resolve(&selector).unwrap(), resolved);
        assert_eq!(cloned_after.resolve(&selector).unwrap(), resolved);
    }

    fn v1_fixture_path() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("platform-8.3.20-v1.v8fb")
    }

    fn stored_sections(
        sections: Vec<(&'static str, Vec<u8>)>,
    ) -> Vec<(&'static str, Vec<u8>, u8, u32)> {
        sections
            .into_iter()
            .map(|(name, data)| {
                let (stored, encoding, raw_len) = encode_section_payload(&data).unwrap();
                (name, stored, encoding, raw_len)
            })
            .collect()
    }

    fn bundle_from_stored_sections(
        profile: &PlatformProfile,
        stored: Vec<(&'static str, Vec<u8>, u8, u32)>,
    ) -> Vec<u8> {
        let mut payload = Vec::new();
        let mut sections = Vec::new();
        for (name, stored, encoding, raw_len) in stored {
            let offset = payload.len() as u32;
            let len = stored.len() as u32;
            let sha256 = hash32(&stored);
            payload.extend_from_slice(&stored);
            sections.push(ManifestSection {
                owner: profile.id.clone(),
                name: name.to_string(),
                offset,
                len,
                sha256,
                encoding,
                raw_len,
            });
        }
        let manifest = Manifest {
            bundle_id: profile.id.clone(),
            platform_range: profile.platform_range.clone(),
            profiles: vec![manifest_profile(profile)],
            overlays: Vec::new(),
            sections,
        };
        assemble_bundle(&manifest, &payload).unwrap()
    }

    fn section_mut<'a>(
        stored: &'a mut [(&'static str, Vec<u8>, u8, u32)],
        name: &str,
    ) -> &'a mut (&'static str, Vec<u8>, u8, u32) {
        stored
            .iter_mut()
            .find(|(n, _, _, _)| *n == name)
            .unwrap_or_else(|| panic!("нет секции {name}"))
    }

    #[test]
    fn v2_fixture_uses_version_2_raw_and_deflate_sections_and_roundtrips() {
        let bytes = fixture_bytes();
        assert_eq!(&bytes[..4], b"V8FB");
        assert_eq!(FORMAT_VERSION, 2);
        assert_eq!(MANIFEST_VERSION, 2);
        assert_eq!(
            u16::from_le_bytes(bytes[4..6].try_into().unwrap()),
            FORMAT_VERSION
        );
        let manifest_len = u32::from_le_bytes(bytes[6..10].try_into().unwrap()) as usize;
        let manifest_raw = &bytes[HEADER_LEN..HEADER_LEN + manifest_len];
        let (manifest_body, checksum) = manifest_raw.split_at(manifest_raw.len() - 32);
        assert_eq!(hash32(manifest_body), checksum);
        assert_eq!(
            u16::from_le_bytes(manifest_body[0..2].try_into().unwrap()),
            MANIFEST_VERSION
        );
        let payload = &bytes[HEADER_LEN + manifest_len..];
        let manifest = decode_manifest(manifest_body, FORMAT_VERSION).unwrap();
        let mut saw_deflate = false;
        for section in &manifest.sections {
            let start = section.offset as usize;
            let end = start + section.len as usize;
            let stored = &payload[start..end];
            assert_eq!(hash32(stored), section.sha256);
            assert!(section.raw_len as usize <= MAX_SECTION_RAW_LEN);
            match section.encoding {
                SECTION_ENCODING_RAW => {
                    assert_eq!(section.raw_len as usize, stored.len());
                }
                SECTION_ENCODING_DEFLATE => {
                    saw_deflate = true;
                    assert!(section.raw_len as usize > stored.len());
                }
                other => panic!("неизвестный encoding {other}"),
            }
        }
        assert!(saw_deflate, "в v2-бандле должна быть deflate-секция");

        let bundle = CompiledBundle::from_bytes(&bytes).unwrap();
        assert_eq!(bundle.format_version, FORMAT_VERSION);
        assert_eq!(bundle.to_bytes().unwrap(), bytes);
    }

    #[test]
    fn mixed_raw_and_deflate_sections_bundle_roundtrips() {
        let profile = fixture_profile();
        let original = encode_profile_sections(&profile).unwrap();
        let events_data = original
            .iter()
            .find(|(name, _)| *name == SECTION_EVENTS)
            .map(|(_, data)| data.clone())
            .unwrap();
        let mut stored = stored_sections(original);
        // Принудительно оставляем events raw, остальные секции сжимаем.
        {
            let (_, bytes, encoding, raw_len) = section_mut(&mut stored, SECTION_EVENTS);
            *bytes = events_data.clone();
            *encoding = SECTION_ENCODING_RAW;
            *raw_len = events_data.len() as u32;
        }
        assert!(
            stored
                .iter()
                .any(|(_, _, enc, _)| *enc == SECTION_ENCODING_RAW)
        );
        assert!(
            stored
                .iter()
                .any(|(_, _, enc, _)| *enc == SECTION_ENCODING_DEFLATE)
        );
        let bytes = bundle_from_stored_sections(&profile, stored);
        let manifest_len = u32::from_le_bytes(bytes[6..10].try_into().unwrap()) as usize;
        let manifest_raw = &bytes[HEADER_LEN..HEADER_LEN + manifest_len];
        let (manifest_body, _) = manifest_raw.split_at(manifest_raw.len() - 32);
        let manifest = decode_manifest(manifest_body, FORMAT_VERSION).unwrap();
        assert!(
            manifest
                .sections
                .iter()
                .any(|s| s.encoding == SECTION_ENCODING_RAW)
        );
        assert!(
            manifest
                .sections
                .iter()
                .any(|s| s.encoding == SECTION_ENCODING_DEFLATE)
        );
        let bundle = CompiledBundle::from_bytes(&bytes).unwrap();
        assert_eq!(*bundle.profiles().unwrap()[0], profile);
        assert_eq!(bundle.to_bytes().unwrap(), bytes);
    }

    #[test]
    fn section_encoding_roundtrips_deflate_and_raw() {
        let compressible = b"abcabcabc".repeat(1000);
        let (stored, encoding, raw_len) = encode_section_payload(&compressible).unwrap();
        assert_eq!(encoding, SECTION_ENCODING_DEFLATE);
        assert_eq!(raw_len as usize, compressible.len());
        assert!(stored.len() < compressible.len());
        let section = ManifestSection {
            owner: "o".into(),
            name: "n".into(),
            offset: 0,
            len: stored.len() as u32,
            sha256: hash32(&stored),
            encoding,
            raw_len,
        };
        assert_eq!(
            decode_section_payload(&section, &stored).unwrap().as_ref(),
            compressible.as_slice()
        );

        let mut incompressible = Vec::new();
        let mut state = 0x1234_5678_9abc_def0u64;
        for _ in 0..4096 {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            incompressible.push((state >> 33) as u8);
        }
        let (stored, encoding, raw_len) = encode_section_payload(&incompressible).unwrap();
        assert_eq!(encoding, SECTION_ENCODING_RAW);
        assert_eq!(raw_len as usize, incompressible.len());
        assert_eq!(stored, incompressible);
        let section = ManifestSection {
            owner: "o".into(),
            name: "n".into(),
            offset: 0,
            len: stored.len() as u32,
            sha256: hash32(&stored),
            encoding,
            raw_len,
        };
        assert_eq!(
            decode_section_payload(&section, &stored).unwrap().as_ref(),
            incompressible.as_slice()
        );
    }

    #[test]
    fn v1_fixture_loads_resolves_validates_and_to_bytes_keeps_v1() {
        let v1_bytes = std::fs::read(v1_fixture_path()).unwrap();
        assert_eq!(
            u16::from_le_bytes(v1_bytes[4..6].try_into().unwrap()),
            FORMAT_VERSION_V1
        );
        let manifest_len = u32::from_le_bytes(v1_bytes[6..10].try_into().unwrap()) as usize;
        let manifest_raw = &v1_bytes[HEADER_LEN..HEADER_LEN + manifest_len];
        let (manifest_body, _) = manifest_raw.split_at(manifest_raw.len() - 32);
        assert_eq!(
            u16::from_le_bytes(manifest_body[0..2].try_into().unwrap()),
            MANIFEST_VERSION_V1
        );
        let payload = &v1_bytes[HEADER_LEN + manifest_len..];
        assert_eq!(&v1_bytes[14..46], hash32(payload));

        let v1 = CompiledBundle::from_bytes(&v1_bytes).unwrap();
        assert_eq!(v1.format_version, FORMAT_VERSION_V1);
        let lazy = CompiledBundle::from_bytes_lazy(&v1_bytes).unwrap();
        lazy.validate_all().unwrap();
        assert_eq!(lazy.to_bytes().unwrap(), v1_bytes);
        assert_eq!(v1.to_bytes().unwrap(), v1_bytes);

        let selector = ProfileSelector::new()
            .platform("8.3.20")
            .format("4/49")
            .xml_schema("2.13")
            .compat("8.3.20");
        let p_v1 = v1.resolve(&selector).unwrap();
        assert_eq!(p_v1.id, "platform-8.3.20");
        assert_eq!(p_v1.oracle_props.len(), 65);
        assert_eq!(
            p_v1.oracle_props.values().map(HashMap::len).sum::<usize>(),
            2272
        );

        let v2 = CompiledBundle::from_bytes(&fixture_bytes()).unwrap();
        assert_eq!(
            v1.profiles().unwrap(),
            v2.profiles().unwrap(),
            "профили v1 и v2 должны декодироваться одинаково"
        );
        assert_eq!(
            v1.resolve(&selector).unwrap(),
            v2.resolve(&selector).unwrap()
        );
        assert_eq!(
            v1.payload_sha256(),
            hash32(&v1_bytes[HEADER_LEN + manifest_len..])
        );
    }

    #[test]
    fn v2_corrupt_deflate_wrong_raw_len_truncation_and_zip_bomb_fail() {
        let profile = fixture_profile();
        let original = encode_profile_sections(&profile).unwrap();

        // Битый deflate: валидные sha/structure, ошибка при распаковке.
        let mut stored = stored_sections(original.clone());
        {
            let (_, bytes, encoding, _) = section_mut(&mut stored, SECTION_ORACLE_PROPS);
            assert_eq!(*encoding, SECTION_ENCODING_DEFLATE);
            bytes[0] ^= 0xff;
        }
        let corrupt = bundle_from_stored_sections(&profile, stored);
        assert!(CompiledBundle::from_bytes_lazy(&corrupt).is_ok());
        let err = CompiledBundle::from_bytes(&corrupt).unwrap_err();
        assert!(
            err.contains("deflate") || err.contains("распаковано"),
            "{err}"
        );
        let lazy = CompiledBundle::from_bytes_lazy(&corrupt).unwrap();
        let err = lazy.resolve_default().unwrap_err();
        assert!(
            err.contains("deflate") || err.contains("распаковано"),
            "{err}"
        );

        // Усечённый deflate-поток.
        let mut stored = stored_sections(original.clone());
        {
            let (_, bytes, _, raw_len) = section_mut(&mut stored, SECTION_ORACLE_PROPS);
            let new_len = bytes.len() / 2;
            bytes.truncate(new_len);
            assert!(*raw_len > new_len as u32);
        }
        let truncated = bundle_from_stored_sections(&profile, stored);
        assert!(CompiledBundle::from_bytes_lazy(&truncated).is_ok());
        let err = CompiledBundle::from_bytes(&truncated).unwrap_err();
        assert!(
            err.contains("deflate") || err.contains("распаковано"),
            "{err}"
        );

        // raw_len меньше фактического (take(raw_len+1) ловит превышение).
        let mut stored = stored_sections(original.clone());
        {
            let (_, bytes, _, raw_len) = section_mut(&mut stored, SECTION_ORACLE_PROPS);
            let compressed = bytes.clone();
            let original_raw_len = *raw_len;
            *raw_len = 10;
            assert!(original_raw_len > *raw_len);
            assert!(!compressed.is_empty());
        }
        let too_small = bundle_from_stored_sections(&profile, stored);
        let err = CompiledBundle::from_bytes(&too_small).unwrap_err();
        assert!(err.contains("raw_len"), "{err}");

        // raw_len больше фактического.
        let mut stored = stored_sections(original.clone());
        {
            let (_, _, _, raw_len) = section_mut(&mut stored, SECTION_ORACLE_PROPS);
            *raw_len += 1;
        }
        let too_large = bundle_from_stored_sections(&profile, stored);
        let err = CompiledBundle::from_bytes(&too_large).unwrap_err();
        assert!(err.contains("raw_len"), "{err}");

        // encoding=raw с raw_len != len отвергается при разборе manifest.
        let mut stored = stored_sections(original.clone());
        {
            let data = original
                .iter()
                .find(|(name, _)| *name == SECTION_EVENTS)
                .map(|(_, data)| data.clone())
                .unwrap();
            let (_, stored_data, encoding, raw_len) = section_mut(&mut stored, SECTION_EVENTS);
            *stored_data = data.clone();
            *encoding = SECTION_ENCODING_RAW;
            *raw_len = data.len() as u32;
        }
        // Явно портим raw_len у raw-секции.
        {
            let (_, _, _, raw_len) = section_mut(&mut stored, SECTION_EVENTS);
            *raw_len += 1;
        }
        let bad_raw_len = bundle_from_stored_sections(&profile, stored);
        let err = CompiledBundle::from_bytes_lazy(&bad_raw_len).unwrap_err();
        assert!(
            err.contains("raw_len") && err.contains("encoding=raw"),
            "{err}"
        );

        // Неизвестный encoding отвергается при разборе manifest.
        let mut stored = stored_sections(original.clone());
        {
            let (_, _, encoding, _) = section_mut(&mut stored, SECTION_EVENTS);
            *encoding = 2;
        }
        let bad_encoding = bundle_from_stored_sections(&profile, stored);
        let err = CompiledBundle::from_bytes_lazy(&bad_encoding).unwrap_err();
        assert!(err.contains("encoding"), "{err}");

        // Zip-bomb: raw_len сверх лимита отвергается до распаковки.
        let mut stored = stored_sections(original);
        {
            let (_, _, _, raw_len) = section_mut(&mut stored, SECTION_ORACLE_PROPS);
            *raw_len = MAX_SECTION_RAW_LEN as u32 + 1;
        }
        let bomb = bundle_from_stored_sections(&profile, stored);
        let err = CompiledBundle::from_bytes_lazy(&bomb).unwrap_err();
        assert!(err.contains("raw_len") && err.contains("zip-bomb"), "{err}");
        let err = CompiledBundle::from_bytes(&bomb).unwrap_err();
        assert!(err.contains("raw_len") && err.contains("zip-bomb"), "{err}");
    }

    #[test]
    fn lazy_v2_does_not_decode_unselected_profile_but_strict_does() {
        let first = fixture_profile();
        let mut second = first.clone();
        second.id = "platform-8.3.21".into();
        second.platform = "8.3.21".into();
        second.platform_range = ">=8.3.21,<8.3.22".into();
        second.xml_schema = "2.14".into();
        second.compat = vec!["8.3.21".into()];
        second.layout.platform_version = "80321".into();

        let first_sections = stored_sections(encode_profile_sections(&first).unwrap());
        let mut second_sections = stored_sections(encode_profile_sections(&second).unwrap());
        {
            let (_, bytes, encoding, _) = section_mut(&mut second_sections, SECTION_ORACLE_PROPS);
            assert_eq!(*encoding, SECTION_ENCODING_DEFLATE);
            bytes[0] ^= 0xff;
        }
        let mut payload = Vec::new();
        let mut sections = Vec::new();
        for (owner, data_sections) in [(&first.id, first_sections), (&second.id, second_sections)] {
            for (name, stored, encoding, raw_len) in data_sections {
                let offset = payload.len() as u32;
                let len = stored.len() as u32;
                let sha256 = hash32(&stored);
                payload.extend_from_slice(&stored);
                sections.push(ManifestSection {
                    owner: owner.clone(),
                    name: name.to_string(),
                    offset,
                    len,
                    sha256,
                    encoding,
                    raw_len,
                });
            }
        }
        let manifest = Manifest {
            bundle_id: "lazy-v2-corrupt-second".into(),
            platform_range: ">=8.3.20,<8.3.22".into(),
            profiles: vec![manifest_profile(&first), manifest_profile(&second)],
            overlays: Vec::new(),
            sections,
        };
        let bytes = assemble_bundle(&manifest, &payload).unwrap();

        // Строгий from_bytes распаковывает всё и ловит битый deflate сразу.
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(
            err.contains("deflate") || err.contains("распаковано"),
            "{err}"
        );

        let lazy = CompiledBundle::from_bytes_lazy(&bytes).unwrap();
        // Невыбранный битый профиль не распаковывается.
        let p20 = lazy
            .resolve(&ProfileSelector::new().platform("8.3.20"))
            .unwrap();
        assert_eq!(p20.id, "platform-8.3.20");
        assert_eq!(p20.oracle_props.len(), 65);
        // Ошибка проявляется при выборе битого профиля и в validate_all.
        let err = lazy
            .resolve(&ProfileSelector::new().platform("8.3.21"))
            .unwrap_err();
        assert!(
            err.contains("deflate") || err.contains("распаковано"),
            "{err}"
        );
        let err = lazy.validate_all().unwrap_err();
        assert!(
            err.contains("deflate") || err.contains("распаковано"),
            "{err}"
        );
        // to_bytes валидирует все варианты, поэтому тоже обязан вернуть ошибку.
        let err = lazy.to_bytes().unwrap_err();
        assert!(
            err.contains("deflate") || err.contains("распаковано"),
            "{err}"
        );
    }

    #[test]
    fn overlay_v2_roundtrips_and_resolves_deflate_sections() {
        let bytes = overlay_bundle_with(|_, _| {});
        assert_eq!(
            u16::from_le_bytes(bytes[4..6].try_into().unwrap()),
            FORMAT_VERSION
        );
        let manifest_len = u32::from_le_bytes(bytes[6..10].try_into().unwrap()) as usize;
        let manifest_raw = &bytes[HEADER_LEN..HEADER_LEN + manifest_len];
        let (manifest_body, _) = manifest_raw.split_at(manifest_raw.len() - 32);
        let manifest = decode_manifest(manifest_body, FORMAT_VERSION).unwrap();
        assert!(
            manifest
                .sections
                .iter()
                .any(|s| s.encoding == SECTION_ENCODING_DEFLATE)
        );
        let lazy = CompiledBundle::from_bytes_lazy(&bytes).unwrap();
        let resolved = lazy.resolve_default().unwrap();
        assert_eq!(
            resolved.events.get("OverlayAddedEvent").map(String::as_str),
            Some("11111111-2222-3333-4444-555555555555")
        );
        assert_eq!(lazy.to_bytes().unwrap(), bytes);
    }

    fn manifest_from_bytes(bytes: &[u8]) -> (u16, Manifest) {
        let version = u16::from_le_bytes(bytes[4..6].try_into().unwrap());
        let manifest_len = u32::from_le_bytes(bytes[6..10].try_into().unwrap()) as usize;
        let manifest_raw = &bytes[HEADER_LEN..HEADER_LEN + manifest_len];
        let (manifest_body, _) = manifest_raw.split_at(manifest_raw.len() - 32);
        (version, decode_manifest(manifest_body, version).unwrap())
    }

    fn payload_of(bytes: &[u8]) -> &[u8] {
        let manifest_len = u32::from_le_bytes(bytes[6..10].try_into().unwrap()) as usize;
        &bytes[HEADER_LEN + manifest_len..]
    }

    fn push_stored_section(
        payload: &mut Vec<u8>,
        sections: &mut Vec<ManifestSection>,
        owner: &str,
        name: &str,
        stored: &[u8],
        encoding: u8,
        raw_len: u32,
    ) {
        let offset = payload.len() as u32;
        let len = stored.len() as u32;
        let sha256 = hash32(stored);
        payload.extend_from_slice(stored);
        sections.push(ManifestSection {
            owner: owner.to_string(),
            name: name.to_string(),
            offset,
            len,
            sha256,
            encoding,
            raw_len,
        });
    }

    fn shared_bundle_from_sections(
        profile: &PlatformProfile,
        sections_data: Vec<(&'static str, Vec<u8>)>,
    ) -> Vec<u8> {
        let mut payload = Vec::new();
        let mut sections = Vec::new();
        for (name, data) in sections_data {
            push_section(&mut payload, &mut sections, SHARED_OWNER, name, &data).unwrap();
        }
        let manifest = Manifest {
            bundle_id: profile.id.clone(),
            platform_range: profile.platform_range.clone(),
            profiles: vec![manifest_profile(profile)],
            overlays: Vec::new(),
            sections,
        };
        assemble_bundle(&manifest, &payload).unwrap()
    }

    fn shared_bundle_from_stored_sections(
        profile: &PlatformProfile,
        stored: Vec<(&'static str, Vec<u8>, u8, u32)>,
    ) -> Vec<u8> {
        let mut payload = Vec::new();
        let mut sections = Vec::new();
        for (name, bytes, encoding, raw_len) in stored {
            push_stored_section(
                &mut payload,
                &mut sections,
                SHARED_OWNER,
                name,
                &bytes,
                encoding,
                raw_len,
            );
        }
        let manifest = Manifest {
            bundle_id: profile.id.clone(),
            platform_range: profile.platform_range.clone(),
            profiles: vec![manifest_profile(profile)],
            overlays: Vec::new(),
            sections,
        };
        assemble_bundle(&manifest, &payload).unwrap()
    }

    #[test]
    fn range_and_combined_fixtures_use_shared_sections() {
        let expected_shared = [
            SECTION_ITEM_META,
            SECTION_CONTEXTS,
            SECTION_COLOR_MAPS,
            SECTION_EVENTS,
            SECTION_STD_PICTURES,
            SECTION_STD_COMMANDS,
            SECTION_ATTRS_SETTINGS,
        ];
        for rel in [
            "profiles/platform-range-8.3.20-8.3.27.v8fb",
            "tests/fixtures/platform-range-8.3.20-8.5.v8fb",
        ] {
            let bytes = std::fs::read(repo_path(rel)).unwrap();
            let (version, manifest) = manifest_from_bytes(&bytes);
            assert_eq!(version, FORMAT_VERSION, "{rel}");
            let payload = payload_of(&bytes);
            let shared_names: Vec<&str> = manifest
                .sections
                .iter()
                .filter(|section| section.owner == SHARED_OWNER)
                .map(|section| section.name.as_str())
                .collect();
            let unique: BTreeSet<&str> = shared_names.iter().copied().collect();
            assert_eq!(
                unique.len(),
                shared_names.len(),
                "{rel}: shared имена уникальны"
            );
            for name in expected_shared {
                assert!(unique.contains(name), "{rel}: нет shared-секции '{name}'");
            }
            let mut shared_raw: HashMap<&str, Vec<u8>> = HashMap::new();
            for section in manifest
                .sections
                .iter()
                .filter(|section| section.owner == SHARED_OWNER)
            {
                let stored = &payload
                    [section.offset as usize..section.offset as usize + section.len as usize];
                let raw = decode_section_payload(section, stored).unwrap();
                shared_raw.insert(section.name.as_str(), raw.into_owned());
            }
            let base_ids: BTreeSet<&str> =
                manifest.profiles.iter().map(|p| p.id.as_str()).collect();
            for section in &manifest.sections {
                if !base_ids.contains(section.owner.as_str()) {
                    continue;
                }
                let Some(shared) = shared_raw.get(section.name.as_str()) else {
                    continue;
                };
                let stored = &payload
                    [section.offset as usize..section.offset as usize + section.len as usize];
                let raw = decode_section_payload(section, stored).unwrap();
                assert_ne!(
                    raw.as_ref(),
                    shared.as_slice(),
                    "{rel}: секция {}:{} дублирует shared '{}'",
                    section.owner,
                    section.name,
                    section.name
                );
            }
            let strict = CompiledBundle::from_bytes(&bytes).unwrap();
            let lazy = CompiledBundle::from_bytes_lazy(&bytes).unwrap();
            assert_eq!(
                lazy.section_count(),
                manifest.sections.len(),
                "{rel}: section_count включает shared"
            );
            assert_eq!(
                lazy.resolved_variants().unwrap(),
                strict.resolved_variants().unwrap(),
                "{rel}: strict/lazy"
            );
            assert_eq!(strict.to_bytes().unwrap(), bytes, "{rel}: round-trip");
        }
    }

    #[test]
    fn logical_sections_dedup_shared_and_keep_overlays_owner_specific() {
        let groups = [
            LogicalSectionGroup::base(
                "p1",
                vec![
                    (SECTION_EVENTS, b"shared-events".to_vec()),
                    (SECTION_CONTEXTS, b"p1-contexts".to_vec()),
                ],
            ),
            LogicalSectionGroup::base(
                "p2",
                vec![
                    (SECTION_EVENTS, b"shared-events".to_vec()),
                    (SECTION_CONTEXTS, b"p2-contexts".to_vec()),
                ],
            ),
            LogicalSectionGroup::overlay("ov", vec![(SECTION_EVENTS, b"shared-events".to_vec())]),
        ];
        let (sections, payload) = assemble_logical_sections(&groups).unwrap();
        let view: Vec<(&str, &str, Vec<u8>)> = sections
            .iter()
            .map(|section| {
                let stored = &payload
                    [section.offset as usize..section.offset as usize + section.len as usize];
                let raw = decode_section_payload(section, stored)
                    .unwrap()
                    .into_owned();
                (section.owner.as_str(), section.name.as_str(), raw)
            })
            .collect();
        assert_eq!(
            view,
            vec![
                (SHARED_OWNER, SECTION_EVENTS, b"shared-events".to_vec()),
                ("p1", SECTION_CONTEXTS, b"p1-contexts".to_vec()),
                ("p2", SECTION_CONTEXTS, b"p2-contexts".to_vec()),
                ("ov", SECTION_EVENTS, b"shared-events".to_vec()),
            ]
        );

        // Без дубликатов порядок и владельцы совпадают с последовательной записью.
        let single = [LogicalSectionGroup::base(
            "solo",
            vec![
                (SECTION_TEMPLATES, b"t".to_vec()),
                (SECTION_EVENTS, b"e".to_vec()),
            ],
        )];
        let (sections, payload) = assemble_logical_sections(&single).unwrap();
        let mut expected_sections = Vec::new();
        let mut expected_payload = Vec::new();
        push_section(
            &mut expected_payload,
            &mut expected_sections,
            "solo",
            SECTION_TEMPLATES,
            b"t",
        )
        .unwrap();
        push_section(
            &mut expected_payload,
            &mut expected_sections,
            "solo",
            SECTION_EVENTS,
            b"e",
        )
        .unwrap();
        assert_eq!(sections.len(), expected_sections.len());
        for (got, want) in sections.iter().zip(&expected_sections) {
            assert_eq!(
                (
                    got.owner.as_str(),
                    got.name.as_str(),
                    got.offset,
                    got.len,
                    got.sha256
                ),
                (
                    want.owner.as_str(),
                    want.name.as_str(),
                    want.offset,
                    want.len,
                    want.sha256
                )
            );
        }
        assert_eq!(payload, expected_payload);
    }

    #[test]
    fn shared_section_resolution_priority_shared_owner_overlay() {
        let base = fixture_profile();
        let mut shared_events = base.events.clone();
        shared_events.insert(
            "SharedOnlyEvent".into(),
            "aaaaaaaa-1111-2222-3333-444444444444".into(),
        );
        let mut owner_events = base.events.clone();
        owner_events.insert(
            "OwnerOnlyEvent".into(),
            "bbbbbbbb-1111-2222-3333-444444444444".into(),
        );
        let mut overlay_events = owner_events.clone();
        overlay_events.insert(
            "OverlayOnlyEvent".into(),
            "cccccccc-1111-2222-3333-444444444444".into(),
        );
        let overlay_id = "overlay-shared-priority";
        let mut payload = Vec::new();
        let mut sections = Vec::new();
        for (name, data) in encode_profile_sections(&base).unwrap() {
            let data = if name == SECTION_EVENTS {
                encode_string_map(&shared_events).unwrap()
            } else {
                data
            };
            push_section(&mut payload, &mut sections, SHARED_OWNER, name, &data).unwrap();
        }
        let owner_data = encode_string_map(&owner_events).unwrap();
        push_section(
            &mut payload,
            &mut sections,
            &base.id,
            SECTION_EVENTS,
            &owner_data,
        )
        .unwrap();
        let overlay_data = encode_string_map(&overlay_events).unwrap();
        push_section(
            &mut payload,
            &mut sections,
            overlay_id,
            SECTION_EVENTS,
            &overlay_data,
        )
        .unwrap();
        let mut mp = manifest_profile(&base);
        mp.overlays = vec![overlay_id.to_string()];
        let ov = ManifestOverlay {
            id: overlay_id.to_string(),
            profile_id: mp.id.clone(),
            platform: base.platform.clone(),
            platform_range: base.platform_range.clone(),
            format: base.format.clone(),
            xml_schema: base.xml_schema.clone(),
            compat: base.compat.clone(),
        };
        let manifest = Manifest {
            bundle_id: base.id.clone(),
            platform_range: base.platform_range.clone(),
            profiles: vec![mp],
            overlays: vec![ov],
            sections,
        };
        let bytes = assemble_bundle(&manifest, &payload).unwrap();
        let (_, parsed_manifest) = manifest_from_bytes(&bytes);
        assert_eq!(
            parsed_manifest
                .sections
                .iter()
                .filter(|s| s.owner == SHARED_OWNER)
                .count(),
            10
        );

        let lazy = CompiledBundle::from_bytes_lazy(&bytes).unwrap();
        let base_profile = lazy.profiles().unwrap()[0].clone();
        assert!(base_profile.events.contains_key("OwnerOnlyEvent"));
        assert!(!base_profile.events.contains_key("SharedOnlyEvent"));
        assert!(!base_profile.events.contains_key("OverlayOnlyEvent"));
        assert_eq!(base_profile.contexts, base.contexts);
        assert_eq!(base_profile.templates, base.templates);

        let resolved = lazy.resolve_default().unwrap();
        assert!(resolved.events.contains_key("OwnerOnlyEvent"));
        assert!(resolved.events.contains_key("OverlayOnlyEvent"));
        assert!(!resolved.events.contains_key("SharedOnlyEvent"));
        assert_eq!(resolved.contexts, base.contexts);
        assert_eq!(resolved.templates, base.templates);

        let strict = CompiledBundle::from_bytes(&bytes).unwrap();
        assert_eq!(strict.profiles().unwrap(), lazy.profiles().unwrap());
        assert_eq!(
            strict.resolve_default().unwrap(),
            lazy.resolve_default().unwrap()
        );
        assert_eq!(strict.to_bytes().unwrap(), bytes);
        assert_eq!(strict.section_count(), parsed_manifest.sections.len());
    }

    #[test]
    fn shared_decode_is_lazy_and_skipped_when_overridden_by_owner() {
        let first = fixture_profile();
        let mut second = first.clone();
        second.id = "platform-8.3.21".into();
        second.platform = "8.3.21".into();
        second.platform_range = ">=8.3.21,<8.3.22".into();
        second.xml_schema = "2.14".into();
        second.compat = vec!["8.3.21".into()];
        second.layout.platform_version = "80321".into();

        let mut payload = Vec::new();
        let mut sections = Vec::new();
        for (name, data) in encode_profile_sections(&first).unwrap() {
            push_section(&mut payload, &mut sections, &first.id, name, &data).unwrap();
        }
        for (name, data) in encode_profile_sections(&second).unwrap() {
            if name != SECTION_EVENTS {
                push_section(&mut payload, &mut sections, &second.id, name, &data).unwrap();
            }
        }
        let events_data = encode_string_map(&second.events).unwrap();
        let (mut stored, encoding, raw_len) = encode_section_payload(&events_data).unwrap();
        assert_eq!(encoding, SECTION_ENCODING_DEFLATE);
        stored[0] ^= 0xff;
        push_stored_section(
            &mut payload,
            &mut sections,
            SHARED_OWNER,
            SECTION_EVENTS,
            &stored,
            encoding,
            raw_len,
        );
        let manifest = Manifest {
            bundle_id: "lazy-shared".into(),
            platform_range: ">=8.3.20,<8.3.22".into(),
            profiles: vec![manifest_profile(&first), manifest_profile(&second)],
            overlays: Vec::new(),
            sections,
        };
        let bytes = assemble_bundle(&manifest, &payload).unwrap();

        let lazy = CompiledBundle::from_bytes_lazy(&bytes).unwrap();
        let a = lazy
            .resolve(&ProfileSelector::new().platform("8.3.20"))
            .unwrap();
        assert_eq!(a.id, first.id);
        assert_eq!(a.events, first.events);
        let err = lazy
            .resolve(&ProfileSelector::new().platform("8.3.21"))
            .unwrap_err();
        assert!(
            err.contains("deflate") || err.contains("распаковано"),
            "{err}"
        );
        let err = lazy.validate_all().unwrap_err();
        assert!(
            err.contains("deflate") || err.contains("распаковано"),
            "{err}"
        );
        let err = lazy.to_bytes().unwrap_err();
        assert!(
            err.contains("deflate") || err.contains("распаковано"),
            "{err}"
        );
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(
            err.contains("deflate") || err.contains("распаковано"),
            "{err}"
        );
    }

    #[test]
    fn shared_sections_fail_closed_on_invalid_structure_and_payload() {
        let profile = fixture_profile();
        let original = encode_profile_sections(&profile).unwrap();

        // Нет ни owner-specific, ни shared для обязательной секции.
        let missing_events: Vec<(&'static str, Vec<u8>)> = original
            .iter()
            .filter(|(name, _)| *name != SECTION_EVENTS)
            .cloned()
            .collect();
        let bytes = shared_bundle_from_sections(&profile, missing_events);
        let err = CompiledBundle::from_bytes_lazy(&bytes).unwrap_err();
        assert!(
            err.contains("у профиля 'platform-8.3.20' нет секции 'events'"),
            "{err}"
        );
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(err.contains("нет секции 'events'"), "{err}");

        let valid = shared_bundle_from_sections(&profile, original.clone());
        let (_, valid_manifest) = manifest_from_bytes(&valid);
        let valid_payload = payload_of(&valid);

        // Неизвестное имя shared-секции.
        let mut unknown = valid_manifest.clone();
        let last = unknown.sections.last().unwrap().clone();
        unknown.sections.push(ManifestSection {
            owner: SHARED_OWNER.into(),
            name: "unknown_section".into(),
            offset: last.offset,
            len: 0,
            sha256: hash32(&[]),
            encoding: SECTION_ENCODING_RAW,
            raw_len: 0,
        });
        let unknown_bytes = assemble_bundle(&unknown, valid_payload).unwrap();
        let err = CompiledBundle::from_bytes_lazy(&unknown_bytes).unwrap_err();
        assert!(err.contains("неизвестная секция"), "{err}");

        // Дубликат shared с тем же именем.
        let mut duplicate = valid_manifest.clone();
        let shared_events = duplicate
            .sections
            .iter()
            .find(|s| s.owner == SHARED_OWNER && s.name == SECTION_EVENTS)
            .unwrap()
            .clone();
        duplicate.sections.push(shared_events);
        let duplicate_bytes = assemble_bundle(&duplicate, valid_payload).unwrap();
        let err = CompiledBundle::from_bytes_lazy(&duplicate_bytes).unwrap_err();
        assert!(err.contains("дублирующаяся shared-секция"), "{err}");

        // Неизвестный owner у секции.
        let mut ghost = valid_manifest.clone();
        ghost.sections[0].owner = "ghost".into();
        let ghost_bytes = assemble_bundle(&ghost, valid_payload).unwrap();
        let err = CompiledBundle::from_bytes_lazy(&ghost_bytes).unwrap_err();
        assert!(err.contains("неизвестного владельца"), "{err}");

        // Неверный len: секция выходит за payload/не совпадает по SHA.
        let mut bad_len = valid_manifest.clone();
        bad_len.sections[0].len += 1;
        let bad_len_bytes = assemble_bundle(&bad_len, valid_payload).unwrap();
        assert!(CompiledBundle::from_bytes_lazy(&bad_len_bytes).is_err());

        // shared в v1 отвергается.
        let v1_bytes = assemble_bundle_v1(&valid_manifest, valid_payload).unwrap();
        let err = CompiledBundle::from_bytes_lazy(&v1_bytes).unwrap_err();
        assert!(err.contains("v1") && err.contains("shared"), "{err}");

        // Пустой profile_id/overlay_id отвергаются.
        let mut empty_profile = valid_manifest.clone();
        empty_profile.profiles[0].id = "  ".into();
        let empty_profile_bytes = assemble_bundle(&empty_profile, valid_payload).unwrap();
        let err = CompiledBundle::from_bytes_lazy(&empty_profile_bytes).unwrap_err();
        assert!(err.contains("пустой profile_id"), "{err}");

        let base_stored = stored_sections(original.clone());

        // Битый deflate в shared: lazy-загрузка проходит, декодирование падает.
        let mut stored = base_stored.clone();
        {
            let (_, bytes, encoding, _) = section_mut(&mut stored, SECTION_ORACLE_PROPS);
            assert_eq!(*encoding, SECTION_ENCODING_DEFLATE);
            bytes[0] ^= 0xff;
        }
        let corrupt = shared_bundle_from_stored_sections(&profile, stored);
        assert!(CompiledBundle::from_bytes_lazy(&corrupt).is_ok());
        let lazy = CompiledBundle::from_bytes_lazy(&corrupt).unwrap();
        let err = lazy.resolve_default().unwrap_err();
        assert!(
            err.contains("deflate") || err.contains("распаковано"),
            "{err}"
        );
        let err = CompiledBundle::from_bytes(&corrupt).unwrap_err();
        assert!(
            err.contains("deflate") || err.contains("распаковано"),
            "{err}"
        );

        // Усечённый deflate-поток shared.
        let mut stored = base_stored.clone();
        {
            let (_, bytes, _, raw_len) = section_mut(&mut stored, SECTION_ORACLE_PROPS);
            let new_len = bytes.len() / 2;
            bytes.truncate(new_len);
            assert!(*raw_len > new_len as u32);
        }
        let truncated = shared_bundle_from_stored_sections(&profile, stored);
        assert!(CompiledBundle::from_bytes_lazy(&truncated).is_ok());
        let err = CompiledBundle::from_bytes(&truncated).unwrap_err();
        assert!(
            err.contains("deflate") || err.contains("распаковано"),
            "{err}"
        );
        let lazy = CompiledBundle::from_bytes_lazy(&truncated).unwrap();
        assert!(lazy.resolve_default().is_err());

        // Неверный raw_len у deflate shared.
        let mut stored = base_stored.clone();
        {
            let (_, _, _, raw_len) = section_mut(&mut stored, SECTION_ORACLE_PROPS);
            *raw_len += 1;
        }
        let bad_raw_len = shared_bundle_from_stored_sections(&profile, stored);
        assert!(CompiledBundle::from_bytes_lazy(&bad_raw_len).is_ok());
        let err = CompiledBundle::from_bytes(&bad_raw_len).unwrap_err();
        assert!(
            err.contains("raw_len") || err.contains("распаковано"),
            "{err}"
        );

        // Неверный raw_len у raw shared отвергается уже при разборе manifest.
        let mut stored = base_stored.clone();
        {
            let data = original
                .iter()
                .find(|(name, _)| *name == SECTION_EVENTS)
                .map(|(_, data)| data.clone())
                .unwrap();
            let (_, bytes, encoding, raw_len) = section_mut(&mut stored, SECTION_EVENTS);
            *bytes = data.clone();
            *encoding = SECTION_ENCODING_RAW;
            *raw_len = data.len() as u32;
            *raw_len += 1;
        }
        let bad_raw = shared_bundle_from_stored_sections(&profile, stored);
        let err = CompiledBundle::from_bytes_lazy(&bad_raw).unwrap_err();
        assert!(
            err.contains("raw_len") && err.contains("encoding=raw"),
            "{err}"
        );

        // Усечение файла shared-бандла.
        let err = CompiledBundle::from_bytes_lazy(&valid[..valid.len() - 1]).unwrap_err();
        assert!(
            err.contains("размер файла") || err.contains("V8FB"),
            "{err}"
        );
    }

    #[test]
    fn rejects_trailing_garbage_after_deflate_stream() {
        let profile = fixture_profile();
        let original = encode_profile_sections(&profile).unwrap();
        let mut stored = stored_sections(original.clone());
        {
            let (_, bytes, encoding, _) = section_mut(&mut stored, SECTION_ORACLE_PROPS);
            assert_eq!(*encoding, SECTION_ENCODING_DEFLATE);
            bytes.push(0xff);
            bytes.push(0xff);
        }
        let bytes = bundle_from_stored_sections(&profile, stored);
        let lazy = CompiledBundle::from_bytes_lazy(&bytes).unwrap();
        let err = lazy.resolve_default().unwrap_err();
        assert!(
            err.contains("лишние байты") && err.contains("deflate"),
            "{err}"
        );
        let err = lazy.validate_all().unwrap_err();
        assert!(
            err.contains("лишние байты") && err.contains("deflate"),
            "{err}"
        );
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(
            err.contains("лишние байты") && err.contains("deflate"),
            "{err}"
        );

        // Контроль: исходный deflate без хвоста проходит lazy и strict.
        let ok = bundle_from_stored_sections(&profile, stored_sections(original));
        let lazy_ok = CompiledBundle::from_bytes_lazy(&ok).unwrap();
        assert_eq!(lazy_ok.validate_all().unwrap(), ());
        assert!(CompiledBundle::from_bytes(&ok).is_ok());
    }

    #[test]
    fn strict_rejects_corrupt_shared_section_overridden_by_owner() {
        let profile = fixture_profile();
        let original = encode_profile_sections(&profile).unwrap();
        let oracle_data = original
            .iter()
            .find(|(name, _)| *name == SECTION_ORACLE_PROPS)
            .map(|(_, data)| data.clone())
            .unwrap();
        let build = |corrupt: bool| -> Vec<u8> {
            let mut payload = Vec::new();
            let mut sections = Vec::new();
            for (name, stored, encoding, raw_len) in stored_sections(original.clone()) {
                push_stored_section(
                    &mut payload,
                    &mut sections,
                    &profile.id,
                    name,
                    &stored,
                    encoding,
                    raw_len,
                );
            }
            let (mut stored, encoding, raw_len) = encode_section_payload(&oracle_data).unwrap();
            assert_eq!(encoding, SECTION_ENCODING_DEFLATE);
            if corrupt {
                stored[0] ^= 0xff;
            }
            push_stored_section(
                &mut payload,
                &mut sections,
                SHARED_OWNER,
                SECTION_ORACLE_PROPS,
                &stored,
                encoding,
                raw_len,
            );
            let manifest = Manifest {
                bundle_id: "shared-overridden".into(),
                platform_range: profile.platform_range.clone(),
                profiles: vec![manifest_profile(&profile)],
                overlays: Vec::new(),
                sections,
            };
            assemble_bundle(&manifest, &payload).unwrap()
        };

        // Контроль: валидная перекрытая shared-секция — strict OK.
        let valid = build(false);
        let strict_ok = CompiledBundle::from_bytes(&valid).unwrap();
        assert_eq!(
            strict_ok.resolve_default().unwrap().oracle_props,
            profile.oracle_props
        );

        // Битый deflate в shared, перекрытой owner: lazy/resolve OK
        // (секция не используется), strict/validate_all/to_bytes — ошибка.
        let corrupt = build(true);
        let lazy = CompiledBundle::from_bytes_lazy(&corrupt).unwrap();
        let resolved = lazy.resolve_default().unwrap();
        assert_eq!(resolved.oracle_props, profile.oracle_props);
        assert_eq!(resolved.events, profile.events);
        let err = lazy.validate_all().unwrap_err();
        assert!(
            err.contains("deflate") || err.contains("распаковано"),
            "{err}"
        );
        let err = lazy.to_bytes().unwrap_err();
        assert!(
            err.contains("deflate") || err.contains("распаковано"),
            "{err}"
        );
        let err = CompiledBundle::from_bytes(&corrupt).unwrap_err();
        assert!(
            err.contains("deflate") || err.contains("распаковано"),
            "{err}"
        );
    }

    #[test]
    fn validates_platform_xml_schema_pairing() {
        // 8.3.20 + 2.22: несовместимая пара отвергается при загрузке manifest.
        let bytes = fixture_bytes();
        let (_, mut manifest) = manifest_from_bytes(&bytes);
        manifest.profiles[0].xml_schema = "2.22".into();
        let bad = assemble_bundle(&manifest, payload_of(&bytes)).unwrap();
        let err = CompiledBundle::from_bytes_lazy(&bad).unwrap_err();
        assert!(
            err.contains("xml_schema") && err.contains("2.22") && err.contains("2.13"),
            "{err}"
        );
        let err = CompiledBundle::from_bytes(&bad).unwrap_err();
        assert!(err.contains("xml_schema") && err.contains("2.22"), "{err}");

        // 8.5.1 + 2.13: несовместимая пара отвергается при загрузке manifest.
        let bytes_851 = std::fs::read(repo_path("profiles/platform-8.5.1.v8fb")).unwrap();
        let (_, mut manifest_851) = manifest_from_bytes(&bytes_851);
        manifest_851.profiles[0].xml_schema = "2.13".into();
        let bad_851 = assemble_bundle(&manifest_851, payload_of(&bytes_851)).unwrap();
        let err = CompiledBundle::from_bytes_lazy(&bad_851).unwrap_err();
        assert!(
            err.contains("xml_schema") && err.contains("2.13") && err.contains("2.21"),
            "{err}"
        );
        let err = CompiledBundle::from_bytes(&bad_851).unwrap_err();
        assert!(err.contains("xml_schema") && err.contains("2.13"), "{err}");

        // PlatformProfile::validate проверяет ту же пару.
        let bundle_851 =
            CompiledBundle::load_file(repo_path("profiles/platform-8.5.1.v8fb")).unwrap();
        let profile_851 = bundle_851.profiles().unwrap()[0].clone();
        assert!(profile_851.validate().is_ok());
        let mut bad_profile = profile_851.clone();
        bad_profile.xml_schema = "2.13".into();
        let err = bad_profile.validate().unwrap_err();
        assert!(
            err.contains("xml_schema") && err.contains("2.13") && err.contains("2.21"),
            "{err}"
        );
        let mut base20 = fixture_profile();
        base20.xml_schema = "2.22".into();
        let err = base20.validate().unwrap_err();
        assert!(
            err.contains("xml_schema") && err.contains("2.22") && err.contains("2.13"),
            "{err}"
        );

        // Корректные пары и overlay-пары 8.3.22/2.15, 8.3.27/2.20 проходят.
        for (rel, platform, xml) in [
            ("profiles/platform-8.5.1.v8fb", "8.5.1", "2.21"),
            ("profiles/platform-8.5.4.v8fb", "8.5.4", "2.22"),
            (
                "profiles/platform-range-8.3.20-8.3.27.v8fb",
                "8.3.20",
                "2.13",
            ),
            (
                "profiles/platform-range-8.3.20-8.3.27.v8fb",
                "8.3.22",
                "2.15",
            ),
            (
                "profiles/platform-range-8.3.20-8.3.27.v8fb",
                "8.3.27",
                "2.20",
            ),
        ] {
            let bytes = std::fs::read(repo_path(rel)).unwrap();
            let bundle = CompiledBundle::from_bytes(&bytes).unwrap();
            let resolved = bundle
                .resolve(&ProfileSelector::new().platform(platform).xml_schema(xml))
                .unwrap();
            assert_eq!(resolved.xml_schema, xml, "{rel} @ {platform}");
        }
    }

    #[test]
    fn rejects_total_raw_len_over_aggregate_limit() {
        let profile = fixture_profile();
        let original = encode_profile_sections(&profile).unwrap();
        // Одна deflate-секция ровно на per-section лимите, остальные секции
        // дают превышение агрегатного лимита.
        let mut stored = stored_sections(original);
        {
            let (_, _, encoding, raw_len) = section_mut(&mut stored, SECTION_ORACLE_PROPS);
            assert_eq!(*encoding, SECTION_ENCODING_DEFLATE);
            *raw_len = MAX_SECTION_RAW_LEN as u32;
        }
        let bytes = bundle_from_stored_sections(&profile, stored);
        let err = CompiledBundle::from_bytes_lazy(&bytes).unwrap_err();
        assert!(
            err.contains("суммарный raw_len") && err.contains("zip-bomb"),
            "{err}"
        );
        let err = CompiledBundle::from_bytes(&bytes).unwrap_err();
        assert!(
            err.contains("суммарный raw_len") && err.contains("zip-bomb"),
            "{err}"
        );

        // Контроль: сумма raw_len в пределах лимита (исходный бандл) грузится.
        let ok = bundle_from_stored_sections(
            &profile,
            stored_sections(encode_profile_sections(&profile).unwrap()),
        );
        assert!(CompiledBundle::from_bytes(&ok).is_ok());
        let total: u64 = manifest_from_bytes(&ok)
            .1
            .sections
            .iter()
            .map(|s| u64::from(s.raw_len))
            .sum();
        assert!(total <= MAX_TOTAL_RAW_LEN as u64);
    }
}
