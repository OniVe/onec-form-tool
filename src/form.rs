//! Сборка управляемой формы 1С (Designer XML 2.13 -> бинарная форма 4/49).

use crate::brace::{self, Node};
use crate::bundle::{FormLayoutCodec, FormPath, OracleProp, PathSeg, PlatformProfile, PropSpec};
use crate::pathsafe::{checked_join, validate_path_name};
use crate::xml::{self, XNode};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const FORMID: &str = "02023637-7868-4a5f-8576-835a76e0c9ba";
const CMDID: &str = "409b9a53-7f7e-4178-86c1-33176c7c7a7a";
const CLASS_GROUP: &str = "cd5394d0-7dda-4b56-8927-93ccbe967a01";
const CLASS_FIELD: &str = "77ffcc29-7f2d-4223-b22f-19666e7250ba";
const CLASS_BUTTON: &str = "a9f3b1ac-f51b-431e-b102-55a69acdecad";
const CLASS_TABLE: &str = "143c00f7-a42d-4cd7-9189-88e4467dc768";
const CLASS_ADDITION: &str = "c5259a1d-518a-4afd-b98d-0176027e4feb";

const DESTIME_GUID: &str = "0e704aa2-07bd-48b9-8223-a0212c4d5fc2";
const ZERO_UUID: &str = "00000000-0000-0000-0000-000000000000";
const MAIN_TABLE_TYPE_GUID: &str = "fc01b5df-97fe-449b-83d4-218a090e681e";
const KEY_FIELDS_GUID: &str = "51e7a0d2-530b-11d4-b98a-008048da3034";
const ORDER_DOC_GUID: &str = "11743ff3-2db3-4cfc-9404-90ed8209437f";
const DATA_PARAMETERS_DOC_GUID: &str = "6217eee1-6289-49d2-9315-d87888cd2d62";
const FILTER_DOC_GUID: &str = "f6841c6b-6c71-4c82-ae9e-d08b49db326c";
const APPEARANCE_DOC_GUID: &str = "93de27ad-a2d8-4b10-a82b-483c9b0648fe";
const GROUP_DOC_GUID: &str = "e2e2f2e9-e309-4212-9c70-3ab32dd93b4d";
const GROUP_PRESENTATION_GUID: &str = "87024738-fc2a-4436-ada1-df79d395c424";
const PERIOD_TYPE_GUID: &str = "2fdc88ec-7c9b-43cd-8ba5-873f043bdd88";

/// Спец-случай раскладки 4/59 (8.5.x): `PictureField.TextColor`/`PictureColor`
/// меняют два вложенных слота шаблонного списка raw39 (индексы
/// `RAW39_COLOR_SLOT_A` и `RAW39_COLOR_SLOT_B`), а oracle-схема хранит только
/// общий путь `[RAW39_ROOT]`. Шаблонный список raw39 имеет длину
/// `RAW39_TEMPLATE_LEN`; для другого корня/длины спец-случай не применяется.
const RAW39_ROOT: usize = 39;
const RAW39_TEMPLATE_LEN: usize = 26;
const RAW39_COLOR_SLOT_A: usize = 10;
const RAW39_COLOR_SLOT_B: usize = 25;

pub struct FormDescriptor {
    pub uuid: String,
    pub name: String,
    pub synonym: Vec<(String, String)>,
    pub comment: String,
    pub form_type: FormType,
    pub include_help_in_contents: bool,
    pub use_purposes: Vec<UsePurpose>,
    pub extended_presentation: Vec<(String, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormType {
    Managed,
    Ordinary,
}

impl FormType {
    fn code(self) -> &'static str {
        match self {
            FormType::Managed => "1",
            FormType::Ordinary => "0",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsePurpose {
    PlatformApplication,
    MobilePlatformApplication,
}

impl UsePurpose {
    fn code(self) -> &'static str {
        match self {
            UsePurpose::PlatformApplication => "1",
            UsePurpose::MobilePlatformApplication => "2",
        }
    }
}

pub struct FormBuilt {
    pub header: Node,
    pub form0: Node,
    pub columns: Vec<String>,
    pub value_list_columns: Vec<String>,
    pub linked_columns: Vec<(String, String)>,
    pub metadata_refs: Vec<MetadataRef>,
    pub type_refs: Vec<(String, String, String)>,
}

#[derive(Clone)]
pub struct MetadataRef {
    pub uuid: String,
    pub kind: String,
    pub blocks: Vec<(String, String)>,
}

fn parse_tok(s: &str) -> Result<Node, String> {
    let t = s.trim();
    if t.is_empty() {
        return Ok(Node::atom(""));
    }
    if t.starts_with('{') || t.starts_with('"') {
        brace::parse(t)
    } else {
        Ok(Node::atom(t))
    }
}

fn numeric_path(path: &[PathSeg]) -> Result<Vec<usize>, String> {
    let mut out = Vec::with_capacity(path.len());
    for p in path {
        match p {
            PathSeg::Idx(i) => out.push(*i),
            PathSeg::Key(k) => return Err(format!("путь с ключом '{k}' пока не поддержан")),
        }
    }
    Ok(out)
}

fn bag_key(path: &[PathSeg]) -> Option<String> {
    match path {
        [PathSeg::Key(first), second] if first == "bag" => match second {
            PathSeg::Key(k) => Some(k.clone()),
            PathSeg::Idx(i) => Some(i.to_string()),
        },
        _ => None,
    }
}

fn atom_str(node: &Node) -> Option<&str> {
    match node {
        Node::Atom(s) => Some(s.as_str()),
        _ => None,
    }
}

fn get_path<'a>(body: &'a [Node], path: &[usize]) -> Option<&'a Node> {
    let (first, rest) = path.split_first()?;
    let mut node = body.get(*first)?;
    for idx in rest {
        node = node.as_list()?.get(*idx)?;
    }
    Some(node)
}

fn set_in_list(list: &mut [Node], path: &[usize], value: Node) -> Result<(), String> {
    let (first, rest) = path
        .split_first()
        .ok_or_else(|| "пустой путь".to_string())?;
    let slot = list
        .get_mut(*first)
        .ok_or_else(|| format!("нет слота {first}"))?;
    if rest.is_empty() {
        *slot = value;
        Ok(())
    } else {
        let sub = slot
            .as_list_mut()
            .ok_or_else(|| format!("слот {first} не список"))?;
        set_in_list(sub, rest, value)
    }
}

fn default_mv_block() -> Node {
    brace::parse(r#"{1,2,0,0,2,{7,3,0,1,100},{3,4,{0}},{3,4,{0}},{4,0,{0},"",-1,-1,1,0,""},{0},"",{"Pattern"},{0},"",{"Pattern"},{0},"",{"Pattern"},0,0}"#)
        .expect("default multiple-values block")
}

fn normalize_crlf(s: &str) -> String {
    let s = s.replace("\r\n", "\n").replace('\r', "\n");
    s.replace('\n', "\r\n")
}

fn xml_text_clean(s: &str) -> String {
    normalize_crlf(s)
}

pub(crate) fn parse_lstr(el: Option<&XNode>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Some(el) = el else { return out };
    for item in el.children.iter().filter(|c| c.local == "item") {
        let lang = item
            .child("lang")
            .map(|n| n.deep_text_trim())
            .unwrap_or_default();
        let content = item
            .child("content")
            .map(|n| xml_text_clean(&n.deep_text()))
            .unwrap_or_default();
        out.push((lang, content));
    }
    out
}

/// Строгий разбор локализованной строки дескриптора: пустой элемент либо
/// только `v8:item` из `v8:lang` и `v8:content`; прочие структуры — ошибка.
pub(crate) fn parse_lstr_strict(el: &XNode, what: &str) -> Result<Vec<(String, String)>, String> {
    if el.children.is_empty() {
        if !el.deep_text_trim().is_empty() {
            return Err(format!(
                "{what}: ожидалась локализованная строка (v8:item/v8:lang/v8:content)"
            ));
        }
        return Ok(Vec::new());
    }
    if !el.text.trim().is_empty() {
        return Err(format!("{what}: неожиданный текст вне v8:item"));
    }
    let mut out = Vec::new();
    for item in &el.children {
        if item.local != "item" {
            return Err(format!(
                "{what}: элемент <{}> не поддержан (ожидался v8:item)",
                item.local
            ));
        }
        if !item.text.trim().is_empty() {
            return Err(format!("{what}: неожиданный текст в v8:item"));
        }
        let mut lang: Option<String> = None;
        let mut content: Option<String> = None;
        for c in &item.children {
            match c.local.as_str() {
                "lang" => {
                    if lang.is_some() {
                        return Err(format!("{what}: v8:item: повторный v8:lang"));
                    }
                    if !c.children.is_empty() {
                        return Err(format!("{what}: v8:lang содержит вложенные элементы"));
                    }
                    let v = c.deep_text_trim();
                    if v.is_empty() {
                        return Err(format!("{what}: v8:item: пустой v8:lang"));
                    }
                    lang = Some(v);
                }
                "content" => {
                    if content.is_some() {
                        return Err(format!("{what}: v8:item: повторный v8:content"));
                    }
                    if !c.children.is_empty() {
                        return Err(format!("{what}: v8:content содержит вложенные элементы"));
                    }
                    content = Some(xml_text_clean(&c.deep_text()));
                }
                other => {
                    return Err(format!("{what}: v8:item: элемент <{other}> не поддержан"));
                }
            }
        }
        let lang = lang.ok_or_else(|| format!("{what}: v8:item: нет v8:lang"))?;
        let content = content.ok_or_else(|| format!("{what}: v8:item: нет v8:content"))?;
        out.push((lang, content));
    }
    Ok(out)
}

/// Локализованная строка в метаданных: `{count,"lang","text",...}`.
pub(crate) fn lstr_meta(items: &[(String, String)]) -> Node {
    let mut out = vec![Node::atom(items.len().to_string())];
    for (lang, text) in items {
        out.push(Node::string(lang.clone()));
        out.push(Node::string(text.clone()));
    }
    Node::List(out)
}

/// Локализованная строка в теле формы: `{1,count,{"lang","text"},...}`.
fn lstr_form(el: Option<&XNode>) -> Node {
    let items = parse_lstr(el);
    let mut out = vec![Node::atom("1"), Node::atom(items.len().to_string())];
    for (lang, text) in items {
        out.push(Node::List(vec![Node::string(lang), Node::string(text)]));
    }
    Node::List(out)
}

fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn wrap_base64_str(s: &str) -> String {
    if s.len() <= 64 {
        return s.to_string();
    }
    let mut out = String::new();
    let mut rest = s;
    while !rest.is_empty() {
        if !out.is_empty() {
            out.push_str("\r\r\n");
        }
        let n = 64.min(rest.len());
        out.push_str(&rest[..n]);
        rest = &rest[n..];
    }
    out
}

fn typed(kind: &str, value: Node) -> Node {
    Node::List(vec![Node::string(kind), value])
}

/// Лексическая проверка xs:decimal: необязательный знак, цифры и не более
/// одной десятичной точки (допускаются формы `1`, `1.5`, `.5`, `1.`).
fn is_decimal_lexeme(value: &str) -> bool {
    let digits = value.strip_prefix(['+', '-']).unwrap_or(value);
    if digits.is_empty() {
        return false;
    }
    let mut parts = digits.split('.');
    let left = parts.next().unwrap_or("");
    let right = parts.next();
    if parts.next().is_some() {
        return false;
    }
    let all_digits = |s: &str| s.chars().all(|c| c.is_ascii_digit());
    match right {
        None => !left.is_empty() && all_digits(left),
        Some(r) => all_digits(left) && all_digits(r) && (!left.is_empty() || !r.is_empty()),
    }
}

fn default_picture() -> Node {
    brace::parse("{4,0,{0},\"\",-1,-1,1,0,\"\"}").expect("картинка по умолчанию")
}

fn embedded_doc(guid: &str, bytes: &[u8]) -> Node {
    Node::List(vec![
        Node::string("#"),
        Node::atom(guid),
        Node::List(vec![Node::atom(format!(
            "#base64:{}",
            base64_encode(bytes)
        ))]),
    ])
}

fn xml_doc(local: &str, body: &str) -> Vec<u8> {
    let mut out = vec![0xef, 0xbb, 0xbf];
    out.extend_from_slice(b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n");
    if body.is_empty() {
        out.extend_from_slice(
            format!(
                "<{local} xmlns=\"http://v8.1c.ru/8.1/data-composition-system/settings\" xmlns:xs=\"http://www.w3.org/2001/XMLSchema\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"/>"
            )
            .as_bytes(),
        );
    } else {
        out.extend_from_slice(
            format!(
                "<{local} xmlns=\"http://v8.1c.ru/8.1/data-composition-system/settings\" xmlns:xs=\"http://www.w3.org/2001/XMLSchema\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">\r\n"
            )
            .as_bytes(),
        );
        out.extend_from_slice(body.as_bytes());
        out.extend_from_slice(format!("</{local}>").as_bytes());
    }
    out
}

const NS_SETTINGS: &str = "http://v8.1c.ru/8.1/data-composition-system/settings";
const NS_CORE: &str = "http://v8.1c.ru/8.1/data-composition-system/core";
const NS_UI: &str = "http://v8.1c.ru/8.1/data/ui";
const NS_XS: &str = "http://www.w3.org/2001/XMLSchema";

fn xml_escape_simple(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn qname_uri(prefix: &str) -> Option<&'static str> {
    match prefix {
        "dcsset" => Some(NS_SETTINGS),
        "dcscor" => Some(NS_CORE),
        "v8ui" | "d5p1" => Some(NS_UI),
        "xs" => Some(NS_XS),
        _ => None,
    }
}

pub(crate) fn metadata_class_id(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "Catalog" => "cf4abea6-37b2-11d4-940f-008048da11f9",
        "Document" => "061d872a-5787-460e-95ac-ed74ea3a3e84",
        "InformationRegister" => "13134201-f60b-11d5-a3c7-0050bae0a776",
        "AccumulationRegister" => "b64d9a40-1642-11d6-a3c7-0050bae0a776",
        "AccountingRegister" => "2deed9b8-0056-4ffe-a473-c20a6c32a0bc",
        "CalculationRegister" => "f2de87a8-64e5-45eb-a22d-b3aedab050e7",
        "ChartOfCharacteristicTypes" => "82a1b659-b220-4d94-a9bd-14d757b95a48",
        "ChartOfAccounts" => "238e7e88-3c5f-48b2-8a3b-81ebbecb20ed",
        "ChartOfCalculationTypes" => "30b100d6-b29f-47ac-aec7-cb8ca8a54767",
        "ExchangePlan" => "857c4a91-e5f4-4fac-86ec-787626f1c108",
        "BusinessProcess" => "fcd3404e-1523-48ce-9bc0-ecdb822684a1",
        "Task" => "3e63355c-1378-4953-be9b-1deb5fb6bec5",
        "Enum" => "f6a80749-5ad7-400b-8519-39dc5dff2542",
        "DataProcessor" => "bf845118-327b-4682-b5c6-285d2a0eb296",
        "Report" => "631b75a0-29e2-11d6-a3c7-0050bae0a776",
        "CommonTemplate" => "0c89c792-16c3-11d5-b96b-0050bae0a95d",
        "SettingsStorage" => "46b4cd97-fd13-4eaa-aba2-3bddd7699218",
        _ => return None,
    })
}

pub(crate) fn metadata_form_class_id(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "Catalog" => "fdf816d2-1ead-11d5-b975-0050bae0a95d",
        "Document" => "fb880e93-47d7-4127-9357-a20e69c17545",
        "InformationRegister" => "13134204-f60b-11d5-a3c7-0050bae0a776",
        "AccumulationRegister" => "b64d9a44-1642-11d6-a3c7-0050bae0a776",
        "AccountingRegister" => "d3b5d6eb-4ea2-4610-a3e2-624d4e815934",
        "CalculationRegister" => "a2cb086c-db98-43e4-a1a9-0760ab048f8d",
        "ChartOfCharacteristicTypes" => "eb2b78a8-40a6-4b7e-b1b3-6ca9966cbc94",
        "ChartOfAccounts" => "5372e285-03db-4f8c-8565-fe56f1aea40e",
        "ChartOfCalculationTypes" => "a7f8f92a-7a4b-484b-937e-42d242e64144",
        "ExchangePlan" => "87c509ab-3d38-4d67-b379-aca796298578",
        "BusinessProcess" => "3f7a8120-b71a-4265-98bf-4d9bc09b7719",
        "Task" => "3f58cbfb-4172-4e54-be49-561a579bb38b",
        "DataProcessor" => "d5b0e5ed-256d-401c-9c36-f630cafd8a62",
        "Report" => "a3b368c0-29e2-11d6-a3c7-0050bae0a776",
        _ => return None,
    })
}

pub(crate) fn metadata_folder(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "Catalog" => "Catalogs",
        "Document" => "Documents",
        "InformationRegister" => "InformationRegisters",
        "AccumulationRegister" => "AccumulationRegisters",
        "AccountingRegister" => "AccountingRegisters",
        "CalculationRegister" => "CalculationRegisters",
        "ChartOfCharacteristicTypes" => "ChartsOfCharacteristicTypes",
        "ChartOfAccounts" => "ChartsOfAccounts",
        "ChartOfCalculationTypes" => "ChartsOfCalculationTypes",
        "ExchangePlan" => "ExchangePlans",
        "BusinessProcess" => "BusinessProcesses",
        "Task" => "Tasks",
        "Enum" => "Enums",
        "DataProcessor" => "DataProcessors",
        "Report" => "Reports",
        "CommonTemplate" => "CommonTemplates",
        "SettingsStorage" => "SettingsStorages",
        _ => return None,
    })
}

fn serialize_settings_node(
    node: &XNode,
    depth: usize,
    default_ns: &str,
    parent_local: &str,
) -> String {
    let local = node.local.as_str();
    let elem_ns = if default_ns == NS_CORE || (parent_local == "appearance" && local == "item") {
        NS_CORE
    } else {
        NS_SETTINGS
    };
    let indent = "\t".repeat(depth);
    let mut attrs = String::new();
    let child_default = if elem_ns != default_ns {
        attrs.push_str(&format!(" xmlns=\"{elem_ns}\""));
        elem_ns
    } else {
        default_ns
    };
    if let Some(ty) = node.attr_ns(xml::NS_XSI, "type") {
        let (uri, local_ty, _orig_prefix) = if let Some((p, l)) = ty.split_once(':') {
            let uri = qname_uri(p).unwrap_or("");
            (uri, l.to_string(), p)
        } else {
            (child_default, ty.to_string(), "")
        };
        let (prefix, decl) = if uri == child_default {
            (None, None)
        } else if uri == NS_XS {
            (Some("xs"), None)
        } else if uri == NS_SETTINGS {
            (Some("dcsset"), Some(("dcsset", NS_SETTINGS)))
        } else if uri == NS_CORE {
            (Some("dcscor"), Some(("dcscor", NS_CORE)))
        } else if uri == NS_UI {
            (Some("d5p1"), Some(("d5p1", NS_UI)))
        } else {
            (None, None)
        };
        if let Some((p, u)) = decl {
            attrs.push_str(&format!(" xmlns:{p}=\"{u}\""));
        }
        let ty_val = match prefix {
            Some(p) => format!("{p}:{local_ty}"),
            None => local_ty,
        };
        attrs.push_str(&format!(" xsi:type=\"{}\"", xml_escape_simple(&ty_val)));
    }
    for a in &node.attrs {
        if a.local == "type" && a.ns == xml::NS_XSI {
            continue;
        }
        if a.local.starts_with("xmlns") {
            continue;
        }
        attrs.push_str(&format!(" {}=\"{}\"", a.local, xml_escape_simple(&a.value)));
    }
    let has_children = !node.children.is_empty();
    if !has_children {
        let text = xml_escape_simple(&node.deep_text());
        if text.is_empty() {
            return format!("{indent}<{local}{attrs}/>\r\n");
        }
        return format!("{indent}<{local}{attrs}>{text}</{local}>\r\n");
    }
    let mut out = format!("{indent}<{local}{attrs}>\r\n");
    for c in &node.children {
        out.push_str(&serialize_settings_node(c, depth + 1, child_default, local));
    }
    out.push_str(&format!("{indent}</{local}>\r\n"));
    out
}

fn serialize_settings_children(container: &XNode, default_ns: &str, parent_local: &str) -> String {
    let mut out = String::new();
    for c in &container.children {
        out.push_str(&serialize_settings_node(c, 1, default_ns, parent_local));
    }
    out
}

fn server_state() -> Node {
    let xml = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<UniversalListServerOnlyState xmlns=\"\" xmlns:xs=\"http://www.w3.org/2001/XMLSchema\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"/>";
    let mut bytes = vec![0xef, 0xbb, 0xbf];
    bytes.extend_from_slice(xml.as_bytes());
    let mut raw = vec![0x41, 0xc1];
    let (first, rest) = bytes.split_at(bytes.len().min(2));
    for chunk in std::iter::once(first).chain(rest.chunks(32768)) {
        if chunk.len() < 256 {
            raw.push(0x9a);
            raw.push(chunk.len() as u8);
        } else {
            raw.push(0x9b);
            raw.extend_from_slice(&(chunk.len() as u16).to_le_bytes());
        }
        raw.extend_from_slice(chunk);
    }
    raw.extend_from_slice(b"  ");
    Node::string(wrap_base64_str(&base64_encode(&raw)))
}

fn roles_default() -> Node {
    Node::List(vec![
        Node::atom("0"),
        Node::List(vec![
            Node::atom("0"),
            Node::List(vec![Node::string("B"), Node::atom("1")]),
            Node::atom("0"),
        ]),
    ])
}

#[derive(Clone)]
struct AttrInfo {
    name: String,
    id: String,
    columns: Vec<(String, String)>,
    kind: AttrKind,
    type_clsid: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AttrKind {
    Other,
    ValueListType,
    DynamicList,
}

struct ItemBuilt {
    class_uuid: String,
    body: Node,
}

struct Builder<'a> {
    profile: &'a PlatformProfile,
    layout_codec: FormLayoutCodec,
    desc: &'a FormDescriptor,
    owner_type_id: &'a str,
    attrs: Vec<AttrInfo>,
    commands: Vec<(String, String)>,
    items: HashMap<String, String>,
    columns_out: Vec<String>,
    config_root: Option<PathBuf>,
    dynamic_fields: HashMap<String, Vec<String>>,
    metadata_refs: RefCell<Vec<MetadataRef>>,
    linked_columns: RefCell<Vec<(String, String)>>,
    type_refs: RefCell<Vec<(String, String, String)>>,
    is_report: bool,
    file_uuid: String,
    owner_name: String,
}

// Публичная точка входа сборки формы: параметры — входные данные формы
// (профиль, дескриптор, владелец, раскладка, модуль, конфиг, uuid).
#[allow(clippy::too_many_arguments)]
pub fn build_form(
    profile: &PlatformProfile,
    desc: &FormDescriptor,
    owner_name: &str,
    owner_type_id: &str,
    layout_xml: &str,
    module_text: &str,
    config_root: Option<&Path>,
    is_report: bool,
    file_uuid: &str,
) -> Result<FormBuilt, String> {
    // Точка входа сборки формы: раскладка/формат профиля проверяются здесь же,
    // чтобы неподдерживаемый формат (4/50, 5/*, рассогласование) не попал в form0.
    let layout_codec = profile.validate()?;
    let root = xml::parse(layout_xml)?;
    if root.local != "Form" {
        return Err(format!(
            "форма {}: ожидался корень Form, найден {}",
            desc.name, root.local
        ));
    }
    crate::bundle::validate_source_xml_version(
        root.attr("version"),
        profile,
        &format!("форма {}", desc.name),
    )?;
    let attrs = collect_attrs(&root)?;
    let dynamic_fields = collect_dynamic_fields(&root, &attrs);
    let mut columns_out = Vec::new();
    for a in &attrs {
        for (_, cid) in &a.columns {
            columns_out.push(cid.clone());
        }
    }
    let value_list_columns = collect_used_value_list_columns(&root, &attrs);
    // Платформа добавляет report-bag только к формам отчёта, размеченным
    // отчётными свойствами; обычная управляемая форма (например,
    // вспомогательная форма отчёта без ReportFormType) кодируется как форма
    // обработки.
    let report_form_layout = is_report
        && [
            "ReportFormType",
            "AutoShowState",
            "ReportResultViewMode",
            "ReportResult",
            "DetailsData",
            "VariantAppearance",
        ]
        .iter()
        .any(|tag| root.child(tag).is_some());
    let commands = collect_commands(&root);
    let mut items = HashMap::new();
    let mut max_id: i64 = 0;
    if let Some(acb) = root.child("AutoCommandBar") {
        collect_items(acb, &mut items, &mut max_id);
    }
    if let Some(ci) = root.child("ChildItems") {
        collect_items(ci, &mut items, &mut max_id);
    }
    if let Some(bf) = root.child("BaseForm")
        && let Some(ci) = bf.child("ChildItems")
    {
        collect_items(ci, &mut items, &mut max_id);
    }
    let mut b = Builder {
        profile,
        layout_codec,
        desc,
        owner_type_id,
        attrs,
        commands,
        items,
        columns_out,
        config_root: config_root.map(Path::to_path_buf),
        dynamic_fields,
        metadata_refs: RefCell::new(Vec::new()),
        linked_columns: RefCell::new(Vec::new()),
        type_refs: RefCell::new(Vec::new()),
        is_report: report_form_layout,
        file_uuid: file_uuid.to_string(),
        owner_name: owner_name.to_string(),
    };

    let mut form0 = build_form0(&mut b, &root, module_text, false)?;
    if let Some(base_form) = root.child("BaseForm") {
        let base_root = XNode {
            local: "Form".to_string(),
            attrs: Vec::new(),
            text: String::new(),
            children: base_form.children.clone(),
        };
        let mut nested = build_form0(&mut b, &base_root, "", true)?;
        mark_extension_pair(&mut form0, &mut nested);
        if let Some(list) = form0.as_list_mut()
            && list.len() >= 10
        {
            list[8] = Node::atom("1");
            list.insert(9, nested);
        }
    }

    let header = build_form_header(desc, layout_codec, profile);
    Ok(FormBuilt {
        header,
        form0,
        columns: std::mem::take(&mut b.columns_out),
        value_list_columns,
        linked_columns: std::mem::take(&mut *b.linked_columns.borrow_mut()),
        metadata_refs: b.metadata_refs.borrow_mut().split_off(0),
        type_refs: b.type_refs.borrow_mut().split_off(0),
    })
}

/// Заголовок формы по одному дескриптору (для обычных форм, где раскладка
/// хранится в `Ext/Form.bin` и `build_form` не вызывается).
pub fn build_form_descriptor_header(
    profile: &PlatformProfile,
    desc: &FormDescriptor,
) -> Result<Node, String> {
    let layout_codec = profile.validate()?;
    Ok(build_form_header(desc, layout_codec, profile))
}

fn build_form0(
    b: &mut Builder,
    root: &XNode,
    module_text: &str,
    embedded_base: bool,
) -> Result<Node, String> {
    let attrs_node = b.build_attributes(root)?;
    let commands_node = b.build_commands(root)?;

    let head_tpl = b.template("FormHead")?;
    let mut props = head_tpl.as_list().ok_or("FormHead: не список")?.to_vec();
    b.apply_form_defaults(&mut props)?;
    let events = b.build_form_events(root)?;
    if props.len() <= 19 {
        return Err("FormHead: слишком короткий шаблон".into());
    }
    props[19] = events;

    let acb = if let Some(n) = root.child("AutoCommandBar") {
        b.build_nested_item(n, "AutoCommandBar", None)?.body
    } else {
        let mut body = b.template_list("AutoCommandBar")?;
        body[1] = Node::List(vec![Node::atom("-1"), Node::atom(FORMID)]);
        if embedded_base {
            body[6] = Node::string("");
        } else {
            body[6] = Node::string("ФормаКоманднаяПанель");
        }
        Node::List(body)
    };
    props.push(acb);

    let mut children = Vec::new();
    if let Some(ci) = root.child("ChildItems") {
        for c in &ci.children {
            children.push(b.build_item(c, None)?);
        }
    }
    props.push(Node::atom(children.len().to_string()));
    for ch in children {
        props.push(Node::atom(ch.class_uuid));
        props.push(ch.body);
    }
    let tail = b.template("FormTail")?;
    props.extend(tail.as_list().ok_or("FormTail: не список")?.iter().cloned());
    if b.is_report {
        let bag = b.report_head_bag();
        if props.len() > 18 {
            props.splice(18..19, bag);
        }
    }
    b.apply_form_xml_props(&mut props, root)?;
    if b.is_report {
        b.apply_report_form_props(&mut props, root)?;
    } else if b.layout_codec == FormLayoutCodec::V4_59 {
        b.apply_form_head_bag(&mut props, root)?;
    }
    let props_node = Node::List(props);

    let code = Node::string(normalize_crlf(module_text));
    let params_node = b.build_form_parameters(root)?;
    let (block6, block7) = b.build_command_interface(root)?;
    Ok(Node::List(vec![
        Node::atom(b.layout_codec.form_format().to_string()),
        props_node,
        code,
        attrs_node,
        params_node,
        commands_node,
        block6,
        block7,
        Node::atom("0"),
        Node::atom("0"),
    ]))
}

fn is_item_node(list: &[Node]) -> bool {
    list.len() > 6
        && matches!(list.first(), Some(Node::Atom(s)) if !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
        && matches!(list.get(1), Some(Node::List(p)) if
            (p.len() == 1 && matches!(p[0], Node::Atom(_)))
            || (p.len() == 2
                && matches!(&p[0], Node::Atom(_))
                && matches!(&p[1], Node::Atom(s) if s == FORMID)))
        && matches!(list.get(6), Some(Node::Str(_)))
}

fn item_explicit_id(list: &[Node]) -> Option<String> {
    if !is_item_node(list) {
        return None;
    }
    let p = list.get(1)?.as_list()?;
    if p.len() != 2 || !matches!(&p[1], Node::Atom(s) if s == FORMID) {
        return None;
    }
    match &p[0] {
        Node::Atom(id) => Some(id.clone()),
        _ => None,
    }
}

fn collect_item_ids(node: &Node, out: &mut HashSet<String>) {
    if let Node::List(list) = node {
        if let Some(id) = item_explicit_id(list) {
            out.insert(id);
        }
        for child in list {
            collect_item_ids(child, out);
        }
    }
}

fn mark_extension_items(node: &mut Node, borrowed: &HashSet<String>, owner: Option<&str>) {
    if let Node::List(list) = node {
        let explicit = item_explicit_id(list);
        let current = explicit.as_deref().or(owner);
        if is_item_node(list) && list.len() > 2 {
            // Неявно созданные платформой элементы (id={0}) с меткой 1
            // (например, ПанельДействийВыделенныхСтрок в 4/59) сохраняют
            // метку 1 независимо от «заимствования» родителя.
            let auto_marked =
                explicit.is_none() && matches!(list.get(2), Some(Node::Atom(s)) if s == "1");
            if !auto_marked {
                let mark = current.is_some_and(|id| borrowed.contains(id));
                list[2] = Node::atom(if mark { "3" } else { "0" });
            }
        }
        let current_owned = current.map(str::to_string);
        for child in list.iter_mut() {
            mark_extension_items(child, borrowed, current_owned.as_deref());
        }
    }
}

fn set_extension_flag(form0: &mut Node) {
    if let Some(list) = form0.as_list_mut()
        && let Some(props) = list.get_mut(1).and_then(Node::as_list_mut)
        && props.len() > 1
    {
        props[1] = Node::atom("3");
    }
}

fn mark_extension_pair(outer: &mut Node, nested: &mut Node) {
    let mut outer_ids = HashSet::new();
    collect_item_ids(outer, &mut outer_ids);
    let mut nested_ids = HashSet::new();
    collect_item_ids(nested, &mut nested_ids);
    let borrowed: HashSet<String> = outer_ids.intersection(&nested_ids).cloned().collect();
    set_extension_flag(outer);
    set_extension_flag(nested);
    mark_extension_items(outer, &borrowed, None);
    mark_extension_items(nested, &borrowed, None);
}

fn build_form_header(
    desc: &FormDescriptor,
    layout_codec: FormLayoutCodec,
    profile: &PlatformProfile,
) -> Node {
    // Версия заголовка формы не вынесена в шаблоны профиля: для 4/59
    // платформа 8.5.1–8.5.3 (код 80501..80503) использует v14 (class_body
    // с завершающим 0 и объектным заголовком v3), а 8.5.4+ (80504+) — v15
    // (объектный заголовок v4 и два дополнительных поля class_body).
    // Для 4/49/4/50 остаётся v13. Согласованность раскладки/шаблонов
    // проверяется в PlatformProfile::validate.
    let platform_code = profile.layout.platform_version.parse::<u32>().unwrap_or(0);
    let header_version = match layout_codec {
        FormLayoutCodec::V4_59 if platform_code >= 80504 => 15u8,
        FormLayoutCodec::V4_59 => 14u8,
        _ => 13u8,
    };
    let v14 = header_version == 14;
    let v15 = header_version == 15;
    let mut obj = vec![
        Node::atom(if v15 { "4" } else { "3" }),
        Node::List(vec![
            Node::atom("1"),
            Node::atom("0"),
            Node::atom(desc.uuid.clone()),
        ]),
        Node::string(desc.name.clone()),
        lstr_meta(&desc.synonym),
        Node::string(desc.comment.clone()),
        Node::atom("0"),
        Node::atom("0"),
        Node::atom("00000000-0000-0000-0000-000000000000"),
        Node::atom("0"),
    ];
    if v15 {
        obj.push(Node::atom("0"));
        obj.push(Node::atom("3"));
    }
    let obj_header = Node::List(obj);
    let mut purposes = vec![Node::atom(desc.use_purposes.len().to_string())];
    for purpose in &desc.use_purposes {
        purposes.push(Node::List(vec![
            Node::string("#"),
            Node::atom("1708fdaa-cbce-4289-b373-07a5a74bee91"),
            Node::atom(purpose.code()),
        ]));
    }
    let mut class_body = vec![
        Node::atom(header_version.to_string()),
        obj_header,
        Node::atom(if desc.include_help_in_contents {
            "1"
        } else {
            "0"
        }),
        Node::atom(desc.form_type.code()),
        Node::List(purposes),
    ];
    if v15 {
        class_body.push(Node::atom("0"));
        class_body.push(Node::atom("1"));
    } else if v14 {
        class_body.push(Node::atom("0"));
    }
    let inner = Node::List(vec![
        Node::atom("0"),
        Node::List(class_body),
        lstr_meta(&desc.extended_presentation),
    ]);
    Node::List(vec![
        Node::atom("1"),
        Node::List(vec![Node::atom("1"), inner]),
        Node::atom("0"),
    ])
}

fn collect_attrs(root: &XNode) -> Result<Vec<AttrInfo>, String> {
    let mut out = Vec::new();
    let Some(attrs) = root.child("Attributes") else {
        return Ok(out);
    };
    for a in attrs.children.iter().filter(|c| c.local == "Attribute") {
        let name = a.attr("name").ok_or("Attribute: нет name")?.to_string();
        let id = a.attr("id").ok_or("Attribute: нет id")?.to_string();
        let mut cols = Vec::new();
        if let Some(cl) = a.child("Columns") {
            for c in cl.children.iter().filter(|c| c.local == "Column") {
                cols.push((
                    c.attr("name").ok_or("Column: нет name")?.to_string(),
                    c.attr("id").ok_or("Column: нет id")?.to_string(),
                ));
            }
        }
        let mut kind = AttrKind::Other;
        let mut type_clsid = None;
        if let Some(t) = a.child("Type") {
            for c in t.children.iter().filter(|c| c.local == "Type") {
                let ty = c.deep_text_trim();
                match ty.as_str() {
                    "v8:ValueListType" => kind = AttrKind::ValueListType,
                    "cfg:DynamicList" => kind = AttrKind::DynamicList,
                    _ => {}
                }
                if type_clsid.is_none() {
                    type_clsid = match ty.as_str() {
                        "xs:string" => Some("9b6abf8b-0173-48e5-b0a0-83b21fcf63c5"),
                        "xs:boolean" => Some("5d4125ad-f6e7-4313-be32-f71d0ab60915"),
                        "xs:decimal" => Some("b0be78f2-0ee6-4d31-a3bb-77dd32ba5bec"),
                        "xs:dateTime" => Some("aae38c48-a877-411c-a6d3-fbaa1f83c4bd"),
                        _ => None,
                    }
                    .map(str::to_string);
                }
            }
        }
        out.push(AttrInfo {
            name,
            id,
            columns: cols,
            kind,
            type_clsid,
        });
    }
    Ok(out)
}

fn collect_dynamic_fields(root: &XNode, attrs: &[AttrInfo]) -> HashMap<String, Vec<String>> {
    let mut out: HashMap<String, Vec<String>> = attrs
        .iter()
        .filter(|a| a.kind == AttrKind::DynamicList)
        .map(|a| (a.name.clone(), Vec::new()))
        .collect();
    if out.is_empty() {
        return out;
    }
    fn add_from_text(text: &str, fields: &mut HashMap<String, Vec<String>>) {
        let text = text.trim().trim_start_matches('~');
        let Some((attr, rest)) = text.split_once('.') else {
            return;
        };
        let Some(list) = fields.get_mut(attr) else {
            return;
        };
        let parts: Vec<&str> = rest.split('.').collect();
        for i in 1..=parts.len() {
            let field = parts[..i].join(".");
            if matches!(
                field.as_str(),
                "DefaultPicture" | "Order" | "SettingsComposer"
            ) {
                continue;
            }
            if !list.contains(&field) {
                list.push(field);
            }
        }
    }
    fn walk(node: &XNode, fields: &mut HashMap<String, Vec<String>>, parent: &str) {
        let leaf = node.children.is_empty();
        if leaf
            && matches!(
                node.local.as_str(),
                "DataPath"
                    | "TitleDataPath"
                    | "FooterDataPath"
                    | "RowPictureDataPath"
                    | "MultipleValueDataPath"
                    | "ReportResult"
                    | "DetailsData"
                    | "VariantAppearance"
            )
        {
            add_from_text(&node.deep_text(), fields);
        }
        if leaf && node.local == "Field" && matches!(parent, "UseAlways" | "Save") {
            add_from_text(&node.deep_text(), fields);
        }
        for c in &node.children {
            walk(c, fields, &node.local);
        }
    }
    walk(root, &mut out, "");
    out
}

fn collect_used_value_list_columns(root: &XNode, attrs: &[AttrInfo]) -> Vec<String> {
    let mut ids = Vec::new();
    fn walk(node: &XNode, attrs: &[AttrInfo], ids: &mut Vec<String>) {
        if node.children.is_empty()
            && matches!(
                node.local.as_str(),
                "DataPath"
                    | "RowPictureDataPath"
                    | "TitleDataPath"
                    | "FooterDataPath"
                    | "MultipleValueDataPath"
            )
        {
            let text = node.deep_text_trim();
            let text = text.strip_prefix('~').unwrap_or(&text);
            if let Some((attr, field)) = text.split_once('.')
                && let Some(info) = attrs
                    .iter()
                    .find(|a| a.kind == AttrKind::ValueListType && a.name == attr)
            {
                let id = match field {
                    "Value" => Some("0"),
                    "Presentation" => Some("1"),
                    "Check" => Some("2"),
                    "Picture" => Some("3"),
                    _ => None,
                };
                if let Some(id) = id
                    && !ids.iter().any(|x| x == id)
                {
                    ids.push(id.to_string());
                }
                let _ = info;
            }
        }
        for c in &node.children {
            walk(c, attrs, ids);
        }
    }
    walk(root, attrs, &mut ids);
    ids.sort_by_key(|s| s.parse::<u32>().unwrap_or(u32::MAX));
    ids
}

fn collect_commands(root: &XNode) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(cmds) = root.child("Commands") {
        for c in cmds.children.iter().filter(|c| c.local == "Command") {
            if let (Some(name), Some(id)) = (c.attr("name"), c.attr("id")) {
                out.push((name.to_string(), id.to_string()));
            }
        }
    }
    out
}

fn collect_items(node: &XNode, out: &mut HashMap<String, String>, max_id: &mut i64) {
    for c in &node.children {
        if let Some(name) = c.attr("name")
            && let Some(id) = c.attr("id")
        {
            if let Ok(n) = id.parse::<i64>()
                && n > *max_id
            {
                *max_id = n;
            }
            out.insert(name.to_string(), id.to_string());
        }
        collect_items(c, out, max_id);
    }
}

impl<'a> Builder<'a> {
    fn template(&self, key: &str) -> Result<Node, String> {
        self.profile
            .templates
            .get(key)
            .cloned()
            .ok_or_else(|| format!("форма {}: нет шаблона {key}", self.desc.name))
    }

    fn template_list(&self, key: &str) -> Result<Vec<Node>, String> {
        let t = self.template(key)?;
        Ok(t.as_list()
            .ok_or_else(|| format!("шаблон {key}: не список"))?
            .to_vec())
    }

    fn set_prop_path(
        &self,
        body: &mut [Node],
        spec: &PropSpec,
        value: Node,
        ctx: &str,
        name: &str,
    ) -> Result<(), String> {
        let path = spec.path.as_ref().ok_or_else(|| {
            format!(
                "форма {}: свойство {ctx}.{name} не имеет пути в формате {}",
                self.desc.name, self.profile.format
            )
        })?;
        let np = numeric_path(path)
            .map_err(|e| format!("форма {}: {ctx}.{name}: {e}", self.desc.name))?;
        set_in_list(body, &np, value)
            .map_err(|e| format!("форма {}: {ctx}.{name}: {e}", self.desc.name))
    }

    fn encode_simple(
        &self,
        ctx: &str,
        name: &str,
        spec: &PropSpec,
        el: &XNode,
    ) -> Result<Node, String> {
        match spec.codec.as_str() {
            "int" => Ok(Node::atom(el.deep_text_trim())),
            "bag_int" => {
                let txt = el.deep_text_trim();
                if txt.parse::<i64>().is_err() {
                    return Err(format!(
                        "форма {}: {ctx}.{name}: ожидалось целое, получено '{txt}'",
                        self.desc.name
                    ));
                }
                Ok(Node::List(vec![Node::string("N"), Node::atom(txt)]))
            }
            "str" => Ok(Node::string(el.deep_text_trim())),
            "flstr" => Ok(lstr_form(Some(el))),
            "table" => {
                let txt = el.deep_text_trim();
                if let Some(k) = spec.map.get(&txt) {
                    return parse_tok(k);
                }
                if ctx == "CheckBoxField"
                    && name == "CheckBoxType"
                    && txt == "Auto"
                    && let Some(k) = &spec.default_key
                {
                    return parse_tok(k);
                }
                Err(format!(
                    "форма {}: {ctx}.{name}: значение '{txt}' не поддержано",
                    self.desc.name
                ))
            }
            "?" => Err(format!(
                "форма {}: {ctx}.{name}: сложное свойство пока не поддержано",
                self.desc.name
            )),
            other => Err(format!(
                "форма {}: {ctx}.{name}: кодек '{other}' не поддержан",
                self.desc.name
            )),
        }
    }

    fn apply_defaults(&self, body: &mut [Node], ctx: &str) -> Result<(), String> {
        let empty = HashMap::new();
        let props = self.profile.contexts.get(ctx).unwrap_or(&empty);
        for (name, spec) in props {
            if !spec.used {
                continue;
            }
            if matches!(
                name.as_str(),
                "DataPath"
                    | "CommandName"
                    | "ChoiceList"
                    | "Settings"
                    | "Columns"
                    | "UseAlways"
                    | "Save"
                    | "Type"
                    | "CommandSet"
                    | "RowPictureDataPath"
                    | "AssociatedTableElementId"
                    | "Picture"
                    | "AdditionSource"
                    | "Events"
                    | "ChildItems"
            ) {
                continue;
            }
            let Some(path) = &spec.path else { continue };
            let Ok(np) = numeric_path(path) else { continue };
            if !matches!(spec.codec.as_str(), "int" | "str" | "flstr" | "table") {
                continue;
            }
            let Some(def) = &spec.default else { continue };
            if def == "<none>" {
                continue;
            }
            let val = parse_tok(def).map_err(|e| {
                format!(
                    "форма {}: {ctx}.{name}: значение по умолчанию: {e}",
                    self.desc.name
                )
            })?;
            set_in_list(body, &np, val)
                .map_err(|e| format!("форма {}: {ctx}.{name}: {e}", self.desc.name))?;
        }
        match ctx {
            "InputField"
            | "LabelField"
            | "CheckBoxField"
            | "PictureField"
            | "TextDocumentField"
            | "PDFDocumentField"
            | "RepresentableDocumentField" => {
                if body.len() > 11 {
                    body[11] = Node::List(vec![Node::atom("0")]);
                }
            }
            "Table" => {
                if body.len() > 11 {
                    body[11] = Node::List(vec![Node::atom("0")]);
                }
                if body.len() > 43 {
                    body[43] = Node::List(vec![Node::atom("0")]);
                }
                if body.len() > 56 {
                    body[56] = Node::List(vec![Node::atom("0")]);
                }
            }
            "Button" => {
                if body.len() > 9 {
                    body[9] = Node::List(vec![Node::atom("0")]);
                    body[8] = Node::List(vec![Node::atom("0")]);
                }
                if body.len() > 15 {
                    body[4] = Node::atom("1");
                    body[15] = Node::atom("2");
                }
                if body.len() > 46 {
                    body[46] = Node::atom("1");
                }
            }
            "UsualGroup" => {
                set_in_list(body, &[20, 1], Node::atom("1"))?;
                set_in_list(body, &[20, 10], Node::atom("1"))?;
                set_in_list(body, &[20, 22], Node::atom("2"))?;
            }
            _ => {}
        }
        Ok(())
    }

    fn apply_item_props(
        &self,
        body: &mut [Node],
        node: &XNode,
        ctx: &str,
        class: &str,
        bag: &mut Vec<(String, Node)>,
    ) -> Result<(), String> {
        let empty = HashMap::new();
        let props = self.profile.contexts.get(ctx).unwrap_or(&empty);
        let structural = [
            "ContextMenu",
            "ExtendedTooltip",
            "AutoCommandBar",
            "ChildItems",
            "UserVisible",
            "SearchStringAddition",
            "ViewStatusAddition",
            "SearchControlAddition",
            "PredefinedChildItems",
            "Table",
        ];
        for c in &node.children {
            let tag = c.local.as_str();
            if structural.contains(&tag) || tag == "AdditionSource" {
                continue;
            }
            match tag {
                "DataPath" => {
                    let txt = c.deep_text_trim();
                    let val = self.data_path(&txt)?;
                    let pos = match class {
                        "Field" | "Table" => 11usize,
                        "Button" => 9usize,
                        _ => {
                            return Err(format!(
                                "форма {}: DataPath у класса {class} не поддержан",
                                self.desc.name
                            ));
                        }
                    };
                    if body.len() <= pos {
                        return Err(format!(
                            "форма {}: {ctx}.DataPath вне шаблона",
                            self.desc.name
                        ));
                    }
                    body[pos] = val;
                    continue;
                }
                "CommandName" => {
                    let val = self.command_ref(&c.deep_text_trim())?;
                    if body.len() <= 8 {
                        return Err(format!("форма {}: CommandName вне шаблона", self.desc.name));
                    }
                    body[8] = val;
                    continue;
                }
                "HorizontalLines" | "VerticalLines" => {
                    let txt = c.deep_text_trim();
                    let val = match txt.as_str() {
                        "true" => "1",
                        "false" => "0",
                        _ => return Err(format!("форма {}: {tag}='{txt}'", self.desc.name)),
                    };
                    let pos = if tag == "HorizontalLines" { 32 } else { 33 };
                    if body.len() > pos {
                        body[pos] = Node::atom(val);
                    }
                    continue;
                }
                "DefaultButton" if ctx == "Button" => {
                    let txt = c.deep_text_trim();
                    let v11 = match txt.as_str() {
                        "true" => "1",
                        "false" => "0",
                        other => {
                            return Err(format!(
                                "форма {}: DefaultButton='{other}'",
                                self.desc.name
                            ));
                        }
                    };
                    if body.len() > 11 {
                        body[11] = Node::atom(v11);
                    }
                    continue;
                }
                "ChoiceList" => {
                    let val = self.encode_choice_list(c)?;
                    set_in_list(body, &[39, 1], val)
                        .map_err(|e| format!("форма {}: ChoiceList: {e}", self.desc.name))?;
                    continue;
                }
                "Period" => {
                    let val = self.encode_period(c)?;
                    bag.push(("7".to_string(), val));
                    continue;
                }
                "TopLevelParent" => {
                    if c.attr_ns(xml::NS_XSI, "nil") != Some("true") {
                        return Err(format!(
                            "форма {}: Table.TopLevelParent поддержан только xsi:nil=\"true\"",
                            self.desc.name
                        ));
                    }
                    bag.push(("10".to_string(), Node::List(vec![Node::string("U")])));
                    continue;
                }
                "RowPictureDataPath" => {
                    match self.row_picture_path(&c.deep_text_trim()) {
                        Ok(val) => {
                            if body.len() <= 43 {
                                return Err(format!(
                                    "форма {}: RowPictureDataPath вне шаблона",
                                    self.desc.name
                                ));
                            }
                            body[43] = val;
                        }
                        Err(e) => {
                            let op = self.profile.oracle_props.get(ctx).and_then(|m| m.get(tag));
                            if let Some(op) = op {
                                self.apply_oracle_prop(body, c, ctx, tag, op)?;
                            } else {
                                return Err(e);
                            }
                        }
                    }
                    continue;
                }
                "CommandSet" if ctx == "Table" => {
                    let val = self.encode_command_set(c, ctx)?;
                    if body.len() <= 56 {
                        return Err(format!("форма {}: CommandSet вне шаблона", self.desc.name));
                    }
                    body[56] = val;
                    // 1С также пишет в bag пустую строку-настройку CommandSet.
                    if !bag.iter().any(|(k, _)| k == "19") {
                        bag.push(("19".to_string(), typed("S", Node::string(""))));
                    }
                    continue;
                }
                _ => {}
            }
            let oracle = self.profile.oracle_props.get(ctx).and_then(|m| {
                let primary = m.get(tag);
                if primary.is_some_and(|op| op.kind == "attr")
                    && let Some(elem_dup) = m.get(&format!("{tag}1")).filter(|op| op.kind == "elem")
                {
                    return Some(elem_dup);
                }
                primary
            });
            if tag == "Events" && oracle.is_none() {
                continue;
            }
            let oracle_safe = oracle.is_some_and(|op| match op.codec.as_str() {
                "noop" => true,
                // Для уже описанных в старой схеме bag-свойств сохраняем их кодеки:
                // oracle-проба значения по умолчанию может не покрывать другие числа.
                "bag" => !props.contains_key(tag),
                "effects" => op
                    .effects
                    .values()
                    .all(|changes| changes.iter().all(|(path, _)| !path.is_empty())),
                "int" | "flstr" | "color" | "font" | "picture" | "shortcut" | "border"
                | "type_desc" | "datetime" | "choice_list" | "choice_params"
                | "choice_param_links" | "type_link" | "lfe_path" | "command_source" | "str"
                | "typed" | "typed_str" | "item_ref" | "command_set" => {
                    !op.paths.is_empty() && op.paths.iter().all(|path| !path.is_empty())
                }
                "formatted_string" => op.paths.iter().all(|path| !path.is_empty()),
                "events" => true,
                "mdref" => true,
                _ => false,
            });
            if oracle_safe {
                let op = oracle.unwrap();
                if op.codec == "bag" {
                    let value = if op.kind == "attr" {
                        c.attr(tag).unwrap_or("").to_string()
                    } else {
                        c.deep_text_trim()
                    };
                    let pairs = op.bag.get(&value).ok_or_else(|| {
                        format!(
                            "форма {}: {ctx}.{tag}: значение '{value}' (bag) не поддержано",
                            self.desc.name
                        )
                    })?;
                    for (k, v) in pairs {
                        bag.push((k.clone(), v.clone()));
                    }
                } else {
                    self.apply_oracle_prop(body, c, ctx, tag, op)?;
                }
                continue;
            }
            if let Some(spec) = props.get(tag) {
                if spec.codec == "?" {
                    return Err(format!(
                        "форма {}: {ctx}.{tag}: сложное свойство пока не поддержано",
                        self.desc.name
                    ));
                }
                let value = if spec.codec == "table" && !spec.map.contains_key(&c.deep_text_trim())
                {
                    if let Some(op) = oracle {
                        self.apply_oracle_prop(body, c, ctx, tag, op)?;
                        continue;
                    }
                    self.encode_simple(ctx, tag, spec, c)?
                } else {
                    self.encode_simple(ctx, tag, spec, c)?
                };
                if let Some(path) = &spec.path
                    && let Some(key) = bag_key(path)
                {
                    bag.push((key, value));
                    continue;
                }
                self.set_prop_path(body, spec, value, ctx, tag)?;
                continue;
            }
            if let Some(op) = oracle {
                self.apply_oracle_prop(body, c, ctx, tag, op)?;
                continue;
            }
            return Err(format!(
                "форма {}: {ctx}: свойство '{tag}' не поддержано",
                self.desc.name
            ));
        }
        // Свойства-атрибуты XML (например, DisplayImportance="High").
        for a in &node.attrs {
            if matches!(a.local.as_str(), "name" | "id") {
                continue;
            }
            if let Some(op) = self
                .profile
                .oracle_props
                .get(ctx)
                .and_then(|m| m.get(&a.local))
                .filter(|op| op.kind == "attr")
            {
                self.apply_oracle_prop(body, node, ctx, &a.local, op)?;
                continue;
            }
            return Err(format!(
                "форма {}: {ctx}: XML-атрибут '{}' не поддержан",
                self.desc.name, a.local
            ));
        }
        Ok(())
    }

    fn set_oracle_paths(
        &self,
        body: &mut [Node],
        paths: &[Vec<usize>],
        value: Node,
        ctx: &str,
        name: &str,
    ) -> Result<(), String> {
        for path in paths {
            self.ensure_oracle_path(body, path)?;
            set_in_list(body, path, value.clone())
                .map_err(|e| format!("форма {}: {ctx}.{name}: {e}", self.desc.name))?;
        }
        Ok(())
    }

    /// Для новых multiple-values свойств 4/50 блок `InputField.raw39[62]`
    /// в шаблоне равен `{0}` и разворачивается в канонический блок из 20
    /// элементов при первой записи вложенного поля.
    fn ensure_oracle_path(&self, body: &mut [Node], path: &[usize]) -> Result<(), String> {
        if path.len() >= 3 && path[0] == 39 && path[1] == 62 {
            let raw39 = body
                .get_mut(39)
                .and_then(Node::as_list_mut)
                .ok_or_else(|| {
                    format!(
                        "форма {}: {}: raw39 вне шаблона",
                        self.desc.name, self.profile.format
                    )
                })?;
            if raw39.len() <= 62 {
                return Err(format!(
                    "форма {}: {}: raw39[62] вне шаблона",
                    self.desc.name, self.profile.format
                ));
            }
            let uninitialized = match &raw39[62] {
                Node::List(items) => {
                    items.len() == 1 && matches!(&items[0], Node::Atom(s) if s == "0")
                }
                _ => true,
            };
            if uninitialized {
                raw39[62] = default_mv_block();
            }
        }
        Ok(())
    }

    fn apply_oracle_prop(
        &self,
        body: &mut [Node],
        el: &XNode,
        ctx: &str,
        name: &str,
        op: &OracleProp,
    ) -> Result<(), String> {
        match op.codec.as_str() {
            "noop" => {
                if self.layout_codec == FormLayoutCodec::V4_59 {
                    self.validate_noop_value(el, ctx, name, op)?;
                }
                Ok(())
            }
            "platform_rejected" => Err(format!(
                "форма {}: {ctx}.{name} не поддерживается платформой 1С во внешних управляемых формах",
                self.desc.name
            )),
            "effects" => {
                let value = if op.kind == "attr" {
                    el.attr(name)
                        .ok_or_else(|| {
                            format!("форма {}: {ctx}.{name}: нет XML-атрибута", self.desc.name)
                        })?
                        .to_string()
                } else {
                    el.deep_text_trim()
                };
                let changes = op.effects.get(&value).ok_or_else(|| {
                    format!(
                        "форма {}: {ctx}.{name}: значение '{value}' не поддержано",
                        self.desc.name
                    )
                })?;
                for (path, node) in changes {
                    self.ensure_oracle_path(body, path)?;
                    set_in_list(body, path, node.clone())
                        .map_err(|e| format!("форма {}: {ctx}.{name}: {e}", self.desc.name))?;
                }
                Ok(())
            }
            "int" => {
                let txt = el.deep_text_trim();
                if txt.parse::<i64>().is_err() {
                    return Err(format!(
                        "форма {}: {ctx}.{name}: ожидалось целое, получено '{txt}'",
                        self.desc.name
                    ));
                }
                self.set_oracle_paths(body, &op.paths, Node::atom(txt), ctx, name)
            }
            "flstr" => {
                let value = lstr_form(Some(el));
                self.set_oracle_paths(body, &op.paths, value, ctx, name)
            }
            "color" => {
                let value = self.encode_color(el, ctx, name)?;
                if self.layout_codec == FormLayoutCodec::V4_59
                    && ctx == "PictureField"
                    && op.paths.len() == 1
                    && op.paths[0].len() == 1
                    && op.paths[0][0] == RAW39_ROOT
                {
                    let raw39 = body
                        .get(RAW39_ROOT)
                        .and_then(Node::as_list)
                        .map(|list| list.to_vec());
                    let mut updated =
                        raw39
                            .filter(|l| l.len() == RAW39_TEMPLATE_LEN)
                            .ok_or_else(|| {
                                format!("форма {}: {ctx}.{name}: raw39 вне шаблона", self.desc.name)
                            })?;
                    // В 4/59 (8.5.x) PictureField.TextColor/PictureColor
                    // меняют два вложенных слота raw39 (индексы
                    // RAW39_COLOR_SLOT_A/B), а oracle-схема хранит только
                    // общий путь [RAW39_ROOT]. Шаблонный список raw39
                    // имеет длину RAW39_TEMPLATE_LEN.
                    updated[RAW39_COLOR_SLOT_A] = value.clone();
                    updated[RAW39_COLOR_SLOT_B] = value.clone();
                    body[RAW39_ROOT] = Node::List(updated);
                    return Ok(());
                }
                self.set_oracle_paths(body, &op.paths, value, ctx, name)
            }
            "font" => {
                let value = self.encode_font(el, ctx, name)?;
                self.set_oracle_paths(body, &op.paths, value, ctx, name)
            }
            "picture" => {
                let value = self.encode_picture(el, ctx, name)?;
                self.set_oracle_paths(body, &op.paths, value, ctx, name)
            }
            "shortcut" => {
                let value = self.encode_shortcut(el, ctx, name)?;
                self.set_oracle_paths(body, &op.paths, value, ctx, name)
            }
            "border" => {
                let template = self.template_list(ctx)?;
                for path in &op.paths {
                    let default_border = get_path(&template, path);
                    let value = self.encode_border(el, ctx, name, default_border)?;
                    let new_list = value.as_list().ok_or("border: не список")?;
                    let same = get_path(body, path)
                        .and_then(Node::as_list)
                        .is_some_and(|cur| cur == new_list);
                    if !same {
                        set_in_list(body, path, value.clone())
                            .map_err(|e| format!("форма {}: {ctx}.{name}: {e}", self.desc.name))?;
                    }
                }
                Ok(())
            }
            "formatted_string" => {
                let lstr = lstr_form(Some(el));
                let flag = if el.attr("formatted") == Some("true") {
                    "1"
                } else {
                    "0"
                };
                for path in &op.paths {
                    let wrapped = get_path(body, path)
                        .and_then(Node::as_list)
                        .is_some_and(|l| {
                            l.len() == 3 && l.get(1).and_then(Node::as_list).is_some()
                        });
                    let value = if wrapped {
                        Node::List(vec![Node::atom("1"), lstr.clone(), Node::atom(flag)])
                    } else {
                        lstr.clone()
                    };
                    set_in_list(body, path, value)
                        .map_err(|e| format!("форма {}: {ctx}.{name}: {e}", self.desc.name))?;
                }
                Ok(())
            }
            "type_desc" => {
                let value = self.encode_available_types(el, ctx, name)?;
                self.set_oracle_paths(body, &op.paths, value, ctx, name)
            }
            "datetime" => {
                let txt = el.deep_text_trim();
                let digits: String = txt.chars().filter(|c| c.is_ascii_digit()).collect();
                if digits.len() != 14 {
                    return Err(format!(
                        "форма {}: {ctx}.{name}: некорректная дата-время '{txt}'",
                        self.desc.name
                    ));
                }
                self.set_oracle_paths(body, &op.paths, Node::atom(digits), ctx, name)
            }
            "choice_list" => {
                let value = self.encode_choice_list(el)?;
                self.set_oracle_paths(body, &op.paths, value, ctx, name)
            }
            "choice_params" => {
                let value = self.encode_choice_params(el, ctx, name)?;
                self.set_oracle_paths(body, &op.paths, value, ctx, name)
            }
            "choice_param_links" => {
                let value = self.encode_choice_param_links(el, ctx, name)?;
                let dual_new = self.layout_codec == FormLayoutCodec::V4_50
                    && op.paths.iter().any(|p| p.as_slice() == [39, 64]);
                if dual_new {
                    let mut new_value = value.clone();
                    if let Some(list) = new_value.as_list_mut() {
                        if !list.is_empty() {
                            list[0] = Node::atom("5007");
                        }
                        list.push(Node::string(""));
                        list.push(Node::string(""));
                    }
                    for path in &op.paths {
                        self.ensure_oracle_path(body, path)?;
                        let v = if path.as_slice() == [39, 64] {
                            new_value.clone()
                        } else {
                            value.clone()
                        };
                        set_in_list(body, path, v)
                            .map_err(|e| format!("форма {}: {ctx}.{name}: {e}", self.desc.name))?;
                    }
                    Ok(())
                } else {
                    self.set_oracle_paths(body, &op.paths, value, ctx, name)
                }
            }
            "type_link" => {
                let value = self.encode_type_link(el, ctx, name)?;
                self.set_oracle_paths(body, &op.paths, value, ctx, name)
            }
            "lfe_path" => {
                let value = self.data_path(&el.deep_text_trim())?;
                self.set_oracle_paths(body, &op.paths, value, ctx, name)
            }
            "str" => {
                let value = Node::string(el.deep_text_trim());
                self.set_oracle_paths(body, &op.paths, value, ctx, name)
            }
            "typed" => {
                let value = self.encode_typed_value(el)?;
                self.set_oracle_paths(body, &op.paths, value, ctx, name)
            }
            "typed_str" => {
                let value = typed("S", Node::string(normalize_crlf(&el.deep_text_trim())));
                self.set_oracle_paths(body, &op.paths, value, ctx, name)
            }
            "item_ref" => {
                let target = el.deep_text_trim();
                let id = self.items.get(&target).cloned().ok_or_else(|| {
                    format!(
                        "форма {}: {ctx}.{name}: элемент '{target}' не найден",
                        self.desc.name
                    )
                })?;
                self.set_oracle_paths(body, &op.paths, Node::atom(id), ctx, name)
            }
            "command_set" => {
                let value = self.encode_command_set(el, ctx)?;
                self.set_oracle_paths(body, &op.paths, value, ctx, name)
            }
            "command_source" => {
                let txt = el.deep_text_trim();
                let value = if txt == "Form" {
                    Node::List(vec![Node::atom("0"), Node::atom(FORMID)])
                } else {
                    return Err(format!(
                        "форма {}: {ctx}.{name}: CommandSource '{txt}' пока не поддержан",
                        self.desc.name
                    ));
                };
                self.set_oracle_paths(body, &op.paths, value, ctx, name)
            }
            "events" => {
                let mut groups: std::collections::BTreeMap<Vec<usize>, Vec<(String, String)>> =
                    std::collections::BTreeMap::new();
                for ev in el.children.iter().filter(|c| c.local == "Event") {
                    let ename = ev
                        .attr("name")
                        .ok_or_else(|| format!("форма {}: Event без name", self.desc.name))?;
                    let handler = ev.deep_text_trim();
                    let has_event_data = !op.event_guids.is_empty() || !op.event_paths.is_empty();
                    let (guid, path) = if ename.len() == 36 && ename.contains('-') {
                        let Some(found) = op
                            .event_guids
                            .iter()
                            .find(|(_, g)| g.eq_ignore_ascii_case(ename))
                            .and_then(|(sym, g)| {
                                op.event_paths.get(sym).map(|p| (g.clone(), p.clone()))
                            })
                        else {
                            if has_event_data {
                                return Err(format!(
                                    "форма {}: {ctx}.{name}: событие с GUID '{ename}' не найдено в event_data",
                                    self.desc.name
                                ));
                            }
                            continue;
                        };
                        found
                    } else {
                        let (Some(guid), Some(path)) = (
                            op.event_guids.get(ename).cloned(),
                            op.event_paths.get(ename).cloned(),
                        ) else {
                            if has_event_data {
                                return Err(format!(
                                    "форма {}: {ctx}.{name}: неизвестное событие '{ename}' (нет в event_data)",
                                    self.desc.name
                                ));
                            }
                            continue;
                        };
                        (guid, path)
                    };
                    groups.entry(path).or_default().push((guid, handler));
                }
                for (path, rows) in groups {
                    let node = self.encode_event_rows(rows);
                    set_in_list(body, &path, node)
                        .map_err(|e| format!("форма {}: {ctx}.{name}: {e}", self.desc.name))?;
                }
                Ok(())
            }
            "mdref" => {
                let txt = el.deep_text_trim();
                if el.children.is_empty() && txt.is_empty() {
                    Ok(())
                } else {
                    let value = self.resolve_mdref_uuid(&txt)?;
                    if op.paths.is_empty() {
                        return Err(format!(
                            "форма {}: {ctx}.{name}: в oracle-схеме нет пути MDObjectRef",
                            self.desc.name
                        ));
                    }
                    for path in &op.paths {
                        set_in_list(body, path, Node::atom(value.clone()))
                            .map_err(|e| format!("форма {}: {ctx}.{name}: {e}", self.desc.name))?;
                    }
                    Ok(())
                }
            }
            other => Err(format!(
                "форма {}: {ctx}.{name}: oracle-кодек '{other}' не поддержан",
                self.desc.name
            )),
        }
    }

    /// Валидация значения noop-свойства по каталогу 8.5.4.
    /// Каталог value_types задаёт три enum-типа, встречающихся у noop-свойств
    /// (FormCommandBarAppearanceMode/DisplayImportance/BWAValue); остальные
    /// primitive-типы проверяются как boolean/integer/string. Неизвестный тип
    /// отвергается fail-closed, чтобы не глотать мусор молча.
    fn validate_noop_value(
        &self,
        el: &XNode,
        ctx: &str,
        name: &str,
        op: &OracleProp,
    ) -> Result<(), String> {
        let value = if op.kind == "attr" {
            el.attr(name).unwrap_or("").to_string()
        } else {
            el.deep_text_trim()
        };
        let ct = op.catalog_type.as_deref().unwrap_or("");
        let base = ct.rsplit_once(':').map(|(_, b)| b).unwrap_or(ct);
        match base {
            "boolean" => {
                if value == "true" || value == "false" {
                    Ok(())
                } else {
                    Err(format!(
                        "форма {}: {ctx}.{name}: ожидалось boolean 'true'/'false', получено '{value}'",
                        self.desc.name
                    ))
                }
            }
            "integer" => {
                if value.parse::<i64>().is_ok() {
                    Ok(())
                } else {
                    Err(format!(
                        "форма {}: {ctx}.{name}: ожидалось целое число, получено '{value}'",
                        self.desc.name
                    ))
                }
            }
            "decimal" => {
                if is_decimal_lexeme(&value) {
                    Ok(())
                } else {
                    Err(format!(
                        "форма {}: {ctx}.{name}: ожидалось десятичное число, получено '{value}'",
                        self.desc.name
                    ))
                }
            }
            "string" => Ok(()),
            "LFEDataPath" => {
                self.data_path(&value)
                    .map(|_| ())
                    .map_err(|e| format!("форма {}: {ctx}.{name}: {e}", self.desc.name))?;
                Ok(())
            }
            "Color" => {
                self.encode_color(el, ctx, name)?;
                Ok(())
            }
            "CommandsContent" => {
                self.encode_command_set(el, ctx)?;
                Ok(())
            }
            "FormItemRef" => {
                if !value.is_empty() && !self.items.contains_key(&value) {
                    return Err(format!(
                        "форма {}: {ctx}.{name}: элемент '{value}' не найден",
                        self.desc.name
                    ));
                }
                Ok(())
            }
            "DataCompositionComplexSettingsViewMode" => {
                if matches!(value.as_str(), "Show" | "DontShow") {
                    Ok(())
                } else {
                    Err(format!(
                        "форма {}: {ctx}.{name}: значение '{value}' не поддержано (допустимо: Show, DontShow)",
                        self.desc.name
                    ))
                }
            }
            _ => {
                let allowed = match base {
                    "FormCommandBarAppearanceMode" => {
                        Some(&["Auto", "CommandBar", "UsualGroup"][..])
                    }
                    "DisplayImportance" => {
                        Some(&["Auto", "VeryHigh", "High", "Usual", "Low", "VeryLow"][..])
                    }
                    "BWAValue" => Some(&["true", "false", "auto"][..]),
                    _ => None,
                };
                if let Some(allowed) = allowed {
                    if allowed.contains(&value.as_str()) {
                        return Ok(());
                    }
                    return Err(format!(
                        "форма {}: {ctx}.{name}: значение '{value}' не поддержано (допустимо: {})",
                        self.desc.name,
                        allowed.join(", ")
                    ));
                }
                if base == "FormItemEvents" {
                    if !el.text.trim().is_empty() {
                        return Err(format!(
                            "форма {}: {ctx}.{name}: ожидались только элементы Event, получен текст '{}'",
                            self.desc.name,
                            el.text.trim()
                        ));
                    }
                    for c in &el.children {
                        if c.local != "Event" || c.attr("name").is_none() {
                            return Err(format!(
                                "форма {}: {ctx}.{name}: недопустимый дочерний элемент '{}' (ожидался Event с name)",
                                self.desc.name, c.local
                            ));
                        }
                    }
                    return Ok(());
                }
                if matches!(
                    base,
                    "FormAttributes" | "FormCommands" | "FormParameters" | "FormCommandInterface"
                ) {
                    return Ok(());
                }
                Err(format!(
                    "форма {}: {ctx}.{name}: тип '{ct}' не поддержан для noop-свойства (fail-closed)",
                    self.desc.name
                ))
            }
        }
    }

    fn encode_color(&self, el: &XNode, ctx: &str, name: &str) -> Result<Node, String> {
        let txt = el.deep_text_trim();
        let (kind, arg) = if txt == "auto" {
            ("4".to_string(), "0".to_string())
        } else if let Some(hex) = txt.strip_prefix('#') {
            let hex = if hex.len() == 3 {
                hex.chars().flat_map(|c| [c, c]).collect::<String>()
            } else {
                hex.to_string()
            };
            if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(format!(
                    "форма {}: {ctx}.{name}: некорректный цвет '{txt}'",
                    self.desc.name
                ));
            }
            let r = u32::from_str_radix(&hex[0..2], 16).map_err(|e| e.to_string())?;
            let g = u32::from_str_radix(&hex[2..4], 16).map_err(|e| e.to_string())?;
            let b = u32::from_str_radix(&hex[4..6], 16).map_err(|e| e.to_string())?;
            let value = (b << 16) | (g << 8) | r;
            ("0".to_string(), value.to_string())
        } else if let Some(rest) = txt.strip_prefix("web:") {
            let id = self.color_map_value("web", rest).ok_or_else(|| {
                format!(
                    "форма {}: {ctx}.{name}: цвет web:{rest} не поддержан",
                    self.desc.name
                )
            })?;
            ("2".to_string(), id.to_string())
        } else if let Some(rest) = txt.strip_prefix("win:") {
            let id = self.color_map_value("win", rest).ok_or_else(|| {
                format!(
                    "форма {}: {ctx}.{name}: цвет win:{rest} не поддержан",
                    self.desc.name
                )
            })?;
            ("1".to_string(), id.to_string())
        } else if let Some(rest) = txt.strip_prefix("style:") {
            let id = self.color_map_value("style", rest).ok_or_else(|| {
                format!(
                    "форма {}: {ctx}.{name}: стиль style:{rest} не поддержан",
                    self.desc.name
                )
            })?;
            ("3".to_string(), id.to_string())
        } else {
            return Err(format!(
                "форма {}: {ctx}.{name}: цвет '{txt}' не поддержан",
                self.desc.name
            ));
        };
        if self.layout_codec == FormLayoutCodec::V4_59 {
            // 8.5.x (4/59) хранит цвет как 4-элементный список с повтором вида.
            Ok(Node::List(vec![
                Node::atom("4"),
                Node::atom(kind.clone()),
                Node::List(vec![Node::atom(arg)]),
                Node::atom(kind),
            ]))
        } else {
            Ok(Node::List(vec![
                Node::atom("3"),
                Node::atom(kind),
                Node::List(vec![Node::atom(arg)]),
            ]))
        }
    }

    fn color_map_value(&self, kind: &str, key: &str) -> Option<i64> {
        let map = self.profile.color_maps.get(kind)?;
        map.get(key).copied().or_else(|| {
            map.iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                .map(|(_, v)| *v)
        })
    }

    fn encode_font(&self, el: &XNode, ctx: &str, name: &str) -> Result<Node, String> {
        let kind = el.attr("kind").unwrap_or("");
        let attr_bool = |k: &str| el.attr(k) == Some("true");
        let weight = if attr_bool("bold") { "700" } else { "400" };
        let italic = if attr_bool("italic") { "1" } else { "0" };
        let underline = if attr_bool("underline") { "1" } else { "0" };
        let strikeout = if attr_bool("strikeout") { "1" } else { "0" };
        let scale = el.attr("scale").unwrap_or("100");
        if scale.parse::<i64>().is_err() {
            return Err(format!(
                "форма {}: {ctx}.{name}: некорректный масштаб шрифта '{scale}'",
                self.desc.name
            ));
        }
        let list = match kind {
            "Absolute" => {
                let height = el.attr("height").unwrap_or("10");
                let h: i64 = height.parse().map_err(|_| {
                    format!(
                        "форма {}: {ctx}.{name}: некорректная высота шрифта '{height}'",
                        self.desc.name
                    )
                })?;
                let face = el.attr("faceName").unwrap_or("");
                vec![
                    Node::atom("7"),
                    Node::atom("0"),
                    Node::atom("575"),
                    Node::atom((h * 10).to_string()),
                    Node::atom("0"),
                    Node::atom("0"),
                    Node::atom("0"),
                    Node::atom(weight),
                    Node::atom(italic),
                    Node::atom(underline),
                    Node::atom(strikeout),
                    Node::atom("0"),
                    Node::atom("0"),
                    Node::atom("0"),
                    Node::atom("0"),
                    Node::atom("0"),
                    Node::string(face),
                    Node::atom("1"),
                    Node::atom(scale),
                ]
            }
            "StyleItem" => {
                let reference = el.attr("ref").unwrap_or("");
                let rest = reference.strip_prefix("style:").ok_or_else(|| {
                    format!(
                        "форма {}: {ctx}.{name}: ссылка шрифта '{reference}' не style:...",
                        self.desc.name
                    )
                })?;
                let id = self
                    .profile
                    .color_maps
                    .get("style")
                    .and_then(|m| m.get(rest))
                    .ok_or_else(|| {
                        format!(
                            "форма {}: {ctx}.{name}: стиль шрифта style:{rest} не поддержан",
                            self.desc.name
                        )
                    })?;
                vec![
                    Node::atom("7"),
                    Node::atom("2"),
                    Node::atom("60"),
                    Node::List(vec![Node::atom(id.to_string())]),
                    Node::atom(weight),
                    Node::atom(italic),
                    Node::atom(underline),
                    Node::atom(strikeout),
                    Node::atom("1"),
                    Node::atom(scale),
                ]
            }
            "AutoFont" => {
                let has_bold = el.attr("bold").is_some();
                let has_italic = el.attr("italic").is_some();
                let has_underline = el.attr("underline").is_some();
                let has_strike = el.attr("strikeout").is_some();
                let has_scale = el.attr("scale").is_some();
                let mut flags = 0i64;
                if has_bold {
                    flags |= 4;
                }
                if has_italic {
                    flags |= 8;
                }
                if has_underline {
                    flags |= 16;
                }
                if has_strike {
                    flags |= 32;
                }
                if has_scale && scale != "100" {
                    flags |= 512;
                }
                let mut v = vec![
                    Node::atom("7"),
                    Node::atom("3"),
                    Node::atom(flags.to_string()),
                ];
                if has_bold {
                    v.push(Node::atom(weight));
                }
                if has_italic {
                    v.push(Node::atom(italic));
                }
                if has_underline {
                    v.push(Node::atom(underline));
                }
                if has_strike {
                    v.push(Node::atom(strikeout));
                }
                v.push(Node::atom("1"));
                v.push(Node::atom(scale));
                v
            }
            other => {
                return Err(format!(
                    "форма {}: {ctx}.{name}: вид шрифта '{other}' не поддержан",
                    self.desc.name
                ));
            }
        };
        Ok(Node::List(list))
    }

    fn picture_ref_node(value: &str) -> Node {
        if value.parse::<i64>().is_ok() {
            Node::List(vec![Node::atom(value)])
        } else {
            Node::List(vec![Node::atom("0"), Node::atom(value)])
        }
    }

    fn encode_picture(&self, el: &XNode, ctx: &str, name: &str) -> Result<Node, String> {
        let reference = el.child("Ref").map(|n| n.deep_text_trim()).ok_or_else(|| {
            format!(
                "форма {}: {ctx}.{name}: картинка без xr:Ref пока не поддержана",
                self.desc.name
            )
        })?;
        let pname = reference.strip_prefix("StdPicture.").ok_or_else(|| {
            format!(
                "форма {}: {ctx}.{name}: ссылка картинки '{reference}' не StdPicture",
                self.desc.name
            )
        })?;
        let value = self.profile.std_pictures.get(pname).ok_or_else(|| {
            format!(
                "форма {}: {ctx}.{name}: StdPicture '{pname}' не найден в профиле платформы (.v8fb)",
                self.desc.name
            )
        })?;
        let transparent = el
            .child("LoadTransparent")
            .map(|n| n.deep_text_trim() != "false")
            .unwrap_or(true);
        Ok(Node::List(vec![
            Node::atom("4"),
            Node::atom("1"),
            Self::picture_ref_node(value),
            Node::string(""),
            Node::atom("-1"),
            Node::atom("-1"),
            Node::atom(if transparent { "1" } else { "0" }),
            Node::atom("0"),
            Node::string(""),
        ]))
    }

    fn encode_shortcut(&self, el: &XNode, ctx: &str, name: &str) -> Result<Node, String> {
        let txt = el.deep_text_trim();
        if txt.is_empty() {
            return Ok(Node::List(vec![
                Node::atom("0"),
                Node::atom("0"),
                Node::atom("0"),
            ]));
        }
        let parts: Vec<&str> = txt.split('+').map(str::trim).collect();
        let mut modifiers = 0i64;
        for p in &parts[..parts.len().saturating_sub(1)] {
            match p.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => modifiers |= 8,
                "shift" => modifiers |= 4,
                "alt" => modifiers |= 16,
                other => {
                    return Err(format!(
                        "форма {}: {ctx}.{name}: модификатор '{other}' не поддержан",
                        self.desc.name
                    ));
                }
            }
        }
        let key = *parts.last().unwrap_or(&"");
        let code: i64 = if key.chars().count() == 1 {
            let c = key.chars().next().unwrap();
            if !c.is_ascii_alphanumeric() {
                return Err(format!(
                    "форма {}: {ctx}.{name}: клавиша '{txt}' не поддержана",
                    self.desc.name
                ));
            }
            c.to_ascii_uppercase() as i64
        } else {
            match key.to_ascii_lowercase().as_str() {
                "space" => 32,
                "tab" => 9,
                "enter" | "return" => 13,
                "backspace" => 8,
                "delete" | "del" => 46,
                "insert" | "ins" => 45,
                "home" => 36,
                "end" => 35,
                "pageup" => 33,
                "pagedown" => 34,
                "left" => 37,
                "up" => 38,
                "right" => 39,
                "down" => 40,
                "escape" | "esc" => 27,
                other => {
                    if let Some(num) = other.strip_prefix('f') {
                        if let Ok(n) = num.parse::<i64>() {
                            if (1..=24).contains(&n) {
                                111 + n
                            } else {
                                return Err(format!(
                                    "форма {}: {ctx}.{name}: клавиша '{txt}' не поддержана",
                                    self.desc.name
                                ));
                            }
                        } else {
                            return Err(format!(
                                "форма {}: {ctx}.{name}: клавиша '{txt}' не поддержана",
                                self.desc.name
                            ));
                        }
                    } else {
                        return Err(format!(
                            "форма {}: {ctx}.{name}: клавиша '{txt}' не поддержана",
                            self.desc.name
                        ));
                    }
                }
            }
        };
        Ok(Node::List(vec![
            Node::atom("0"),
            Node::atom(code.to_string()),
            Node::atom(modifiers.to_string()),
        ]))
    }

    fn encode_border(
        &self,
        el: &XNode,
        ctx: &str,
        name: &str,
        default_border: Option<&Node>,
    ) -> Result<Node, String> {
        let width: i64 = el.attr("width").unwrap_or("1").parse().map_err(|_| {
            format!(
                "форма {}: {ctx}.{name}: некорректная ширина рамки",
                self.desc.name
            )
        })?;
        let style = el
            .children
            .iter()
            .find(|c| c.local == "style")
            .map(|n| n.deep_text_trim())
            .ok_or_else(|| {
                format!(
                    "форма {}: {ctx}.{name}: рамка без v8ui:style",
                    self.desc.name
                )
            })?;
        let code = match style.as_str() {
            "WithoutBorder" => 0,
            "Single" => 1,
            "Embossed" => 2,
            "Underline" => 4,
            "Overline" => 7,
            "Double" => 200,
            other => {
                return Err(format!(
                    "форма {}: {ctx}.{name}: стиль рамки '{other}' не поддержан",
                    self.desc.name
                ));
            }
        };
        // 8.3.22 в 4/49 (как и 4/50 8.3.23+) сохраняет style-GUID рамки
        // 48312c09-...; 8.3.20/8.3.21 в 4/49 для не-шаблонной рамки пишут
        // нулевой GUID. Если code/width совпадают с шаблонной рамкой
        // (например, WithoutBorder width=1 у LabelDecoration или
        // Single width=1 у CalendarField/PeriodField), платформа оставляет
        // шаблонный список с его style-GUID (подтверждено сборками
        // 8.3.21.1895 и 8.3.22.2557).
        let preserves_border_style = self.layout_codec == FormLayoutCodec::V4_50
            || self
                .profile
                .layout
                .platform_version
                .parse::<u32>()
                .is_ok_and(|code| code >= 80322);
        let default_list = default_border.and_then(Node::as_list);
        let is_default = default_list.is_some_and(|d| {
            d.len() >= 6
                && d[3] == Node::atom(code.to_string())
                && d[4] == Node::atom(width.to_string())
        });
        let style_ref = if preserves_border_style {
            "48312c09-257f-4b29-b280-284dd89efc1e".to_string()
        } else if is_default {
            default_list
                .and_then(|d| d.get(6))
                .and_then(atom_str)
                .unwrap_or("48312c09-257f-4b29-b280-284dd89efc1e")
                .to_string()
        } else {
            ZERO_UUID.to_string()
        };
        Ok(Node::List(vec![
            Node::atom("3"),
            Node::atom("0"),
            Node::List(vec![Node::atom("0")]),
            Node::atom(code.to_string()),
            Node::atom(width.to_string()),
            Node::atom("0"),
            Node::atom(&style_ref),
        ]))
    }

    fn encode_available_types(&self, el: &XNode, ctx: &str, name: &str) -> Result<Node, String> {
        let mut out = vec![Node::string("Pattern")];
        for t in el.children.iter().filter(|c| c.local == "Type") {
            let text = t.deep_text_trim();
            let desc = match text.as_str() {
                "xs:string" => {
                    let len = el
                        .child("StringQualifiers")
                        .and_then(|q| q.child("Length"))
                        .and_then(|n| n.deep_text_trim().parse::<i64>().ok())
                        .unwrap_or(0);
                    let allowed = el
                        .child("StringQualifiers")
                        .and_then(|q| q.child("AllowedLength"))
                        .map(|n| n.deep_text_trim())
                        .unwrap_or_else(|| "Variable".to_string());
                    if len == 0 && allowed == "Variable" {
                        Node::List(vec![Node::string("S")])
                    } else {
                        let code = match allowed.as_str() {
                            "Fixed" => "0",
                            "Variable" => "1",
                            other => {
                                return Err(format!(
                                    "форма {}: {ctx}.{name}: AllowedLength '{other}' не поддержан",
                                    self.desc.name
                                ));
                            }
                        };
                        Node::List(vec![
                            Node::string("S"),
                            Node::atom(len.to_string()),
                            Node::atom(code),
                        ])
                    }
                }
                "xs:decimal" => {
                    let q = el.child("NumberQualifiers");
                    let digits = q
                        .and_then(|q| q.child("Digits"))
                        .and_then(|n| n.deep_text_trim().parse::<i64>().ok())
                        .unwrap_or(0);
                    let frac = q
                        .and_then(|q| q.child("FractionDigits"))
                        .and_then(|n| n.deep_text_trim().parse::<i64>().ok())
                        .unwrap_or(0);
                    let sign = q
                        .and_then(|q| q.child("AllowedSign"))
                        .map(|n| n.deep_text_trim())
                        .unwrap_or_else(|| "Any".to_string());
                    let sign_code = match sign.as_str() {
                        "Any" => "0",
                        "NonNegative" => "1",
                        other => {
                            return Err(format!(
                                "форма {}: {ctx}.{name}: AllowedSign '{other}' не поддержан",
                                self.desc.name
                            ));
                        }
                    };
                    Node::List(vec![
                        Node::string("N"),
                        Node::atom(digits.to_string()),
                        Node::atom(frac.to_string()),
                        Node::atom(sign_code),
                    ])
                }
                "v8:TypeDescription" => Node::List(vec![
                    Node::string("#"),
                    Node::atom("f5c65050-3bbb-11d5-b988-0050bae0a95d"),
                ]),
                other => {
                    return Err(format!(
                        "форма {}: {ctx}.{name}: тип '{other}' в AvailableTypes пока не поддержан",
                        self.desc.name
                    ));
                }
            };
            out.push(desc);
        }
        Ok(Node::List(out))
    }

    fn encode_des_time_value(&self, el: &XNode, ctx: &str, name: &str) -> Result<Node, String> {
        let pres = lstr_form(el.child("Presentation"));
        let value_el = el
            .child("Value")
            .ok_or_else(|| format!("форма {}: {ctx}.{name}: значение без Value", self.desc.name))?;
        let typed_val = self.encode_typed_value(value_el)?;
        Ok(Node::List(vec![
            Node::atom("0"),
            Node::atom("1"),
            typed_val,
            Node::atom(ZERO_UUID),
            Node::atom(ZERO_UUID),
            pres,
        ]))
    }

    fn encode_choice_params(&self, el: &XNode, ctx: &str, name: &str) -> Result<Node, String> {
        let items: Vec<&XNode> = el.children.iter().filter(|c| c.local == "item").collect();
        let mut out = vec![Node::atom("0"), Node::atom(items.len().to_string())];
        for item in items {
            let pname = item.attr("name").ok_or_else(|| {
                format!(
                    "форма {}: {ctx}.{name}: ChoiceParameters.item без name",
                    self.desc.name
                )
            })?;
            let val = item.child("value").ok_or_else(|| {
                format!(
                    "форма {}: {ctx}.{name}: ChoiceParameters.item без value",
                    self.desc.name
                )
            })?;
            let inner = self.encode_des_time_value(val, ctx, name)?;
            out.push(Node::string(pname));
            out.push(Node::List(vec![
                Node::string("#"),
                Node::atom(DESTIME_GUID),
                inner,
            ]));
        }
        Ok(Node::List(out))
    }

    fn resolve_simple_attr(&self, path: &str, ctx: &str, name: &str) -> Result<String, String> {
        let p = path.trim().strip_prefix('~').unwrap_or(path.trim());
        let first = p.split('.').next().unwrap_or("");
        let attr = self
            .attrs
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(first))
            .ok_or_else(|| {
                format!(
                    "форма {}: {ctx}.{name}: путь '{path}' не найден среди реквизитов",
                    self.desc.name
                )
            })?;
        if let Some(clsid) = &attr.type_clsid {
            let mut linked = self.linked_columns.borrow_mut();
            if !linked.iter().any(|(id, _)| id == &attr.id) {
                linked.push((attr.id.clone(), clsid.clone()));
            }
        }
        Ok(attr.id.clone())
    }

    fn encode_choice_param_links(&self, el: &XNode, ctx: &str, name: &str) -> Result<Node, String> {
        let links: Vec<&XNode> = el.children.iter().filter(|c| c.local == "Link").collect();
        let mut out = vec![Node::atom("5006"), Node::atom(links.len().to_string())];
        for link in links {
            let lname = link
                .child("Name")
                .map(|n| n.deep_text_trim())
                .ok_or_else(|| format!("форма {}: {ctx}.{name}: Link без Name", self.desc.name))?;
            let dp = link
                .child("DataPath")
                .map(|n| n.deep_text_trim())
                .unwrap_or_default();
            let attr_id = self.resolve_simple_attr(&dp, ctx, name)?;
            let change = link
                .child("ValueChange")
                .map(|n| n.deep_text_trim())
                .unwrap_or_else(|| "Clear".to_string());
            let change_code = match change.as_str() {
                "Clear" => "0",
                "DontChange" => "1",
                other => {
                    return Err(format!(
                        "форма {}: {ctx}.{name}: ValueChange '{other}' не поддержан",
                        self.desc.name
                    ));
                }
            };
            out.push(Node::string(lname));
            out.push(Node::atom("1"));
            out.push(Node::List(vec![Node::atom(attr_id)]));
            out.push(Node::atom(change_code));
        }
        Ok(Node::List(out))
    }

    fn encode_type_link(&self, el: &XNode, ctx: &str, name: &str) -> Result<Node, String> {
        let dp = el
            .child("DataPath")
            .map(|n| n.deep_text_trim())
            .unwrap_or_default();
        let link_item = el
            .child("LinkItem")
            .map(|n| n.deep_text_trim())
            .unwrap_or_else(|| "0".to_string());
        if link_item.parse::<i64>().is_err() {
            return Err(format!(
                "форма {}: {ctx}.{name}: LinkItem '{link_item}' не число",
                self.desc.name
            ));
        }
        if dp.is_empty() {
            Ok(Node::List(vec![
                Node::atom("3"),
                Node::atom("0"),
                Node::atom(link_item),
            ]))
        } else {
            let attr_id = self.resolve_simple_attr(&dp, ctx, name)?;
            Ok(Node::List(vec![
                Node::atom("3"),
                Node::atom("1"),
                Node::List(vec![Node::atom(attr_id)]),
                Node::atom(link_item),
            ]))
        }
    }

    fn data_path(&self, value: &str) -> Result<Node, String> {
        let value = value.trim();
        if value.is_empty() || value == "0" {
            return Ok(Node::List(vec![Node::atom("0")]));
        }
        let value = value.strip_prefix('~').unwrap_or(value);
        let parts: Vec<&str> = value.split('.').collect();
        if parts.is_empty() || parts[0] == "Items" {
            return Err(format!(
                "форма {}: DataPath '{value}' пока не поддержан",
                self.desc.name
            ));
        }
        let attr = self
            .attrs
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(parts[0]))
            .ok_or_else(|| {
                format!(
                    "форма {}: DataPath '{value}': нет реквизита '{}'",
                    self.desc.name, parts[0]
                )
            })?;
        let mut out = vec![Node::atom(parts.len().saturating_sub(1).max(1).to_string())];
        if parts.len() == 1 {
            out = vec![Node::atom("1")];
            out.push(Node::List(vec![Node::atom(attr.id.clone())]));
            return Ok(Node::List(out));
        }
        if parts.len() == 2 {
            let field_id = match attr.kind {
                AttrKind::ValueListType => match parts[1] {
                    "Value" => "0".to_string(),
                    "Presentation" => "1".to_string(),
                    "Check" => "2".to_string(),
                    "Picture" => "3".to_string(),
                    other => {
                        return Err(format!(
                            "форма {}: DataPath '{value}': нет поля ValueListType '{other}'",
                            self.desc.name
                        ));
                    }
                },
                AttrKind::DynamicList => {
                    if parts[1] == "DefaultPicture" {
                        "10000000".to_string()
                    } else if let Some(fields) = self.dynamic_fields.get(&attr.name) {
                        let pos = fields
                            .iter()
                            .position(|f| f.eq_ignore_ascii_case(parts[1]))
                            .ok_or_else(|| {
                                format!(
                                    "форма {}: DataPath '{value}': нет поля динамического списка '{}'",
                                    self.desc.name, parts[1]
                                )
                            })?;
                        (pos + 2).to_string()
                    } else {
                        return Err(format!(
                            "форма {}: DataPath '{value}': нет полей динамического списка",
                            self.desc.name
                        ));
                    }
                }
                AttrKind::Other => {
                    let col = attr
                        .columns
                        .iter()
                        .find(|(n, _)| n.eq_ignore_ascii_case(parts[1]))
                        .ok_or_else(|| {
                            format!(
                                "форма {}: DataPath '{value}': нет колонки '{}'",
                                self.desc.name, parts[1]
                            )
                        })?;
                    col.1.clone()
                }
            };
            return Ok(Node::List(vec![
                Node::atom("2"),
                Node::List(vec![Node::atom(attr.id.clone())]),
                Node::List(vec![Node::atom(field_id)]),
            ]));
        }
        Err(format!(
            "форма {}: DataPath '{value}' глубже двух уровней не поддержан",
            self.desc.name
        ))
    }

    fn row_picture_path(&self, value: &str) -> Result<Node, String> {
        let value = value.trim().strip_prefix('~').unwrap_or(value.trim());
        if value.is_empty() || value == "0" {
            return Ok(Node::List(vec![Node::atom("0")]));
        }
        let parts: Vec<&str> = value.split('.').collect();
        if parts.len() != 2 {
            return Err(format!(
                "форма {}: RowPictureDataPath '{value}' пока не поддержан",
                self.desc.name
            ));
        }
        let attr = self
            .attrs
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(parts[0]))
            .ok_or_else(|| {
                format!(
                    "форма {}: RowPictureDataPath '{value}': нет реквизита '{}'",
                    self.desc.name, parts[0]
                )
            })?;
        let field_id = match attr.kind {
            AttrKind::ValueListType => match parts[1] {
                "Value" => "0".to_string(),
                "Presentation" => "1".to_string(),
                "Check" => "2".to_string(),
                "Picture" => "3".to_string(),
                other => {
                    return Err(format!(
                        "форма {}: RowPictureDataPath '{value}': нет поля '{other}'",
                        self.desc.name
                    ));
                }
            },
            AttrKind::DynamicList => {
                if parts[1] == "DefaultPicture" {
                    "10000000".to_string()
                } else if let Some(fields) = self.dynamic_fields.get(&attr.name) {
                    let pos = fields
                        .iter()
                        .position(|f| f.eq_ignore_ascii_case(parts[1]))
                        .ok_or_else(|| {
                            format!(
                                "форма {}: RowPictureDataPath '{value}': нет поля '{}'",
                                self.desc.name, parts[1]
                            )
                        })?;
                    (pos + 2).to_string()
                } else {
                    return Err(format!(
                        "форма {}: RowPictureDataPath '{value}': нет полей динамического списка",
                        self.desc.name
                    ));
                }
            }
            AttrKind::Other => attr
                .columns
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(parts[1]))
                .map(|(_, id)| id.clone())
                .ok_or_else(|| {
                    format!(
                        "форма {}: RowPictureDataPath '{value}': нет колонки '{}'",
                        self.desc.name, parts[1]
                    )
                })?,
        };
        Ok(Node::List(vec![
            Node::atom("1"),
            Node::List(vec![Node::atom(field_id)]),
        ]))
    }

    fn encode_typed_value(&self, el: &XNode) -> Result<Node, String> {
        let ty = el.attr_ns(xml::NS_XSI, "type").unwrap_or("");
        let text = el.deep_text_trim();
        match ty {
            "xs:string" => Ok(typed("S", Node::string(normalize_crlf(&text)))),
            "xs:boolean" => Ok(typed(
                "B",
                Node::atom(if text == "true" { "1" } else { "0" }),
            )),
            "xs:decimal" => {
                let digits = text.strip_prefix(['+', '-']).unwrap_or(&text);
                if digits.is_empty()
                    || !digits.chars().all(|c| c.is_ascii_digit() || c == '.')
                    || digits.matches('.').count() > 1
                {
                    return Err(format!(
                        "форма {}: некорректное decimal-значение '{text}'",
                        self.desc.name
                    ));
                }
                Ok(typed("N", Node::atom(text)))
            }
            "xs:dateTime" => {
                let digits: String = text.chars().filter(|c| c.is_ascii_digit()).collect();
                if digits.len() != 14 {
                    return Err(format!(
                        "форма {}: некорректная дата '{text}'",
                        self.desc.name
                    ));
                }
                Ok(typed("D", Node::atom(digits)))
            }
            other => Err(format!(
                "форма {}: typed-значение '{other}' пока не поддержано",
                self.desc.name
            )),
        }
    }

    fn encode_choice_list(&self, el: &XNode) -> Result<Node, String> {
        let mut pairs = Vec::new();
        let mut tails = Vec::new();
        for item in el.children.iter().filter(|c| c.local == "Item") {
            let pres = item
                .child("Presentation")
                .map(|n| n.deep_text_trim())
                .unwrap_or_default();
            let check = item
                .child("CheckState")
                .map(|n| n.deep_text_trim())
                .unwrap_or_else(|| "0".to_string());
            let value = item
                .child("Value")
                .ok_or_else(|| format!("форма {}: ChoiceList.Item без Value", self.desc.name))?;
            let typed_val_el = value
                .child("Value")
                .ok_or_else(|| format!("форма {}: ChoiceList.Value без Value", self.desc.name))?;
            let typed_val = self.encode_typed_value(typed_val_el)?;
            let lstr = lstr_form(value.child("Presentation"));
            let inner = Node::List(vec![
                Node::atom("0"),
                Node::atom("1"),
                typed_val,
                Node::atom(ZERO_UUID),
                Node::atom(ZERO_UUID),
                lstr,
            ]);
            let destime = Node::List(vec![Node::string("#"), Node::atom(DESTIME_GUID), inner]);
            pairs.push(Node::string(pres));
            pairs.push(destime);
            tails.push(Node::List(vec![Node::atom(check), default_picture()]));
        }
        let n = tails.len();
        let mut out = vec![Node::atom("3"), Node::atom(n.to_string())];
        out.extend(pairs);
        out.extend(tails);
        Ok(Node::List(out))
    }

    fn encode_period(&self, el: &XNode) -> Result<Node, String> {
        let variant = el
            .child("variant")
            .map(|n| n.deep_text_trim())
            .unwrap_or_default();
        if variant != "Custom" {
            return Err(format!(
                "форма {}: Period вариант '{variant}' пока не поддержан",
                self.desc.name
            ));
        }
        let to_atom = |name: &str| -> Result<String, String> {
            let text = el
                .child(name)
                .map(|n| n.deep_text_trim())
                .unwrap_or_default();
            let digits: String = text.chars().filter(|c| c.is_ascii_digit()).collect();
            if digits.len() != 14 {
                return Err(format!(
                    "форма {}: Period.{name}: некорректная дата '{text}'",
                    self.desc.name
                ));
            }
            Ok(digits)
        };
        let start = to_atom("startDate")?;
        let end = to_atom("endDate")?;
        Ok(Node::List(vec![
            Node::string("#"),
            Node::atom(PERIOD_TYPE_GUID),
            Node::List(vec![Node::atom("0"), Node::atom(start), Node::atom(end)]),
        ]))
    }

    fn encode_command_set(&self, el: &XNode, ctx: &str) -> Result<Node, String> {
        let mut guids = Vec::new();
        let map = self.profile.std_commands.get(ctx);
        for c in &el.children {
            match c.local.as_str() {
                "ExcludedCommand" => {
                    let name = c.deep_text_trim();
                    let guid = map.and_then(|m| m.get(&name)).ok_or_else(|| {
                        format!(
                            "форма {}: {ctx}: ExcludedCommand '{name}' не поддержан",
                            self.desc.name,
                        )
                    })?;
                    guids.push(guid.clone());
                }
                other => {
                    return Err(format!(
                        "форма {}: CommandSet.{other} пока не поддержан",
                        self.desc.name
                    ));
                }
            }
        }
        guids.sort();
        let mut out = vec![Node::atom(guids.len().to_string())];
        for g in guids {
            out.push(Node::atom(g));
        }
        Ok(Node::List(out))
    }

    fn resolve_metadata_uuid(&self, full_name: &str) -> Result<String, String> {
        let (kind, name) = full_name.split_once('.').ok_or_else(|| {
            format!(
                "форма {}: некорректное имя метаданных '{full_name}'",
                self.desc.name
            )
        })?;
        let class_id = match kind {
            "Catalog" => "cf4abea6-37b2-11d4-940f-008048da11f9",
            "Document" => "061d872a-5787-460e-95ac-ed74ea3a3e84",
            "InformationRegister" => "13134201-f60b-11d5-a3c7-0050bae0a776",
            "AccumulationRegister" => "b64d9a40-1642-11d6-a3c7-0050bae0a776",
            "AccountingRegister" => "2deed9b8-0056-4ffe-a473-c20a6c32a0bc",
            "CalculationRegister" => "f2de87a8-64e5-45eb-a22d-b3aedab050e7",
            "ChartOfCharacteristicTypes" => "82a1b659-b220-4d94-a9bd-14d757b95a48",
            "ChartOfAccounts" => "238e7e88-3c5f-48b2-8a3b-81ebbecb20ed",
            "ChartOfCalculationTypes" => "30b100d6-b29f-47ac-aec7-cb8ca8a54767",
            "ExchangePlan" => "857c4a91-e5f4-4fac-86ec-787626f1c108",
            "BusinessProcess" => "fcd3404e-1523-48ce-9bc0-ecdb822684a1",
            "Task" => "3e63355c-1378-4953-be9b-1deb5fb6bec5",
            "Enum" => "f6a80749-5ad7-400b-8519-39dc5dff2542",
            "DataProcessor" => "bf845118-327b-4682-b5c6-285d2a0eb296",
            "Report" => "631b75a0-29e2-11d6-a3c7-0050bae0a776",
            "CommonTemplate" => "0c89c792-16c3-11d5-b96b-0050bae0a95d",
            other => {
                return Err(format!(
                    "форма {}: метаданные вида '{other}' пока не поддержаны",
                    self.desc.name
                ));
            }
        };
        let folder = match kind {
            "Catalog" => "Catalogs",
            "Document" => "Documents",
            "InformationRegister" => "InformationRegisters",
            "AccumulationRegister" => "AccumulationRegisters",
            "AccountingRegister" => "AccountingRegisters",
            "CalculationRegister" => "CalculationRegisters",
            "ChartOfCharacteristicTypes" => "ChartsOfCharacteristicTypes",
            "ChartOfAccounts" => "ChartsOfAccounts",
            "ChartOfCalculationTypes" => "ChartsOfCalculationTypes",
            "ExchangePlan" => "ExchangePlans",
            "BusinessProcess" => "BusinessProcesses",
            "Task" => "Tasks",
            "Enum" => "Enums",
            "DataProcessor" => "DataProcessors",
            "Report" => "Reports",
            "CommonTemplate" => "CommonTemplates",
            other => {
                return Err(format!(
                    "форма {}: метаданные вида '{other}' пока не поддержаны",
                    self.desc.name
                ));
            }
        };
        let root = self.config_root.as_ref().ok_or_else(|| {
            format!(
                "форма {}: для '{full_name}' нужен каталог конфигурации (--config src/cf)",
                self.desc.name
            )
        })?;
        let what = format!("форма {}: метаданные '{full_name}'", self.desc.name);
        validate_path_name(name, &what)?;
        let type_file = format!("{name}.xml");
        let path = checked_join(root, &[folder, &type_file], &what)?;
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut text =
            String::from_utf8(bytes).map_err(|e| format!("{}: не UTF-8: {e}", path.display()))?;
        if text.starts_with('\u{feff}') {
            text.remove(0);
        }
        let doc = xml::parse(&text)?;
        let uuid = doc
            .children
            .iter()
            .find_map(|c| c.attr("uuid"))
            .map(str::to_string)
            .ok_or_else(|| format!("{}: нет uuid корневого объекта", path.display()))?;
        self.add_metadata_ref(
            uuid.clone(),
            "1",
            vec![(class_id.to_string(), name.to_string())],
        );
        Ok(uuid)
    }

    fn add_metadata_ref(&self, uuid: String, kind: &str, blocks: Vec<(String, String)>) {
        let mut refs = self.metadata_refs.borrow_mut();
        if !refs.iter().any(|r| r.uuid == uuid) {
            refs.push(MetadataRef {
                uuid,
                kind: kind.to_string(),
                blocks,
            });
        }
    }

    fn resolve_mdref_uuid(&self, text: &str) -> Result<String, String> {
        let text = text.trim();
        if text.len() == 36
            && text.contains('-')
            && text.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
        {
            if let Some(mr) = self.find_metadata_ref_by_uuid(text)? {
                self.add_metadata_ref(mr.uuid.clone(), &mr.kind, mr.blocks.clone());
            }
            return Ok(text.to_string());
        }
        let parts: Vec<&str> = text.split('.').collect();
        match parts.as_slice() {
            [kind, name] => self.resolve_metadata_uuid(&format!("{kind}.{name}")),
            [kind, name, "Form", form] => {
                let folder = match *kind {
                    "Catalog" => "Catalogs",
                    "Document" => "Documents",
                    "InformationRegister" => "InformationRegisters",
                    "AccumulationRegister" => "AccumulationRegisters",
                    "AccountingRegister" => "AccountingRegisters",
                    "CalculationRegister" => "CalculationRegisters",
                    "ChartOfCharacteristicTypes" => "ChartsOfCharacteristicTypes",
                    "ChartOfAccounts" => "ChartsOfAccounts",
                    "ChartOfCalculationTypes" => "ChartsOfCalculationTypes",
                    "ExchangePlan" => "ExchangePlans",
                    "BusinessProcess" => "BusinessProcesses",
                    "Task" => "Tasks",
                    "Enum" => "Enums",
                    "DataProcessor" => "DataProcessors",
                    "Report" => "Reports",
                    "CommonForm" => "CommonForms",
                    other => {
                        return Err(format!(
                            "форма {}: ссылка '{text}': вид '{other}' пока не поддержан",
                            self.desc.name
                        ));
                    }
                };
                let root = self.config_root.as_ref().ok_or_else(|| {
                    format!(
                        "форма {}: для ссылки '{text}' нужен каталог конфигурации (--config src/cf)",
                        self.desc.name
                    )
                })?;
                let what = format!("форма {}: ссылка '{text}'", self.desc.name);
                validate_path_name(name, &what)?;
                validate_path_name(form, &what)?;
                let form_file = format!("{form}.xml");
                let path = checked_join(root, &[folder, name, "Forms", &form_file], &what)?;
                let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                let mut xml_text = String::from_utf8(bytes)
                    .map_err(|e| format!("{}: не UTF-8: {e}", path.display()))?;
                if xml_text.starts_with('\u{feff}') {
                    xml_text.remove(0);
                }
                let doc = xml::parse(&xml_text)?;
                let form_uuid = doc
                    .children
                    .iter()
                    .find_map(|c| c.attr("uuid"))
                    .map(str::to_string)
                    .ok_or_else(|| format!("{}: нет uuid формы", path.display()))?;
                let owner_class = metadata_class_id(kind).ok_or_else(|| {
                    format!(
                        "форма {}: ссылка '{text}': класс метаданных '{kind}' не поддержан",
                        self.desc.name
                    )
                })?;
                let form_class = metadata_form_class_id(kind).ok_or_else(|| {
                    format!(
                        "форма {}: ссылка '{text}': класс формы для '{kind}' не поддержан",
                        self.desc.name
                    )
                })?;
                self.add_metadata_ref(
                    form_uuid.clone(),
                    "2",
                    vec![
                        (owner_class.to_string(), name.to_string()),
                        (form_class.to_string(), form.to_string()),
                    ],
                );
                Ok(form_uuid)
            }
            _ => Err(format!(
                "форма {}: некорректная ссылка MDObjectRef '{text}'",
                self.desc.name
            )),
        }
    }

    fn find_metadata_ref_by_uuid(&self, uuid: &str) -> Result<Option<MetadataRef>, String> {
        let Some(root) = self.config_root.as_ref() else {
            return Ok(None);
        };
        let kinds: &[(&str, &str, &str, Option<&str>)] = &[
            (
                "SettingsStorage",
                "SettingsStorages",
                "46b4cd97-fd13-4eaa-aba2-3bddd7699218",
                None,
            ),
            (
                "Catalog",
                "Catalogs",
                "cf4abea6-37b2-11d4-940f-008048da11f9",
                Some("fdf816d2-1ead-11d5-b975-0050bae0a95d"),
            ),
            (
                "Document",
                "Documents",
                "061d872a-5787-460e-95ac-ed74ea3a3e84",
                Some("fb880e93-47d7-4127-9357-a20e69c17545"),
            ),
            (
                "InformationRegister",
                "InformationRegisters",
                "13134201-f60b-11d5-a3c7-0050bae0a776",
                Some("13134204-f60b-11d5-a3c7-0050bae0a776"),
            ),
            (
                "AccumulationRegister",
                "AccumulationRegisters",
                "b64d9a40-1642-11d6-a3c7-0050bae0a776",
                Some("b64d9a44-1642-11d6-a3c7-0050bae0a776"),
            ),
            (
                "AccountingRegister",
                "AccountingRegisters",
                "2deed9b8-0056-4ffe-a473-c20a6c32a0bc",
                Some("d3b5d6eb-4ea2-4610-a3e2-624d4e815934"),
            ),
            (
                "CalculationRegister",
                "CalculationRegisters",
                "f2de87a8-64e5-45eb-a22d-b3aedab050e7",
                Some("a2cb086c-db98-43e4-a1a9-0760ab048f8d"),
            ),
            (
                "ChartOfCharacteristicTypes",
                "ChartsOfCharacteristicTypes",
                "82a1b659-b220-4d94-a9bd-14d757b95a48",
                Some("eb2b78a8-40a6-4b7e-b1b3-6ca9966cbc94"),
            ),
            (
                "ChartOfAccounts",
                "ChartsOfAccounts",
                "238e7e88-3c5f-48b2-8a3b-81ebbecb20ed",
                Some("5372e285-03db-4f8c-8565-fe56f1aea40e"),
            ),
            (
                "ChartOfCalculationTypes",
                "ChartsOfCalculationTypes",
                "30b100d6-b29f-47ac-aec7-cb8ca8a54767",
                Some("a7f8f92a-7a4b-484b-937e-42d242e64144"),
            ),
            (
                "ExchangePlan",
                "ExchangePlans",
                "857c4a91-e5f4-4fac-86ec-787626f1c108",
                Some("87c509ab-3d38-4d67-b379-aca796298578"),
            ),
            (
                "BusinessProcess",
                "BusinessProcesses",
                "fcd3404e-1523-48ce-9bc0-ecdb822684a1",
                Some("3f7a8120-b71a-4265-98bf-4d9bc09b7719"),
            ),
            (
                "Task",
                "Tasks",
                "3e63355c-1378-4953-be9b-1deb5fb6bec5",
                Some("3f58cbfb-4172-4e54-be49-561a579bb38b"),
            ),
            (
                "Enum",
                "Enums",
                "f6a80749-5ad7-400b-8519-39dc5dff2542",
                None,
            ),
            (
                "DataProcessor",
                "DataProcessors",
                "bf845118-327b-4682-b5c6-285d2a0eb296",
                Some("d5b0e5ed-256d-401c-9c36-f630cafd8a62"),
            ),
            (
                "Report",
                "Reports",
                "631b75a0-29e2-11d6-a3c7-0050bae0a776",
                Some("a3b368c0-29e2-11d6-a3c7-0050bae0a776"),
            ),
            (
                "CommonTemplate",
                "CommonTemplates",
                "0c89c792-16c3-11d5-b96b-0050bae0a95d",
                None,
            ),
        ];
        for (_, folder, class_id, _) in kinds {
            let dir = root.join(folder);
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in rd.filter_map(Result::ok) {
                let p = entry.path();
                if p.extension().and_then(|s| s.to_str()) != Some("xml") {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(&p) else {
                    continue;
                };
                let Ok(doc) = xml::parse(&text) else {
                    continue;
                };
                let Some(obj) = doc.children.iter().find(|c| c.attr("uuid").is_some()) else {
                    continue;
                };
                if obj.attr("uuid") == Some(uuid) {
                    let name = p
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                        .to_string();
                    return Ok(Some(MetadataRef {
                        uuid: uuid.to_string(),
                        kind: "1".to_string(),
                        blocks: vec![(class_id.to_string(), name)],
                    }));
                }
            }
        }
        for (_, folder, class_id, form_class) in kinds {
            let Some(form_class) = form_class else {
                continue;
            };
            let dir = root.join(folder);
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in rd.filter_map(Result::ok) {
                let p = entry.path();
                if !p.is_dir() {
                    continue;
                }
                let forms = p.join("Forms");
                let Ok(frd) = std::fs::read_dir(&forms) else {
                    continue;
                };
                let owner_name = p
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                for fe in frd.filter_map(Result::ok) {
                    let fp = fe.path();
                    if fp.extension().and_then(|s| s.to_str()) != Some("xml") {
                        continue;
                    }
                    let Ok(text) = std::fs::read_to_string(&fp) else {
                        continue;
                    };
                    let Ok(doc) = xml::parse(&text) else {
                        continue;
                    };
                    let Some(form_node) = doc.children.iter().find(|c| c.attr("uuid").is_some())
                    else {
                        continue;
                    };
                    if form_node.attr("uuid") == Some(uuid) {
                        let form_name = fp
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("")
                            .to_string();
                        return Ok(Some(MetadataRef {
                            uuid: uuid.to_string(),
                            kind: "2".to_string(),
                            blocks: vec![
                                (class_id.to_string(), owner_name),
                                (form_class.to_string(), form_name),
                            ],
                        }));
                    }
                }
            }
        }
        Ok(None)
    }

    fn resolve_cfg_type(&self, type_name: &str) -> Result<String, String> {
        let (prefix, name) = type_name.split_once('.').ok_or_else(|| {
            format!(
                "форма {}: некорректный тип конфигурации '{type_name}'",
                self.desc.name
            )
        })?;
        let metadata_kinds = [
            "ChartOfCharacteristicTypes",
            "ChartOfCalculationTypes",
            "InformationRegister",
            "AccumulationRegister",
            "AccountingRegister",
            "CalculationRegister",
            "ChartOfAccounts",
            "BusinessProcess",
            "ExchangePlan",
            "DataProcessor",
            "CommonTemplate",
            "Catalog",
            "Document",
            "Report",
            "Enum",
            "Task",
        ];
        let kind = metadata_kinds
            .iter()
            .copied()
            .find(|k| prefix.starts_with(k))
            .ok_or_else(|| {
                format!(
                    "форма {}: тип конфигурации '{type_name}' пока не поддержан",
                    self.desc.name
                )
            })?;
        let class_id = match kind {
            "Catalog" => "cf4abea6-37b2-11d4-940f-008048da11f9",
            "Document" => "061d872a-5787-460e-95ac-ed74ea3a3e84",
            "InformationRegister" => "13134201-f60b-11d5-a3c7-0050bae0a776",
            "AccumulationRegister" => "b64d9a40-1642-11d6-a3c7-0050bae0a776",
            "AccountingRegister" => "2deed9b8-0056-4ffe-a473-c20a6c32a0bc",
            "CalculationRegister" => "f2de87a8-64e5-45eb-a22d-b3aedab050e7",
            "ChartOfCharacteristicTypes" => "82a1b659-b220-4d94-a9bd-14d757b95a48",
            "ChartOfAccounts" => "238e7e88-3c5f-48b2-8a3b-81ebbecb20ed",
            "ChartOfCalculationTypes" => "30b100d6-b29f-47ac-aec7-cb8ca8a54767",
            "ExchangePlan" => "857c4a91-e5f4-4fac-86ec-787626f1c108",
            "BusinessProcess" => "fcd3404e-1523-48ce-9bc0-ecdb822684a1",
            "Task" => "3e63355c-1378-4953-be9b-1deb5fb6bec5",
            "Enum" => "f6a80749-5ad7-400b-8519-39dc5dff2542",
            "DataProcessor" => "bf845118-327b-4682-b5c6-285d2a0eb296",
            "Report" => "631b75a0-29e2-11d6-a3c7-0050bae0a776",
            "CommonTemplate" => "0c89c792-16c3-11d5-b96b-0050bae0a95d",
            _ => unreachable!(),
        };
        let folder = match kind {
            "Catalog" => "Catalogs",
            "Document" => "Documents",
            "InformationRegister" => "InformationRegisters",
            "AccumulationRegister" => "AccumulationRegisters",
            "AccountingRegister" => "AccountingRegisters",
            "CalculationRegister" => "CalculationRegisters",
            "ChartOfCharacteristicTypes" => "ChartsOfCharacteristicTypes",
            "ChartOfAccounts" => "ChartsOfAccounts",
            "ChartOfCalculationTypes" => "ChartsOfCalculationTypes",
            "ExchangePlan" => "ExchangePlans",
            "BusinessProcess" => "BusinessProcesses",
            "Task" => "Tasks",
            "Enum" => "Enums",
            "DataProcessor" => "DataProcessors",
            "Report" => "Reports",
            "CommonTemplate" => "CommonTemplates",
            _ => unreachable!(),
        };
        let root = self.config_root.as_ref().ok_or_else(|| {
            format!(
                "форма {}: для типа '{type_name}' нужен каталог конфигурации (--config src/cf)",
                self.desc.name
            )
        })?;
        let what = format!("форма {}: тип '{type_name}'", self.desc.name);
        validate_path_name(name, &what)?;
        let type_file = format!("{name}.xml");
        let path = checked_join(root, &[folder, &type_file], &what)?;
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut xml_text =
            String::from_utf8(bytes).map_err(|e| format!("{}: не UTF-8: {e}", path.display()))?;
        if xml_text.starts_with('\u{feff}') {
            xml_text.remove(0);
        }
        let doc = xml::parse(&xml_text)?;
        let obj = doc
            .children
            .iter()
            .find(|c| c.attr("uuid").is_some())
            .ok_or_else(|| format!("{}: нет корневого объекта", path.display()))?;
        let object_uuid = obj.attr("uuid").unwrap_or_default().to_string();
        let internal = obj
            .child("InternalInfo")
            .ok_or_else(|| format!("{}: нет InternalInfo", path.display()))?;
        for (rank, gt) in internal
            .children
            .iter()
            .filter(|c| c.local == "GeneratedType")
            .enumerate()
        {
            if gt.attr("name") == Some(type_name) {
                let type_id = gt
                    .child("TypeId")
                    .map(|n| n.deep_text_trim())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| format!("{}: нет TypeId для '{type_name}'", path.display()))?;
                self.add_metadata_ref(
                    object_uuid.clone(),
                    "1",
                    vec![(class_id.to_string(), name.to_string())],
                );
                {
                    let mut trefs = self.type_refs.borrow_mut();
                    if !trefs.iter().any(|(tid, _, _)| tid == &type_id) {
                        trefs.push((type_id.clone(), object_uuid, rank.to_string()));
                    }
                }
                return Ok(type_id);
            }
        }
        Err(format!(
            "{}: GeneratedType '{type_name}' не найден",
            path.display()
        ))
    }

    fn parse_bool_child(&self, el: &XNode, name: &str, default: bool) -> bool {
        el.child(name)
            .map(|n| n.deep_text_trim() == "true")
            .unwrap_or(default)
    }

    fn build_dynamic_settings(&self, attr: &XNode, st: &XNode) -> Result<Node, String> {
        let attr_name = attr.attr("name").ok_or("Attribute: нет name")?;
        let mut rows: Vec<(String, Node)> = Vec::new();
        let mut push = |key: &str, value: Node| rows.push((key.to_string(), value));
        let query_text = st
            .child("QueryText")
            .map(|n| normalize_crlf(&n.deep_text()))
            .unwrap_or_default();
        push("QueryText", typed("S", Node::string(query_text)));
        let main_table = st
            .child("MainTable")
            .map(|n| n.deep_text_trim())
            .unwrap_or_default();
        let (main_uuid, main_cat) = if main_table.is_empty() {
            (ZERO_UUID.to_string(), 0)
        } else {
            (self.resolve_metadata_uuid(&main_table)?, 1)
        };
        push(
            "MainTable",
            Node::List(vec![
                Node::string("#"),
                Node::atom(MAIN_TABLE_TYPE_GUID),
                Node::atom(main_uuid),
            ]),
        );
        push(
            "MainTableCategory",
            typed("N", Node::atom(main_cat.to_string())),
        );
        let key_type = st
            .child("KeyType")
            .map(|n| n.deep_text_trim())
            .unwrap_or_default();
        let key_type_code = match key_type.as_str() {
            "" => 0,
            "FieldValue" => 1,
            "RowKey" => 2,
            other => {
                return Err(format!(
                    "форма {}: DynamicList.KeyType '{other}' не поддержан",
                    self.desc.name
                ));
            }
        };
        push("KeyType", typed("N", Node::atom(key_type_code.to_string())));
        let mut key_fields = vec![Node::atom(
            st.children
                .iter()
                .filter(|c| c.local == "KeyField")
                .count()
                .to_string(),
        )];
        for kf in st.children.iter().filter(|c| c.local == "KeyField") {
            key_fields.push(typed("S", Node::string(kf.deep_text_trim())));
        }
        push(
            "KeyFields",
            Node::List(vec![
                Node::string("#"),
                Node::atom(KEY_FIELDS_GUID),
                Node::List(key_fields),
            ]),
        );
        let dynamic = self.parse_bool_child(st, "DynamicDataRead", true);
        push(
            "DynamicalDataSelection",
            typed("B", Node::atom(if dynamic { "0" } else { "1" })),
        );
        let auto_fill = self.parse_bool_child(st, "AutoFillAvailableFields", true);
        push(
            "AutoFillAvailableFields",
            typed("B", Node::atom(if auto_fill { "1" } else { "0" })),
        );
        let manual = self.parse_bool_child(st, "ManualQuery", false);
        push(
            "ManualQuery",
            typed("B", Node::atom(if manual { "1" } else { "0" })),
        );
        let fields = self
            .dynamic_fields
            .get(attr_name)
            .cloned()
            .unwrap_or_default();
        for (i, field) in fields.iter().enumerate() {
            let id = (i + 2).to_string();
            push(
                &format!("FieldsMapItemId{i}"),
                typed("N", Node::atom(id.clone())),
            );
            push(
                &format!("FieldsMapItemName{i}"),
                typed("S", Node::string(field.clone())),
            );
            push(&format!("FiledsMapItemId{i}"), typed("N", Node::atom(id)));
            push(
                &format!("FiledsMapItemName{i}"),
                typed("S", Node::string(field.clone())),
            );
        }
        push(
            "FieldsMapSecondaryNamesLoaded",
            typed("B", Node::atom(if fields.is_empty() { "0" } else { "1" })),
        );
        let mut required = Vec::new();
        if let Some(always) = attr.child("UseAlways") {
            for f in always.children.iter().filter(|c| c.local == "Field") {
                let text = f.deep_text_trim();
                if let Some(rest) = text.strip_prefix(&format!("{attr_name}.")) {
                    if let Some(pos) = fields.iter().position(|x| x == rest) {
                        required.push(pos as i64 + 2);
                    } else if rest == "DefaultPicture" {
                        required.push(10000000);
                    }
                }
            }
        }
        required.sort_unstable();
        for (i, id) in required.into_iter().enumerate() {
            push(
                &format!("ReqMapFieldId{i}"),
                typed("N", Node::atom(id.to_string())),
            );
        }
        let auto_save = self.parse_bool_child(st, "AutoSaveUserSettings", true);
        push(
            "AutoSaveUserSettings",
            typed("B", Node::atom(if auto_save { "1" } else { "0" })),
        );
        let list_settings = st.child("ListSettings");
        let default_doc = |node: Option<&XNode>, id: &str| -> bool {
            let Some(node) = node else { return false };
            if !node.attrs.is_empty() || !node.text.trim().is_empty() {
                return false;
            }
            let view = node.child("viewMode").map(|n| n.deep_text_trim());
            let user = node.child("userSettingID").map(|n| n.deep_text_trim());
            node.children.len() == 2
                && view.as_deref() == Some("Normal")
                && user.as_deref() == Some(id)
        };
        let filter = list_settings.and_then(|ls| ls.child("filter"));
        if let Some(filter) = filter
            && !default_doc(Some(filter), "dfcece9d-5077-440b-b6b3-45a5cb4538eb")
        {
            let body = serialize_settings_children(filter, NS_SETTINGS, "filter");
            push(
                "Filter",
                embedded_doc(FILTER_DOC_GUID, &xml_doc("Filter", &body)),
            );
        }
        let order = list_settings.and_then(|ls| ls.child("order"));
        if let Some(order) = order
            && !default_doc(Some(order), "88619765-ccb3-46c6-ac52-38e9c992ebd4")
        {
            let body = serialize_settings_children(order, NS_SETTINGS, "order");
            push(
                "Order",
                embedded_doc(ORDER_DOC_GUID, &xml_doc("Order", &body)),
            );
        }
        let appearance = list_settings.and_then(|ls| ls.child("conditionalAppearance"));
        if let Some(appearance) = appearance
            && !default_doc(Some(appearance), "b75fecce-942b-4aed-abc9-e6a02e460fb3")
        {
            let body =
                serialize_settings_children(appearance, NS_SETTINGS, "conditionalAppearance");
            push(
                "Appearance",
                embedded_doc(
                    APPEARANCE_DOC_GUID,
                    &xml_doc("ConditionalAppearance", &body),
                ),
            );
        }
        let group_items: Vec<&XNode> = list_settings
            .into_iter()
            .flat_map(|ls| ls.children.iter())
            .filter(|c| c.local == "item")
            .flat_map(|item| {
                item.child("groupItems")
                    .into_iter()
                    .flat_map(|gi| gi.children.iter())
            })
            .collect();
        let view = list_settings
            .and_then(|ls| ls.child("itemsViewMode"))
            .map(|n| n.deep_text_trim())
            .unwrap_or_else(|| "Normal".to_string());
        let group_id = list_settings
            .and_then(|ls| ls.child("itemsUserSettingID"))
            .map(|n| n.deep_text_trim())
            .unwrap_or_else(|| "911b6018-f537-43e8-a417-da56b22f9aec".to_string());
        if !group_items.is_empty() {
            let mut body = String::new();
            for gi in &group_items {
                body.push_str(&serialize_settings_node(gi, 1, NS_SETTINGS, "GroupItems"));
            }
            push("GroupSelectedSettingId", typed("S", Node::string(group_id)));
            let view_code = match view.as_str() {
                "Normal" => "0",
                other => {
                    return Err(format!(
                        "форма {}: DynamicList.itemsViewMode '{other}' пока не поддержан",
                        self.desc.name
                    ));
                }
            };
            push(
                "GroupSelectedSettingViewMode",
                typed("N", Node::atom(view_code)),
            );
            push(
                "Group",
                embedded_doc(GROUP_DOC_GUID, &xml_doc("GroupItems", &body)),
            );
            push(
                "GroupSelectedSettingPresentation",
                Node::List(vec![
                    Node::string("#"),
                    Node::atom(GROUP_PRESENTATION_GUID),
                    Node::List(vec![Node::atom("0")]),
                ]),
            );
        } else if view != "Normal" || group_id != "911b6018-f537-43e8-a417-da56b22f9aec" {
            return Err(format!(
                "форма {}: нестандартные групповые настройки DynamicList пока не поддержаны",
                self.desc.name
            ));
        }
        let invisible = self.parse_bool_child(st, "GetInvisibleFieldPresentations", true);
        push(
            "GetInvisibleFieldPresentations",
            typed("B", Node::atom(if invisible { "1" } else { "0" })),
        );
        push("ServerState", typed("S", server_state()));
        push(
            "DataParameters",
            embedded_doc(
                DATA_PARAMETERS_DOC_GUID,
                &xml_doc("DataParameterValues", ""),
            ),
        );
        let mut out = vec![Node::atom("0"), Node::atom(rows.len().to_string())];
        for (k, v) in rows {
            out.push(Node::string(k));
            out.push(v);
        }
        Ok(Node::List(out))
    }

    fn relative_fields(&self, attr: &AttrInfo, el: Option<&XNode>) -> Result<Node, String> {
        let mut rows = Vec::new();
        if let Some(el) = el {
            for f in el.children.iter().filter(|c| c.local == "Field") {
                let path = self.data_path(&f.deep_text_trim())?;
                let mut parts = path
                    .as_list()
                    .ok_or_else(|| format!("форма {}: плохой путь поля", self.desc.name))?
                    .to_vec();
                if parts.len() < 2 {
                    return Err(format!(
                        "форма {}: плохой путь поля реквизита",
                        self.desc.name
                    ));
                }
                let belongs = parts[1]
                    .as_list()
                    .and_then(|l| l.first())
                    .and_then(atom_str)
                    == Some(attr.id.as_str());
                if !belongs {
                    return Err(format!(
                        "форма {}: поле {} относится к другому реквизиту",
                        self.desc.name,
                        f.deep_text_trim()
                    ));
                }
                let n: i64 = atom_str(&parts[0])
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(|| format!("форма {}: плохой счётчик пути", self.desc.name))?;
                parts.remove(1);
                parts[0] = Node::atom((n - 1).to_string());
                rows.push(Node::List(parts));
            }
        }
        rows.sort_by_key(brace::write);
        let mut out = vec![Node::atom("0"), Node::atom(rows.len().to_string())];
        out.extend(rows);
        Ok(Node::List(out))
    }

    fn command_ref(&self, text: &str) -> Result<Node, String> {
        let text = text.trim();
        if text.is_empty() || text == "0" {
            return Ok(Node::List(vec![Node::atom("0")]));
        }
        if let Some(uuid) = text.strip_prefix("0:")
            && uuid.len() == 36
            && uuid.contains('-')
        {
            return Ok(Node::List(vec![Node::atom("0"), Node::atom(uuid)]));
        }
        if let Some(name) = text.strip_prefix("Form.Command.") {
            let id = self
                .commands
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, id)| id.clone())
                .ok_or_else(|| {
                    format!(
                        "форма {}: CommandName '{text}': команда не найдена",
                        self.desc.name
                    )
                })?;
            return Ok(Node::List(vec![Node::atom(id), Node::atom(CMDID)]));
        }
        if let Some(name) = text.strip_prefix("Form.StandardCommand.") {
            if let Some(guid) = self
                .profile
                .std_commands
                .get("Form")
                .and_then(|m| m.get(name))
            {
                return Ok(Node::List(vec![Node::atom("0"), Node::atom(guid.clone())]));
            }
            return Err(format!(
                "форма {}: стандартная команда '{name}' не найдена в карте команд",
                self.desc.name
            ));
        }
        if let Some(name) = text.strip_prefix("CommonCommand.") {
            let root = self.config_root.as_ref().ok_or_else(|| {
                format!(
                    "форма {}: для команды '{text}' нужен каталог конфигурации (--config src/cf)",
                    self.desc.name
                )
            })?;
            let what = format!("форма {}: команда '{text}'", self.desc.name);
            validate_path_name(name, &what)?;
            let cmd_file = format!("{name}.xml");
            let path = checked_join(root, &["CommonCommands", &cmd_file], &what)?;
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let mut xml_text = String::from_utf8(bytes)
                .map_err(|e| format!("{}: не UTF-8: {e}", path.display()))?;
            if xml_text.starts_with('\u{feff}') {
                xml_text.remove(0);
            }
            let doc = xml::parse(&xml_text)?;
            let uuid = doc
                .children
                .iter()
                .find_map(|c| c.attr("uuid"))
                .ok_or_else(|| format!("{}: нет uuid команды", path.display()))?;
            return Ok(Node::List(vec![
                Node::atom("0"),
                Node::atom(uuid.to_string()),
            ]));
        }
        if text.contains(".StandardCommand.") {
            return Err(format!(
                "форма {}: команда '{text}' (StandardCommand метаданных) не поддерживается платформой 1С во внешних управляемых формах",
                self.desc.name
            ));
        }
        Err(format!(
            "форма {}: CommandName '{text}' пока не поддержан",
            self.desc.name
        ))
    }

    fn build_command_interface(&self, root: &XNode) -> Result<(Node, Node), String> {
        let Some(ci) = root.child("CommandInterface") else {
            let empty = || Node::List(vec![Node::atom("0"), Node::atom("0")]);
            return Ok((empty(), empty()));
        };
        let nav = self.build_command_interface_section(ci, "NavigationPanel")?;
        let bar = self.build_command_interface_section(ci, "CommandBar")?;
        Ok((nav, bar))
    }

    fn build_form_parameters(&self, root: &XNode) -> Result<Node, String> {
        let mut items = Vec::new();
        if let Some(params) = root.child("Parameters") {
            for p in params.children.iter().filter(|c| c.local == "Parameter") {
                let name = p
                    .attr("name")
                    .ok_or_else(|| format!("форма {}: Parameter без name", self.desc.name))?;
                let pattern = self.pattern(p.child("Type"))?;
                let key = p
                    .child("KeyParameter")
                    .map(|n| n.deep_text_trim() == "true")
                    .unwrap_or(false);
                items.push(Node::List(vec![
                    Node::atom("0"),
                    Node::string(name.to_string()),
                    pattern,
                    Node::atom(if key { "1" } else { "0" }),
                ]));
            }
        }
        let mut out = vec![Node::atom("0"), Node::atom(items.len().to_string())];
        out.extend(items);
        Ok(Node::List(out))
    }

    fn build_command_interface_section(&self, ci: &XNode, section: &str) -> Result<Node, String> {
        let mut items = Vec::new();
        if let Some(sec) = ci.child(section) {
            for (pos, item) in sec
                .children
                .iter()
                .filter(|c| c.local == "Item")
                .enumerate()
            {
                items.push(self.build_command_interface_item(item, pos, section)?);
            }
        }
        let mut out = vec![Node::atom("0"), Node::atom(items.len().to_string())];
        out.extend(items);
        Ok(Node::List(out))
    }

    fn build_command_interface_item(
        &self,
        item: &XNode,
        pos: usize,
        section: &str,
    ) -> Result<Node, String> {
        let cmd = item
            .child("Command")
            .map(|n| n.deep_text_trim())
            .unwrap_or_default();
        let cmd_ref = self.command_ref(&cmd)?;
        let attr = if let Some(a) = item.child("Attribute") {
            let text = a.deep_text_trim();
            if text.is_empty() {
                Node::List(vec![Node::atom("0")])
            } else {
                self.data_path(&text)?
            }
        } else {
            Node::List(vec![Node::atom("0")])
        };
        let type_code = match item
            .child("Type")
            .map(|n| n.deep_text_trim())
            .unwrap_or_default()
            .as_str()
        {
            "" | "Auto" => "0",
            "Added" => "1",
            other => {
                return Err(format!(
                    "форма {}: CommandInterface.{section}.Type '{other}' не поддержан",
                    self.desc.name
                ));
            }
        };
        let group = if let Some(g) = item.child("CommandGroup") {
            let name = g.deep_text_trim();
            let guid = match name.as_str() {
                "FormCommandBarImportant" => "cb50f5c0-8013-4262-93a2-f0db379d6b6b",
                "FormCommandBarCreateBasedOn" => "dc2ade0f-383e-4c78-85f2-c0dabc0e2dc0",
                "FormNavigationPanelGoTo" => "eacad741-96b9-4b3a-bf79-dde9ecead1a1",
                "FormNavigationPanelImportant" => "dc11a6be-de1f-4b64-a7a5-9b17bf4ec9f2",
                "FormNavigationPanelSeeAlso" => "8ab1540c-0bfa-4fa6-a1e1-5d5069efc7d8",
                _ if name.len() == 36 && name.contains('-') => name.as_str(),
                other => {
                    return Err(format!(
                        "форма {}: CommandInterface.{section}.CommandGroup '{other}' не поддержан",
                        self.desc.name
                    ));
                }
            };
            Node::List(vec![Node::atom("0"), Node::atom(guid)])
        } else {
            Node::List(vec![Node::atom("0")])
        };
        let index = item
            .child("Index")
            .map(|n| n.deep_text_trim().parse::<u32>())
            .transpose()
            .map_err(|_| {
                format!(
                    "форма {}: CommandInterface.{section}.Index не число",
                    self.desc.name
                )
            })?
            .unwrap_or(0);
        let default_visible = item
            .child("DefaultVisible")
            .map(|n| n.deep_text_trim() != "false")
            .unwrap_or(true);
        let visible = self.roles_for(item.child("Visible"))?;
        Ok(Node::List(vec![
            Node::atom("3"),
            Node::atom(pos.to_string()),
            cmd_ref,
            attr,
            Node::atom(type_code),
            group,
            Node::atom(index.to_string()),
            Node::atom(if default_visible { "1" } else { "0" }),
            visible,
        ]))
    }

    fn apply_form_defaults(&self, props: &mut [Node]) -> Result<(), String> {
        let Some(ctx) = self.profile.contexts.get("Form") else {
            return Ok(());
        };
        for spec in ctx.values() {
            if !spec.used {
                continue;
            }
            let Some(path) = &spec.path else { continue };
            let mut idxs = Vec::new();
            for p in path {
                match p {
                    PathSeg::Key(k) if k == "h" => {}
                    PathSeg::Idx(i) => idxs.push(*i),
                    _ => {
                        idxs.clear();
                        break;
                    }
                }
            }
            if idxs.len() == 1 {
                let raw_idx = 1 + idxs[0];
                let Some(def) = &spec.default else { continue };
                let val = parse_tok(def)?;
                if raw_idx < props.len() {
                    props[raw_idx] = val;
                }
            }
        }
        Ok(())
    }

    fn apply_form_xml_props(&self, props: &mut [Node], root: &XNode) -> Result<(), String> {
        let structural = [
            "AutoCommandBar",
            "Attributes",
            "BaseForm",
            "Commands",
            "Events",
            "ChildItems",
            "CommandInterface",
            "Parameters",
        ];
        for c in &root.children {
            let tag = c.local.as_str();
            if structural.contains(&tag) {
                continue;
            }
            if let Some(op) = self
                .profile
                .oracle_props
                .get("Form")
                .and_then(|m| m.get(tag))
            {
                self.apply_oracle_form_prop(props, c, tag, op)?;
                continue;
            }
            if let Some(spec) = self
                .profile
                .contexts
                .get("Form")
                .and_then(|ctx| ctx.get(tag))
            {
                let Some(path) = &spec.path else {
                    return Err(format!(
                        "форма {}: свойство формы '{tag}' без пути",
                        self.desc.name
                    ));
                };
                let mut idxs = Vec::new();
                for p in path {
                    match p {
                        PathSeg::Key(k) if k == "h" => {}
                        PathSeg::Idx(i) => idxs.push(*i),
                        PathSeg::Key(k) => {
                            return Err(format!(
                                "форма {}: свойство формы '{tag}' с путём {k}",
                                self.desc.name
                            ));
                        }
                    }
                }
                if idxs.len() != 1 {
                    return Err(format!(
                        "форма {}: свойство формы '{tag}': неожиданный путь",
                        self.desc.name
                    ));
                }
                let value = self.encode_simple("Form", tag, spec, c)?;
                let raw_idx = 1 + idxs[0];
                if raw_idx < props.len() {
                    props[raw_idx] = value;
                }
                continue;
            }
            return Err(format!(
                "форма {}: свойство формы '{tag}' не поддержано",
                self.desc.name
            ));
        }
        Ok(())
    }

    /// Не-отчётные формы 4/59: свойства с типами LFEDataPath
    /// (ReportResult/DetailsData/VariantAppearance) и FormItemRef
    /// (GroupList/CustomSettingsFolder) платформа 8.5.4 сохраняет в
    /// form-head bag (props[18] = count + пары key/value, ключи по
    /// возрастанию: 1/5/6/20/23). Для отчётов используется
    /// report_head_bag + apply_report_form_props.
    fn apply_form_head_bag(&self, props: &mut Vec<Node>, root: &XNode) -> Result<(), String> {
        let g11 = "11cfd3e0-86f8-4480-aaa5-dc6a6ccac689";
        let mut entries: Vec<(u32, Node)> = Vec::new();
        for c in &root.children {
            let (key, is_ref) = match c.local.as_str() {
                "GroupList" => (1u32, true),
                "ReportResult" => (5, false),
                "DetailsData" => (6, false),
                "VariantAppearance" => (20, false),
                "CustomSettingsFolder" => (23, true),
                _ => continue,
            };
            let txt = c.deep_text_trim();
            let val = if is_ref {
                let id = if txt.is_empty() {
                    "0".to_string()
                } else {
                    self.items.get(&txt).cloned().ok_or_else(|| {
                        format!(
                            "форма {}: Form.{}: элемент '{txt}' не найден",
                            self.desc.name, c.local
                        )
                    })?
                };
                typed("N", Node::atom(id))
            } else {
                let inner = if txt.is_empty() {
                    Node::List(vec![Node::atom("0"), Node::string("")])
                } else {
                    let dp = self.data_path(&txt)?;
                    let mut parts = dp
                        .as_list()
                        .ok_or_else(|| {
                            format!(
                                "форма {}: Form.{}: плохой путь '{txt}'",
                                self.desc.name, c.local
                            )
                        })?
                        .to_vec();
                    parts.push(Node::string(""));
                    Node::List(parts)
                };
                Node::List(vec![Node::string("#"), Node::atom(g11), inner])
            };
            if let Some(slot) = entries.iter_mut().find(|(k, _)| *k == key) {
                slot.1 = val;
            } else {
                entries.push((key, val));
            }
        }
        if entries.is_empty() {
            return Ok(());
        }
        entries.sort_by_key(|(k, _)| *k);
        if props.get(18).and_then(atom_str) != Some("0") {
            return Err(format!(
                "форма {}: FormHead[18] (bag) не пуст в шаблоне",
                self.desc.name
            ));
        }
        let mut bag = Vec::with_capacity(1 + entries.len() * 2);
        bag.push(Node::atom(entries.len().to_string()));
        for (k, v) in entries {
            bag.push(Node::atom(k.to_string()));
            bag.push(v);
        }
        props.splice(18..19, bag);
        Ok(())
    }

    fn set_form_path(
        &self,
        props: &mut [Node],
        path: &FormPath,
        value: Node,
    ) -> Result<(), String> {
        let idx = match path {
            FormPath::Head(i) => {
                if self.is_report && *i >= 18 {
                    *i + 42
                } else {
                    *i
                }
            }
            FormPath::Tail(i) => {
                let tail_len = self.form_tail_len();
                let start = props
                    .len()
                    .checked_sub(tail_len)
                    .ok_or("свойство формы: короткий хвост")?;
                start + *i
            }
        };
        let slot = props.get_mut(idx).ok_or_else(|| {
            format!(
                "форма {}: слот свойства формы {idx} вне тела",
                self.desc.name
            )
        })?;
        *slot = value;
        Ok(())
    }

    /// Длина хвоста формы берётся из шаблона профиля (`FormTail`), чтобы
    /// 4/49 с Field 59 (8.3.21/8.3.22) оставался на 23 слотах, а 4/50 — на 24;
    /// кодек раскладки используется только как fallback.
    fn form_tail_len(&self) -> usize {
        self.profile
            .templates
            .get("FormTail")
            .and_then(Node::as_list)
            .map(|list| list.len())
            .filter(|len| *len > 0)
            .unwrap_or_else(|| self.layout_codec.form_tail_len())
    }

    fn report_head_bag(&self) -> Vec<Node> {
        let mut out = vec![Node::atom("21")];
        let keys = [
            "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16", "17", "18", "19",
            "20", "21", "22", "23", "27", "29",
        ];
        let mut add = |k: &str, v: Node| {
            out.push(Node::atom(k));
            out.push(v);
        };
        let g11 = "11cfd3e0-86f8-4480-aaa5-dc6a6ccac689";
        let ref0 = || {
            Node::List(vec![
                Node::string("#"),
                Node::atom(g11),
                Node::List(vec![Node::atom("0"), Node::string("")]),
            ])
        };
        let code = |g: &str| Node::List(vec![Node::string("#"), Node::atom(g), Node::atom("0")]);
        let urn = |n: &str| {
            typed(
                "S",
                Node::string(format!(
                    "urn:form:ext:{n}:{}@v=\"0000000000000000000000000000000000000000\"",
                    self.file_uuid
                )),
            )
        };
        add(keys[0], ref0());
        add(keys[1], ref0());
        add(keys[2], code("acbc2eeb-2efb-48e4-b78a-661fd09fcf80"));
        add(keys[3], urn("14"));
        add(keys[4], urn("13"));
        add(keys[5], urn("16"));
        add(keys[6], urn("15"));
        add(
            keys[7],
            typed(
                "S",
                Node::string(format!("ВнешнийОтчет.{}", self.owner_name)),
            ),
        );
        add(keys[8], typed("S", Node::string("Основной")));
        add(keys[9], typed("B", Node::atom("0")));
        add(keys[10], Node::List(vec![Node::string("U")]));
        add(keys[11], typed("B", Node::atom("0")));
        add(
            keys[12],
            brace::parse(
                r##"{"#",4772b3b4-f4a3-49c0-a1a5-8cb5961511a3,{6,1e512aab-1b41-4ef6-9375-f0137be9dd91,0,0,{1,{1e512aab-1b41-4ef6-9375-f0137be9dd91,{"Основной",0,{"S","Основной"},{4,0,{0},"",-1,-1,0,0,""},0,0,""}}},{"Pattern"},0,0}}"##,
            )
            .expect("report bag key 17"),
        );
        add(keys[13], typed("S", Node::string("Основной")));
        add(keys[14], typed("S", Node::string("")));
        add(keys[15], ref0());
        add(keys[16], code("f26c3706-a6ca-45cb-869a-e6ad38cd5f78"));
        add(keys[17], typed("S", Node::string(ZERO_UUID)));
        add(keys[18], typed("N", Node::atom("0")));
        add(keys[19], code("b9311bea-b26b-4ae0-8b5d-7b64048fd2df"));
        add(keys[20], code("874260df-7e23-4f02-9e10-5794914b5adf"));
        let _ = &mut add;
        out
    }

    fn apply_report_form_props(&self, props: &mut [Node], root: &XNode) -> Result<(), String> {
        let set_code = |props: &mut [Node], idx: usize, code: &str| {
            if let Some(Node::List(l)) = props.get_mut(idx)
                && l.len() > 2
            {
                l[2] = Node::atom(code);
            }
        };
        if let Some(el) = root.child("ReportFormType") {
            let code = match el.deep_text_trim().as_str() {
                "" | "Main" => "0",
                "Settings" => "1",
                "Variant" => "2",
                other => {
                    return Err(format!(
                        "форма {}: ReportFormType '{other}' не поддержан",
                        self.desc.name
                    ));
                }
            };
            set_code(props, 24, code);
        }
        if let Some(el) = root.child("AutoShowState") {
            let code = match el.deep_text_trim().as_str() {
                "" | "Auto" => "0",
                "DontShow" => "1",
                other => {
                    return Err(format!(
                        "форма {}: AutoShowState '{other}' не поддержан",
                        self.desc.name
                    ));
                }
            };
            set_code(props, 52, code);
        }
        if let Some(el) = root.child("ReportResultViewMode") {
            let code = match el.deep_text_trim().as_str() {
                "" | "Auto" => "0",
                "Compact" => "2",
                other => {
                    return Err(format!(
                        "форма {}: ReportResultViewMode '{other}' не поддержан",
                        self.desc.name
                    ));
                }
            };
            set_code(props, 58, code);
        }
        for (tag, idx) in [
            ("ReportResult", 20usize),
            ("DetailsData", 22usize),
            ("VariantAppearance", 50usize),
        ] {
            if let Some(el) = root.child(tag) {
                let txt = el.deep_text_trim();
                let inner = if txt.is_empty() {
                    Node::List(vec![Node::atom("0"), Node::string("")])
                } else {
                    let dp = self.data_path(&txt)?;
                    let mut parts = dp
                        .as_list()
                        .ok_or_else(|| format!("форма {}: плохой путь {tag}", self.desc.name))?
                        .to_vec();
                    parts.push(Node::string(""));
                    Node::List(parts)
                };
                if let Some(Node::List(l)) = props.get_mut(idx) {
                    l[2] = inner;
                }
            }
        }
        Ok(())
    }

    fn apply_oracle_form_prop(
        &self,
        props: &mut [Node],
        el: &XNode,
        name: &str,
        op: &OracleProp,
    ) -> Result<(), String> {
        match op.codec.as_str() {
            "noop" => {
                if self.layout_codec == FormLayoutCodec::V4_59 {
                    self.validate_noop_value(el, "Form", name, op)?;
                }
                Ok(())
            }
            "platform_rejected" => Err(format!(
                "форма {}: Form.{name} не поддерживается платформой 1С во внешних управляемых формах",
                self.desc.name
            )),
            "base_form" => Ok(()),
            "version_attr" => Ok(()),
            "command_interface" | "parameters" => Ok(()),
            "form_effects" => {
                let value = el.deep_text_trim();
                let changes = op.form_effects.get(&value).ok_or_else(|| {
                    format!(
                        "форма {}: Form.{name}: значение '{value}' не поддержано",
                        self.desc.name
                    )
                })?;
                for (path, node) in changes {
                    self.set_form_path(props, path, node.clone())?;
                }
                Ok(())
            }
            "form_int" => {
                let txt = el.deep_text_trim();
                if txt.parse::<i64>().is_err() {
                    return Err(format!(
                        "форма {}: Form.{name}: ожидалось целое '{txt}'",
                        self.desc.name
                    ));
                }
                for path in &op.form_paths {
                    self.set_form_path(props, path, Node::atom(txt.clone()))?;
                }
                Ok(())
            }
            "form_flstr" => {
                let value = lstr_form(Some(el));
                for path in &op.form_paths {
                    self.set_form_path(props, path, value.clone())?;
                }
                Ok(())
            }
            "form_lfe_path" => {
                let value = self.data_path(&el.deep_text_trim())?;
                for path in &op.form_paths {
                    self.set_form_path(props, path, value.clone())?;
                }
                Ok(())
            }
            "form_command_set" => {
                let value = self.encode_command_set(el, "Form")?;
                for path in &op.form_paths {
                    self.set_form_path(props, path, value.clone())?;
                }
                Ok(())
            }
            "form_utf16_pair" => {
                // Платформа 8.5.4 кодирует WindowViewMode первыми двумя
                // UTF-16 code unit в little-endian u32 (props[55]); пустое
                // значение не меняет слот (0).
                let txt = el.deep_text_trim();
                if matches!(txt.as_str(), "InMainWindow" | "InDialogWindow") {
                    return Err(format!(
                        "форма {}: Form.{name}: значение '{txt}' недетерминировано платформой 8.5.4 (повторные пробы дают разные значения слота 55); fail-closed",
                        self.desc.name
                    ));
                }
                let encoded: String = txt
                    .encode_utf16()
                    .take(2)
                    .enumerate()
                    .fold(0u32, |acc, (i, unit)| acc | (u32::from(unit) << (16 * i)))
                    .to_string();
                for path in &op.form_paths {
                    self.set_form_path(props, path, Node::atom(encoded.clone()))?;
                }
                Ok(())
            }
            "form_picture" => {
                if el.children.is_empty() && el.deep_text_trim().is_empty() {
                    return Ok(());
                }
                let value = self.encode_picture(el, "Form", name)?;
                for path in &op.form_paths {
                    self.set_form_path(props, path, value.clone())?;
                }
                Ok(())
            }
            "form_mobile_bar" => {
                let mut ids = Vec::new();
                for item in el.children.iter().filter(|c| c.local == "Item") {
                    let value = item
                        .child("Value")
                        .map(|n| n.deep_text_trim())
                        .unwrap_or_default();
                    let id = if let Some(id) = self.items.get(&value) {
                        id.clone()
                    } else if let Some((prefix, _)) = value.split_once(':') {
                        if !prefix.is_empty() && prefix.chars().all(|c| c.is_ascii_digit()) {
                            prefix.to_string()
                        } else {
                            "0".to_string()
                        }
                    } else {
                        "0".to_string()
                    };
                    ids.push(id);
                }
                let mut out = vec![Node::atom("49"), Node::atom(ids.len().to_string())];
                for id in ids {
                    out.push(Node::string(""));
                    out.push(typed("N", Node::atom(id)));
                }
                let value = Node::List(out);
                for path in &op.form_paths {
                    self.set_form_path(props, path, value.clone())?;
                }
                Ok(())
            }
            "form_mdref" => {
                let txt = el.deep_text_trim();
                if el.children.is_empty() && txt.is_empty() {
                    Ok(())
                } else {
                    let value = self.resolve_mdref_uuid(&txt)?;
                    if op.form_paths.is_empty() {
                        return Err(format!(
                            "форма {}: Form.{name}: в oracle-схеме нет пути MDObjectRef",
                            self.desc.name
                        ));
                    }
                    for path in &op.form_paths {
                        self.set_form_path(props, path, Node::atom(value.clone()))?;
                    }
                    Ok(())
                }
            }
            other => Err(format!(
                "форма {}: Form.{name}: oracle-кодек '{other}' не поддержан",
                self.desc.name
            )),
        }
    }

    fn build_form_events(&self, root: &XNode) -> Result<Node, String> {
        let mut rows = Vec::new();
        if let Some(evs) = root.child("Events") {
            for e in evs.children.iter().filter(|c| c.local == "Event") {
                let name = e.attr("name").ok_or("Event: нет name")?;
                let guid = if name.contains('-') && name.len() == 36 {
                    name.to_string()
                } else {
                    self.profile.events.get(name).cloned().ok_or_else(|| {
                        format!(
                            "форма {}: событие формы '{name}' не поддержано",
                            self.desc.name
                        )
                    })?
                };
                rows.push((guid, e.deep_text_trim()));
            }
        }
        Ok(self.encode_event_rows(rows))
    }

    fn encode_event_rows(&self, mut rows: Vec<(String, String)>) -> Node {
        if rows.is_empty() {
            return Node::List(vec![Node::atom("0"), Node::atom("1"), Node::atom("0")]);
        }
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        let mut out = vec![Node::atom(rows.len().to_string())];
        for (guid, handler) in &rows {
            out.push(Node::atom(guid.clone()));
            out.push(Node::string(handler.clone()));
        }
        out.push(Node::atom("1"));
        out.push(Node::atom("0"));
        for (guid, _) in &rows {
            out.push(Node::atom(guid.clone()));
            out.push(Node::atom("0"));
            out.push(Node::atom("1"));
        }
        Node::List(out)
    }

    fn build_attributes(&self, root: &XNode) -> Result<Node, String> {
        let mut rows = Vec::new();
        if let Some(attrs) = root.child("Attributes") {
            for a in attrs.children.iter().filter(|c| c.local == "Attribute") {
                rows.push(self.build_attribute(a)?);
            }
        }
        let mut out = vec![Node::atom("4"), Node::atom(rows.len().to_string())];
        out.extend(rows);
        out.push(Node::atom("0"));
        out.push(Node::atom("0"));
        out.push(self.profile.attrs_settings.clone());
        Ok(Node::List(out))
    }

    fn roles_for(&self, el: Option<&XNode>) -> Result<Node, String> {
        let Some(el) = el else {
            return Ok(roles_default());
        };
        let mut common = true;
        for c in &el.children {
            if c.local == "Common" {
                common = c.deep_text_trim() != "false";
            } else if c.local == "Value" {
                return Err(format!(
                    "форма {}: роли со значениями пока не поддержаны",
                    self.desc.name
                ));
            }
        }
        Ok(Node::List(vec![
            Node::atom("0"),
            Node::List(vec![
                Node::atom("0"),
                Node::List(vec![
                    Node::string("B"),
                    Node::atom(if common { "1" } else { "0" }),
                ]),
                Node::atom("0"),
            ]),
        ]))
    }

    fn build_attribute(&self, a: &XNode) -> Result<Node, String> {
        let name = a.attr("name").ok_or("Attribute: нет name")?;
        let id = a.attr("id").ok_or("Attribute: нет id")?;
        let attr_info = self
            .attrs
            .iter()
            .find(|x| x.name == name)
            .cloned()
            .ok_or_else(|| format!("форма {}: нет данных реквизита '{name}'", self.desc.name))?;
        let title = lstr_form(a.child("Title"));
        let typ = self.pattern(a.child("Type"))?;
        let main = a
            .child("MainAttribute")
            .map(|n| n.deep_text_trim() == "true")
            .unwrap_or(false);
        let saved = a
            .child("SavedData")
            .map(|n| n.deep_text_trim() == "true")
            .unwrap_or(false);
        let fill = a
            .child("FillCheck")
            .map(|n| n.deep_text_trim() == "ShowError")
            .unwrap_or(false);
        let mut body = vec![
            Node::atom("9"),
            Node::List(vec![Node::atom(id)]),
            Node::atom("0"),
            Node::string(name),
            title,
            typ,
            self.roles_for(a.child("View"))?,
            self.roles_for(a.child("Edit"))?,
            self.relative_fields(&attr_info, a.child("UseAlways"))?,
            self.relative_fields(&attr_info, a.child("Save"))?,
            Node::atom(if main { "1" } else { "0" }),
            Node::atom(if saved { "1" } else { "0" }),
            Node::atom(if fill { "1" } else { "0" }),
        ];
        let mut cols = Vec::new();
        if let Some(cl) = a.child("Columns") {
            for c in cl.children.iter().filter(|c| c.local == "Column") {
                cols.push(self.build_column(c)?);
            }
        }
        body.push(Node::atom(cols.len().to_string()));
        body.extend(cols);
        let settings = if let Some(st) = a.child("Settings") {
            let ty = st.attr_ns(xml::NS_XSI, "type").unwrap_or("");
            match ty {
                "DynamicList" => self.build_dynamic_settings(a, st)?,
                "v8:TypeDescription" => self.build_type_description_settings(st)?,
                other => {
                    return Err(format!(
                        "форма {}: Attribute.Settings ({other}) пока не поддержан",
                        self.desc.name
                    ));
                }
            }
        } else {
            Node::List(vec![Node::atom("0"), Node::atom("0")])
        };
        body.push(settings);
        body.push(Node::List(vec![Node::atom("0"), Node::atom("0")]));
        Ok(Node::List(body))
    }

    fn build_type_description_settings(&self, st: &XNode) -> Result<Node, String> {
        let pattern = self.pattern(Some(st))?;
        Ok(Node::List(vec![
            Node::atom("0"),
            Node::atom("1"),
            Node::string("ElementType"),
            Node::List(vec![
                Node::string("#"),
                Node::atom("f5c65050-3bbb-11d5-b988-0050bae0a95d"),
                pattern,
            ]),
        ]))
    }

    fn build_column(&self, c: &XNode) -> Result<Node, String> {
        let name = c.attr("name").ok_or("Column: нет name")?;
        let id = c.attr("id").ok_or("Column: нет id")?;
        let fill = c
            .child("FillCheck")
            .map(|n| n.deep_text_trim() == "ShowError")
            .unwrap_or(false);
        Ok(Node::List(vec![
            Node::atom("5"),
            Node::atom(id),
            Node::atom("0"),
            Node::string(name),
            lstr_form(c.child("Title")),
            self.pattern(c.child("Type"))?,
            self.roles_for(c.child("View"))?,
            self.roles_for(c.child("Edit"))?,
            Node::List(vec![Node::atom("0"), Node::atom("0")]),
            Node::atom(if fill { "1" } else { "0" }),
        ]))
    }

    fn pattern(&self, el: Option<&XNode>) -> Result<Node, String> {
        let mut out = vec![Node::string("Pattern")];
        let mut sortable: Vec<(String, Node)> = Vec::new();
        let Some(el) = el else {
            return Ok(Node::List(out));
        };
        for c in &el.children {
            if c.local != "Type" && c.local != "TypeSet" {
                continue;
            }
            let name = c.deep_text_trim();
            let mut item: Vec<Node> = Vec::new();
            match name.as_str() {
                "xs:string" => {
                    item.push(Node::string("S"));
                    if let Some(q) = el.child("StringQualifiers") {
                        let len: u32 = q
                            .child("Length")
                            .map(|n| n.deep_text_trim().parse().unwrap_or(0))
                            .unwrap_or(0);
                        let allowed = q
                            .child("AllowedLength")
                            .map(|n| n.deep_text_trim().to_string())
                            .unwrap_or_else(|| "Variable".into());
                        let variable = allowed != "Fixed";
                        if len != 0 || !variable {
                            item.push(Node::atom(len.to_string()));
                            item.push(Node::atom(if variable { "1" } else { "0" }));
                        }
                    }
                }
                "xs:boolean" => item.push(Node::string("B")),
                "xs:decimal" => {
                    item.push(Node::string("N"));
                    if let Some(q) = el.child("NumberQualifiers") {
                        let digits = q
                            .child("Digits")
                            .map(|n| n.deep_text_trim().to_string())
                            .unwrap_or_else(|| "0".into());
                        let frac = q
                            .child("FractionDigits")
                            .map(|n| n.deep_text_trim().to_string())
                            .unwrap_or_else(|| "0".into());
                        let nonneg = q
                            .child("AllowedSign")
                            .map(|n| n.deep_text_trim() == "Nonnegative")
                            .unwrap_or(false);
                        item.push(Node::atom(digits));
                        item.push(Node::atom(frac));
                        item.push(Node::atom(if nonneg { "1" } else { "0" }));
                    }
                }
                "xs:dateTime" => {
                    item.push(Node::string("D"));
                    if let Some(fr) = el
                        .child("DateQualifiers")
                        .and_then(|q| q.child("DateFractions"))
                        .map(|n| n.deep_text_trim().to_string())
                    {
                        match fr.as_str() {
                            "DateTime" => {}
                            "Date" => item.push(Node::string("D")),
                            "Time" => item.push(Node::string("T")),
                            _ => {
                                return Err(format!(
                                    "форма {}: DateFractions '{fr}'",
                                    self.desc.name
                                ));
                            }
                        }
                    }
                }
                "cfg:ExternalDataProcessorObject" | "cfg:ExternalReportObject" => unreachable!(),
                n if n.starts_with("cfg:ExternalDataProcessorObject.")
                    || n.starts_with("cfg:ExternalReportObject.") =>
                {
                    item.push(Node::string("#"));
                    item.push(Node::atom(self.owner_type_id));
                }
                "v8:ValueTable" => {
                    item.push(Node::string("#"));
                    item.push(Node::atom("acf6192e-81ca-46ef-93a6-5a6968b78663"));
                }
                "v8ui:Picture" => {
                    item.push(Node::string("#"));
                    item.push(Node::atom("e6f51714-91cb-4dce-94fe-90ae3e3e1ad1"));
                }
                "v8:ValueListType" => {
                    item.push(Node::string("#"));
                    item.push(Node::atom("4772b3b4-f4a3-49c0-a1a5-8cb5961511a3"));
                }
                "v8:UUID" => {
                    item.push(Node::string("#"));
                    item.push(Node::atom("fc01b5df-97fe-449b-83d4-218a090e681e"));
                }
                "v8ui:FormattedString" => {
                    item.push(Node::string("#"));
                    item.push(Node::atom("140b5ff4-37b1-4df5-b5ec-a0bfd2b94f8f"));
                }
                "v8ui:Color" => {
                    item.push(Node::string("#"));
                    item.push(Node::atom("9cd510c7-abfc-11d4-9434-004095e12fc7"));
                }
                "v8:StandardPeriod" => {
                    item.push(Node::string("#"));
                    item.push(Node::atom("2fdc88ec-7c9b-43cd-8ba5-873f043bdd88"));
                }
                "cfg:DynamicList" => {
                    item.push(Node::string("#"));
                    item.push(Node::atom("65abad24-838b-4987-8b35-ed9e2bd4d9c8"));
                }
                n if n.starts_with("cfg:") => {
                    let type_id = self.resolve_cfg_type(&n[4..])?;
                    item.push(Node::string("#"));
                    item.push(Node::atom(type_id));
                }
                other => {
                    return Err(format!(
                        "форма {}: тип '{other}' пока не поддержан",
                        self.desc.name
                    ));
                }
            }
            let key = match item.first() {
                Some(Node::Str(s)) if s == "#" => item
                    .get(1)
                    .and_then(atom_str)
                    .map(|s| s.to_lowercase())
                    .unwrap_or_default(),
                Some(Node::Str(code)) => match code.as_str() {
                    "B" => "80000000-0000-0000-0000-000000000000".to_string(),
                    "S" => "81000000-0000-0000-0000-000000000000".to_string(),
                    "D" => "a0000000-0000-0000-0000-000000000000".to_string(),
                    "N" => "e0000000-0000-0000-0000-000000000000".to_string(),
                    other => other.to_lowercase(),
                },
                _ => String::new(),
            };
            sortable.push((key, Node::List(item)));
        }
        sortable.sort_by(|a, b| a.0.cmp(&b.0));
        out.extend(sortable.into_iter().map(|(_, n)| n));
        Ok(Node::List(out))
    }

    fn build_commands(&self, root: &XNode) -> Result<Node, String> {
        let mut rows = Vec::new();
        if let Some(cmds) = root.child("Commands") {
            for c in cmds.children.iter().filter(|c| c.local == "Command") {
                rows.push(self.build_command(c)?);
            }
        }
        let mut out = vec![Node::atom("0"), Node::atom(rows.len().to_string())];
        out.extend(rows);
        Ok(Node::List(out))
    }

    fn build_command(&self, c: &XNode) -> Result<Node, String> {
        let name = c.attr("name").ok_or("Command: нет name")?;
        let id = c.attr("id").ok_or("Command: нет id")?;
        let title = lstr_form(c.child("Title"));
        let tooltip = lstr_form(c.child("ToolTip"));
        let action = c
            .child("Action")
            .map(|n| n.deep_text_trim())
            .unwrap_or_default();
        let repr_txt = c
            .child("Representation")
            .map(|n| n.deep_text_trim())
            .unwrap_or_default();
        let repr = match repr_txt.as_str() {
            "" => "3",
            "Text" => "0",
            "Picture" => "1",
            "TextPicture" | "PictureAndText" => "2",
            other => {
                return Err(format!(
                    "форма {}: Command.Representation '{other}' не поддержан",
                    self.desc.name
                ));
            }
        };
        let cur_row_txt = c
            .child("CurrentRowUse")
            .map(|n| n.deep_text_trim())
            .unwrap_or_default();
        let cur_row_use = match cur_row_txt.as_str() {
            "" => "2",
            "DontUse" => "1",
            "Use" => "0",
            other => {
                return Err(format!(
                    "форма {}: Command.CurrentRowUse '{other}' не поддержан",
                    self.desc.name
                ));
            }
        };
        let mut assoc = Node::atom("0");
        if let Some(a) = c.child("AssociatedTableElementId") {
            let tname = a.deep_text_trim();
            let tid = self.items.get(tname.as_str()).cloned().ok_or_else(|| {
                format!(
                    "форма {}: AssociatedTableElementId '{tname}'",
                    self.desc.name
                )
            })?;
            assoc = Node::atom(tid);
        }
        let picture = if let Some(p) = c.child("Picture") {
            let reference = p.child("Ref").map(|n| n.deep_text_trim()).ok_or_else(|| {
                format!(
                    "форма {}: Command.Picture без xr:Ref (xr:Abs) пока не поддержан",
                    self.desc.name
                )
            })?;
            let name = reference.strip_prefix("StdPicture.").ok_or_else(|| {
                format!(
                    "форма {}: Command.Picture ref '{reference}' пока не поддержан",
                    self.desc.name
                )
            })?;
            let guid = self.profile.std_pictures.get(name).ok_or_else(|| {
                format!(
                    "форма {}: StdPicture '{name}' не найден в профиле платформы (.v8fb)",
                    self.desc.name
                )
            })?;
            let transparent = p
                .child("LoadTransparent")
                .map(|n| n.deep_text_trim() != "false")
                .unwrap_or(true);
            let mut pic = default_picture();
            let list = pic
                .as_list_mut()
                .ok_or("картинка по умолчанию: не список")?;
            list[1] = Node::atom("1");
            list[2] = Node::List(vec![Node::atom("0"), Node::atom(guid.clone())]);
            list[6] = Node::atom(if transparent { "1" } else { "0" });
            pic
        } else {
            default_picture()
        };
        let flag = if cur_row_use != "0" { "1" } else { "0" };
        let body = Node::List(vec![
            Node::atom("9"),
            Node::List(vec![Node::atom(id), Node::atom(CMDID)]),
            Node::string(name),
            title,
            tooltip,
            roles_default(),
            Node::List(vec![Node::atom("0"), Node::atom("0"), Node::atom("0")]),
            picture,
            Node::string(action),
            Node::atom(repr),
            Node::atom("0"),
            Node::atom("0"),
            Node::List(vec![Node::atom("0"), Node::atom("0")]),
            Node::atom(flag),
            assoc,
            Node::atom("1"),
            Node::atom("0"),
            Node::atom("0"),
            Node::atom(cur_row_use),
        ]);
        Ok(body)
    }

    fn build_item(&mut self, node: &XNode, parent_tag: Option<&str>) -> Result<ItemBuilt, String> {
        let tag = node.local.as_str();
        if self.layout_codec == FormLayoutCodec::V4_59
            && matches!(tag, "RowActionsPanel" | "SelectedItemsActionsPanel")
        {
            return Err(format!(
                "форма {}: явный элемент '{tag}' не поддержан платформой {} (профиль '{}'; XML-загрузчик молча отбрасывает панели; fail-closed)",
                self.desc.name, self.profile.platform, self.profile.id
            ));
        }
        let hard = match tag {
            "InputField" | "LabelField" | "CheckBoxField" | "PictureField"
            | "TextDocumentField" | "PDFDocumentField" => Some(("Field", CLASS_FIELD, 6usize)),
            "Button" => Some(("Button", CLASS_BUTTON, 5usize)),
            "Table" => Some(("Table", CLASS_TABLE, 5usize)),
            "UsualGroup" | "Pages" | "Page" | "Popup" => Some(("Group", CLASS_GROUP, 6usize)),
            _ => None,
        };
        let (class, class_uuid, name_idx) = if let Some((c, cu, ni)) = hard {
            (c, cu.to_string(), ni)
        } else if let Some(meta) = self.profile.item_meta.get(tag) {
            let c = match meta.class_uuid.as_str() {
                CLASS_FIELD => "Field",
                CLASS_GROUP => "Group",
                _ => "Decoration",
            };
            (c, meta.class_uuid.clone(), meta.name_idx)
        } else {
            return Err(format!(
                "форма {}: элемент '{tag}' (родитель {:?}) пока не поддержан",
                self.desc.name, parent_tag
            ));
        };
        if !self.profile.templates.contains_key(tag) {
            return Err(format!(
                "форма {}: нет шаблона {} для элемента '{tag}'",
                self.desc.name, self.profile.format
            ));
        }
        let mut body = self.template_list(tag)?;
        self.apply_defaults(&mut body, tag)?;
        let mut bag = Vec::new();
        self.apply_item_props(&mut body, node, tag, class, &mut bag)?;
        let name = node
            .attr("name")
            .ok_or_else(|| format!("форма {}: {tag}: нет name", self.desc.name))?;
        let id = node
            .attr("id")
            .ok_or_else(|| format!("форма {}: {tag}: нет id", self.desc.name))?;
        if body.len() <= name_idx {
            return Err(format!("форма {}: {tag}: короткий шаблон", self.desc.name));
        }
        body[1] = Node::List(vec![Node::atom(id), Node::atom(FORMID)]);
        body[name_idx] = Node::string(name);

        // Вложенные элементы на фиксированных позициях шаблона профиля.
        let hard_nested: &[(usize, &str)] = match tag {
            "InputField" | "LabelField" | "CheckBoxField" | "PictureField"
            | "TextDocumentField" => &[(42, "ContextMenu"), (52, "ExtendedTooltip")],
            "PDFDocumentField" => &[
                (42, "ContextMenu"),
                (52, "ExtendedTooltip"),
                (58, "ViewStatusAddition"),
            ],
            "UsualGroup" | "Pages" | "Page" | "Popup" => &[(25, "ExtendedTooltip")],
            "Button" => &[(32, "ExtendedTooltip")],
            "Table" => &[
                (58, "ContextMenu"),
                (60, "AutoCommandBar"),
                (73, "ExtendedTooltip"),
                (78, "SearchStringAddition"),
                (80, "ViewStatusAddition"),
                (82, "SearchControlAddition"),
            ],
            _ => &[],
        };
        let meta_nested: Vec<(usize, String)> = self
            .profile
            .item_meta
            .get(tag)
            .map(|m| m.nested.clone())
            .unwrap_or_default();
        let has_meta = !meta_nested.is_empty();
        let mut nested: Vec<(usize, String)> = if !has_meta {
            hard_nested
                .iter()
                .map(|(p, t)| (*p, (*t).to_string()))
                .collect()
        } else {
            meta_nested
        };
        if self.layout_codec == FormLayoutCodec::V4_59 && !has_meta {
            match tag {
                "InputField" | "LabelField" | "CheckBoxField" | "PictureField"
                | "TextDocumentField" => nested.push((63, "SelectedItemsActionsPanel".into())),
                "PDFDocumentField" => nested.push((64, "SelectedItemsActionsPanel".into())),
                "Table" => {
                    nested.push((107, "SelectedItemsActionsPanel".into()));
                    nested.push((113, "RowActionsPanel".into()));
                }
                _ => {}
            }
        }
        for (pos, ntag) in &nested {
            let ntag = ntag.as_str();
            if *pos >= body.len() {
                return Err(format!(
                    "форма {}: {tag}: позиция вложенного {ntag} вне шаблона",
                    self.desc.name
                ));
            }
            let nbody = if let Some(child) = node.child(ntag) {
                self.build_nested_item(child, tag, Some(name))?.body
            } else {
                self.default_nested(ntag, name, Some(id), &mut Vec::new())?
            };
            body[*pos] = nbody;
        }
        if tag == "Table" && self.layout_codec == FormLayoutCodec::V4_59 {
            let panel_prefix = format!("{name}ПанельДействийВыделенныхСтрок");
            for (pos, ntag) in [
                (124usize, "SearchStringAddition"),
                (126usize, "SearchControlAddition"),
            ] {
                if pos < body.len() {
                    let mut nb =
                        self.default_nested(ntag, &panel_prefix, Some(id), &mut Vec::new())?;
                    let suffix = if ntag == "SearchStringAddition" {
                        "СтрокаПоиска"
                    } else {
                        "УправлениеПоиском"
                    };
                    if let Some(list) = nb.as_list_mut()
                        && list.len() > 24
                    {
                        list[24] = Node::string(format!("{name}{suffix}"));
                    }
                    body[pos] = nb;
                }
            }
        }

        // Дочерние элементы.
        let hard_children_at = match tag {
            "UsualGroup" | "Pages" | "Page" | "Popup" => Some(21usize),
            "Table" => Some(61usize),
            _ => None,
        };
        let children_at = self
            .profile
            .item_meta
            .get(tag)
            .and_then(|m| m.children_at)
            .or(hard_children_at);
        if let Some(ci) = node.child("ChildItems") {
            let at = children_at.ok_or_else(|| {
                format!(
                    "форма {}: {tag} не может содержать ChildItems",
                    self.desc.name
                )
            })?;
            let mut kids = Vec::new();
            for c in &ci.children {
                kids.push(self.build_item(c, Some(tag))?);
            }
            insert_children(&mut body, at, &kids)?;
        } else if let Some(at) = children_at
            && at < body.len()
        {
            body[at] = Node::atom("0");
        }
        // Вложенное свойство Table у элемента.
        // 4/50: XML — прямой <Table> или <PredefinedChildItems><Table>;
        // allowlist InputField/PDFDocumentField; маркер count=1 в последнем
        // слоте шаблона (58/59), тело таблицы дописывается в конец.
        // 4/59 (платформа 8.5.4): поддержаны только прямые <Table> у полей
        // (InputField/PDFDocumentField/LabelField/CheckBoxField/PictureField/
        // TextDocumentField/RepresentableDocumentField); маркер в слоте 58
        // (PDFDocumentField — 59), тело таблицы вставляется сразу после
        // маркера со сдвигом хвоста шаблона. <PredefinedChildItems><Table>
        // платформой 8.5.4 не сохраняется — fail-closed.
        // Остальные контексты и 4/49 завершаются ошибкой (fail-closed).
        let direct_nested_table = node.child("Table");
        let predef_nested_table = node
            .child("PredefinedChildItems")
            .and_then(|p| p.child("Table"));
        let nested_table = if self.layout_codec == FormLayoutCodec::V4_59 {
            if let Some(predef) = node.child("PredefinedChildItems")
                && (!predef.children.is_empty() || !predef.deep_text_trim().is_empty())
            {
                let child = predef
                    .children
                    .first()
                    .map(|c| c.local.as_str())
                    .unwrap_or("<text>");
                return Err(format!(
                    "форма {}: PredefinedChildItems.{child} у '{tag}' не поддержан платформой 8.5.4 (отбрасывается загрузчиком; fail-closed)",
                    self.desc.name
                ));
            }
            direct_nested_table
        } else {
            direct_nested_table.or(predef_nested_table)
        };
        if let Some(table_node) = nested_table {
            match self.layout_codec {
                FormLayoutCodec::V4_49 => {
                    return Err(format!(
                        "форма {}: вложенный Table у '{tag}' поддержан только в форматах 4/50 и 4/59 (профиль {})",
                        self.desc.name, self.profile.format
                    ));
                }
                FormLayoutCodec::V4_50 => {
                    if !matches!(tag, "InputField" | "PDFDocumentField") {
                        return Err(format!(
                            "форма {}: вложенный Table у элемента '{tag}' не поддержан (allowlist: InputField, PDFDocumentField)",
                            self.desc.name
                        ));
                    }
                }
                FormLayoutCodec::V4_59 => {
                    if !matches!(
                        tag,
                        "InputField"
                            | "PDFDocumentField"
                            | "LabelField"
                            | "CheckBoxField"
                            | "PictureField"
                            | "TextDocumentField"
                            | "RepresentableDocumentField"
                    ) {
                        return Err(format!(
                            "форма {}: вложенный Table у элемента '{tag}' не поддержан (allowlist 4/59: поля InputField, PDFDocumentField, LabelField, CheckBoxField, PictureField, TextDocumentField, RepresentableDocumentField)",
                            self.desc.name
                        ));
                    }
                }
            }
            let marker_slot = match self.layout_codec {
                FormLayoutCodec::V4_50 => body.len().checked_sub(1).ok_or_else(|| {
                    format!(
                        "форма {}: {tag}: пустой шаблон для вложенного Table",
                        self.desc.name
                    )
                })?,
                FormLayoutCodec::V4_59 => {
                    if tag == "PDFDocumentField" {
                        59
                    } else {
                        58
                    }
                }
                FormLayoutCodec::V4_49 => unreachable!(),
            };
            if marker_slot >= body.len() {
                return Err(format!(
                    "форма {}: {tag}: маркерный слот {marker_slot} вложенного Table вне шаблона {}",
                    self.desc.name, self.profile.format
                ));
            };
            let occupied_nested = nested.iter().any(|(p, _)| *p == marker_slot);
            let slot_atom = atom_str(&body[marker_slot]).map(str::to_string);
            if occupied_nested || slot_atom.as_deref() != Some("0") {
                return Err(format!(
                    "форма {}: {tag}: маркерный слот {marker_slot} вложенного Table занят или не свободен в шаблоне {}",
                    self.desc.name, self.profile.format
                ));
            }
            let mut nested_table = self.build_item(table_node, Some(tag))?;
            if table_node.child("DataPath").is_none()
                && let Some(list) = nested_table.body.as_list_mut()
                && list.len() > 11
                && body.len() > 11
            {
                // Платформа наследует DataPath родительского поля
                // вложенной таблице, если он не задан явно.
                list[11] = body[11].clone();
            }
            if self.layout_codec == FormLayoutCodec::V4_59
                && table_node.child("ShowCommandBar").is_none()
            {
                // Платформа 8.5.4 для вложенной в поле таблицы без явного
                // ShowCommandBar записывает авто-значение (эффект auto:
                // template-слот 110 = 1; после вставки детей слот сдвигается
                // на 2*число_детей). В дампе это <ShowCommandBar>auto</...>.
                if let Some(list) = nested_table.body.as_list_mut() {
                    let base_len = self
                        .profile
                        .templates
                        .get("Table")
                        .and_then(Node::as_list)
                        .map(|l| l.len())
                        .unwrap_or(127);
                    let idx = 110 + list.len().saturating_sub(base_len);
                    if list.len() > idx && atom_str(&list[idx]) == Some("0") {
                        list[idx] = Node::atom("1");
                    }
                }
            }
            body[marker_slot] = Node::atom("1");
            if self.layout_codec == FormLayoutCodec::V4_59 {
                body.insert(marker_slot + 1, nested_table.body);
            } else {
                body.push(nested_table.body);
            }
        }
        if !bag.is_empty() {
            if tag != "Table" {
                return Err(format!(
                    "форма {}: bag-свойства поддержаны только для Table",
                    self.desc.name
                ));
            }
            if body.len() <= 54 {
                return Err(format!(
                    "форма {}: Table: bag-позиция вне шаблона",
                    self.desc.name
                ));
            }
            body[54] = Node::atom(bag.len().to_string());
            let mut ins = Vec::with_capacity(bag.len() * 2);
            for (k, v) in bag {
                ins.push(Node::atom(k));
                ins.push(v);
            }
            body.splice(55..55, ins);
        }
        self.apply_user_visible(&mut body, node, tag)?;
        Ok(ItemBuilt {
            class_uuid,
            body: Node::List(body),
        })
    }

    fn build_nested_item(
        &mut self,
        node: &XNode,
        parent_tag: &str,
        parent_name: Option<&str>,
    ) -> Result<ItemBuilt, String> {
        let tag = node.local.as_str();
        if self.layout_codec == FormLayoutCodec::V4_59
            && matches!(tag, "RowActionsPanel" | "SelectedItemsActionsPanel")
        {
            return Err(format!(
                "форма {}: явный вложенный элемент '{tag}' не поддержан платформой 8.5.4 (XML-загрузчик молча отбрасывает панели; fail-closed)",
                self.desc.name
            ));
        }
        // Вложенный <Table> (включая <PredefinedChildItems><Table>) —
        // свойство только 4/50-allowlist InputField/PDFDocumentField и
        // обрабатывается в build_item; у вложенных элементов (ContextMenu/
        // ExtendedTooltip/AutoCommandBar/дополнения) он не поддержан.
        let nested_table = node.child("Table").or_else(|| {
            node.child("PredefinedChildItems")
                .and_then(|p| p.child("Table"))
        });
        if nested_table.is_some() {
            if self.layout_codec == FormLayoutCodec::V4_59 {
                return Err(format!(
                    "форма {}: вложенный Table у вложенного элемента '{tag}' ({parent_tag}) не поддержан в 4/59 (fail-closed)",
                    self.desc.name
                ));
            }
            if self.layout_codec != FormLayoutCodec::V4_50 {
                return Err(format!(
                    "форма {}: вложенный Table у '{tag}' ({parent_tag}) поддержан только в формате 4/50 (профиль {})",
                    self.desc.name, self.profile.format
                ));
            }
            return Err(format!(
                "форма {}: вложенный Table у элемента '{tag}' не поддержан (allowlist: InputField, PDFDocumentField)",
                self.desc.name
            ));
        }
        let (class_uuid, name_idx) = match tag {
            "AutoCommandBar" => (CLASS_GROUP, 6usize),
            "ContextMenu" => (CLASS_GROUP, 6usize),
            "ExtendedTooltip" => (CLASS_GROUP, 6usize),
            "SearchStringAddition" | "ViewStatusAddition" | "SearchControlAddition" => {
                (CLASS_ADDITION, 6usize)
            }
            _ => {
                return Err(format!(
                    "форма {}: вложенный элемент '{tag}' ({parent_tag}) не поддержан",
                    self.desc.name
                ));
            }
        };
        let mut body = self.template_list(tag)?;
        let id = node
            .attr("id")
            .ok_or_else(|| format!("форма {}: {tag}: нет id", self.desc.name))?;
        let name = node
            .attr("name")
            .ok_or_else(|| format!("форма {}: {tag}: нет name", self.desc.name))?;
        if body.len() <= name_idx {
            return Err(format!("форма {}: {tag}: короткий шаблон", self.desc.name));
        }
        body[1] = Node::List(vec![Node::atom(id), Node::atom(FORMID)]);
        body[name_idx] = Node::string(name);
        let mut bag = Vec::new();
        self.apply_item_props(&mut body, node, tag, "Group", &mut bag)?;
        if !bag.is_empty() {
            return Err(format!(
                "форма {}: {tag}: bag-свойства у вложенного элемента не поддержаны",
                self.desc.name
            ));
        }

        match tag {
            "AutoCommandBar" | "ContextMenu" => {
                if let Some(ci) = node.child("ChildItems") {
                    let mut kids = Vec::new();
                    for c in &ci.children {
                        kids.push(self.build_item(c, Some(tag))?);
                    }
                    insert_children(&mut body, 21, &kids)?;
                } else if body.len() > 21 {
                    body[21] = Node::atom("0");
                }
            }
            "ExtendedTooltip" => {}
            "SearchStringAddition" | "ViewStatusAddition" | "SearchControlAddition" => {
                if let Some(src) = node.child("AdditionSource") {
                    let item_name =
                        src.child("Item")
                            .map(|n| n.deep_text_trim())
                            .ok_or_else(|| {
                                format!("форма {}: AdditionSource без Item", self.desc.name)
                            })?;
                    let item_id = self.items.get(&item_name).cloned().ok_or_else(|| {
                        format!(
                            "форма {}: AdditionSource.Item '{item_name}' не найден",
                            self.desc.name
                        )
                    })?;
                    let kind_txt = src
                        .child("Type")
                        .map(|n| n.deep_text_trim())
                        .unwrap_or_default();
                    let kind = match kind_txt.as_str() {
                        "SearchStringRepresentation" => "0",
                        "ViewStatusRepresentation" => "1",
                        "SearchControl" => "2",
                        other => {
                            return Err(format!(
                                "форма {}: AdditionSource.Type '{other}' не поддержан",
                                self.desc.name
                            ));
                        }
                    };
                    if body.len() > 19 {
                        body[19] = Node::List(vec![Node::atom(item_id), Node::atom(kind)]);
                    }
                }
                for (pos, ntag) in [(15usize, "ContextMenu"), (17usize, "ExtendedTooltip")] {
                    let nbody = if let Some(child) = node.child(ntag) {
                        self.build_nested_item(child, tag, Some(name))?.body
                    } else {
                        self.default_nested(ntag, name, None, &mut Vec::new())?
                    };
                    if pos < body.len() {
                        body[pos] = nbody;
                    }
                }
            }
            _ => {}
        }
        let _ = parent_name;
        self.apply_user_visible(&mut body, node, tag)?;
        Ok(ItemBuilt {
            class_uuid: class_uuid.to_string(),
            body: Node::List(body),
        })
    }

    fn apply_user_visible(
        &self,
        body: &mut Vec<Node>,
        node: &XNode,
        ctx: &str,
    ) -> Result<(), String> {
        let Some(uv) = node.child("UserVisible") else {
            return Ok(());
        };
        let op = self
            .profile
            .oracle_props
            .get(ctx)
            .and_then(|m| m.get("UserVisible"))
            .ok_or_else(|| {
                format!(
                    "форма {}: {ctx}.UserVisible: нет oracle-схемы",
                    self.desc.name
                )
            })?;
        let k = op.insert_at.ok_or_else(|| {
            format!(
                "форма {}: {ctx}.UserVisible: не определена позиция вставки",
                self.desc.name
            )
        })?;
        if k == 0 || k > body.len() {
            return Err(format!(
                "форма {}: {ctx}.UserVisible: позиция вставки {k} вне тела",
                self.desc.name
            ));
        }
        let roles = self.roles_for(Some(uv))?;
        body[k - 1] = Node::atom("1");
        body.insert(k, roles);
        Ok(())
    }

    fn default_nested(
        &mut self,
        ntag: &str,
        parent_name: &str,
        parent_id: Option<&str>,
        _unused: &mut Vec<Node>,
    ) -> Result<Node, String> {
        let mut body = self.template_list(ntag)?;
        let suffix = match ntag {
            "ContextMenu" => "КонтекстноеМеню",
            "ExtendedTooltip" => "РасширеннаяПодсказка",
            "AutoCommandBar" => "КоманднаяПанель",
            "SearchStringAddition" => "СтрокаПоиска",
            "ViewStatusAddition" => "СостояниеПросмотра",
            "SearchControlAddition" => "УправлениеПоиском",
            "SelectedItemsActionsPanel" => "ПанельДействийВыделенныхСтрок",
            "RowActionsPanel" => "ДействияСтроки",
            _ => "",
        };
        // Для неявно созданного платформой вложенного элемента 1С пишет id=0.
        body[1] = Node::List(vec![Node::atom("0")]);
        body[6] = Node::string(format!("{parent_name}{suffix}"));
        if matches!(
            ntag,
            "SearchStringAddition" | "ViewStatusAddition" | "SearchControlAddition"
        ) {
            let full_name = format!("{parent_name}{suffix}");
            for (pos, inner_tag, inner_suffix) in [
                (15usize, "ContextMenu", "КонтекстноеМеню"),
                (17usize, "ExtendedTooltip", "РасширеннаяПодсказка"),
            ] {
                if pos < body.len() {
                    let mut inner = self.template_list(inner_tag)?;
                    inner[1] = Node::List(vec![Node::atom("0")]);
                    inner[6] = Node::string(format!("{full_name}{inner_suffix}"));
                    body[pos] = Node::List(inner);
                }
            }
            let kind = match ntag {
                "SearchStringAddition" => "0",
                "ViewStatusAddition" => "1",
                _ => "2",
            };
            if body.len() > 19 {
                body[19] = Node::List(vec![Node::atom(parent_id.unwrap_or("0")), Node::atom(kind)]);
            }
        }
        Ok(Node::List(body))
    }
}

fn insert_children(body: &mut Vec<Node>, at: usize, children: &[ItemBuilt]) -> Result<(), String> {
    if at >= body.len() {
        return Err(format!(
            "позиция детей {at} вне шаблона (длина {})",
            body.len()
        ));
    }
    body[at] = Node::atom(children.len().to_string());
    let mut ins = Vec::with_capacity(children.len() * 2);
    for ch in children {
        ins.push(Node::atom(ch.class_uuid.clone()));
        ins.push(ch.body.clone());
    }
    body.splice(at + 1..at + 1, ins);
    Ok(())
}
