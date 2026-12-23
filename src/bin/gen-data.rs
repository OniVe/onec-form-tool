//! Генератор `data/` из собственных эталонных сборок 1С 8.3.20.
//!
//! Входы:
//! - `tools/schema_449.json` — собственная компактная схема свойств 4/49;
//! - эталонные исходники и собранные платформой EPF (аргумент `--reference`,
//!   ожидается корень проекта вида `onec_prod3`: `src/epf/...` и `build/*.epf`).
//!
//! Выходы в `--out`:
//! - `props_449.json`, `templates_449.json`, `events.json`,
//!   `attrs_settings_base64.txt`.

use onec_form_tool::brace::{self, Node};
use onec_form_tool::container;
use onec_form_tool::xml::{self, XNode};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

const FORMID: &str = "02023637-7868-4a5f-8576-835a76e0c9ba";
const REFERENCE_PROCESSORS: &[&str] = &[
    "AuxDiag",
    "AuxUpdateIB",
    "ЗаполнитьОприходование",
    "ЗаполнитьТранспортныеСредстваСтанки",
    "УправлениеСоставомOData",
    "УсиНастройка",
    "ИнтеграцияССервиснойШиной",
];

/// (ключ шаблона, обработка-источник, имя элемента в Form.xml)
const TEMPLATE_SPECS: &[(&str, &str, &str)] = &[
    ("AutoCommandBar", "AuxDiag", "ФормаКоманднаяПанель"),
    (
        "ContextMenu",
        "AuxDiag",
        "РезультатОбновленияКонтекстноеМеню",
    ),
    (
        "ExtendedTooltip",
        "AuxDiag",
        "РезультатОбновленияРасширеннаяПодсказка",
    ),
    ("InputField", "AuxDiag", "РезультатОбновления"),
    ("LabelField", "УправлениеСоставомOData", "ПолноеИмя"),
    ("CheckBoxField", "УсиНастройка", "Активировать"),
    (
        "PictureField",
        "УправлениеСоставомOData",
        "СписокОбъектовКартинка",
    ),
    ("UsualGroup", "УсиНастройка", "ГруппаПараметры"),
    ("Pages", "УправлениеСоставомOData", "ГруппаСтраницы"),
    ("Page", "УправлениеСоставомOData", "СтраницаОбъекты"),
    ("Table", "УправлениеСоставомOData", "СписокОбъектов"),
    ("Button", "ЗаполнитьТранспортныеСредстваСтанки", "Заполнить"),
    (
        "SearchStringAddition",
        "УправлениеСоставомOData",
        "СписокОбъектовСтрокаПоиска",
    ),
    (
        "ViewStatusAddition",
        "УправлениеСоставомOData",
        "СписокОбъектовСостояниеПросмотра",
    ),
    (
        "SearchControlAddition",
        "УправлениеСоставомOData",
        "СписокОбъектовУправлениеПоиском",
    ),
    (
        "Popup",
        "ИнтеграцияССервиснойШиной",
        "ФормаГруппаСформировать",
    ),
    (
        "TextDocumentField",
        "ИнтеграцияССервиснойШиной",
        "ТелоСообщения",
    ),
];

const FORM_STRUCTURAL: &[&str] = &[
    "AutoCommandBar",
    "Events",
    "ChildItems",
    "Attributes",
    "Commands",
    "Parameters",
    "CommandInterface",
];

const ITEM_STRUCTURAL: &[&str] = &[
    "ChildItems",
    "ContextMenu",
    "ExtendedTooltip",
    "AutoCommandBar",
    "SearchStringAddition",
    "ViewStatusAddition",
    "SearchControlAddition",
    "AdditionSource",
    "Events",
];

struct RefForm {
    processor: String,
    layout: XNode,
    form0: Node,
    /// id элемента -> сырое тело item-списка из бинарной формы.
    items: HashMap<String, Vec<Node>>,
}

fn read_text(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    String::from_utf8(bytes).map_err(|e| format!("{}: не UTF-8: {e}", path.display()))
}

fn node_atom(n: &Node) -> Option<&str> {
    match n {
        Node::Atom(s) => Some(s),
        _ => None,
    }
}

fn node_str(n: &Node) -> Option<&str> {
    match n {
        Node::Str(s) => Some(s),
        _ => None,
    }
}

fn is_item_body(v: &[Node]) -> bool {
    v.len() > 6
        && match &v[1] {
            Node::List(p) => p.len() == 2 && matches!(&p[1], Node::Atom(s) if s == FORMID),
            _ => false,
        }
}

fn collect_items(node: &Node, out: &mut HashMap<String, Vec<Node>>) {
    if let Node::List(v) = node {
        if is_item_body(v) {
            if let Some(id) = v[1].as_list().and_then(|p| p.first()).and_then(node_atom) {
                out.insert(id.to_string(), v.clone());
            }
        }
        for child in v {
            collect_items(child, out);
        }
    }
}

fn load_reference(root: &Path) -> Result<Vec<RefForm>, String> {
    let mut out = Vec::new();
    for processor in REFERENCE_PROCESSORS {
        let root_xml = root
            .join("src")
            .join("epf")
            .join(format!("{processor}.xml"));
        let root_doc = xml::parse(&read_text(&root_xml)?)?;
        let obj = root_doc
            .child("ExternalDataProcessor")
            .ok_or_else(|| format!("{}: нет ExternalDataProcessor", root_xml.display()))?;
        let mut form_names = Vec::new();
        if let Some(children) = obj.child("ChildObjects") {
            for c in children.children.iter().filter(|c| c.local == "Form") {
                form_names.push(c.deep_text_trim());
            }
        }
        let golden = container::read_epf(&root.join("build").join(format!("{processor}.epf")))?;
        for form_name in form_names {
            let desc_path = root
                .join("src")
                .join("epf")
                .join(processor)
                .join("Forms")
                .join(format!("{form_name}.xml"));
            let desc_doc = xml::parse(&read_text(&desc_path)?)?;
            let fnode = desc_doc
                .child("Form")
                .ok_or_else(|| format!("{}: нет Form", desc_path.display()))?;
            let fuuid = fnode.attr("uuid").ok_or("Form: нет uuid")?;
            let layout_path = root
                .join("src")
                .join("epf")
                .join(processor)
                .join("Forms")
                .join(&form_name)
                .join("Ext")
                .join("Form.xml");
            let layout = xml::parse(&read_text(&layout_path)?)?;
            let entry_name = format!("{fuuid}.0");
            let entry = golden
                .iter()
                .find(|e| e.name == entry_name)
                .ok_or_else(|| format!("{}: нет записи {entry_name}", processor))?;
            let text = std::str::from_utf8(&entry.data)
                .map_err(|e| format!("{processor}: форма не UTF-8: {e}"))?;
            let form0 = brace::parse(text)?;
            let mut items = HashMap::new();
            collect_items(&form0, &mut items);
            out.push(RefForm {
                processor: (*processor).to_string(),
                layout,
                form0,
                items,
            });
        }
    }
    Ok(out)
}

fn find_by_name<'a>(node: &'a XNode, name: &str) -> Option<&'a XNode> {
    if node.attr("name") == Some(name) {
        return Some(node);
    }
    for c in &node.children {
        if let Some(found) = find_by_name(c, name) {
            return Some(found);
        }
    }
    None
}

fn normalize_template(tag: &str, raw: &[Node]) -> Vec<Node> {
    let mut v = raw.to_vec();
    let children_at = match tag {
        "AutoCommandBar" | "ContextMenu" | "UsualGroup" | "Pages" | "Page" | "Popup" => Some(21),
        "Table" => Some(61),
        _ => None,
    };
    if let Some(at) = children_at {
        if let Some(n) = v
            .get(at)
            .and_then(node_atom)
            .and_then(|s| s.parse::<usize>().ok())
        {
            let start = at + 1;
            let end = start + n * 2;
            if n > 0 && end <= v.len() {
                v.drain(start..end);
            }
        }
        if at < v.len() {
            v[at] = Node::atom("0");
        }
    }
    v
}

fn compact(node: &Node, out: &mut String) {
    match node {
        Node::List(items) => {
            out.push('{');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                compact(item, out);
            }
            out.push('}');
        }
        Node::Str(s) => {
            out.push('"');
            for ch in s.chars() {
                if ch == '"' {
                    out.push('"');
                }
                out.push(ch);
            }
            out.push('"');
        }
        Node::Atom(s) => out.push_str(s),
    }
}

fn compact_string(node: &Node) -> String {
    let mut out = String::new();
    compact(node, &mut out);
    out
}

fn build_templates(refs: &[RefForm]) -> Result<BTreeMap<String, String>, String> {
    let mut templates = BTreeMap::new();
    let aux = refs
        .iter()
        .find(|r| r.processor == "AuxDiag")
        .ok_or("нет эталона AuxDiag")?;
    let form0 = aux.form0.as_list().ok_or("AuxDiag: form0 не список")?;
    let props = form0
        .get(1)
        .and_then(Node::as_list)
        .ok_or("AuxDiag: нет props формы")?;
    if props.len() < 46 {
        return Err("AuxDiag: неожиданная длина props формы".into());
    }
    let head = Node::List(props[..22].to_vec());
    let tail_start = props.len() - 23;
    let tail = Node::List(props[tail_start..].to_vec());
    templates.insert("FormHead".to_string(), compact_string(&head));
    templates.insert("FormTail".to_string(), compact_string(&tail));

    for (key, processor, xml_name) in TEMPLATE_SPECS {
        let rf = refs
            .iter()
            .find(|r| r.processor == *processor)
            .ok_or_else(|| format!("нет эталона {processor}"))?;
        let el = find_by_name(&rf.layout, xml_name)
            .ok_or_else(|| format!("{processor}: в Form.xml нет элемента '{xml_name}'"))?;
        let id = el
            .attr("id")
            .ok_or_else(|| format!("{processor}/{xml_name}: нет id"))?;
        let raw = rf
            .items
            .get(id)
            .ok_or_else(|| format!("{processor}/{xml_name}: id {id} не найден в форме 1С"))?;
        let body = normalize_template(key, raw);
        templates.insert((*key).to_string(), compact_string(&Node::List(body)));
    }
    Ok(templates)
}

fn build_events(refs: &[RefForm]) -> Result<BTreeMap<String, String>, String> {
    let mut events = BTreeMap::new();
    for rf in refs {
        let Some(xml_events) = rf.layout.child("Events") else {
            continue;
        };
        let form0 = rf.form0.as_list().ok_or("form0 не список")?;
        let props = form0
            .get(1)
            .and_then(Node::as_list)
            .ok_or("нет props формы")?;
        let event_node = props
            .get(19)
            .and_then(Node::as_list)
            .ok_or("нет блока событий формы")?;
        let count = event_node
            .first()
            .and_then(node_atom)
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(0);
        for ev in xml_events.children.iter().filter(|c| c.local == "Event") {
            let name = ev.attr("name").ok_or("Event: нет name")?;
            let handler = ev.deep_text_trim();
            let mut found = None;
            for i in 0..count {
                let guid = event_node.get(1 + 2 * i).and_then(node_atom);
                let raw_handler = event_node.get(2 + 2 * i).and_then(node_str);
                if raw_handler == Some(handler.as_str()) {
                    found = guid.map(str::to_string);
                    break;
                }
            }
            if let Some(guid) = found {
                events.insert(name.to_string(), guid);
            } else {
                return Err(format!(
                    "{}/{}: событие '{name}' ({handler}) не найдено в форме 1С",
                    rf.processor, name
                ));
            }
        }
    }
    Ok(events)
}

fn build_attrs_settings(refs: &[RefForm]) -> Result<String, String> {
    let aux = refs
        .iter()
        .find(|r| r.processor == "AuxDiag")
        .ok_or("нет эталона AuxDiag")?;
    let form0 = aux.form0.as_list().ok_or("AuxDiag: form0 не список")?;
    let attrs = form0
        .get(3)
        .and_then(Node::as_list)
        .ok_or("AuxDiag: нет блока реквизитов")?;
    let last = attrs.last().ok_or("AuxDiag: пустой блок реквизитов")?;
    let atom = match last {
        Node::List(v) => v.first().and_then(node_atom),
        Node::Atom(s) => Some(s.as_str()),
        _ => None,
    };
    atom.map(str::to_string)
        .ok_or_else(|| "AuxDiag: не найден хвост настроек реквизитов".to_string())
}

fn build_std_pictures(refs: &[RefForm]) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    for rf in refs {
        let Some(cmds) = rf.layout.child("Commands") else {
            continue;
        };
        let form0 = rf.form0.as_list().ok_or("form0 не список")?;
        let top_cmds = form0
            .get(5)
            .and_then(Node::as_list)
            .ok_or("нет блока команд формы")?;
        let raw_cmds = top_cmds.get(2..).unwrap_or_default();
        for c in cmds.children.iter().filter(|c| c.local == "Command") {
            let Some(pic) = c.child("Picture") else {
                continue;
            };
            let Some(r) = pic.child("Ref") else {
                continue;
            };
            let ref_name = r.deep_text_trim();
            let Some(name) = ref_name.strip_prefix("StdPicture.") else {
                continue;
            };
            let cname = c.attr("name").ok_or("Command: нет name")?;
            let raw = raw_cmds.iter().find_map(|cmd| {
                let list = cmd.as_list()?;
                (node_str(list.get(2)?) == Some(cname)).then_some(list)
            });
            let Some(raw) = raw else {
                return Err(format!(
                    "{}/{}: команда '{cname}' не найдена в форме 1С",
                    rf.processor, cname
                ));
            };
            let Some(pic_raw) = raw.get(7).and_then(Node::as_list) else {
                return Err(format!("{cname}: нет картинки в форме 1С"));
            };
            let Some(id) = pic_raw.get(2).and_then(Node::as_list) else {
                return Err(format!("{cname}: плохая ссылка картинки"));
            };
            if id.len() == 2 && node_atom(&id[0]) == Some("0") {
                if let Some(guid) = node_atom(&id[1]) {
                    out.insert(name.to_string(), guid.to_string());
                } else {
                    return Err(format!(
                        "{cname}: ссылка StdPicture.{name} не является GUID-ссылкой"
                    ));
                }
            } else {
                return Err(format!(
                    "{cname}: ссылка StdPicture.{name} не является GUID-ссылкой"
                ));
            }
        }
    }
    Ok(out)
}

fn read_json_map(path: &Path) -> Result<BTreeMap<String, String>, String> {
    let text = read_text(path)?;
    let val: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut out = BTreeMap::new();
    for (k, v) in val
        .as_object()
        .ok_or_else(|| format!("{}: ожидался объект", path.display()))?
    {
        out.insert(
            k.clone(),
            v.as_str()
                .ok_or_else(|| format!("{}[{k}]: ожидалась строка", path.display()))?
                .to_string(),
        );
    }
    Ok(out)
}

fn scan_used(root: &XNode, used: &mut BTreeSet<(String, String)>) {
    for c in &root.children {
        if !FORM_STRUCTURAL.contains(&c.local.as_str()) {
            used.insert(("Form".to_string(), c.local.clone()));
        }
    }
    walk_used(root, used);
}

fn walk_used(node: &XNode, used: &mut BTreeSet<(String, String)>) {
    for c in &node.children {
        let tag = c.local.as_str();
        let ctx = match tag {
            "InputField"
            | "LabelField"
            | "CheckBoxField"
            | "PictureField"
            | "TextDocumentField"
            | "Button"
            | "UsualGroup"
            | "Pages"
            | "Page"
            | "Table"
            | "Popup"
            | "AutoCommandBar"
            | "ContextMenu"
            | "ExtendedTooltip"
            | "SearchStringAddition"
            | "ViewStatusAddition"
            | "SearchControlAddition" => Some(tag),
            _ => None,
        };
        if let Some(ctx) = ctx {
            for p in &c.children {
                if !ITEM_STRUCTURAL.contains(&p.local.as_str()) {
                    used.insert((ctx.to_string(), p.local.clone()));
                }
            }
        }
        walk_used(c, used);
    }
}

fn build_props(schema_spec: &Path, refs: &[RefForm]) -> Result<Value, String> {
    let spec_text = read_text(schema_spec)?;
    let spec: Value =
        serde_json::from_str(&spec_text).map_err(|e| format!("{}: {e}", schema_spec.display()))?;
    let contexts = spec
        .get("contexts")
        .and_then(Value::as_object)
        .ok_or("schema_449: нет contexts")?;

    let mut used = BTreeSet::new();
    for rf in refs {
        scan_used(&rf.layout, &mut used);
    }

    let mut out_contexts = Map::new();
    for (ctx, props_val) in contexts {
        let props = props_val
            .as_object()
            .ok_or_else(|| format!("schema_449.{ctx}: ожидался объект"))?;
        let mut out_props = Map::new();
        for (name, entry) in props {
            let codec = entry
                .get("codec")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("schema_449.{ctx}.{name}: нет codec"))?;
            let path = entry
                .get("path")
                .cloned()
                .ok_or_else(|| format!("schema_449.{ctx}.{name}: нет path"))?;
            let default = entry.get("default").cloned().unwrap_or(Value::Null);
            let mut obj = Map::new();
            obj.insert("path".into(), path);
            obj.insert("codec".into(), json!(codec));
            obj.insert("default".into(), default.clone());
            obj.insert(
                "used".into(),
                json!(used.contains(&(ctx.clone(), name.clone()))),
            );
            if codec == "table" {
                let map = entry.get("map").cloned().unwrap_or_else(|| json!({}));
                let default_key = default
                    .as_str()
                    .filter(|s| *s != "<none>")
                    .map(|s| json!(s))
                    .unwrap_or(Value::Null);
                obj.insert("map".into(), map);
                obj.insert("default_key".into(), default_key.clone());
                obj.insert("default_marker".into(), default_key);
            }
            out_props.insert(name.clone(), Value::Object(obj));
        }
        out_contexts.insert(ctx.clone(), json!({ "props": Value::Object(out_props) }));
    }
    Ok(json!({ "contexts": Value::Object(out_contexts) }))
}

fn parse_args() -> Result<(PathBuf, PathBuf, PathBuf), String> {
    let mut reference =
        PathBuf::from(std::env::var("ONEC_PROD3").unwrap_or_else(|_| "../onec_prod3".to_string()));
    let mut out = PathBuf::from("data");
    let mut schema = PathBuf::from("tools/schema_449.json");
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!(
                    "Использование: gen-data [--reference <путь к onec_prod3>] [--out <каталог data>] [--schema <schema_449.json>]"
                );
                std::process::exit(0);
            }
            "--reference" => {
                reference = args.next().ok_or("--reference: нет значения")?.into();
            }
            "--out" => {
                out = args.next().ok_or("--out: нет значения")?.into();
            }
            "--schema" => {
                schema = args.next().ok_or("--schema: нет значения")?.into();
            }
            other => return Err(format!("неизвестный аргумент: {other}")),
        }
    }
    Ok((reference, out, schema))
}

fn run() -> Result<(), String> {
    let (reference, out, schema) = parse_args()?;
    let refs = load_reference(&reference)?;
    let templates = build_templates(&refs)?;
    let events = build_events(&refs)?;
    let attrs_settings = build_attrs_settings(&refs)?;
    let props = build_props(&schema, &refs)?;
    let std_pictures = build_std_pictures(&refs)?;
    let table_commands_path = schema.with_file_name("std_table_commands.json");
    let std_table_commands = read_json_map(&table_commands_path)?;

    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let write_json = |name: &str, value: &Value| -> Result<(), String> {
        let path = out.join(name);
        let mut text =
            serde_json::to_string_pretty(value).map_err(|e| format!("{}: {e}", path.display()))?;
        text.push('\n');
        std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
    };
    write_json("templates_449.json", &json!(templates))?;
    write_json("events.json", &json!(events))?;
    write_json("props_449.json", &props)?;
    write_json("std_pictures.json", &json!(std_pictures))?;
    write_json("std_table_commands.json", &json!(std_table_commands))?;
    let attrs_path = out.join("attrs_settings_base64.txt");
    std::fs::write(&attrs_path, attrs_settings)
        .map_err(|e| format!("{}: {e}", attrs_path.display()))?;

    println!(
        "gen-data: сгенерировано в {}: {} шаблонов, {} событий, {} контекстов свойств; {}",
        out.display(),
        templates.len(),
        events.len(),
        props["contexts"].as_object().map_or(0, Map::len),
        attrs_path.display()
    );
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("gen-data: {e}");
        std::process::exit(1);
    }
}
