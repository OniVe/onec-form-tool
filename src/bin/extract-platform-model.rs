//! Извлечение каталога свойств управляемых форм из ресурсов платформы 1С.
//!
//! В `mngbase_root.res` платформа хранит XDTO-модель `logform` (65 типов и
//! сотни свойств с типами и значениями по умолчанию). Это собственный источник
//! для будущего oracle-генератора полной схемы 4/49.
//!
//! Запуск:
//!   extract-platform-model --res mngbase_root.res --out tools/platform_logform_catalog.json

use onec_form_tool::xml::{self, XNode};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;

fn parse_args() -> Result<(Vec<PathBuf>, PathBuf), String> {
    let mut res = Vec::new();
    let mut out = PathBuf::from("tools/platform_logform_catalog.json");
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "-h" | "--help" => {
                println!(
                    "Использование: extract-platform-model [--res <mngbase_root.res>] [--core-res <mngcore_root.res>] [--out <json>]"
                );
                std::process::exit(0);
            }
            "--res" | "--core-res" => res.push(args.next().ok_or("--res: нет значения")?.into()),
            "--out" => out = args.next().ok_or("--out: нет значения")?.into(),
            other => return Err(format!("неизвестный аргумент: {other}")),
        }
    }
    if res.is_empty() {
        res.push(PathBuf::from("mngbase_root.res"));
        res.push(PathBuf::from("mngcore_root.res"));
    }
    Ok((res, out))
}

fn find_models(bytes: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while let Some(rel) = find_bytes(&bytes[pos..], b"<model") {
        let start = pos + rel;
        let Some(end_rel) = find_bytes(&bytes[start..], b"</model>") else {
            break;
        };
        let end = start + end_rel + b"</model>".len();
        if let Ok(text) = std::str::from_utf8(&bytes[start..end]) {
            out.push(text.to_string());
        }
        pos = end;
    }
    out
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn collect_object_types(node: &XNode, out: &mut Vec<XNode>) {
    if node.local == "objectType" {
        out.push(node.clone());
    }
    for c in &node.children {
        collect_object_types(c, out);
    }
}

fn collect_value_types(node: &XNode, out: &mut Vec<XNode>) {
    if node.local == "valueType" {
        out.push(node.clone());
    }
    for c in &node.children {
        collect_value_types(c, out);
    }
}

fn prop_json(p: &XNode) -> (String, Value) {
    let name = p.attr("name").unwrap_or_default().to_string();
    let mut m = Map::new();
    for key in ["type", "default", "lowerBound", "form"] {
        if let Some(v) = p.attr(key) {
            m.insert(key.to_string(), json!(v));
        }
    }
    (name, Value::Object(m))
}

fn resolve_props(
    name: &str,
    raw: &BTreeMap<String, XNode>,
    cache: &mut BTreeMap<String, Map<String, Value>>,
    visiting: &mut Vec<String>,
) -> Map<String, Value> {
    if let Some(v) = cache.get(name) {
        return v.clone();
    }
    let Some(node) = raw.get(name) else {
        return Map::new();
    };
    let mut props = Map::new();
    if let Some(base) = node.attr("base") {
        let base_name = base.rsplit(':').next().unwrap_or(base);
        if base_name != name && !visiting.iter().any(|x| x == base_name) {
            visiting.push(name.to_string());
            let inherited = resolve_props(base_name, raw, cache, visiting);
            visiting.pop();
            for (k, v) in inherited {
                props.insert(k, v);
            }
        }
    }
    for c in &node.children {
        if c.local == "property" {
            let (pn, pv) = prop_json(c);
            props.insert(pn, pv);
        }
    }
    cache.insert(name.to_string(), props.clone());
    props
}

fn run() -> Result<(), String> {
    let (res_paths, out_path) = parse_args()?;
    let mut found_objects = None;
    let mut found_values = None;
    for res_path in &res_paths {
        let bytes = std::fs::read(res_path).map_err(|e| format!("{}: {e}", res_path.display()))?;
        for text in &find_models(&bytes) {
            let Ok(doc) = xml::parse(text) else {
                continue;
            };
            for pkg in doc.children.iter().filter(|p| p.local == "package") {
                match pkg.attr("targetNamespace") {
                    Some("http://v8.1c.ru/8.3/xcf/logform") => {
                        if found_objects.is_none() {
                            found_objects = Some(pkg.clone());
                        }
                    }
                    Some("http://v8.1c.ru/8.2/managed-application/logform") => {
                        if found_values.is_none() {
                            found_values = Some(pkg.clone());
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    let pkg = found_objects
        .ok_or_else(|| format!("пакет XDTO xcf/logform не найден в {:?}", res_paths))?;

    let mut type_nodes = Vec::new();
    collect_object_types(&pkg, &mut type_nodes);
    let raw: BTreeMap<String, XNode> = type_nodes
        .iter()
        .filter_map(|n| n.attr("name").map(|name| (name.to_string(), n.clone())))
        .collect();
    let mut cache = BTreeMap::new();
    let mut object_types = Map::new();
    for (name, node) in &raw {
        let props = resolve_props(name, &raw, &mut cache, &mut Vec::new());
        let mut obj = Map::new();
        if let Some(base) = node.attr("base") {
            obj.insert("base".into(), json!(base));
        }
        obj.insert("properties".into(), Value::Object(props));
        object_types.insert(name.clone(), Value::Object(obj));
    }

    let mut value_nodes = Vec::new();
    if let Some(pkg) = &found_values {
        collect_value_types(pkg, &mut value_nodes);
    }
    let mut value_types = Map::new();
    for v in value_nodes {
        let Some(name) = v.attr("name") else {
            continue;
        };
        let mut obj = Map::new();
        if let Some(base) = v.attr("base") {
            obj.insert("base".into(), json!(base));
        }
        let enums: Vec<Value> = v
            .children
            .iter()
            .filter(|c| c.local == "enumeration")
            .map(|c| json!(c.deep_text_trim()))
            .collect();
        if !enums.is_empty() {
            obj.insert("enumerations".into(), Value::Array(enums));
        }
        value_types.insert(name.to_string(), Value::Object(obj));
    }

    let catalog = json!({
        "source": "platform mngbase_root.res + mngcore_root.res, XDTO packages xcf/logform + managed-application/logform",
        "object_types": Value::Object(object_types),
        "value_types": Value::Object(value_types)
    });
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let mut text = serde_json::to_string_pretty(&catalog)
        .map_err(|e| format!("{}: {e}", out_path.display()))?;
    text.push('\n');
    std::fs::write(&out_path, text).map_err(|e| format!("{}: {e}", out_path.display()))?;
    println!(
        "extract-platform-model: {} типов объектов, {} valueType -> {}",
        catalog["object_types"].as_object().map_or(0, Map::len),
        catalog["value_types"].as_object().map_or(0, Map::len),
        out_path.display()
    );
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("extract-platform-model: {e}");
        std::process::exit(1);
    }
}
