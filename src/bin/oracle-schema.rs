//! Oracle-генератор схемы управляемых форм 4/49 по пробным сборкам 1С.
//!
//! Этап 1: генерация пробной формы со всеми типами элементов, сборка
//! платформой 1С 8.3.20 и извлечение шаблонов/метаданных элементов.
//!
//! Использование:
//!   oracle-schema emit-baseline <каталог>
//!   <собрать <каталог>/out.epf платформой 1С из <каталог>/ProbeAll.xml>
//!   oracle-schema learn-baseline <каталог> <data-каталог>

use onec_form_tool::brace::{self, Node};
use onec_form_tool::container;
use onec_form_tool::xml;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::Path;

const FORMID: &str = "02023637-7868-4a5f-8576-835a76e0c9ba";
const FIELD_CLASS: &str = "77ffcc29-7f2d-4223-b22f-19666e7250ba";
const DECORATION_CLASS: &str = "3d3cb80c-508b-41fa-8a18-680cdf5f1712";
const GROUP_CLASS: &str = "cd5394d0-7dda-4b56-8927-93ccbe967a01";

type BagProp = BTreeMap<(String, String), BTreeMap<String, Vec<(String, String)>>>;
type FormsByPath = BTreeMap<String, BTreeMap<String, Vec<(Vec<usize>, String)>>>;
type ProbeForm = (BTreeMap<String, Vec<Node>>, Vec<Value>);

const PROBE_TYPES: &[&str] = &[
    "PDFDocumentField",
    "RadioButtonField",
    "CalendarField",
    "ChartField",
    "SpreadSheetDocumentField",
    "FormattedDocumentField",
    "DendrogramField",
    "GanttChartField",
    "GeographicalSchemaField",
    "GraphicalSchemaField",
    "HTMLDocumentField",
    "PeriodField",
    "PlannerField",
    "ProgressBarField",
    "TrackBarField",
    "LabelDecoration",
    "PictureDecoration",
    "ButtonGroup",
    "ColumnGroup",
    "CommandBar",
];

/// Штатные элементы, шаблоны которых для 4/49 брались из эталонных
/// обработок (`gen-data`), а для 4/50 снимаются тем же пробным прогоном.
const STANDARD_TYPES: &[&str] = &[
    "AutoCommandBar",
    "Button",
    "CheckBoxField",
    "ContextMenu",
    "ExtendedTooltip",
    "InputField",
    "LabelField",
    "Page",
    "Pages",
    "PictureField",
    "Popup",
    "SearchControlAddition",
    "SearchStringAddition",
    "Table",
    "TextDocumentField",
    "UsualGroup",
    "ViewStatusAddition",
];

const PROBE_TYPES_85: &[&str] = &[
    "RepresentableDocumentField",
    "RowActionsPanel",
    "SelectedItemsActionsPanel",
];

const PROBE_CTX_TYPES: &[&str] = &[
    "Addition",
    "AutoCommandBar",
    "Button",
    "ButtonGroup",
    "CalendarField",
    "ChartField",
    "CheckBoxField",
    "ColumnGroup",
    "CommandBar",
    "ContextMenu",
    "Decoration",
    "DendrogramField",
    "FormattedDocumentField",
    "GanttChartField",
    "GeographicalSchemaField",
    "GraphicalSchemaField",
    "HTMLDocumentField",
    "InputField",
    "LabelDecoration",
    "LabelField",
    "Page",
    "Pages",
    "PeriodField",
    "PictureDecoration",
    "PictureField",
    "PDFDocumentField",
    "PlannerField",
    "Popup",
    "ProgressBarField",
    "RadioButtonField",
    "SearchControlAddition",
    "SearchStringAddition",
    "SpreadSheetDocumentField",
    "Table",
    "TextDocumentField",
    "TrackBarField",
    "UsualGroup",
    "ViewStatusAddition",
    "RepresentableDocumentField",
    "RowActionsPanel",
    "SelectedItemsActionsPanel",
];

const ROOT_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<MetaDataObject xmlns="http://v8.1c.ru/8.3/MDClasses" xmlns:app="http://v8.1c.ru/8.2/managed-application/core" xmlns:cfg="http://v8.1c.ru/8.1/data/enterprise/current-config" xmlns:cmi="http://v8.1c.ru/8.2/managed-application/cmi" xmlns:ent="http://v8.1c.ru/8.1/data/enterprise" xmlns:lf="http://v8.1c.ru/8.2/managed-application/logform" xmlns:style="http://v8.1c.ru/8.1/data/ui/style" xmlns:sys="http://v8.1c.ru/8.1/data/ui/fonts/system" xmlns:v8="http://v8.1c.ru/8.1/data/core" xmlns:v8ui="http://v8.1c.ru/8.1/data/ui" xmlns:web="http://v8.1c.ru/8.1/data/ui/colors/web" xmlns:win="http://v8.1c.ru/8.1/data/ui/colors/windows" xmlns:xen="http://v8.1c.ru/8.3/xcf/enums" xmlns:xpr="http://v8.1c.ru/8.3/xcf/predef" xmlns:xr="http://v8.1c.ru/8.3/xcf/readable" xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" version="2.13">
	<ExternalDataProcessor uuid="11111111-1111-4111-8111-111111111111">
		<InternalInfo>
			<xr:ContainedObject>
				<xr:ClassId>c3831ec8-d8d5-4f93-8a22-f9bfae07327f</xr:ClassId>
				<xr:ObjectId>22222222-2222-4222-8222-222222222222</xr:ObjectId>
			</xr:ContainedObject>
			<xr:GeneratedType name="ExternalDataProcessorObject.ProbeAll" category="Object">
				<xr:TypeId>33333333-3333-4333-8333-333333333333</xr:TypeId>
				<xr:ValueId>44444444-4444-4444-8444-444444444444</xr:ValueId>
			</xr:GeneratedType>
		</InternalInfo>
		<Properties>
			<Name>ProbeAll</Name>
			<Synonym/>
			<Comment/>
			<DefaultForm>ExternalDataProcessor.ProbeAll.Form.Форма</DefaultForm>
			<AuxiliaryForm/>
		</Properties>
		<ChildObjects>
			<Form>Форма</Form>
		</ChildObjects>
	</ExternalDataProcessor>
</MetaDataObject>"#;

const FORM_DESC: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<MetaDataObject xmlns="http://v8.1c.ru/8.3/MDClasses" xmlns:app="http://v8.1c.ru/8.2/managed-application/core" xmlns:cfg="http://v8.1c.ru/8.1/data/enterprise/current-config" xmlns:v8="http://v8.1c.ru/8.1/data/core" xmlns:xr="http://v8.1c.ru/8.3/xcf/readable" xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" version="2.13">
	<Form uuid="55555555-5555-4555-8555-555555555555">
		<Properties>
			<Name>Форма</Name>
			<Synonym/>
			<Comment/>
			<FormType>Managed</FormType>
			<IncludeHelpInContents>false</IncludeHelpInContents>
			<UsePurposes>
				<v8:Value xsi:type="app:ApplicationUsePurpose">PlatformApplication</v8:Value>
				<v8:Value xsi:type="app:ApplicationUsePurpose">MobilePlatformApplication</v8:Value>
			</UsePurposes>
			<ExtendedPresentation/>
		</Properties>
	</Form>
</MetaDataObject>"#;

fn form_xml(elements: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Form xmlns="http://v8.1c.ru/8.3/xcf/logform" xmlns:app="http://v8.1c.ru/8.2/managed-application/core" xmlns:cfg="http://v8.1c.ru/8.1/data/enterprise/current-config" xmlns:dcsset="http://v8.1c.ru/8.1/data-composition-system/settings" xmlns:ent="http://v8.1c.ru/8.1/data/enterprise" xmlns:lf="http://v8.1c.ru/8.2/managed-application/logform" xmlns:style="http://v8.1c.ru/8.1/data/ui/style" xmlns:sys="http://v8.1c.ru/8.1/data/ui/fonts/system" xmlns:v8="http://v8.1c.ru/8.1/data/core" xmlns:v8ui="http://v8.1c.ru/8.1/data/ui" xmlns:web="http://v8.1c.ru/8.1/data/ui/colors/web" xmlns:win="http://v8.1c.ru/8.1/data/ui/colors/windows" xmlns:xr="http://v8.1c.ru/8.3/xcf/readable" xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" version="2.13">
<AutoCommandBar name="ФормаКоманднаяПанель" id="-1"/>
<Events><Event name="OnCreateAtServer">ПриСозданииНаСервере</Event></Events>
<ChildItems>
{elements}
</ChildItems>
<Attributes>
<Attribute name="Объект" id="1"><Type><v8:Type>cfg:ExternalDataProcessorObject.ProbeAll</v8:Type></Type><MainAttribute>true</MainAttribute></Attribute>
</Attributes>
<Commands/>
</Form>"#
    )
}

fn write_with_bom(path: &Path, text: &str) -> Result<(), String> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    let mut bytes = vec![0xef, 0xbb, 0xbf];
    bytes.extend_from_slice(text.as_bytes());
    std::fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}

fn emit_baseline(dir: &Path, ver_arg: &str) -> Result<(), String> {
    let is_851 = ver_arg == "8.5.1";
    let is_85 = matches!(ver_arg, "8.5" | "8.5.4" | "8.5.1");
    if !is_85 && ver_arg != "8.3" {
        return Err(format!("emit-baseline: неизвестная версия '{ver_arg}'"));
    }
    let all_types: Vec<&str> = PROBE_TYPES
        .iter()
        .chain(if is_85 { PROBE_TYPES_85 } else { &[] }.iter())
        .chain(STANDARD_TYPES.iter())
        .copied()
        .collect();
    let elements: Vec<String> = all_types
        .iter()
        .filter(|tag| **tag != "ExtendedTooltip")
        .enumerate()
        .filter(|(_, tag)| !(is_851 && **tag == "RepresentableDocumentField"))
        .map(|(i, tag)| format!(r#"<{tag} name="{tag}1" id="{}"/>"#, 100 + i))
        .collect();
    let ver = if is_851 {
        "2.21"
    } else if is_85 {
        "2.22"
    } else {
        "2.13"
    };
    write_with_bom(
        &dir.join("ProbeAll.xml"),
        &ROOT_XML.replace("version=\"2.13\"", &format!("version=\"{ver}\"")),
    )?;
    let base = dir.join("ProbeAll");
    write_with_bom(
        &base.join("Forms/Форма.xml"),
        &FORM_DESC.replace("version=\"2.13\"", &format!("version=\"{ver}\"")),
    )?;
    write_with_bom(
        &base.join("Forms/Форма/Ext/Form.xml"),
        &form_xml(&elements.join("\n")).replace("version=\"2.13\"", &format!("version=\"{ver}\"")),
    )?;
    std::fs::create_dir_all(base.join("Forms/Форма/Ext/Form"))
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::write(base.join("Forms/Форма/Ext/Form/Module.bsl"), "")
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::create_dir_all(base.join("Ext")).map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::write(base.join("Ext/ObjectModule.bsl"), "")
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    println!("oracle-schema: пробный исходник: {}", dir.display());
    Ok(())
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

fn collect_items(node: &Node, out: &mut BTreeMap<String, Vec<Node>>) {
    if let Node::List(v) = node {
        if is_item_body(v)
            && let Some(id) = v[1].as_list().and_then(|p| p.first()).and_then(node_atom)
        {
            out.insert(id.to_string(), v.clone());
        }
        for c in v {
            collect_items(c, out);
        }
    }
}

fn collect_classes(node: &Node, out: &mut BTreeMap<String, String>) {
    if let Node::List(v) = node {
        for w in v.windows(2) {
            if let Node::Atom(cls) = &w[0]
                && cls.len() == 36
                && cls.contains('-')
                && let Node::List(body) = &w[1]
                && is_item_body(body)
                && let Some(id) = body[1]
                    .as_list()
                    .and_then(|p| p.first())
                    .and_then(node_atom)
            {
                out.insert(id.to_string(), cls.clone());
            }
        }
        for c in v {
            collect_classes(c, out);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ProbeLayout {
    layout: String,
    is_new_49: bool,
}

/// Определяет раскладку/поколение пробной сборки по РЕЗУЛЬТАТУ платформенной
/// сборки (`out.epf` → form0), а не по авторскому исходному XML: платформа
/// 8.3.20 молча отбрасывает `PDFDocumentField` и пишет шаблоны Field 57/raw[0]=35,
/// а 8.3.21/8.3.22 — тело `PDFDocumentField` (60/37) и шаблоны Field 59/raw[0]=37.
fn detect_probe_layout(
    form0: &Node,
    bodies: &BTreeMap<String, Vec<Node>>,
) -> Result<ProbeLayout, String> {
    let props = form0
        .as_list()
        .and_then(|l| l.get(1))
        .and_then(Node::as_list)
        .ok_or("в форме нет props")?;
    let layout = props
        .first()
        .and_then(node_atom)
        .unwrap_or("49")
        .to_string();
    let is_450 = match layout.as_str() {
        "49" | "59" => false,
        "50" => true,
        other => return Err(format!("неизвестная раскладка формы '{other}'")),
    };
    let has_new_field_body = bodies
        .values()
        .any(|b| b.len() == 59 && b.first().and_then(node_atom) == Some("37"));
    let has_pdf_body = bodies
        .values()
        .any(|b| b.len() == 60 && b.first().and_then(node_atom) == Some("37"));
    Ok(ProbeLayout {
        layout,
        is_new_49: !is_450 && (has_new_field_body || has_pdf_body),
    })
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
            for c in s.chars() {
                if c == '"' {
                    out.push('"');
                }
                out.push(c);
            }
            out.push('"');
        }
        Node::Atom(s) => out.push_str(s),
    }
}

fn read_text(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    String::from_utf8(bytes).map_err(|e| format!("{}: не UTF-8: {e}", path.display()))
}

fn classification(tag: &str) -> (&'static str, Option<usize>, Vec<(usize, &'static str)>) {
    if tag.ends_with("Decoration") {
        (
            DECORATION_CLASS,
            None,
            vec![(20, "ContextMenu"), (26, "ExtendedTooltip")],
        )
    } else if matches!(tag, "ButtonGroup" | "ColumnGroup" | "CommandBar") {
        (GROUP_CLASS, Some(21), vec![(25, "ExtendedTooltip")])
    } else if matches!(tag, "RowActionsPanel" | "SelectedItemsActionsPanel") {
        (GROUP_CLASS, None, vec![])
    } else {
        (
            FIELD_CLASS,
            None,
            vec![
                (42, "ContextMenu"),
                (52, "ExtendedTooltip"),
                (63, "SelectedItemsActionsPanel"),
            ],
        )
    }
}

fn version_code(node: &Node) -> Option<u32> {
    match node {
        Node::List(items) => {
            if items.len() >= 3
                && node_atom(&items[0]) == Some("216")
                && node_atom(&items[1]) == Some("0")
                && let Some(inner) = items[2].as_list()
                && let Some(code) = inner
                    .first()
                    .and_then(node_atom)
                    .and_then(|s| s.parse::<u32>().ok())
            {
                return Some(code);
            }
            items.iter().find_map(version_code)
        }
        _ => None,
    }
}

/// Код платформы из записи `version` собранного EPF:
/// `{ {216,0,{80501,0}} }` — 8.5.1, `80504` — 8.5.4, `803xx` — 8.3.x.
fn epf_platform_code(epf: &[container::Entry]) -> Option<u32> {
    let entry = epf.iter().find(|e| e.name == "version")?;
    let text = std::str::from_utf8(&entry.data).ok()?;
    let text = text.trim_start_matches('\u{feff}').trim();
    let node = brace::parse(text).ok()?;
    version_code(&node)
}

fn learn_baseline(dir: &Path, data_dir: &Path) -> Result<(), String> {
    let form = xml::parse(&read_text(&dir.join("ProbeAll/Forms/Форма/Ext/Form.xml"))?)?;
    let epf = container::read_epf(&dir.join("out.epf"))?;
    let form0_entry = epf
        .iter()
        .find(|e| e.name.ends_with(".0") && e.data.starts_with(&[0xef, 0xbb, 0xbf, b'{', b'4']))
        .ok_or("в пробном EPF не найдена форма")?;
    let form0 = brace::parse(std::str::from_utf8(&form0_entry.data).map_err(|e| e.to_string())?)?;
    let mut bodies = BTreeMap::new();
    collect_items(&form0, &mut bodies);
    let mut classes = BTreeMap::new();
    collect_classes(&form0, &mut classes);

    let props = form0
        .as_list()
        .and_then(|l| l.get(1))
        .and_then(Node::as_list)
        .ok_or("в форме нет props")?;
    let probe = detect_probe_layout(&form0, &bodies)?;
    let layout = probe.layout;
    let is_450 = layout == "50";
    let is_459 = layout == "59";
    let platform_code = epf_platform_code(&epf);
    let is_851 = platform_code == Some(80501);
    if is_851 && !is_459 {
        return Err(format!(
            "8.5.1 (80501): неожиданная раскладка формы '{layout}' (ожидалась 59)"
        ));
    }
    let is_new_49 = probe.is_new_49;
    let is_new_layout = is_459 || is_450 || is_new_49;

    let mut oracle_templates = Map::new();
    let mut standard_templates = Map::new();

    let mut meta = Map::new();
    for c in form
        .child("ChildItems")
        .ok_or("нет ChildItems")?
        .children
        .iter()
    {
        let tag = c.local.as_str();
        let is_oracle = PROBE_TYPES.contains(&tag)
            || (is_459
                && PROBE_TYPES_85.contains(&tag)
                && !(is_851 && tag == "RepresentableDocumentField"));
        let is_standard = STANDARD_TYPES.contains(&tag);
        if !is_oracle && !is_standard {
            continue;
        }
        if !is_new_layout && !is_oracle {
            continue;
        }
        if !is_new_layout && tag == "PDFDocumentField" {
            continue;
        }
        let id = c.attr("id").ok_or("элемент без id")?;
        let name = c.attr("name").ok_or("элемент без name")?;
        let fallback: Option<Vec<Node>> = if is_459
            && matches!(tag, "RowActionsPanel" | "SelectedItemsActionsPanel")
            && !bodies.contains_key(id)
        {
            // 8.5.1/8.5.4 XML-загрузчик не материализует панели как самостоятельные
            // элементы, но платформа строит их шаблоны внутри полей/таблиц:
            // SelectedItemsActionsPanel — InputField[63], RowActionsPanel — Table[113].
            let src_tag = if tag == "SelectedItemsActionsPanel" {
                "InputField"
            } else {
                "Table"
            };
            let src_id = form
                .child("ChildItems")
                .and_then(|ci| ci.children.iter().find(|c| c.local == src_tag))
                .and_then(|c| c.attr("id"));
            let slot = if tag == "SelectedItemsActionsPanel" {
                63
            } else {
                113
            };
            src_id
                .and_then(|sid| bodies.get(sid))
                .and_then(|b| b.get(slot))
                .and_then(Node::as_list)
                .map(|l| {
                    let mut v = l.to_vec();
                    if v.len() > 6 {
                        v[6] = Node::string(name.to_string());
                    }
                    v
                })
        } else {
            None
        };
        let body = if let Some(b) = bodies.get(id) {
            b
        } else if let Some(b) = &fallback {
            b
        } else {
            if tag == "ExtendedTooltip" {
                continue;
            }
            return Err(format!("{tag} id={id} не найден в форме 1С"));
        };
        let mut s = String::new();
        compact(&Node::List(body.clone()), &mut s);
        if is_oracle {
            oracle_templates.insert(tag.to_string(), json!(s));
        }
        if is_standard {
            standard_templates.insert(tag.to_string(), json!(s));
        }
        let name_idx = body
            .iter()
            .position(|n| node_str(n) == Some(name))
            .ok_or_else(|| format!("{tag}: не найден слот имени"))?;
        if is_oracle {
            let (class_expected, children_at, nested) = if tag == "PDFDocumentField" {
                (
                    FIELD_CLASS,
                    None,
                    vec![
                        (42, "ContextMenu"),
                        (52, "ExtendedTooltip"),
                        (58, "ViewStatusAddition"),
                        (64, "SelectedItemsActionsPanel"),
                    ],
                )
            } else {
                classification(tag)
            };
            let class_uuid = classes
                .get(id)
                .cloned()
                .unwrap_or_else(|| class_expected.to_string());
            let nested_json: Vec<Value> = nested.iter().map(|(p, t)| json!([p, t])).collect();
            meta.insert(
                tag.to_string(),
                json!({
                    "class_uuid": class_uuid,
                    "name_idx": name_idx,
                    "children_at": children_at,
                    "nested": nested_json,
                }),
            );
        }
    }

    if is_new_layout {
        // ExtendedTooltip платформа не сохраняет как самостоятельный элемент
        // верхнего уровня; его шаблон совпадает с обязательной подсказкой поля.
        if let Some(input_id) = form
            .child("ChildItems")
            .and_then(|ci| ci.children.iter().find(|c| c.local == "InputField"))
            .and_then(|c| c.attr("id"))
            && let Some(input_body) = bodies.get(input_id).and_then(|b| b.get(52))
        {
            let mut s = String::new();
            compact(input_body, &mut s);
            standard_templates.insert("ExtendedTooltip".to_string(), json!(s));
        }
        let tail_len = if is_459 {
            36
        } else if is_450 {
            24
        } else {
            23
        };
        if props.len() < 22 + tail_len {
            return Err(format!(
                "раскладка {layout}: неожиданная длина props формы ({})",
                props.len(),
            ));
        }
        let mut s = String::new();
        compact(&Node::List(props[..22].to_vec()), &mut s);
        standard_templates.insert("FormHead".to_string(), json!(s));
        let tail_start = props
            .len()
            .checked_sub(tail_len)
            .ok_or_else(|| format!("раскладка {layout}: короткий хвост формы"))?;
        let mut s = String::new();
        compact(&Node::List(props[tail_start..].to_vec()), &mut s);
        standard_templates.insert("FormTail".to_string(), json!(s));
    }

    let (oracle_name, meta_name) = if is_851 {
        ("templates_oracle_851.json", "item_meta_851.json")
    } else if is_459 {
        ("templates_oracle_459.json", "item_meta_459.json")
    } else if is_450 {
        ("templates_oracle_450.json", "item_meta_450.json")
    } else {
        ("templates_oracle_449.json", "item_meta_449.json")
    };
    if is_851 || is_459 {
        let templates_path = data_dir.join(if is_851 {
            "templates_851.json"
        } else {
            "templates_459.json"
        });
        let mut text = serde_json::to_string_pretty(&Value::Object(standard_templates))
            .map_err(|e| e.to_string())?;
        text.push('\n');
        std::fs::write(&templates_path, text).map_err(|e| e.to_string())?;
    } else if is_450 {
        let templates_path = data_dir.join("templates_450.json");
        let mut text = serde_json::to_string_pretty(&Value::Object(standard_templates))
            .map_err(|e| e.to_string())?;
        text.push('\n');
        std::fs::write(&templates_path, text).map_err(|e| e.to_string())?;
    } else if is_new_49 {
        // Для 4/49 с 8.3.21+ (Field 59 / PDFDocumentField) штатные шаблоны
        // отличаются от 8.3.20, поэтому снимаем их тем же пробным прогоном.
        let templates_path = data_dir.join("templates_449.json");
        let mut text = serde_json::to_string_pretty(&Value::Object(standard_templates))
            .map_err(|e| e.to_string())?;
        text.push('\n');
        std::fs::write(&templates_path, text).map_err(|e| e.to_string())?;
    }
    let oracle_path = data_dir.join(oracle_name);
    let oracle_count = oracle_templates.len();
    let mut text = serde_json::to_string_pretty(&Value::Object(oracle_templates))
        .map_err(|e| e.to_string())?;
    text.push('\n');
    std::fs::write(&oracle_path, text).map_err(|e| e.to_string())?;
    let meta_path = data_dir.join(meta_name);
    let mut text = serde_json::to_string_pretty(&Value::Object(meta)).map_err(|e| e.to_string())?;
    text.push('\n');
    std::fs::write(&meta_path, text).map_err(|e| e.to_string())?;
    println!(
        "oracle-schema: выучено шаблонов: {} (layout {}) -> {}",
        oracle_count
            + if is_new_layout {
                STANDARD_TYPES.len() + 2
            } else {
                0
            },
        layout,
        data_dir.display()
    );
    Ok(())
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

const WEB_COLORS: &[&str] = &[
    "AliceBlue",
    "AntiqueWhite",
    "Aqua",
    "Aquamarine",
    "Azure",
    "Beige",
    "Bisque",
    "Black",
    "BlanchedAlmond",
    "Blue",
    "BlueViolet",
    "Brown",
    "BurlyWood",
    "CadetBlue",
    "Chartreuse",
    "Chocolate",
    "Coral",
    "CornflowerBlue",
    "Cornsilk",
    "Crimson",
    "Cyan",
    "DarkBlue",
    "DarkCyan",
    "DarkGoldenrod",
    "DarkGray",
    "DarkGreen",
    "DarkKhaki",
    "DarkMagenta",
    "DarkOliveGreen",
    "DarkOrange",
    "DarkOrchid",
    "DarkRed",
    "DarkSalmon",
    "DarkSeaGreen",
    "DarkSlateBlue",
    "DarkSlateGray",
    "DarkTurquoise",
    "DarkViolet",
    "DeepPink",
    "DeepSkyBlue",
    "DimGray",
    "DodgerBlue",
    "Firebrick",
    "FloralWhite",
    "ForestGreen",
    "Fuchsia",
    "Gainsboro",
    "GhostWhite",
    "Gold",
    "Goldenrod",
    "Gray",
    "Green",
    "GreenYellow",
    "Honeydew",
    "HotPink",
    "IndianRed",
    "Indigo",
    "Ivory",
    "Khaki",
    "Lavender",
    "LavenderBlush",
    "LawnGreen",
    "LemonChiffon",
    "LightBlue",
    "LightCoral",
    "LightCyan",
    "LightGoldenrodYellow",
    "LightGray",
    "LightGreen",
    "LightPink",
    "LightSalmon",
    "LightSeaGreen",
    "LightSkyBlue",
    "LightSlateGray",
    "LightSteelBlue",
    "LightYellow",
    "Lime",
    "LimeGreen",
    "Linen",
    "Magenta",
    "Maroon",
    "MediumAquamarine",
    "MediumBlue",
    "MediumOrchid",
    "MediumPurple",
    "MediumSeaGreen",
    "MediumSlateBlue",
    "MediumSpringGreen",
    "MediumTurquoise",
    "MediumVioletRed",
    "MidnightBlue",
    "MintCream",
    "MistyRose",
    "Moccasin",
    "NavajoWhite",
    "Navy",
    "OldLace",
    "Olive",
    "OliveDrab",
    "Orange",
    "OrangeRed",
    "Orchid",
    "PaleGoldenrod",
    "PaleGreen",
    "PaleTurquoise",
    "PaleVioletRed",
    "PapayaWhip",
    "PeachPuff",
    "Peru",
    "Pink",
    "Plum",
    "PowderBlue",
    "Purple",
    "Red",
    "RosyBrown",
    "RoyalBlue",
    "SaddleBrown",
    "Salmon",
    "SandyBrown",
    "SeaGreen",
    "SeaShell",
    "Sienna",
    "Silver",
    "SkyBlue",
    "SlateBlue",
    "SlateGray",
    "Snow",
    "SpringGreen",
    "SteelBlue",
    "Tan",
    "Teal",
    "Thistle",
    "Tomato",
    "Turquoise",
    "Violet",
    "Wheat",
    "White",
    "WhiteSmoke",
    "Yellow",
    "YellowGreen",
];

const WIN_COLORS: &[&str] = &[
    "ButtonDarkShadow",
    "ButtonText",
    "DisabledText",
    "MenuBar",
    "ScrollBar",
];

const COLOR_STYLES: &[&str] = &[
    "AccentColor",
    "ActivityColor",
    "AuxiliaryNavigationColor",
    "BorderColor",
    "ButtonBackColor",
    "ButtonBorderColor",
    "ButtonTextColor",
    "FieldAlternativeBackColor",
    "FieldBackColor",
    "FieldSelectionBackColor",
    "FieldTextColor",
    "FormBackColor",
    "FormTextColor",
    "ImportantColor",
    "NavigationColor",
    "NegativeTextColor",
    "ReportGroup1BackColor",
    "ReportGroup2BackColor",
    "ReportHeaderBackColor",
    "ReportLineColor",
    "SpecialTextColor",
    "TableHeaderBackColor",
    "TableHeaderTextColor",
    "ToolTipBackColor",
    "ToolTipTextColor",
];

const FONT_STYLES: &[&str] = &[
    "ExtraLargeTextFont",
    "LargeTextFont",
    "NormalTextFont",
    "SmallTextFont",
    "TextFont",
];

const EVENT_NAMES: &[&str] = &[
    "AdditionalDetailProcessing",
    "AfterDeleteRow",
    "AfterWrite",
    "AfterWriteAtServer",
    "AutoComplete",
    "BeforeAddRow",
    "BeforeClose",
    "BeforeCollapse",
    "BeforeCreate",
    "BeforeDelete",
    "BeforeDeleteRow",
    "BeforeEditEnd",
    "BeforeExpand",
    "BeforeLoadDataFromSettingsAtServer",
    "BeforeLoadUserSettingsAtServer",
    "BeforeLoadVariantAtServer",
    "BeforePrint",
    "BeforeRowChange",
    "BeforeStartEdit",
    "BeforeStartQuickEdit",
    "BeforeWrite",
    "BeforeWriteAtServer",
    "ChoiceProcessing",
    "Clearing",
    "Click",
    "CommandGenerateProcessing",
    "Creating",
    "DetailProcessing",
    "DocumentComplete",
    "Drag",
    "DragCheck",
    "DragEnd",
    "DragStart",
    "EditTextChange",
    "ExternalEvent",
    "FillCheckProcessingAtServer",
    "MultipleValueOpening",
    "MultipleValuesDelete",
    "NavigationProcessing",
    "NewWriteProcessing",
    "NotificationProcessing",
    "OnActivate",
    "OnActivateCell",
    "OnActivateDate",
    "OnActivateField",
    "OnActivateRow",
    "OnChange",
    "OnChangeAreaContent",
    "OnClick",
    "OnClose",
    "OnCreateAtServer",
    "OnCurrentPageChange",
    "OnCurrentParentChange",
    "OnCurrentRepresentationPeriodChange",
    "OnEditEnd",
    "OnGetDataAtServer",
    "OnLoadDataFromSettingsAtServer",
    "OnLoadUserSettingsAtServer",
    "OnLoadVariantAtServer",
    "OnOpen",
    "OnPeriodOutput",
    "OnReadAtServer",
    "OnReopen",
    "OnSaveDataInSettingsAtServer",
    "OnSaveUserSettingsAtServer",
    "OnSaveVariantAtServer",
    "OnStartEdit",
    "OnUpdateUserSettingSetAtServer",
    "OnWriteAtServer",
    "Opening",
    "RefreshRequestProcessing",
    "Selection",
    "StartChoice",
    "StartListChoice",
    "TextEditEnd",
    "Tuning",
    "URLGetProcessing",
    "URLListGetProcessing",
    "URLProcessing",
    "ValueChoice",
];

fn complex_variants(pn: &str, tl: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let push = |out: &mut Vec<(String, String)>, value: &str, inner: String| {
        out.push((value.to_string(), inner));
    };
    match tl {
        "Color" => {
            for v in ["#FCFCFC", "#FF0000"] {
                push(&mut out, v, format!("<{pn}>{v}</{pn}>"));
            }
        }
        "Font" => {
            for (label, attrs) in [
                (
                    "styleItem",
                    r#"ref="style:NormalTextFont" bold="true" italic="false" underline="false" strikeout="false" kind="StyleItem""#,
                ),
                (
                    "abs_base",
                    r#"faceName="Arial" height="10" bold="false" italic="false" underline="false" strikeout="false" kind="Absolute" scale="100""#,
                ),
                ("auto_bold", r#"bold="true" kind="AutoFont""#),
            ] {
                push(&mut out, label, format!("<{pn} {attrs}/>"));
            }
        }
        "Picture" => {
            for name in ["SwitchActivity", "Print"] {
                push(
                    &mut out,
                    name,
                    format!(
                        "<{pn}><xr:Ref>StdPicture.{name}</xr:Ref><xr:LoadTransparent>true</xr:LoadTransparent></{pn}>"
                    ),
                );
            }
        }
        "ShortCutType" => {
            for v in ["F5", "Ctrl+S"] {
                push(&mut out, v, format!("<{pn}>{v}</{pn}>"));
            }
        }
        "Border" => {
            for (label, width, style) in [("single", 1, "Single"), ("double", 1, "Double")] {
                push(
                    &mut out,
                    label,
                    format!(
                        "<{pn} width=\"{width}\"><v8ui:style xsi:type=\"v8ui:ControlBorderType\">{style}</v8ui:style></{pn}>"
                    ),
                );
            }
        }
        "UseOutput" => {
            for v in ["Auto", "Disable", "Enable"] {
                push(&mut out, v, format!("<{pn}>{v}</{pn}>"));
            }
        }
        "SpreadSheetDocumentScrollBarUse" => {
            for v in ["true", "false", "DontUse", "UseAlways"] {
                push(&mut out, v, format!("<{pn}>{v}</{pn}>"));
            }
        }
        "SpreadsheetDocumentPointerType" => {
            for v in ["Special", "Regular"] {
                push(&mut out, v, format!("<{pn}>{v}</{pn}>"));
            }
        }
        "DataCompositionSettingsViewMode" => {
            for v in ["All", "QuickAccess"] {
                push(&mut out, v, format!("<{pn}>{v}</{pn}>"));
            }
        }
        "FormattedStringType" => {
            let lstr = r#"<v8:item><v8:lang>ru</v8:lang><v8:content>Test</v8:content></v8:item>"#;
            for (label, attr) in [
                ("plain", ""),
                ("formatted_false", " formatted=\"false\""),
                ("formatted_true", " formatted=\"true\""),
            ] {
                push(&mut out, label, format!("<{pn}{attr}>{lstr}</{pn}>"));
            }
        }
        "LocalStringType" => {
            push(
                &mut out,
                "Test",
                format!(
                    "<{pn}><v8:item><v8:lang>ru</v8:lang><v8:content>Test</v8:content></v8:item></{pn}>"
                ),
            );
        }
        "TypeDescription" => {
            for (label, inner) in [
                (
                    "str",
                    "<v8:Type>xs:string</v8:Type><v8:StringQualifiers><v8:Length>0</v8:Length><v8:AllowedLength>Variable</v8:AllowedLength></v8:StringQualifiers>",
                ),
                (
                    "str10",
                    "<v8:Type>xs:string</v8:Type><v8:StringQualifiers><v8:Length>10</v8:Length><v8:AllowedLength>Fixed</v8:AllowedLength></v8:StringQualifiers>",
                ),
                (
                    "num",
                    "<v8:Type>xs:decimal</v8:Type><v8:NumberQualifiers><v8:Digits>10</v8:Digits><v8:FractionDigits>2</v8:FractionDigits><v8:AllowedSign>Any</v8:AllowedSign></v8:NumberQualifiers>",
                ),
                ("typedef", "<v8:Type>v8:TypeDescription</v8:Type>"),
            ] {
                push(&mut out, label, format!("<{pn}>{inner}</{pn}>"));
            }
        }
        "dateTime" => {
            for v in ["2020-01-02T03:04:05", "2021-12-31T23:59:58"] {
                push(&mut out, v, format!("<{pn}>{v}</{pn}>"));
            }
        }
        "ValueList" => {
            push(
                &mut out,
                "one",
                format!(
                    "<{pn}><xr:Item><xr:Presentation/><xr:CheckState>0</xr:CheckState><xr:Value xsi:type=\"FormChoiceListDesTimeValue\"><Presentation/><Value xsi:type=\"xs:string\">Test</Value></xr:Value></xr:Item></{pn}>"
                ),
            );
        }
        "ChoiceParameters" => {
            push(
                &mut out,
                "bool_t",
                format!(
                    "<{pn}><app:item name=\"Test\"><app:value xsi:type=\"FormChoiceListDesTimeValue\"><Presentation/><Value xsi:type=\"xs:boolean\">true</Value></app:value></app:item></{pn}>"
                ),
            );
        }
        "ChoiceParameterLinks" => {
            push(
                &mut out,
                "one",
                format!(
                    "<{pn}><xr:Link><xr:Name>Test</xr:Name><xr:DataPath xsi:type=\"xs:string\">Объект</xr:DataPath><xr:ValueChange>Clear</xr:ValueChange></xr:Link></{pn}>"
                ),
            );
        }
        "TypeLink" => {
            push(
                &mut out,
                "one",
                format!(
                    "<{pn}><xr:DataPath>Объект</xr:DataPath><xr:LinkItem>0</xr:LinkItem></{pn}>"
                ),
            );
        }
        "MDObjectRef" => {
            push(&mut out, "empty", format!("<{pn}/>"));
            push(
                &mut out,
                "uuid",
                format!("<{pn}>3732d6f9-2be1-4d1f-b6af-e6f41c153dcb</{pn}>"),
            );
        }
        "LFEDataPath" => {
            push(&mut out, "Объект", format!("<{pn}>Объект</{pn}>"));
        }
        "CommandsContent" => {
            push(
                &mut out,
                "excl",
                format!("<{pn}><ExcludedCommand>Add</ExcludedCommand></{pn}>"),
            );
        }
        "AdjustableBoolean" => {
            for v in ["false", "true"] {
                push(
                    &mut out,
                    v,
                    format!("<{pn}><xr:Common>{v}</xr:Common></{pn}>"),
                );
            }
        }
        "CommandSourceName" => {
            push(&mut out, "form", format!("<{pn}>Form</{pn}>"));
        }
        "string" if pn != "CommandName" => {
            push(&mut out, "Test", format!("<{pn}>Test</{pn}>"));
        }
        "?" if matches!(pn, "MaxValue" | "MinValue") => {
            push(
                &mut out,
                "10",
                format!("<{pn} xsi:type=\"xs:decimal\">10</{pn}>"),
            );
        }
        "?" if pn == "RowFilter" => {
            push(&mut out, "", format!("<{pn} xsi:nil=\"true\"/>"));
        }
        "?" if pn == "AssociatedTableElementId" => {
            push(
                &mut out,
                "T",
                format!(
                    "<{pn} xsi:type=\"xs:string\">T</{pn}><ChildItems><Table name=\"T\" id=\"200\"/></ChildItems>"
                ),
            );
        }
        _ => {}
    }
    out
}

fn emit_props_all(dir: &Path, catalog_path: &Path) -> Result<(), String> {
    let catalog: Value = serde_json::from_str(&read_text(catalog_path)?)
        .map_err(|e| format!("{}: {e}", catalog_path.display()))?;
    let value_types = catalog
        .get("value_types")
        .and_then(Value::as_object)
        .ok_or("каталог: нет value_types")?;
    let obj_types = catalog
        .get("object_types")
        .and_then(Value::as_object)
        .ok_or("каталог: нет object_types")?;
    for ctx in PROBE_CTX_TYPES {
        let Some(props) = obj_types
            .get(*ctx)
            .and_then(|o| o.get("properties"))
            .and_then(Value::as_object)
        else {
            continue;
        };
        let mut variants: Vec<(String, String, String, bool)> = Vec::new();
        for (pn, p) in props {
            // В XDTO-модели присутствует синтетический дубль DisplayImportance1,
            // который платформа игнорирует; реальное свойство — XML-атрибут DisplayImportance.
            if pn == "DisplayImportance1" {
                continue;
            }
            if pn == "CommandSet"
                && !matches!(
                    *ctx,
                    "SpreadSheetDocumentField"
                        | "FormattedDocumentField"
                        | "InputField"
                        | "LabelField"
                        | "CheckBoxField"
                        | "PictureField"
                        | "TextDocumentField"
                        | "CalendarField"
                        | "ChartField"
                        | "DendrogramField"
                        | "GanttChartField"
                        | "GeographicalSchemaField"
                        | "GraphicalSchemaField"
                        | "HTMLDocumentField"
                        | "PeriodField"
                        | "PlannerField"
                        | "ProgressBarField"
                        | "RadioButtonField"
                        | "TrackBarField"
                )
            {
                continue;
            }
            if matches!(
                pn.as_str(),
                "ChildItems"
                    | "ContextMenu"
                    | "ExtendedTooltip"
                    | "AutoCommandBar"
                    | "AdditionSource"
                    | "FunctionalOptions"
                    | "ContentType"
                    | "Save"
                    | "UseAlways"
                    | "Columns"
                    | "Settings"
                    | "Parameter"
                    | "Source"
                    | "PredefinedChildItems"
                    | "Table"
                    | "RowActionsPanel"
                    | "SelectedItemsActionsPanel"
            ) {
                continue;
            }
            let Some(typ) = p.get("type").and_then(Value::as_str) else {
                for (val, inner) in complex_variants(pn, "?") {
                    variants.push((pn.clone(), val, inner, false));
                }
                continue;
            };
            let tl = typ.rsplit(':').next().unwrap_or(typ);
            let is_attr = p.get("form").and_then(Value::as_str) == Some("Attribute");
            if is_attr {
                if pn != "DisplayImportance" {
                    continue;
                }
                if let Some(en) = value_types
                    .get("DisplayImportance")
                    .and_then(|v| v.get("enumerations"))
                    .and_then(Value::as_array)
                {
                    for v in en {
                        if let Some(vs) = v.as_str() {
                            variants.push((
                                pn.clone(),
                                vs.to_string(),
                                format!("{pn}=\"{}\"", xml_escape(vs)),
                                true,
                            ));
                        }
                    }
                }
                continue;
            }
            if tl == "boolean" {
                for v in ["true", "false"] {
                    variants.push((
                        pn.clone(),
                        v.to_string(),
                        format!("<{pn}>{v}</{pn}>"),
                        false,
                    ));
                }
            } else if tl == "decimal" {
                for v in ["1", "13"] {
                    variants.push((
                        pn.clone(),
                        v.to_string(),
                        format!("<{pn}>{v}</{pn}>"),
                        false,
                    ));
                }
            } else if let Some(en) = value_types
                .get(tl)
                .and_then(|v| v.get("enumerations"))
                .and_then(Value::as_array)
            {
                for v in en {
                    if let Some(vs) = v.as_str() {
                        // 8.5.4 XML-загрузчик отвергает ShowAlways для Table.RowActionsShowType
                        // (каталог XDTO содержит значение, но вся форма не загружается).
                        if *ctx == "Table" && pn == "RowActionsShowType" && vs == "ShowAlways" {
                            continue;
                        }
                        variants.push((
                            pn.clone(),
                            vs.to_string(),
                            format!("<{pn}>{}</{pn}>", xml_escape(vs)),
                            false,
                        ));
                    }
                }
            } else {
                for (val, inner) in complex_variants(pn, tl) {
                    let inner = if pn == "CommandSet" {
                        match *ctx {
                            "SpreadSheetDocumentField" => inner.replace(
                                "<ExcludedCommand>Add</ExcludedCommand>",
                                "<ExcludedCommand>Bold</ExcludedCommand>",
                            ),
                            "FormattedDocumentField" => inner.replace(
                                "<ExcludedCommand>Add</ExcludedCommand>",
                                "<ExcludedCommand>AlignCenter</ExcludedCommand>",
                            ),
                            _ => inner.replace(
                                "<ExcludedCommand>Add</ExcludedCommand>",
                                "<ExcludedCommand>CancelEdit</ExcludedCommand>",
                            ),
                        }
                    } else {
                        inner
                    };
                    variants.push((pn.clone(), val, inner, false));
                }
            }
        }
        for ev in EVENT_NAMES {
            variants.push((
                "Events".to_string(),
                (*ev).to_string(),
                format!("<Events><Event name=\"{ev}\">H</Event></Events>"),
                false,
            ));
        }
        let d = dir.join(ctx);
        let mut elements = vec![format!(r#"<{ctx} name="Base" id="1000"/>"#)];
        let mut manifest = Vec::new();
        for (i, (prop, value, inner, is_attr)) in variants.iter().enumerate() {
            let name = format!("V{i:04}");
            let id = (1001 + i).to_string();
            if *is_attr {
                elements.push(format!(r#"<{ctx} name="{name}" id="{id}" {inner}/>"#));
            } else {
                elements.push(format!(r#"<{ctx} name="{name}" id="{id}">{inner}</{ctx}>"#));
            }
            manifest.push(json!({
                "id": id,
                "name": name,
                "prop": prop,
                "value": value,
                "kind": if *is_attr { "attr" } else { "elem" },
            }));
        }
        write_with_bom(&d.join("ProbeAll.xml"), ROOT_XML)?;
        let base = d.join("ProbeAll");
        write_with_bom(&base.join("Forms/Форма.xml"), FORM_DESC)?;
        write_with_bom(
            &base.join("Forms/Форма/Ext/Form.xml"),
            &form_xml(&elements.join("\n")),
        )?;
        std::fs::create_dir_all(base.join("Forms/Форма/Ext/Form"))
            .map_err(|e| format!("{}: {e}", d.display()))?;
        std::fs::write(base.join("Forms/Форма/Ext/Form/Module.bsl"), "")
            .map_err(|e| format!("{}: {e}", d.display()))?;
        std::fs::create_dir_all(base.join("Ext")).map_err(|e| format!("{}: {e}", d.display()))?;
        std::fs::write(base.join("Ext/ObjectModule.bsl"), "")
            .map_err(|e| format!("{}: {e}", d.display()))?;
        let mut text = serde_json::to_string_pretty(&json!({
            "ctx": ctx,
            "variants": manifest
        }))
        .map_err(|e| e.to_string())?;
        text.push('\n');
        std::fs::write(d.join("manifest.json"), text).map_err(|e| e.to_string())?;
    }
    let events_xml = format!(
        "<Events>\n{}\n</Events>",
        EVENT_NAMES
            .iter()
            .map(|n| format!("<Event name=\"{n}\">H_{n}</Event>"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    let mut fe_form = form_xml(r#"<InputField name="Base" id="1000"/>"#);
    fe_form = fe_form.replace(
        "<Events><Event name=\"OnCreateAtServer\">ПриСозданииНаСервере</Event></Events>",
        &events_xml,
    );
    let fe = dir.join("FormEvents");
    write_with_bom(&fe.join("ProbeAll.xml"), ROOT_XML)?;
    write_with_bom(&fe.join("ProbeAll/Forms/Форма.xml"), FORM_DESC)?;
    write_with_bom(&fe.join("ProbeAll/Forms/Форма/Ext/Form.xml"), &fe_form)?;
    std::fs::create_dir_all(fe.join("ProbeAll/Forms/Форма/Ext/Form"))
        .map_err(|e| format!("{}: {e}", fe.display()))?;
    std::fs::write(fe.join("ProbeAll/Forms/Форма/Ext/Form/Module.bsl"), "")
        .map_err(|e| format!("{}: {e}", fe.display()))?;
    std::fs::create_dir_all(fe.join("ProbeAll/Ext"))
        .map_err(|e| format!("{}: {e}", fe.display()))?;
    std::fs::write(fe.join("ProbeAll/Ext/ObjectModule.bsl"), "")
        .map_err(|e| format!("{}: {e}", fe.display()))?;
    if let Some(form_props) = obj_types
        .get("Form")
        .and_then(|o| o.get("properties"))
        .and_then(Value::as_object)
    {
        let skip = [
            "Attributes",
            "AutoCommandBar",
            "ChildItems",
            "CommandInterface",
            "Commands",
            "ContextMenu",
            "Events",
            "ExtendedTooltip",
            "Parameters",
            "SearchControlAddition",
            "SearchStringAddition",
            "ViewStatusAddition",
            "CustomSettingsFolder",
            "GroupList",
            "version",
        ];
        let mut fvars: Vec<(String, String, String)> = Vec::new();
        for (pn, p) in form_props {
            if skip.contains(&pn.as_str()) {
                continue;
            }
            let typ = p.get("type").and_then(Value::as_str).unwrap_or("");
            let tl = typ.rsplit(':').next().unwrap_or(typ);
            let mut add = |val: &str, inner: String| {
                fvars.push((pn.clone(), val.to_string(), inner));
            };
            if tl == "boolean" {
                for v in ["true", "false"] {
                    add(v, format!("<{pn}>{v}</{pn}>"));
                }
            } else if tl == "decimal" {
                for v in ["1", "13"] {
                    add(v, format!("<{pn}>{v}</{pn}>"));
                }
            } else if let Some(en) = value_types
                .get(tl)
                .and_then(|v| v.get("enumerations"))
                .and_then(Value::as_array)
            {
                for v in en {
                    if let Some(vs) = v.as_str() {
                        add(vs, format!("<{pn}>{}</{pn}>", xml_escape(vs)));
                    }
                }
            } else if tl == "LocalStringType" {
                add(
                    "Test",
                    format!(
                        "<{pn}><v8:item><v8:lang>ru</v8:lang><v8:content>Test</v8:content></v8:item></{pn}>"
                    ),
                );
            } else if tl == "LFEDataPath" {
                add("Объект", format!("<{pn}>Объект</{pn}>"));
            } else if tl == "MDObjectRef" {
                add("empty", format!("<{pn}/>"));
                add(
                    "uuid",
                    format!("<{pn}>c6df0466-672c-4597-81dc-9d74b5768eee</{pn}>"),
                );
            } else if tl == "ValueList" {
                add(
                    "one",
                    format!(
                        "<{pn}><xr:Item><xr:Presentation/><xr:CheckState>0</xr:CheckState><xr:Value xsi:type=\"xs:string\">Test</xr:Value></xr:Item></{pn}>"
                    ),
                );
            } else if tl == "CommandsContent" {
                add(
                    "Abort",
                    format!("<{pn}><ExcludedCommand>Abort</ExcludedCommand></{pn}>"),
                );
            } else if pn == "BaseForm" {
                add(
                    "nested",
                    format!("<{pn}><AutoTitle>false</AutoTitle></{pn}>"),
                );
            } else {
                let extra: &[&str] = match pn.as_str() {
                    "AutoShowState" => &["Auto", "DontShow"],
                    "AutoTime" => &["CurrentOrLast"],
                    "ReportResultViewMode" => &["Auto", "Compact"],
                    "UseForFoldersAndItems" => &["Items", "Folders"],
                    "UsePostingMode" => &["Auto"],
                    "ViewModeApplicationOnSetReportResult" => &["Auto"],
                    _ => &[],
                };
                for v in extra {
                    add(v, format!("<{pn}>{}</{pn}>", xml_escape(v)));
                }
            }
        }
        let fp = dir.join("FormProps");
        let forms_root = fp.join("ProbeAll");
        let total = 1 + fvars.len();
        let mut names = Vec::new();
        for i in 0..total {
            names.push(format!("F{i:04}"));
        }
        let child_forms = names
            .iter()
            .map(|n| format!("<Form>{n}</Form>"))
            .collect::<Vec<_>>()
            .join("");
        let root_text = ROOT_XML
            .replace("<Form>Форма</Form>", &child_forms)
            .replace(
                "ExternalDataProcessor.ProbeAll.Form.Форма",
                &format!("ExternalDataProcessor.ProbeAll.Form.{}", names[0]),
            );
        write_with_bom(&fp.join("ProbeAll.xml"), &root_text)?;
        std::fs::create_dir_all(forms_root.join("Ext"))
            .map_err(|e| format!("{}: {e}", fp.display()))?;
        std::fs::write(forms_root.join("Ext/ObjectModule.bsl"), "")
            .map_err(|e| format!("{}: {e}", fp.display()))?;
        let mut fman = vec![json!({
            "uuid": "55555555-5555-4555-8555-000000000001",
            "name": names[0],
            "prop": "",
            "value": "",
        })];
        for i in 1..total {
            let (prop, value, inner) = &fvars[i - 1];
            fman.push(json!({
                "uuid": format!("55555555-5555-4555-8555-{:012}", i + 1),
                "name": names[i],
                "prop": prop,
                "value": value,
                "inner": inner,
            }));
        }
        for i in 0..total {
            let name = &names[i];
            let uuid = format!("55555555-5555-4555-8555-{:012}", i + 1);
            let desc = FORM_DESC
                .replace("<Name>Форма</Name>", &format!("<Name>{name}</Name>"))
                .replace("55555555-5555-4555-8555-555555555555", &uuid);
            write_with_bom(&forms_root.join(format!("Forms/{name}.xml")), &desc)?;
            let mut fx = form_xml("");
            if i > 0 {
                let (prop, _, inner) = &fvars[i - 1];
                if prop == "BaseForm" {
                    fx = fx.replace("</Form>", &format!("{inner}\n</Form>"));
                } else {
                    fx = fx.replace("<ChildItems>", &format!("{inner}\n<ChildItems>"));
                }
            }
            let fdir = forms_root.join(format!("Forms/{name}/Ext"));
            write_with_bom(&fdir.join("Form.xml"), &fx)?;
            std::fs::create_dir_all(fdir.join("Form"))
                .map_err(|e| format!("{}: {e}", fp.display()))?;
            std::fs::write(fdir.join("Form/Module.bsl"), "")
                .map_err(|e| format!("{}: {e}", fp.display()))?;
        }
        let mut text =
            serde_json::to_string_pretty(&json!({"forms": fman})).map_err(|e| e.to_string())?;
        text.push('\n');
        std::fs::write(fp.join("manifest.json"), text).map_err(|e| e.to_string())?;
    }
    println!("oracle-schema: пробные формы свойств: {}", dir.display());
    Ok(())
}

fn node_diff(a: &Node, b: &Node, path: &mut Vec<usize>, out: &mut Vec<(Vec<usize>, String)>) {
    match (a, b) {
        (Node::List(x), Node::List(y)) if x.len() == y.len() => {
            for (i, (u, v)) in x.iter().zip(y.iter()).enumerate() {
                if u != v {
                    path.push(i);
                    node_diff(u, v, path, out);
                    path.pop();
                }
            }
        }
        _ => {
            if a != b {
                let mut s = String::new();
                compact(b, &mut s);
                out.push((path.clone(), s));
            }
        }
    }
}

const EXTRA_ENUMS: &[&str] = &[
    "UseOutput",
    "SpreadSheetDocumentScrollBarUse",
    "SpreadsheetDocumentPointerType",
    "DataCompositionSettingsViewMode",
];

fn complex_codec(tl: &str) -> Option<&'static str> {
    match tl {
        "Color" => Some("color"),
        "Font" => Some("font"),
        "Picture" => Some("picture"),
        "ShortCutType" => Some("shortcut"),
        "Border" => Some("border"),
        "FormattedStringType" => Some("formatted_string"),
        "TypeDescription" => Some("type_desc"),
        "dateTime" => Some("datetime"),
        "ValueList" => Some("choice_list"),
        "ChoiceParameters" => Some("choice_params"),
        "ChoiceParameterLinks" => Some("choice_param_links"),
        "CommandsContent" => Some("command_set"),
        "TypeLink" => Some("type_link"),
        "MDObjectRef" => Some("mdref"),
        "LFEDataPath" => Some("lfe_path"),
        "CommandSourceName" => Some("command_source"),
        "string" => Some("str"),
        _ => None,
    }
}

fn common_prefix(paths: &[Vec<usize>]) -> Vec<usize> {
    let Some(first) = paths.first() else {
        return Vec::new();
    };
    let mut len = first.len();
    for p in paths.iter().skip(1) {
        let common = first
            .iter()
            .zip(p.iter())
            .take_while(|(a, b)| a == b)
            .count();
        len = len.min(common);
    }
    first[..len].to_vec()
}

fn find_insert_at(base: &[Node], body: &[Node], _name_idx: usize) -> Option<usize> {
    if body.len() != base.len() + 1 {
        return None;
    }
    let is_roles = |n: &Node| -> bool {
        let Some(l) = n.as_list() else {
            return false;
        };
        if l.len() != 2 || !matches!(&l[0], Node::Atom(s) if s == "0") {
            return false;
        }
        let Some(inner) = l[1].as_list() else {
            return false;
        };
        inner.len() == 3
            && inner[1]
                .as_list()
                .and_then(|v| v.first())
                .is_some_and(|v| matches!(v, Node::Str(s) if s == "B"))
    };
    for k in 1..base.len() {
        if !matches!(&base[k - 1], Node::Atom(s) if s == "0")
            || !matches!(&body[k - 1], Node::Atom(s) if s == "1")
            || !is_roles(&body[k])
        {
            continue;
        }
        let mut ok = true;
        for i in 0..k - 1 {
            if i == 1 {
                continue;
            }
            if base[i] != body[i] {
                ok = false;
                break;
            }
        }
        if ok {
            return Some(k);
        }
    }
    None
}

fn learn_props(dir: &Path, catalog_path: &Path, data_dir: &Path) -> Result<(), String> {
    let catalog: Value = serde_json::from_str(&read_text(catalog_path)?)
        .map_err(|e| format!("{}: {e}", catalog_path.display()))?;
    let value_types = catalog
        .get("value_types")
        .and_then(Value::as_object)
        .ok_or("каталог: нет value_types")?;
    let obj_types = catalog
        .get("object_types")
        .and_then(Value::as_object)
        .ok_or("каталог: нет object_types")?;
    let mut contexts = Map::new();
    let mut events_map: BTreeMap<String, String> = BTreeMap::new();
    for ctx in PROBE_CTX_TYPES {
        let d = dir.join(ctx);
        if !d.join("out.epf").exists() || !d.join("manifest.json").exists() {
            continue;
        }
        let Some(cat_props) = obj_types
            .get(*ctx)
            .and_then(|o| o.get("properties"))
            .and_then(Value::as_object)
        else {
            continue;
        };
        let manifest: Value = serde_json::from_str(&read_text(&d.join("manifest.json"))?)
            .map_err(|e| e.to_string())?;
        let epf = container::read_epf(&d.join("out.epf"))?;
        let form0_entry = epf
            .iter()
            .find(|e| e.name.ends_with(".0") && e.data.starts_with(&[0xef, 0xbb, 0xbf, b'{', b'4']))
            .ok_or_else(|| format!("{ctx}: в out.epf нет формы"))?;
        let form0 =
            brace::parse(std::str::from_utf8(&form0_entry.data).map_err(|e| e.to_string())?)?;
        let mut items = BTreeMap::new();
        collect_items(&form0, &mut items);
        let Some(base) = items.get("1000") else {
            continue;
        };
        let base_node = Node::List(base.clone());
        let name_idx = base
            .iter()
            .position(|n| node_str(n) == Some("Base"))
            .unwrap_or(6);
        let mut ignore = vec![1usize, name_idx];
        if *ctx == "PDFDocumentField" {
            ignore.extend([42, 52, 58, 64]);
        } else if ctx.ends_with("Decoration") || *ctx == "Decoration" {
            ignore.extend([20, 26]);
        } else if matches!(
            *ctx,
            "UsualGroup"
                | "Pages"
                | "Page"
                | "Popup"
                | "ButtonGroup"
                | "ColumnGroup"
                | "CommandBar"
                | "AutoCommandBar"
                | "ContextMenu"
        ) {
            ignore.push(25);
            ignore.push(21);
        } else if ctx.ends_with("Addition") || *ctx == "Addition" {
            ignore.extend([15, 17]);
        } else if *ctx == "Button" {
            ignore.push(32);
        } else if *ctx == "Table" {
            ignore.extend([58, 60, 73, 78, 80, 82, 61, 107, 113, 124, 126]);
        } else {
            ignore.extend([42, 52, 63]);
        }

        type Changes = Vec<(Vec<usize>, String)>;
        let mut by_prop: BTreeMap<(String, String), BTreeMap<String, Changes>> = BTreeMap::new();
        let mut bag_prop: BagProp = BTreeMap::new();
        let mut roles_insert: BTreeMap<String, usize> = BTreeMap::new();
        for v in manifest["variants"].as_array().into_iter().flatten() {
            let Some(id) = v.get("id").and_then(Value::as_str) else {
                continue;
            };
            let Some(body) = items.get(id) else {
                continue;
            };
            let prop = v
                .get("prop")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let value = v
                .get("value")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let kind = v
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("elem")
                .to_string();
            let mut changes = Vec::new();
            let diff_body = if prop == "AssociatedTableElementId" && body.len() == base.len() + 2 {
                let mut b = body.clone();
                b.drain(22..24);
                b
            } else {
                body.clone()
            };
            node_diff(
                &base_node,
                &Node::List(diff_body),
                &mut Vec::new(),
                &mut changes,
            );
            let is_roles = cat_props
                .get(&prop)
                .and_then(|p| p.get("type"))
                .and_then(Value::as_str)
                .is_some_and(|t| t.ends_with("AdjustableBoolean"));
            if is_roles
                && body.len() == base.len() + 1
                && let Some(k) = find_insert_at(base, body, name_idx)
            {
                roles_insert.insert(prop.clone(), k);
                continue;
            }
            // Свойства-элементы "мешка" Table меняют длину тела: платформа вставляет
            // пары (ключ, значение) после позиции 54. Извлекаем их из нового тела.
            if changes.iter().any(|(p, _)| p.is_empty()) && base.len() > 54 && body.len() > 54 {
                let base_count = base[54].clone();
                if matches!(base_count, Node::Atom(ref s) if s == "0") {
                    let k = match &body[54] {
                        Node::Atom(s) => s.parse::<usize>().ok(),
                        _ => None,
                    };
                    if let Some(k) = k
                        && k > 0
                        && body.len() == base.len() + 2 * k
                    {
                        let mut pairs = Vec::new();
                        for i in 0..k {
                            let mut key = String::new();
                            compact(&body[55 + 2 * i], &mut key);
                            let key = key.trim_matches('"').to_string();
                            let mut val = String::new();
                            compact(&body[55 + 2 * i + 1], &mut val);
                            pairs.push((key, val));
                        }
                        bag_prop
                            .entry((prop.clone(), kind.clone()))
                            .or_default()
                            .insert(value.clone(), pairs);
                        continue;
                    }
                }
            }
            changes.retain(|(p, _)| !p.first().is_some_and(|x| ignore.contains(x)));
            by_prop
                .entry((prop, kind))
                .or_default()
                .insert(value, changes);
        }
        let mut outctx = Map::new();
        for ((prop, kind), vals) in bag_prop {
            let typ = cat_props
                .get(&prop)
                .and_then(|p| p.get("type"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let mut bag = Map::new();
            for (value, pairs) in vals {
                bag.insert(
                    value,
                    Value::Array(pairs.into_iter().map(|(k, v)| json!([k, v])).collect()),
                );
            }
            let mut entry = Map::new();
            entry.insert("kind".into(), json!(kind));
            entry.insert("catalog_type".into(), json!(typ));
            entry.insert("codec".into(), json!("bag"));
            entry.insert("bag".into(), Value::Object(bag));
            outctx.insert(prop, Value::Object(entry));
        }
        for (prop, insert_at) in roles_insert {
            let typ = cat_props
                .get(&prop)
                .and_then(|p| p.get("type"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let mut entry = Map::new();
            entry.insert("kind".into(), json!("elem"));
            entry.insert("catalog_type".into(), json!(typ));
            entry.insert("codec".into(), json!("roles"));
            entry.insert("insert_at".into(), json!(insert_at));
            outctx.insert(prop, Value::Object(entry));
        }
        for ((prop, kind), vals) in by_prop {
            let typ = cat_props
                .get(&prop)
                .and_then(|p| p.get("type"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let tl = typ.rsplit(':').next().unwrap_or(&typ);
            let allpaths: Vec<Vec<usize>> = {
                let mut set = std::collections::BTreeSet::new();
                for changes in vals.values() {
                    for (p, _) in changes {
                        set.insert(p.clone());
                    }
                }
                set.into_iter().collect()
            };
            let mut entry = Map::new();
            entry.insert("kind".into(), json!(kind));
            entry.insert("catalog_type".into(), json!(typ));
            let mut handled = false;
            if prop == "Events" {
                let mut event_data = Map::new();
                for (value, changes) in &vals {
                    for (path, raw) in changes {
                        if let Ok(node) = brace::parse(raw)
                            && let Some(list) = node.as_list()
                            && let Some(guid) = list
                                .get(1)
                                .and_then(node_atom)
                                .filter(|s| s.len() == 36 && s.contains('-'))
                        {
                            let mut obj = Map::new();
                            obj.insert("path".into(), json!(path));
                            obj.insert("guid".into(), json!(guid));
                            event_data.insert(value.clone(), Value::Object(obj));
                            break;
                        }
                    }
                }
                if !event_data.is_empty() {
                    handled = true;
                    entry.insert("codec".into(), json!("events"));
                    entry.insert("event_data".into(), Value::Object(event_data));
                }
            }
            let is_enum = tl == "boolean"
                || value_types
                    .get(tl)
                    .and_then(|v| v.get("enumerations"))
                    .is_some()
                || EXTRA_ENUMS.contains(&tl);
            if handled {
                // Events уже разобраны выше.
            } else if is_enum {
                handled = true;
                if allpaths.is_empty() {
                    entry.insert("codec".into(), json!("noop"));
                } else {
                    let mut eff = Map::new();
                    for (value, changes) in vals {
                        let arr: Vec<Value> =
                            changes.into_iter().map(|(p, s)| json!([p, s])).collect();
                        eff.insert(value, Value::Array(arr));
                    }
                    entry.insert("codec".into(), json!("effects"));
                    entry.insert("effects".into(), Value::Object(eff));
                }
            } else if tl == "decimal" {
                handled = true;
                if allpaths.is_empty() {
                    entry.insert("codec".into(), json!("noop"));
                } else {
                    let mut path: Option<Vec<usize>> = None;
                    let mut ok = true;
                    for (value, changes) in &vals {
                        for (p, raw) in changes {
                            if raw != value {
                                ok = false;
                            }
                            match &path {
                                None => path = Some(p.clone()),
                                Some(prev) if prev == p => {}
                                Some(_) => ok = false,
                            }
                        }
                    }
                    if ok {
                        if let Some(p) = path {
                            entry.insert("codec".into(), json!("int"));
                            entry.insert("paths".into(), json!([p]));
                        } else {
                            entry.insert("codec".into(), json!("noop"));
                        }
                    } else {
                        handled = false;
                    }
                }
            } else if tl == "LocalStringType" {
                handled = true;
                if allpaths.is_empty() {
                    entry.insert("codec".into(), json!("noop"));
                } else {
                    let p = &allpaths[0];
                    let ok = allpaths.len() == 1
                        && vals.values().all(|changes| {
                            changes
                                .iter()
                                .all(|(cp, raw)| cp == p && raw.starts_with("{1,1,"))
                        });
                    if ok {
                        entry.insert("codec".into(), json!("flstr"));
                        entry.insert("paths".into(), json!([p]));
                    } else {
                        handled = false;
                    }
                }
            } else if matches!(prop.as_str(), "MaxValue" | "MinValue") {
                handled = true;
                if allpaths.is_empty() {
                    entry.insert("codec".into(), json!("noop"));
                } else {
                    let pref = common_prefix(&allpaths);
                    if pref.is_empty() {
                        handled = false;
                    } else {
                        entry.insert("codec".into(), json!("typed"));
                        entry.insert("paths".into(), json!([pref]));
                    }
                }
            } else if prop == "AssociatedTableElementId" {
                handled = true;
                if allpaths.is_empty() {
                    entry.insert("codec".into(), json!("noop"));
                } else {
                    let pref = common_prefix(&allpaths);
                    if pref.is_empty() {
                        handled = false;
                    } else {
                        entry.insert("codec".into(), json!("item_ref"));
                        entry.insert("paths".into(), json!([pref]));
                    }
                }
            } else if let Some(codec) = complex_codec(tl) {
                handled = true;
                entry.insert("codec".into(), json!(codec));
                if codec == "mdref" {
                    // Пустая ссылка не меняет тело; для непустой сохраняем путь.
                    if !allpaths.is_empty() {
                        let pref = common_prefix(&allpaths);
                        if !pref.is_empty() {
                            entry.insert("paths".into(), json!([pref]));
                        }
                    }
                } else if codec == "formatted_string" {
                    let mut roots = std::collections::BTreeSet::new();
                    for p in &allpaths {
                        if let Some(first) = p.first() {
                            roots.insert(vec![*first]);
                        }
                    }
                    entry.insert("paths".into(), json!(roots.into_iter().collect::<Vec<_>>()));
                } else if allpaths.is_empty() {
                    entry.insert("codec".into(), json!("noop"));
                } else {
                    let mut pref = common_prefix(&allpaths);
                    if codec == "border" {
                        // Платформа 8.3.22+ меняет только код стиля внутри
                        // списка рамки; кодек border пишет рамку целиком,
                        // поэтому путь должен указывать на сам слот рамки
                        // (ближайший список по пути), а не на его подэлемент.
                        while !pref.is_empty()
                            && !matches!(node_at_path(&base_node, &pref), Some(Node::List(_)))
                        {
                            pref.pop();
                        }
                    }
                    if pref.is_empty() {
                        handled = false;
                    } else {
                        entry.insert("paths".into(), json!([pref]));
                    }
                }
            }
            if handled {
                outctx.insert(prop, Value::Object(entry));
            } else {
                eprintln!("oracle-schema: пропущено свойство {ctx}.{prop} ({typ})");
            }
        }
        contexts.insert((*ctx).to_string(), Value::Object(outctx));
    }
    let fe = dir.join("FormEvents");
    if fe.join("out.epf").exists() {
        let epf = container::read_epf(&fe.join("out.epf"))?;
        if let Some(entry) = epf
            .iter()
            .find(|e| e.name.ends_with(".0") && e.data.starts_with(&[0xef, 0xbb, 0xbf, b'{', b'4']))
        {
            let form0 = brace::parse(std::str::from_utf8(&entry.data).map_err(|e| e.to_string())?)?;
            if let Some(evs) = form0
                .as_list()
                .and_then(|l| l.get(1))
                .and_then(Node::as_list)
                .and_then(|p| p.get(19))
                .and_then(Node::as_list)
            {
                let n = evs
                    .first()
                    .and_then(node_atom)
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(0);
                for i in 0..n {
                    let guid = evs.get(1 + 2 * i).and_then(node_atom);
                    let handler = evs.get(2 + 2 * i).and_then(node_str);
                    if let (Some(guid), Some(h)) = (guid, handler)
                        && let Some(name) = h.strip_prefix("H_")
                    {
                        events_map.insert(name.to_string(), guid.to_string());
                    }
                }
            }
        }
    }
    let fp = dir.join("FormProps");
    if fp.join("out.epf").exists() {
        let form_props = obj_types
            .get("Form")
            .and_then(|o| o.get("properties"))
            .and_then(Value::as_object)
            .ok_or("каталог: нет Form")?;
        let manifest: Value = serde_json::from_str(&read_text(&fp.join("manifest.json"))?)
            .map_err(|e| e.to_string())?;
        let epf = container::read_epf(&fp.join("out.epf"))?;
        let read_props = |uuid: &str| -> Result<Option<Vec<Node>>, String> {
            let entry_name = format!("{uuid}.0");
            let Some(entry) = epf.iter().find(|e| e.name == entry_name) else {
                return Ok(None);
            };
            let form0 = brace::parse(std::str::from_utf8(&entry.data).map_err(|e| e.to_string())?)?;
            Ok(form0
                .as_list()
                .and_then(|l| l.get(1))
                .and_then(Node::as_list)
                .map(|p| p.to_vec()))
        };
        let forms = manifest["forms"].as_array().cloned().unwrap_or_default();
        if let Some(base_form) = forms.iter().find(|f| {
            f.get("prop")
                .and_then(Value::as_str)
                .unwrap_or("")
                .is_empty()
        }) {
            let base_uuid = base_form.get("uuid").and_then(Value::as_str).unwrap_or("");
            if let Some(base_props) = read_props(base_uuid)? {
                let base_len = base_props.len();
                let form_tail_len = match base_props.first().and_then(node_atom) {
                    Some("59") => 36,
                    Some("50") => 24,
                    _ => 23,
                };
                let mut fby: FormsByPath = BTreeMap::new();
                for f in forms.iter().filter(|f| {
                    !f.get("prop")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .is_empty()
                }) {
                    let prop = f
                        .get("prop")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let value = f
                        .get("value")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let uuid = f.get("uuid").and_then(Value::as_str).unwrap_or("");
                    let Some(body_props) = read_props(uuid)? else {
                        continue;
                    };
                    let mut changes = Vec::new();
                    node_diff(
                        &Node::List(base_props.clone()),
                        &Node::List(body_props),
                        &mut Vec::new(),
                        &mut changes,
                    );
                    fby.entry(prop).or_default().insert(value, changes);
                }
                let encode_path = |path: &[usize]| -> Option<String> {
                    let idx = *path.first()?;
                    if idx <= 21 {
                        Some(format!("h:{idx}"))
                    } else if base_len >= form_tail_len && idx >= base_len - form_tail_len {
                        Some(format!("t:{}", idx - (base_len - form_tail_len)))
                    } else {
                        None
                    }
                };
                let mut form_out = Map::new();
                for (prop, vals) in fby {
                    let Some(pinfo) = form_props.get(&prop) else {
                        continue;
                    };
                    let typ = pinfo
                        .get("type")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let tl = typ.rsplit(':').next().unwrap_or(&typ);
                    if prop == "BaseForm" {
                        let mut entry = Map::new();
                        entry.insert("kind".into(), json!("elem"));
                        entry.insert("catalog_type".into(), json!(typ));
                        entry.insert("codec".into(), json!("base_form"));
                        form_out.insert(prop, Value::Object(entry));
                        continue;
                    }
                    let extra_enum = matches!(
                        prop.as_str(),
                        "AutoShowState"
                            | "AutoTime"
                            | "ReportResultViewMode"
                            | "UseForFoldersAndItems"
                            | "UsePostingMode"
                            | "ViewModeApplicationOnSetReportResult"
                    );
                    let is_enum = tl == "boolean"
                        || extra_enum
                        || value_types
                            .get(tl)
                            .and_then(|v| v.get("enumerations"))
                            .is_some();
                    let mut entry = Map::new();
                    entry.insert("kind".into(), json!("elem"));
                    entry.insert("catalog_type".into(), json!(typ));
                    if is_enum {
                        let mut eff = Map::new();
                        let mut ok = true;
                        for (value, changes) in &vals {
                            let mut arr = Vec::new();
                            for (p, raw) in changes {
                                if p.len() != 1 {
                                    ok = false;
                                    break;
                                }
                                let Some(ep) = encode_path(p) else {
                                    ok = false;
                                    break;
                                };
                                arr.push(json!([ep, raw]));
                            }
                            if !ok {
                                break;
                            }
                            eff.insert(value.clone(), Value::Array(arr));
                        }
                        if !ok {
                            continue;
                        }
                        entry.insert("codec".into(), json!("form_effects"));
                        entry.insert("form_effects".into(), Value::Object(eff));
                    } else if matches!(
                        tl,
                        "decimal"
                            | "LocalStringType"
                            | "LFEDataPath"
                            | "CommandsContent"
                            | "ValueList"
                    ) {
                        let mut path: Option<String> = None;
                        let mut ok = true;
                        for changes in vals.values() {
                            for (p, _) in changes {
                                if p.len() != 1 {
                                    ok = false;
                                    break;
                                }
                                let Some(ep) = encode_path(p) else {
                                    ok = false;
                                    break;
                                };
                                match &path {
                                    None => path = Some(ep),
                                    Some(prev) if *prev == ep => {}
                                    Some(_) => ok = false,
                                }
                            }
                        }
                        let Some(path) = path else {
                            entry.insert("codec".into(), json!("noop"));
                            form_out.insert(prop, Value::Object(entry));
                            continue;
                        };
                        if !ok {
                            continue;
                        }
                        let codec = match tl {
                            "decimal" => "form_int",
                            "LocalStringType" => "form_flstr",
                            "CommandsContent" => "form_command_set",
                            "ValueList" => "form_mobile_bar",
                            _ => "form_lfe_path",
                        };
                        entry.insert("codec".into(), json!(codec));
                        entry.insert("form_paths".into(), json!([path]));
                    } else if tl == "MDObjectRef" {
                        let mut path: Option<String> = None;
                        let mut ok = true;
                        for changes in vals.values() {
                            for (p, _) in changes {
                                if p.len() != 1 {
                                    ok = false;
                                    break;
                                }
                                let Some(ep) = encode_path(p) else {
                                    ok = false;
                                    break;
                                };
                                match &path {
                                    None => path = Some(ep),
                                    Some(prev) if *prev == ep => {}
                                    Some(_) => ok = false,
                                }
                            }
                        }
                        if !ok {
                            continue;
                        }
                        entry.insert("codec".into(), json!("form_mdref"));
                        if let Some(path) = path {
                            entry.insert("form_paths".into(), json!([path]));
                        }
                    } else {
                        continue;
                    }
                    form_out.insert(prop, Value::Object(entry));
                }
                if form_props.contains_key("version") && !form_out.contains_key("version") {
                    let mut entry = Map::new();
                    entry.insert("kind".into(), json!("attr"));
                    entry.insert("catalog_type".into(), json!("xs:string"));
                    entry.insert("codec".into(), json!("version_attr"));
                    form_out.insert("version".to_string(), Value::Object(entry));
                }
                if !form_out.is_empty() {
                    contexts.insert("Form".to_string(), Value::Object(form_out));
                }
            }
        }
    }
    for (name, info) in obj_types {
        if contexts.contains_key(name) {
            continue;
        }
        let Some(props) = info.get("properties").and_then(Value::as_object) else {
            continue;
        };
        let mut out = Map::new();
        let codec = auxiliary_codec(name);
        for (pn, p) in props {
            let typ = p
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("xs:string")
                .to_string();
            out.insert(
                pn.clone(),
                json!({
                    "catalog_type": typ,
                    "codec": codec,
                    "kind": "elem",
                }),
            );
        }
        contexts.insert(name.clone(), Value::Object(out));
    }
    complete_catalog_props(&mut contexts, obj_types);
    std::fs::create_dir_all(data_dir).map_err(|e| e.to_string())?;
    let mut out_name = "oracle_props_449.json";
    let candidates = std::iter::once(dir.join("FormProps/out.epf"))
        .chain(PROBE_CTX_TYPES.iter().map(|c| dir.join(c).join("out.epf")));
    for candidate in candidates {
        let Ok(epf) = container::read_epf(&candidate) else {
            continue;
        };
        match epf_platform_code(&epf) {
            Some(80501) => {
                out_name = "oracle_props_851.json";
                break;
            }
            Some(80504) => {
                out_name = "oracle_props_459.json";
                break;
            }
            _ => {}
        }
        let Some(entry) = epf.iter().find(|e| {
            e.name.ends_with(".0") && e.data.starts_with(&[0xef, 0xbb, 0xbf, b'{', b'4'])
        }) else {
            continue;
        };
        let form0 = brace::parse(std::str::from_utf8(&entry.data).map_err(|e| e.to_string())?)?;
        let layout = form0
            .as_list()
            .and_then(|l| l.get(1))
            .and_then(Node::as_list)
            .and_then(|p| p.first())
            .and_then(node_atom);
        if layout == Some("50") {
            out_name = "oracle_props_450.json";
            break;
        } else if layout == Some("59") {
            out_name = "oracle_props_459.json";
            break;
        }
    }
    let path = data_dir.join(out_name);
    let mut text = serde_json::to_string_pretty(&json!({
        "contexts": contexts,
        "events": events_map
    }))
    .map_err(|e| e.to_string())?;
    text.push('\n');
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    println!("oracle-schema: свойства форм -> {}", path.display());
    Ok(())
}

fn auxiliary_codec(ctx: &str) -> &'static str {
    match ctx {
        "FormAttribute" => "form_attribute",
        "FormAttributes" => "form_attributes",
        "FormAttributeColumn" | "FormAttributeColumns" | "FormAttributeAdditionalColumns" => {
            "form_attribute_column"
        }
        "FormCommand" => "form_command",
        "FormCommandAction" => "form_command_action",
        "FormCommands" => "form_commands",
        "FormParameter" => "form_parameter",
        "FormParameters" => "form_parameters",
        "DynamicList" => "dynamic_list",
        "FormChoiceListDesTimeValue" => "choice_list_value",
        "FormItemEvents" | "FormItemEvent" => "events",
        "FormCommandInterface" | "FormCommandInterfaceItems" | "FormCommandInterfaceItem" => {
            "command_interface"
        }
        "CommandsContent" => "command_set",
        _ => "structural",
    }
}

/// Дополняет контексты всеми свойствами XDTO-каталога, которые не
/// сериализуются отдельными oracle-пробами: унаследованные структурные
/// элементы, XML-атрибуты, ручные/платформенные исключения.
fn complete_catalog_props(contexts: &mut Map<String, Value>, obj_types: &Map<String, Value>) {
    // 8.5.x: три свойства формы и панели действий имеют подтверждённые
    // платформой кодеки (form_effects/form_utf16_pair/form_picture и
    // platform_rejected для явных панелей).
    let is_854 = obj_types
        .get("Form")
        .and_then(|o| o.get("properties"))
        .and_then(Value::as_object)
        .is_some_and(|p| p.contains_key("ScaleVariant"));
    let is_851 = is_854 && !obj_types.contains_key("RepresentableDocumentField");
    let platform = if is_851 { "8.5.1" } else { "8.5.4" };
    let structural = [
        "AutoCommandBar",
        "ChildItems",
        "ContextMenu",
        "ExtendedTooltip",
        "SearchStringAddition",
        "SearchControlAddition",
        "ViewStatusAddition",
        "AdditionSource",
    ];
    for (ctx, info) in obj_types {
        let Some(cprops) = info.get("properties").and_then(Value::as_object) else {
            continue;
        };
        let entry = contexts
            .entry(ctx.clone())
            .or_insert_with(|| Value::Object(Map::new()));
        let Some(out) = entry.as_object_mut() else {
            continue;
        };
        for (pn, p) in cprops {
            let typ = p.get("type").and_then(Value::as_str).unwrap_or("xs:string");
            if is_854 && ctx == "Form" {
                let special = match pn.as_str() {
                    "ScaleVariant" => Some(json!({
                        "catalog_type": typ,
                        "codec": "form_effects",
                        "kind": "elem",
                        "form_effects": {
                            "Auto": [],
                            "Normal": [["t:35", "1"]],
                            "Compact": [["t:35", "2"]],
                            "NormalIfPossible": [["t:35", "3"]]
                        },
                        "note": format!("платформа {platform}: ScaleVariant -> props[61] (FormTail[35]); Auto=0, Normal=1, Compact=2, NormalIfPossible=3; прочие значения отвергаются")
                    })),
                    "WindowViewMode" => Some(json!({
                        "catalog_type": typ,
                        "codec": "form_utf16_pair",
                        "kind": "elem",
                        "form_paths": ["t:29"],
                        "note": format!("платформа {platform}: WindowViewMode -> props[55] (FormTail[29]) = первые два UTF-16 code unit строки, little-endian u32 (пусто -> 0); дамп платформы выдаёт xsi:nil; InMainWindow/InDialogWindow недетерминированы (fail-closed)")
                    })),
                    "CreateButtonsGroupPicture" => Some(json!({
                        "catalog_type": typ,
                        "codec": "form_picture",
                        "kind": "elem",
                        "form_paths": ["t:25"],
                        "note": format!("платформа {platform}: CreateButtonsGroupPicture -> props[51] (FormTail[25]), формат Picture (StdPicture ref); пустой элемент без эффекта")
                    })),
                    _ => None,
                };
                if let Some(value) = special {
                    out.insert(pn.clone(), value);
                    continue;
                }
            }
            if ctx == "Form" && pn == "Table" {
                let obj = out
                    .entry(pn.clone())
                    .or_insert_with(|| Value::Object(Map::new()));
                if let Some(obj) = obj.as_object_mut() {
                    obj.insert("catalog_type".into(), json!(typ));
                    obj.insert("codec".into(), json!("platform_rejected"));
                    obj.insert("kind".into(), json!("elem"));
                    obj.insert(
                        "note".into(),
                        json!(
                            "элемент <Table> на корне <Form> не поддержан во внешних управляемых формах (fail-closed: 8.3.20 отклоняет, 8.3.21+ молча теряет)"
                        ),
                    );
                }
                continue;
            }
            if ctx == "Form"
                && matches!(
                    pn.as_str(),
                    "ContextMenu"
                        | "ExtendedTooltip"
                        | "SearchStringAddition"
                        | "SearchControlAddition"
                        | "ViewStatusAddition"
                )
            {
                let obj = out
                    .entry(pn.clone())
                    .or_insert_with(|| Value::Object(Map::new()));
                if let Some(obj) = obj.as_object_mut() {
                    obj.insert("catalog_type".into(), json!(typ));
                    obj.insert("codec".into(), json!("platform_rejected"));
                    obj.insert(
                        "note".into(),
                        json!("XML-загрузчик 1С отклоняет этот элемент на корне <Form> внешней управляемой формы"),
                    );
                }
                continue;
            }
            if is_854 && matches!(pn.as_str(), "RowActionsPanel" | "SelectedItemsActionsPanel") {
                let is_structural = out
                    .get(pn)
                    .and_then(|v| v.get("codec"))
                    .and_then(Value::as_str)
                    == Some("structural");
                if !is_structural {
                    let mut e = Map::new();
                    e.insert("catalog_type".into(), json!(typ));
                    e.insert("codec".into(), json!("platform_rejected"));
                    e.insert("kind".into(), json!("elem"));
                    e.insert(
                        "note".into(),
                        json!(format!("XML-загрузчик {platform} молча отбрасывает явные RowActionsPanel/SelectedItemsActionsPanel (standalone и вложенные); fail-closed")),
                    );
                    out.insert(pn.clone(), Value::Object(e));
                    continue;
                }
            }
            if out.contains_key(pn) {
                continue;
            }
            let is_attr = p.get("form").and_then(Value::as_str) == Some("Attribute");
            let mut e = Map::new();
            if matches!(pn.as_str(), "name" | "id") && is_attr {
                e.insert("catalog_type".into(), json!(typ));
                e.insert("codec".into(), json!("xml_attr"));
                e.insert("kind".into(), json!("attr"));
            } else if structural.contains(&pn.as_str()) {
                e.insert("catalog_type".into(), json!(typ));
                e.insert("codec".into(), json!("structural"));
                e.insert("kind".into(), json!("elem"));
            } else if pn == "Table" {
                // Table — структурный дочерний элемент (вложенная таблица
                // обрабатывается в form.rs: allowlist 4/50 или ошибка), а не
                // noop-свойство без oracle-пробы.
                e.insert("catalog_type".into(), json!(typ));
                e.insert("codec".into(), json!("structural"));
                e.insert("kind".into(), json!("elem"));
            } else if pn == "Events" {
                e.insert("catalog_type".into(), json!(typ));
                e.insert("codec".into(), json!("noop"));
                e.insert("kind".into(), json!("elem"));
                e.insert(
                    "note".into(),
                    json!(
                        "oracle-проба 1С не показала бинарного эффекта событий для этого контекста"
                    ),
                );
            } else if pn == "DisplayImportance1" {
                e.insert("catalog_type".into(), json!(typ));
                e.insert("codec".into(), json!("noop"));
                e.insert("kind".into(), json!("elem"));
                e.insert(
                    "note".into(),
                    json!("синтетический дубль XML-атрибута DisplayImportance в XDTO; платформа игнорирует"),
                );
            } else if ctx == "Button" && pn == "CommandName" {
                e.insert("catalog_type".into(), json!(typ));
                e.insert("codec".into(), json!("command_ref"));
                e.insert("kind".into(), json!("elem"));
                e.insert("paths".into(), json!([[8]]));
            } else if ctx == "Button" && pn == "Parameter" {
                e.insert("catalog_type".into(), json!("xs:string"));
                e.insert("codec".into(), json!("typed_str"));
                e.insert("kind".into(), json!("elem"));
                e.insert("paths".into(), json!([[33]]));
                e.insert(
                    "note".into(),
                    json!("oracle-проба 1С: XML-загрузчик принимает <Parameter> -> {\"S\",\"...\"} в body[33]; выгрузка 8.3.20.2257 такого EPF падает (Unexpected type of logform button parameter) даже для эталона 1С"),
                );
            } else if matches!(
                ctx.as_str(),
                "SearchStringAddition" | "ViewStatusAddition" | "SearchControlAddition"
            ) && pn == "Source"
            {
                e.insert("catalog_type".into(), json!(typ));
                e.insert("codec".into(), json!("platform_rejected"));
                e.insert("kind".into(), json!("elem"));
                e.insert(
                    "note".into(),
                    json!("XML-загрузчик 1С 8.3.20.2257 отклоняет элемент <Source>; используется <AdditionSource><Item>...<Type>...</AdditionSource>"),
                );
            } else if ctx == "Table" && pn == "UpdateOnDataChange" {
                e.insert("catalog_type".into(), json!(typ));
                e.insert("codec".into(), json!("bag"));
                e.insert("kind".into(), json!("elem"));
                e.insert(
                    "bag".into(),
                    json!({"Auto": [["14", "{\"#\",eac7bfa0-10b4-4369-996c-d258871ad519,0}"]]}),
                );
            } else if ctx == "Table" && pn == "ChoiceFoldersAndItems" {
                e.insert("catalog_type".into(), json!(typ));
                e.insert("codec".into(), json!("bag"));
                e.insert("kind".into(), json!("elem"));
                e.insert(
                    "bag".into(),
                    json!({
                        "Folders": [["8", "{\"#\",59ef2b80-c86b-11d5-a3c1-0050bae0a776,1}"]],
                        "FoldersAndItems": [["8", "{\"#\",59ef2b80-c86b-11d5-a3c1-0050bae0a776,2}"]],
                        "Items": [["8", "{\"#\",59ef2b80-c86b-11d5-a3c1-0050bae0a776,0}"]]
                    }),
                );
            } else if ctx == "Table" && pn == "Period" {
                e.insert("catalog_type".into(), json!(typ));
                e.insert("codec".into(), json!("period"));
                e.insert("kind".into(), json!("elem"));
                e.insert(
                    "note".into(),
                    json!("обрабатывается encode_period в form.rs (bag key 7)"),
                );
            } else if ctx == "Table" && pn == "TopLevelParent" {
                e.insert("catalog_type".into(), json!(typ));
                e.insert("codec".into(), json!("top_level_parent"));
                e.insert("kind".into(), json!("elem"));
                e.insert(
                    "note".into(),
                    json!("xsi:nil=\"true\" -> bag key 10 = {\"U\"}"),
                );
            } else if ctx == "Table" && pn == "CommandSet" {
                e.insert("catalog_type".into(), json!(typ));
                e.insert("codec".into(), json!("command_set"));
                e.insert("kind".into(), json!("elem"));
                e.insert("paths".into(), json!([[56]]));
                e.insert(
                    "note".into(),
                    json!("body[56] + bag key 19; команды из std_commands_449.json[Table]"),
                );
            } else {
                e.insert("catalog_type".into(), json!(typ));
                e.insert("codec".into(), json!("noop"));
                e.insert("kind".into(), json!("elem"));
                e.insert("note".into(), json!("нет отдельной oracle-пробы"));
            }
            out.insert(pn.clone(), Value::Object(e));
        }
    }
}

fn write_probe_form(base: &Path, ctx: &str, variants: &[(String, String)]) -> Result<(), String> {
    let mut elements = vec![format!(r#"<{ctx} name="Base" id="1000"/>"#)];
    let mut manifest = Vec::new();
    for (i, (value, inner)) in variants.iter().enumerate() {
        let name = format!("V{i:04}");
        let id = (1001 + i).to_string();
        elements.push(format!(r#"<{ctx} name="{name}" id="{id}">{inner}</{ctx}>"#));
        manifest.push(json!({
            "id": id,
            "name": name,
            "value": value,
            "kind": "elem",
        }));
    }
    write_with_bom(&base.join("ProbeAll.xml"), ROOT_XML)?;
    let root = base.join("ProbeAll");
    write_with_bom(&root.join("Forms/Форма.xml"), FORM_DESC)?;
    write_with_bom(
        &root.join("Forms/Форма/Ext/Form.xml"),
        &form_xml(&elements.join("\n")),
    )?;
    std::fs::create_dir_all(root.join("Forms/Форма/Ext/Form"))
        .map_err(|e| format!("{}: {e}", base.display()))?;
    std::fs::write(root.join("Forms/Форма/Ext/Form/Module.bsl"), "")
        .map_err(|e| format!("{}: {e}", base.display()))?;
    std::fs::create_dir_all(root.join("Ext")).map_err(|e| format!("{}: {e}", base.display()))?;
    std::fs::write(root.join("Ext/ObjectModule.bsl"), "")
        .map_err(|e| format!("{}: {e}", base.display()))?;
    let mut text = serde_json::to_string_pretty(&json!({"ctx": ctx, "variants": manifest}))
        .map_err(|e| e.to_string())?;
    text.push('\n');
    std::fs::write(base.join("manifest.json"), text).map_err(|e| e.to_string())?;
    Ok(())
}

fn emit_color_map(dir: &Path) -> Result<(), String> {
    let mut colors = Vec::new();
    for name in WEB_COLORS {
        let v = format!("web:{name}");
        colors.push((v.clone(), format!("<BackColor>{v}</BackColor>")));
    }
    for name in WIN_COLORS {
        let v = format!("win:{name}");
        colors.push((v.clone(), format!("<BackColor>{v}</BackColor>")));
    }
    for name in COLOR_STYLES {
        let v = format!("style:{name}");
        colors.push((v.clone(), format!("<BackColor>{v}</BackColor>")));
    }
    write_probe_form(&dir.join("ColorMap"), "InputField", &colors)?;
    let fonts: Vec<(String, String)> = FONT_STYLES
        .iter()
        .map(|name| {
            (
                format!("style:{name}"),
                format!(
                    "<Font ref=\"style:{name}\" bold=\"false\" italic=\"false\" underline=\"false\" strikeout=\"false\" kind=\"StyleItem\"/>"
                ),
            )
        })
        .collect();
    write_probe_form(&dir.join("FontMap"), "InputField", &fonts)?;
    println!(
        "oracle-schema: пробы карт цветов/шрифтов: {}",
        dir.display()
    );
    Ok(())
}

fn node_at_path<'a>(mut node: &'a Node, path: &[usize]) -> Option<&'a Node> {
    for idx in path {
        node = node.as_list()?.get(*idx)?;
    }
    Some(node)
}

fn probe_field_path(base: &[Node], body: &[Node], ignore: &[usize]) -> Option<Vec<usize>> {
    let mut changes = Vec::new();
    node_diff(
        &Node::List(base.to_vec()),
        &Node::List(body.to_vec()),
        &mut Vec::new(),
        &mut changes,
    );
    changes.retain(|(p, _)| !p.first().is_some_and(|x| ignore.contains(x)));
    let paths: Vec<Vec<usize>> = changes.into_iter().map(|(p, _)| p).collect();
    if paths.is_empty() {
        return None;
    }
    let pref = common_prefix(&paths);
    if pref.is_empty() { None } else { Some(pref) }
}

fn load_probe_form(d: &Path) -> Result<ProbeForm, String> {
    let manifest: Value =
        serde_json::from_str(&read_text(&d.join("manifest.json"))?).map_err(|e| e.to_string())?;
    let epf = container::read_epf(&d.join("out.epf"))?;
    let form0_entry = epf
        .iter()
        .find(|e| e.name.ends_with(".0") && e.data.starts_with(&[0xef, 0xbb, 0xbf, b'{', b'4']))
        .ok_or_else(|| format!("{}: в out.epf нет формы", d.display()))?;
    let form0 = brace::parse(std::str::from_utf8(&form0_entry.data).map_err(|e| e.to_string())?)?;
    let mut items = BTreeMap::new();
    collect_items(&form0, &mut items);
    let variants = manifest["variants"].as_array().cloned().unwrap_or_default();
    Ok((items, variants))
}

fn learn_color_map(dir: &Path, data_dir: &Path) -> Result<(), String> {
    let mut web = Map::new();
    let mut win = Map::new();
    let mut style = Map::new();
    let (items, variants) = load_probe_form(&dir.join("ColorMap"))?;
    let base = items.get("1000").ok_or("ColorMap: нет Base")?;
    let name_idx = base
        .iter()
        .position(|n| node_str(n) == Some("Base"))
        .unwrap_or(6);
    // 63 — вложенная панель действий выделенных строк (4/59); её имя
    // выводится из имени элемента и не относится к пробуемому свойству.
    let ignore = [1usize, name_idx, 42, 52, 63];
    for v in variants {
        let Some(id) = v.get("id").and_then(Value::as_str) else {
            continue;
        };
        let Some(body) = items.get(id) else {
            continue;
        };
        let Some(mut path) = probe_field_path(base, body, &ignore) else {
            continue;
        };
        let body_node = Node::List(body.clone());
        while !path.is_empty()
            && !node_at_path(&body_node, &path)
                .and_then(Node::as_list)
                .is_some_and(|l| l.len() >= 3)
        {
            path.pop();
        }
        let Some(node) = node_at_path(&body_node, &path) else {
            continue;
        };
        let Some(list) = node.as_list() else { continue };
        if list.len() < 3 {
            continue;
        }
        let Some(arg) = list[2]
            .as_list()
            .and_then(|l| l.first())
            .and_then(node_atom)
        else {
            continue;
        };
        let Ok(num) = arg.parse::<i64>() else {
            continue;
        };
        let value = v.get("value").and_then(Value::as_str).unwrap_or("");
        if let Some(name) = value.strip_prefix("web:") {
            web.insert(name.to_string(), json!(num));
        } else if let Some(name) = value.strip_prefix("win:") {
            win.insert(name.to_string(), json!(num));
        } else if let Some(name) = value.strip_prefix("style:") {
            style.insert(name.to_string(), json!(num));
        }
    }
    let (f_items, f_variants) = load_probe_form(&dir.join("FontMap"))?;
    let f_base = f_items.get("1000").ok_or("FontMap: нет Base")?;
    let f_name_idx = f_base
        .iter()
        .position(|n| node_str(n) == Some("Base"))
        .unwrap_or(6);
    let f_ignore = [1usize, f_name_idx, 42, 52, 63];
    for v in f_variants {
        let Some(id) = v.get("id").and_then(Value::as_str) else {
            continue;
        };
        let Some(body) = f_items.get(id) else {
            continue;
        };
        let Some(mut path) = probe_field_path(f_base, body, &f_ignore) else {
            continue;
        };
        let body_node = Node::List(body.clone());
        while !path.is_empty()
            && !node_at_path(&body_node, &path)
                .and_then(Node::as_list)
                .is_some_and(|l| l.len() >= 4)
        {
            path.pop();
        }
        let Some(node) = node_at_path(&body_node, &path) else {
            continue;
        };
        let Some(list) = node.as_list() else { continue };
        if list.len() < 4 {
            continue;
        }
        let Some(arg) = list[3]
            .as_list()
            .and_then(|l| l.first())
            .and_then(node_atom)
        else {
            continue;
        };
        let Ok(num) = arg.parse::<i64>() else {
            continue;
        };
        let value = v.get("value").and_then(Value::as_str).unwrap_or("");
        if let Some(name) = value.strip_prefix("style:") {
            style.insert(name.to_string(), json!(num));
        }
    }
    std::fs::create_dir_all(data_dir).map_err(|e| e.to_string())?;
    let path = data_dir.join("color_maps_449.json");
    let mut text = serde_json::to_string_pretty(&json!({
        "web": web,
        "win": win,
        "style": style,
    }))
    .map_err(|e| e.to_string())?;
    text.push('\n');
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    println!("oracle-schema: карты цветов -> {}", path.display());
    Ok(())
}

fn emit_picture_map(dir: &Path, names_file: &Path) -> Result<(), String> {
    let text = read_text(names_file)?;
    let variants: Vec<(String, String)> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|name| {
            (
                name.to_string(),
                format!(
                    "<ChoiceButtonPicture><xr:Ref>StdPicture.{name}</xr:Ref><xr:LoadTransparent>true</xr:LoadTransparent></ChoiceButtonPicture>"
                ),
            )
        })
        .collect();
    write_probe_form(&dir.join("PictureMap"), "InputField", &variants)?;
    println!(
        "oracle-schema: проба стандартных картинок ({}): {}",
        variants.len(),
        dir.display()
    );
    Ok(())
}

fn learn_picture_map(dir: &Path, data_dir: &Path) -> Result<(), String> {
    let (items, variants) = load_probe_form(&dir.join("PictureMap"))?;
    let base = items.get("1000").ok_or("PictureMap: нет Base")?;
    let name_idx = base
        .iter()
        .position(|n| node_str(n) == Some("Base"))
        .unwrap_or(6);
    let ignore = [1usize, name_idx, 42, 52, 63];
    let mut map = Map::new();
    for v in variants {
        let Some(id) = v.get("id").and_then(Value::as_str) else {
            continue;
        };
        let Some(body) = items.get(id) else {
            continue;
        };
        let Some(path) = probe_field_path(base, body, &ignore) else {
            continue;
        };
        let body_node = Node::List(body.clone());
        let Some(node) = node_at_path(&body_node, &path) else {
            continue;
        };
        let Some(list) = node.as_list() else { continue };
        if list.len() < 3 {
            continue;
        }
        let Some(ref_list) = list[2].as_list() else {
            continue;
        };
        let value = if ref_list.len() == 2 && matches!(&ref_list[0], Node::Atom(s) if s == "0") {
            node_atom(&ref_list[1])
        } else if ref_list.len() == 1 {
            node_atom(&ref_list[0])
        } else {
            None
        };
        let Some(value) = value else { continue };
        let name = v.get("value").and_then(Value::as_str).unwrap_or("");
        if !name.is_empty() {
            map.insert(name.to_string(), json!(value));
        }
    }
    std::fs::create_dir_all(data_dir).map_err(|e| e.to_string())?;
    let path = data_dir.join("std_pictures_449.json");
    let mut text = serde_json::to_string_pretty(&Value::Object(map)).map_err(|e| e.to_string())?;
    text.push('\n');
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    println!("oracle-schema: карта картинок -> {}", path.display());
    Ok(())
}

fn emit_command_map(dir: &Path, names_file: &Path) -> Result<(), String> {
    let text = read_text(names_file)?;
    let mut by_ctx: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((ctx, name)) = line.split_once('\t') else {
            return Err(format!("строка без ctx<TAB>command: {line}"));
        };
        by_ctx
            .entry(ctx.trim().to_string())
            .or_default()
            .push(name.trim().to_string());
    }
    for (ctx, names) in &by_ctx {
        if ctx == "Form" {
            let d = dir.join(ctx);
            let base = d.join("ProbeAll");
            let total = 1 + names.len();
            let fnames: Vec<String> = (0..total).map(|i| format!("F{i:04}")).collect();
            let child_forms = fnames
                .iter()
                .map(|n| format!("<Form>{n}</Form>"))
                .collect::<Vec<_>>()
                .join("");
            let root_text = ROOT_XML
                .replace("<Form>Форма</Form>", &child_forms)
                .replace(
                    "ExternalDataProcessor.ProbeAll.Form.Форма",
                    &format!("ExternalDataProcessor.ProbeAll.Form.{}", fnames[0]),
                );
            write_with_bom(&d.join("ProbeAll.xml"), &root_text)?;
            std::fs::create_dir_all(base.join("Ext"))
                .map_err(|e| format!("{}: {e}", d.display()))?;
            std::fs::write(base.join("Ext/ObjectModule.bsl"), "")
                .map_err(|e| format!("{}: {e}", d.display()))?;
            let mut variants = Vec::new();
            for i in 0..total {
                let name = &fnames[i];
                let uuid = format!("55555555-5555-4555-8555-{:012}", i + 1);
                let desc = FORM_DESC
                    .replace("<Name>Форма</Name>", &format!("<Name>{name}</Name>"))
                    .replace("55555555-5555-4555-8555-555555555555", &uuid);
                write_with_bom(&base.join(format!("Forms/{name}.xml")), &desc)?;
                let mut fx = form_xml("");
                if i > 0 {
                    fx = fx.replace(
                        "<ChildItems>",
                        &format!(
                            "<CommandSet><ExcludedCommand>{}</ExcludedCommand></CommandSet>\n<ChildItems>",
                            names[i - 1]
                        ),
                    );
                    variants.push(json!({"command": names[i - 1], "uuid": uuid, "name": name}));
                }
                let fdir = base.join(format!("Forms/{name}/Ext"));
                write_with_bom(&fdir.join("Form.xml"), &fx)?;
                std::fs::create_dir_all(fdir.join("Form"))
                    .map_err(|e| format!("{}: {e}", d.display()))?;
                std::fs::write(fdir.join("Form/Module.bsl"), "")
                    .map_err(|e| format!("{}: {e}", d.display()))?;
            }
            let mut manifest = serde_json::to_string_pretty(&json!({
                "ctx": ctx,
                "base_uuid": "55555555-5555-4555-8555-000000000001",
                "variants": variants,
            }))
            .map_err(|e| e.to_string())?;
            manifest.push('\n');
            std::fs::write(d.join("manifest.json"), manifest).map_err(|e| e.to_string())?;
            continue;
        }
        let mut elements = vec![format!(r#"<{ctx} name="Base" id="1000"/>"#)];
        let mut variants = Vec::new();
        for (i, name) in names.iter().enumerate() {
            let id = (1001 + i).to_string();
            let vname = format!("V{i:04}");
            let prefix = if ctx == "Table" {
                "<DataPath>Типы</DataPath>"
            } else {
                ""
            };
            elements.push(format!(
                r#"<{ctx} name="{vname}" id="{id}">{prefix}<CommandSet><ExcludedCommand>{name}</ExcludedCommand></CommandSet></{ctx}>"#
            ));
            variants.push(json!({"id": id, "name": vname, "command": name}));
        }
        let d = dir.join(ctx);
        write_with_bom(&d.join("ProbeAll.xml"), ROOT_XML)?;
        let base = d.join("ProbeAll");
        write_with_bom(&base.join("Forms/Форма.xml"), FORM_DESC)?;
        let mut fx = form_xml(&elements.join("\n"));
        if ctx == "Table" {
            fx = fx.replace(
                "</Attributes>",
                "<Attribute name=\"Типы\" id=\"99\"><Type><v8:Type>v8:ValueListType</v8:Type></Type></Attribute>\n</Attributes>",
            );
        }
        write_with_bom(&base.join("Forms/Форма/Ext/Form.xml"), &fx)?;
        std::fs::create_dir_all(base.join("Forms/Форма/Ext/Form"))
            .map_err(|e| format!("{}: {e}", d.display()))?;
        std::fs::write(base.join("Forms/Форма/Ext/Form/Module.bsl"), "")
            .map_err(|e| format!("{}: {e}", d.display()))?;
        std::fs::create_dir_all(base.join("Ext")).map_err(|e| format!("{}: {e}", d.display()))?;
        std::fs::write(base.join("Ext/ObjectModule.bsl"), "")
            .map_err(|e| format!("{}: {e}", d.display()))?;
        let mut manifest = serde_json::to_string_pretty(&json!({"ctx": ctx, "variants": variants}))
            .map_err(|e| e.to_string())?;
        manifest.push('\n');
        std::fs::write(d.join("manifest.json"), manifest).map_err(|e| e.to_string())?;
    }
    println!("oracle-schema: пробы команд: {}", dir.display());
    Ok(())
}

fn learn_command_map(dir: &Path, data_dir: &Path) -> Result<(), String> {
    let path = data_dir.join("std_commands_449.json");
    let mut all = if path.exists() {
        serde_json::from_str::<Value>(&read_text(&path)?)
            .map_err(|e| e.to_string())?
            .as_object()
            .cloned()
            .ok_or("std_commands_449: ожидался объект")?
    } else {
        Map::new()
    };
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    entries.sort();
    for d in entries {
        if !d.join("manifest.json").exists() || !d.join("out.epf").exists() {
            continue;
        }
        let manifest: Value = serde_json::from_str(&read_text(&d.join("manifest.json"))?)
            .map_err(|e| e.to_string())?;
        let ctx = manifest["ctx"]
            .as_str()
            .ok_or("command map: нет ctx")?
            .to_string();
        let epf = container::read_epf(&d.join("out.epf"))?;
        if ctx == "Form" {
            let read_props = |uuid: &str| -> Result<Option<Vec<Node>>, String> {
                let entry_name = format!("{uuid}.0");
                let Some(entry) = epf.iter().find(|e| e.name == entry_name) else {
                    return Ok(None);
                };
                let form0 =
                    brace::parse(std::str::from_utf8(&entry.data).map_err(|e| e.to_string())?)?;
                Ok(form0
                    .as_list()
                    .and_then(|l| l.get(1))
                    .and_then(Node::as_list)
                    .map(|p| p.to_vec()))
            };
            let base_uuid = manifest["base_uuid"]
                .as_str()
                .ok_or("Form command map: нет base_uuid")?;
            let base_props = read_props(base_uuid)?
                .ok_or_else(|| format!("{}: нет базовой формы", d.display()))?;
            let mut map = Map::new();
            for v in manifest["variants"].as_array().into_iter().flatten() {
                let Some(command) = v.get("command").and_then(Value::as_str) else {
                    continue;
                };
                let Some(uuid) = v.get("uuid").and_then(Value::as_str) else {
                    continue;
                };
                let Some(props) = read_props(uuid)? else {
                    continue;
                };
                let mut guid: Option<String> = None;
                for (a, b) in base_props.iter().zip(props.iter()) {
                    if a == b {
                        continue;
                    }
                    if let Some(l) = b.as_list()
                        && l.len() == 2
                        && let Some(g) = node_atom(&l[1])
                        && g.len() == 36
                        && g.contains('-')
                    {
                        guid = Some(g.to_string());
                    }
                }
                if let Some(g) = guid {
                    map.insert(command.to_string(), json!(g));
                }
            }
            let mut merged = all
                .get(&ctx)
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            for (k, v) in map {
                merged.insert(k, v);
            }
            all.insert(ctx, Value::Object(merged));
            continue;
        }
        let entry = epf
            .iter()
            .find(|e| e.name.ends_with(".0") && e.data.starts_with(&[0xef, 0xbb, 0xbf, b'{', b'4']))
            .ok_or_else(|| format!("{}: нет формы", d.display()))?;
        let form0 = brace::parse(std::str::from_utf8(&entry.data).map_err(|e| e.to_string())?)?;
        let mut items = BTreeMap::new();
        collect_items(&form0, &mut items);
        let mut map = Map::new();
        for v in manifest["variants"].as_array().into_iter().flatten() {
            let Some(id) = v.get("id").and_then(Value::as_str) else {
                continue;
            };
            let Some(command) = v.get("command").and_then(Value::as_str) else {
                continue;
            };
            let Some(body) = items.get(id) else {
                continue;
            };
            for n in body {
                let Some(l) = n.as_list() else { continue };
                let Some(count) = l
                    .first()
                    .and_then(node_atom)
                    .and_then(|s| s.parse::<usize>().ok())
                else {
                    continue;
                };
                if count == 0 || l.len() != count + 1 {
                    continue;
                }
                let guids: Vec<&str> = l[1..].iter().filter_map(node_atom).collect();
                if guids.len() == 1 && guids[0].len() == 36 && guids[0].contains('-') {
                    map.insert(command.to_string(), json!(guids[0]));
                    break;
                }
            }
        }
        let mut merged = all
            .get(&ctx)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        for (k, v) in map {
            merged.insert(k, v);
        }
        all.insert(ctx, Value::Object(merged));
    }
    std::fs::create_dir_all(data_dir).map_err(|e| e.to_string())?;
    let mut text = serde_json::to_string_pretty(&Value::Object(all)).map_err(|e| e.to_string())?;
    text.push('\n');
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    println!("oracle-schema: карта команд -> {}", path.display());
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let res = match args.as_slice() {
        [cmd, dir] if cmd == "emit-baseline" => emit_baseline(Path::new(dir), "8.3"),
        [cmd, dir, ver]
            if cmd == "emit-baseline"
                && matches!(ver.as_str(), "8.3" | "8.5" | "8.5.4" | "8.5.1") =>
        {
            emit_baseline(Path::new(dir), ver)
        }
        [cmd, dir, data] if cmd == "learn-baseline" => {
            learn_baseline(Path::new(dir), Path::new(data))
        }
        [cmd, dir, catalog] if cmd == "emit-props" => {
            emit_props_all(Path::new(dir), Path::new(catalog))
        }
        [cmd, dir, catalog, data] if cmd == "learn-props" => {
            learn_props(Path::new(dir), Path::new(catalog), Path::new(data))
        }
        [cmd, dir] if cmd == "emit-color-map" => emit_color_map(Path::new(dir)),
        [cmd, dir, data] if cmd == "learn-color-map" => {
            learn_color_map(Path::new(dir), Path::new(data))
        }
        [cmd, dir, names] if cmd == "emit-picture-map" => {
            emit_picture_map(Path::new(dir), Path::new(names))
        }
        [cmd, dir, data] if cmd == "learn-picture-map" => {
            learn_picture_map(Path::new(dir), Path::new(data))
        }
        [cmd, dir, names] if cmd == "emit-command-map" => {
            emit_command_map(Path::new(dir), Path::new(names))
        }
        [cmd, dir, data] if cmd == "learn-command-map" => {
            learn_command_map(Path::new(dir), Path::new(data))
        }
        _ => {
            eprintln!(
                "Использование: oracle-schema emit-baseline <dir> | learn-baseline <dir> <data> | emit-props <dir> <catalog> | learn-props <dir> <catalog> <data>"
            );
            std::process::exit(2);
        }
    };
    if let Err(e) = res {
        eprintln!("oracle-schema: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn item_body(raw0: &str, id: &str, len: usize) -> Vec<Node> {
        let mut v = vec![
            Node::atom(raw0),
            Node::List(vec![Node::atom(id), Node::atom(FORMID)]),
        ];
        while v.len() < len {
            v.push(Node::atom("0"));
        }
        v
    }

    fn form0_with(layout: &str, bodies: Vec<Vec<Node>>) -> (Node, BTreeMap<String, Vec<Node>>) {
        let items: Vec<Node> = bodies.iter().cloned().map(Node::List).collect();
        let form0 = Node::List(vec![
            Node::atom("4"),
            Node::List(vec![Node::atom(layout)]),
            Node::List(items),
        ]);
        let mut map = BTreeMap::new();
        collect_items(&form0, &mut map);
        (form0, map)
    }

    #[test]
    fn detect_probe_layout_by_output_bodies_not_source_xml() {
        // 8.3.20: Field 57/raw0=35, тело PDFDocumentField платформой отброшено.
        let (form0, bodies) = form0_with("49", vec![item_body("35", "100", 57)]);
        let probe = detect_probe_layout(&form0, &bodies).unwrap();
        assert_eq!(probe.layout, "49");
        assert!(!probe.is_new_49);
        assert!(!bodies.contains_key("200"));

        // 8.3.21/8.3.22: Field 59/raw0=37 и тело PDFDocumentField 60/37.
        let (form0, bodies) = form0_with(
            "49",
            vec![item_body("37", "100", 59), item_body("37", "200", 60)],
        );
        let probe = detect_probe_layout(&form0, &bodies).unwrap();
        assert_eq!(probe.layout, "49");
        assert!(probe.is_new_49);

        // Достаточно одного маркера: Field 59/37 без PDF-тела...
        let (form0, bodies) = form0_with("49", vec![item_body("37", "100", 59)]);
        assert!(detect_probe_layout(&form0, &bodies).unwrap().is_new_49);
        // ...или только PDF-тело 60/37.
        let (form0, bodies) = form0_with("49", vec![item_body("37", "200", 60)]);
        assert!(detect_probe_layout(&form0, &bodies).unwrap().is_new_49);

        // 4/50: layout 50 из props[0], отдельный is_new_49 не нужен.
        let (form0, bodies) = form0_with(
            "50",
            vec![item_body("37", "100", 59), item_body("37", "200", 60)],
        );
        let probe = detect_probe_layout(&form0, &bodies).unwrap();
        assert_eq!(probe.layout, "50");
        assert!(!probe.is_new_49);
    }

    #[test]
    fn detect_probe_layout_rejects_unknown_layout() {
        let (form0, bodies) = form0_with("51", vec![]);
        let err = detect_probe_layout(&form0, &bodies).unwrap_err();
        assert!(err.contains("неизвестная раскладка"), "{err}");
    }

    #[test]
    fn epf_platform_code_reads_version_entry() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let code = |name: &str| {
            let epf = container::read_epf(&root.join(name)).unwrap();
            epf_platform_code(&epf)
        };
        assert_eq!(code("tests/fixtures/Oracle459Features.epf"), Some(80504));
        assert_eq!(code("tests/fixtures/Oracle450Features.epf"), Some(80323));
        assert_eq!(code("tests/fixtures/Oracle449BaseForm.epf"), Some(80320));
        let mk = |code: u32| {
            let text = format!("\u{feff}{{\r\n{{216,0,\r\n{{{code},0}}\r\n}}\r\n}}");
            vec![container::Entry {
                name: "version".into(),
                data: text.into_bytes(),
            }]
        };
        assert_eq!(epf_platform_code(&mk(80501)), Some(80501));
        assert_eq!(epf_platform_code(&mk(80504)), Some(80504));
        assert_eq!(
            epf_platform_code(&[container::Entry {
                name: "version".into(),
                data: b"garbage".to_vec(),
            }]),
            None
        );
        assert_eq!(epf_platform_code(&[]), None);
    }

    #[test]
    fn emit_baseline_851_xml_221_without_representable_document_field() {
        let dir = temp_dir("emit851");
        emit_baseline(&dir, "8.5.1").unwrap();
        for rel in [
            "ProbeAll.xml",
            "ProbeAll/Forms/Форма.xml",
            "ProbeAll/Forms/Форма/Ext/Form.xml",
        ] {
            let text = read_text(&dir.join(rel)).unwrap();
            assert!(text.contains("version=\"2.21\""), "{rel}");
            assert!(!text.contains("version=\"2.22\""), "{rel}");
            assert!(!text.contains("version=\"2.13\""), "{rel}");
        }
        let form = read_text(&dir.join("ProbeAll/Forms/Форма/Ext/Form.xml")).unwrap();
        assert!(!form.contains("RepresentableDocumentField"));
        assert!(form.contains("<RowActionsPanel "));
        assert!(form.contains("<SelectedItemsActionsPanel "));
        let _ = std::fs::remove_dir_all(&dir);

        let dir85 = temp_dir("emit854");
        emit_baseline(&dir85, "8.5").unwrap();
        let form85 = read_text(&dir85.join("ProbeAll/Forms/Форма/Ext/Form.xml")).unwrap();
        assert!(form85.contains("version=\"2.22\""));
        assert!(form85.contains("RepresentableDocumentField"));
        let _ = std::fs::remove_dir_all(&dir85);
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "onec-form-tool-oracle-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn learn_baseline_8320_not_new_49_and_8321_detected() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        // 8.3.20: исходный ProbeAll содержит PDFDocumentField (emit-baseline
        // всегда его пишет), но платформа 8.3.20 его отбросила; результат
        // сборки — старые тела Field 57/35 без PDF-тела.
        let dir = temp_dir("8320");
        let form_xml = dir.join("ProbeAll/Forms/Форма/Ext/Form.xml");
        std::fs::create_dir_all(form_xml.parent().unwrap()).unwrap();
        std::fs::write(
            &form_xml,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<Form xmlns="http://v8.1c.ru/8.3/xcf/logform" version="2.13">
<ChildItems>
<PDFDocumentField name="PDF" id="999"/>
</ChildItems>
</Form>"#,
        )
        .unwrap();
        std::fs::copy(
            root.join("tests/fixtures/Oracle449Features.epf"),
            dir.join("out.epf"),
        )
        .unwrap();
        let out20 = dir.join("data_out");
        std::fs::create_dir_all(&out20).unwrap();
        learn_baseline(&dir, &out20).expect("learn-baseline 8.3.20 не должен падать");
        assert!(
            !out20.join("templates_449.json").exists(),
            "8.3.20 не должен перезаписывать штатные шаблоны 4/49"
        );
        let oracle: Value = serde_json::from_str(
            &std::fs::read_to_string(out20.join("templates_oracle_449.json")).unwrap(),
        )
        .unwrap();
        assert!(
            oracle.get("PDFDocumentField").is_none(),
            "в данные 8.3.20 не должен попасть PDFDocumentField"
        );
        let _ = std::fs::remove_dir_all(&dir);

        // 8.3.21: результат сборки содержит Field 59/37 и тело PDFDocumentField;
        // learn-baseline распознаёт новое поколение 4/49 и учит PDFDocumentField.
        let dir = temp_dir("8321");
        let form_xml = dir.join("ProbeAll/Forms/Форма/Ext/Form.xml");
        std::fs::create_dir_all(form_xml.parent().unwrap()).unwrap();
        std::fs::write(
            &form_xml,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<Form xmlns="http://v8.1c.ru/8.3/xcf/logform" version="2.14">
<ChildItems>
<PDFDocumentField name="PDFПоле" id="200"/>
</ChildItems>
</Form>"#,
        )
        .unwrap();
        std::fs::copy(
            root.join("tests/fixtures/Oracle8321Features.epf"),
            dir.join("out.epf"),
        )
        .unwrap();
        let out21 = dir.join("data_out");
        std::fs::create_dir_all(&out21).unwrap();
        learn_baseline(&dir, &out21).expect("learn-baseline 8.3.21 должен пройти");
        assert!(out21.join("templates_449.json").exists());
        let oracle: Value = serde_json::from_str(
            &std::fs::read_to_string(out21.join("templates_oracle_449.json")).unwrap(),
        )
        .unwrap();
        assert!(oracle["PDFDocumentField"].is_string());
        let meta: Value = serde_json::from_str(
            &std::fs::read_to_string(out21.join("item_meta_449.json")).unwrap(),
        )
        .unwrap();
        assert!(meta["PDFDocumentField"].is_object());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn learn_baseline_851_detected_by_version_entry() {
        let dir = temp_dir("learn851");
        let form_xml = dir.join("ProbeAll/Forms/Форма/Ext/Form.xml");
        std::fs::create_dir_all(form_xml.parent().unwrap()).unwrap();
        std::fs::write(
            &form_xml,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<Form xmlns="http://v8.1c.ru/8.3/xcf/logform" version="2.21">
<ChildItems>
<InputField name="F" id="100"/>
</ChildItems>
</Form>"#,
        )
        .unwrap();
        let mut props = vec![Node::atom("59")];
        props.resize(58, Node::atom("0"));
        let mut body = item_body("48", "100", 53);
        body[6] = Node::string("F");
        let form0 = Node::List(vec![
            Node::atom("4"),
            Node::List(props),
            Node::List(vec![Node::List(body)]),
        ]);
        let mut form0_text = String::new();
        compact(&form0, &mut form0_text);
        let mut form0_bytes = vec![0xef, 0xbb, 0xbf];
        form0_bytes.extend_from_slice(form0_text.as_bytes());
        let mut entries = vec![
            container::Entry {
                name: "version".into(),
                data: "\u{feff}{\r\n{216,0,\r\n{80501,0}\r\n}\r\n}"
                    .as_bytes()
                    .to_vec(),
            },
            container::Entry {
                name: "11111111-1111-4111-8111-111111111111.0".into(),
                data: form0_bytes,
            },
        ];
        let epf = container::write_epf(&mut entries).unwrap();
        std::fs::write(dir.join("out.epf"), epf).unwrap();
        let out = dir.join("data_out");
        std::fs::create_dir_all(&out).unwrap();
        learn_baseline(&dir, &out).expect("learn-baseline 8.5.1 должен пройти");
        assert!(out.join("templates_851.json").exists());
        assert!(out.join("templates_oracle_851.json").exists());
        assert!(out.join("item_meta_851.json").exists());
        assert!(!out.join("templates_459.json").exists());
        assert!(!out.join("templates_oracle_459.json").exists());
        let standard: Value =
            serde_json::from_str(&std::fs::read_to_string(out.join("templates_851.json")).unwrap())
                .unwrap();
        assert!(standard["FormHead"].is_string());
        assert!(standard["FormTail"].is_string());
        assert!(standard["InputField"].is_string());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn learn_props_851_detected_by_version_entry() {
        for (code, expected) in [
            (80501u32, "oracle_props_851.json"),
            (80504, "oracle_props_459.json"),
        ] {
            let dir = temp_dir(&format!("learnprops{code}"));
            let fp = dir.join("FormProps");
            std::fs::create_dir_all(&fp).unwrap();
            std::fs::write(fp.join("manifest.json"), r#"{"forms":[]}"#).unwrap();
            let mut entries = vec![container::Entry {
                name: "version".into(),
                data: format!("\u{feff}{{\r\n{{216,0,\r\n{{{code},0}}\r\n}}\r\n}}").into_bytes(),
            }];
            let epf = container::write_epf(&mut entries).unwrap();
            std::fs::write(fp.join("out.epf"), epf).unwrap();
            let catalog = dir.join("catalog.json");
            std::fs::write(
                &catalog,
                r#"{"value_types":{},"object_types":{"Form":{"properties":{}}}}"#,
            )
            .unwrap();
            let out = dir.join("data");
            std::fs::create_dir_all(&out).unwrap();
            learn_props(&dir, &catalog, &out).unwrap();
            assert!(out.join(expected).exists(), "ожидался {expected}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn complete_catalog_props_reproduces_854_special_entries() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let catalog: Value = serde_json::from_str(
            &std::fs::read_to_string(root.join("tools/platform_logform_catalog_85.json")).unwrap(),
        )
        .unwrap();
        let committed: Value = serde_json::from_str(
            &std::fs::read_to_string(root.join("data/oracle_props_459.json")).unwrap(),
        )
        .unwrap();
        let obj_types = catalog["object_types"].as_object().unwrap();
        let committed_ctx = committed["contexts"].as_object().unwrap();

        // Эмулируем learn-props: вспомогательные/непробные контексты уже
        // заполнены structural-записями, а Form и пробные контексты — нет.
        let mut contexts = Map::new();
        for (ctx, cval) in committed_ctx {
            if ctx == "Form" {
                continue;
            }
            let mut pre = Map::new();
            if let Some(props) = cval.as_object() {
                for (pn, v) in props {
                    if v.get("codec").and_then(Value::as_str) == Some("structural") {
                        pre.insert(pn.clone(), v.clone());
                    }
                }
            }
            if !pre.is_empty() {
                contexts.insert(ctx.clone(), Value::Object(pre));
            }
        }
        complete_catalog_props(&mut contexts, obj_types);
        for prop in [
            "ScaleVariant",
            "WindowViewMode",
            "CreateButtonsGroupPicture",
        ] {
            assert_eq!(
                contexts["Form"][prop], committed_ctx["Form"][prop],
                "Form.{prop}"
            );
        }
        let mut panels = 0usize;
        for (ctx, info) in obj_types {
            let Some(props) = info.get("properties").and_then(Value::as_object) else {
                continue;
            };
            for pn in ["RowActionsPanel", "SelectedItemsActionsPanel"] {
                if !props.contains_key(pn) {
                    continue;
                }
                let expected = &committed_ctx[ctx][pn];
                assert_eq!(&contexts[ctx][pn], expected, "{ctx}.{pn}");
                if expected.get("codec").and_then(Value::as_str) == Some("platform_rejected") {
                    panels += 1;
                }
            }
        }
        assert_eq!(panels, 76);
    }

    #[test]
    fn complete_catalog_props_reproduces_851_special_entries() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let catalog: Value = serde_json::from_str(
            &std::fs::read_to_string(root.join("tools/platform_logform_catalog_851.json")).unwrap(),
        )
        .unwrap();
        let committed: Value = serde_json::from_str(
            &std::fs::read_to_string(root.join("data/oracle_props_851.json")).unwrap(),
        )
        .unwrap();
        let obj_types = catalog["object_types"].as_object().unwrap();
        let committed_ctx = committed["contexts"].as_object().unwrap();

        let mut contexts = Map::new();
        for (ctx, cval) in committed_ctx {
            if ctx == "Form" {
                continue;
            }
            let mut pre = Map::new();
            if let Some(props) = cval.as_object() {
                for (pn, v) in props {
                    if v.get("codec").and_then(Value::as_str) == Some("structural") {
                        pre.insert(pn.clone(), v.clone());
                    }
                }
            }
            if !pre.is_empty() {
                contexts.insert(ctx.clone(), Value::Object(pre));
            }
        }
        complete_catalog_props(&mut contexts, obj_types);
        for prop in [
            "ScaleVariant",
            "WindowViewMode",
            "CreateButtonsGroupPicture",
        ] {
            assert_eq!(
                contexts["Form"][prop], committed_ctx["Form"][prop],
                "Form.{prop}"
            );
            let note = contexts["Form"][prop]["note"].as_str().unwrap();
            assert!(note.contains("8.5.1"), "Form.{prop}: {note}");
        }
        let mut panels = 0usize;
        for (ctx, info) in obj_types {
            let Some(props) = info.get("properties").and_then(Value::as_object) else {
                continue;
            };
            for pn in ["RowActionsPanel", "SelectedItemsActionsPanel"] {
                if !props.contains_key(pn) {
                    continue;
                }
                let expected = &committed_ctx[ctx][pn];
                assert_eq!(&contexts[ctx][pn], expected, "{ctx}.{pn}");
                if expected.get("codec").and_then(Value::as_str) == Some("platform_rejected") {
                    panels += 1;
                }
            }
        }
        assert_eq!(panels, 74);
    }
}
