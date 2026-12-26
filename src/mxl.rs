//! Сборка бинарного макета табличного документа MXL8 (`MOXCEL`) из XML
//! `Ext/Template.xml` (пространство имён `http://v8.1c.ru/8.2/data/spreadsheet`).
//!
//! Поддержано подмножество фазы A (по эталонной сборке 8.3.20.2257):
//! `languageSettings`, `columns`, `rowsItem` (ячейки `<c>` с `f`, `parameter`,
//! `detailParameter`, `tl`, `v`, `d`, `r`, а также простые строки/литералы),
//! `templateMode`, `defaultFormatIndex`, `height`, `vgRows`, `namedItem`
//! (`NamedItemCells`), `font` (`Absolute` и `StyleItem style:NormalTextFont`),
//! `format` (базовые свойства формата). Неизвестные элементы/свойства/цвета —
//! ошибка fail-closed.

use crate::brace::{self, Node};
use crate::xml::{self, XNode};

const ZERO_UUID: &str = "00000000-0000-0000-0000-000000000000";
const MXL_VERSION_11: u16 = 11;
const MXL_VERSION_12: u16 = 12;
/// Предел абсолютного индекса строки (`rowsItem.index`/`indexTo`).
const MAX_MXL_ROW_INDEX: usize = 1_000_000;
/// Предел суммарного числа строк после разворачивания диапазонов `index..=indexTo`.
const MAX_MXL_ROWS: usize = 65_536;
/// Верхняя граница размера шрифта (пункты); нижняя — строго больше нуля.
const MAX_FONT_HEIGHT: f64 = 4096.0;

#[derive(Clone, Copy)]
struct MxlCodec {
    version: u16,
    tail_extra_zero: bool,
    font_v8: bool,
    color_v4: bool,
}

fn codec_for_platform(platform_code: u32) -> MxlCodec {
    if platform_code < 80322 {
        MxlCodec {
            version: MXL_VERSION_11,
            tail_extra_zero: false,
            font_v8: false,
            color_v4: false,
        }
    } else if platform_code < 80501 {
        MxlCodec {
            version: MXL_VERSION_12,
            tail_extra_zero: true,
            font_v8: false,
            color_v4: false,
        }
    } else {
        MxlCodec {
            version: MXL_VERSION_12,
            tail_extra_zero: true,
            font_v8: true,
            color_v4: true,
        }
    }
}

#[derive(Default)]
struct Doc {
    current_lang: Option<String>,
    default_lang: Option<String>,
    langs: Vec<(String, String, String)>,
    column_sets: Vec<ColumnSet>,
    rows: Vec<Row>,
    template_mode: bool,
    default_format_index: usize,
    height: usize,
    named_items: Vec<NamedItem>,
    fonts: Vec<FontDef>,
    formats: Vec<FormatDef>,
}

#[derive(Default, Clone)]
struct ColumnSet {
    size: usize,
    id: Option<String>,
    format_index: Option<usize>,
    columns: Vec<(usize, usize)>,
}

#[derive(Default, Clone)]
struct Row {
    index: usize,
    index_to: Option<usize>,
    f: usize,
    empty: bool,
    columns_id: Option<String>,
    cells: Vec<(usize, Cell)>,
}

#[derive(Default, Clone)]
enum CellValue {
    #[default]
    None,
    Typed(String, String),
    DefaultVal(String, String),
    Ref(i64),
}

#[derive(Default, Clone)]
struct Cell {
    f: usize,
    parameter: Option<String>,
    detail_parameter: Option<String>,
    tl: Option<Vec<(String, String)>>,
    value: CellValue,
}

#[derive(Default, Clone)]
struct NamedItem {
    name: String,
    area_type: u8,
    begin_row: i64,
    end_row: i64,
    begin_column: i64,
    end_column: i64,
    columns_id: Option<String>,
}

#[derive(Clone)]
enum FontDef {
    Absolute {
        face: String,
        height: f64,
        bold: bool,
        italic: bool,
        underline: bool,
        strikeout: bool,
        scale: i64,
    },
    StyleNormal {
        bold: bool,
        italic: bool,
        underline: bool,
        strikeout: bool,
    },
}

#[derive(Default, Clone)]
struct FormatDef {
    props: Vec<(String, String)>,
    mask_present: bool,
}

impl FormatDef {
    fn get(&self, tag: &str) -> Option<&str> {
        self.props
            .iter()
            .find(|(k, _)| k == tag)
            .map(|(_, v)| v.as_str())
    }
}

fn text(node: &XNode) -> String {
    node.deep_text_trim()
}

fn opt_text(node: &XNode, tag: &str) -> Result<Option<String>, String> {
    match node.child(tag) {
        Some(n) => Ok(Some(text(n))),
        None => Ok(None),
    }
}

fn parse_bool(s: &str, what: &str) -> Result<bool, String> {
    match s {
        "true" => Ok(true),
        "false" => Ok(false),
        other => Err(format!("{what}: ожидалось true/false, получено '{other}'")),
    }
}

fn parse_int(s: &str, what: &str) -> Result<i64, String> {
    s.parse::<i64>()
        .map_err(|_| format!("{what}: ожидалось целое, получено '{s}'"))
}

fn parse_usize(s: &str, what: &str) -> Result<usize, String> {
    s.parse::<usize>()
        .map_err(|_| format!("{what}: ожидалось неотрицательное целое, получено '{s}'"))
}

pub fn build_mxl_bytes(xml_text: &str) -> Result<Vec<u8>, String> {
    build_mxl_bytes_with_platform(xml_text, 80320)
}

pub fn build_mxl_bytes_with_platform(
    xml_text: &str,
    platform_code: u32,
) -> Result<Vec<u8>, String> {
    build_mxl_bytes_codec(xml_text, codec_for_platform(platform_code))
}

fn build_mxl_bytes_codec(xml_text: &str, codec: MxlCodec) -> Result<Vec<u8>, String> {
    let root = xml::parse(xml_text)?;
    if root.local != "document" {
        return Err(format!(
            "макет SpreadsheetDocument: ожидался корень <document>, получен <{}>",
            root.local
        ));
    }
    let mut doc = Doc {
        default_lang: Some("ru".into()),
        template_mode: true,
        ..Doc::default()
    };
    parse_document(&root, &mut doc)?;
    if doc.column_sets.is_empty() {
        doc.column_sets.push(ColumnSet::default());
    }
    serialize_mxl(&doc, codec)
}

fn parse_document(root: &XNode, doc: &mut Doc) -> Result<(), String> {
    let mut seen_template_mode = false;
    let mut seen_default_format = false;
    let mut seen_height = false;
    let mut seen_language_settings = false;
    for ch in &root.children {
        match ch.local.as_str() {
            "languageSettings" => {
                if seen_language_settings {
                    return Err(
                        "макет SpreadsheetDocument: <languageSettings> указан дважды".into(),
                    );
                }
                seen_language_settings = true;
                parse_language_settings(ch, doc)?;
            }
            "columns" => doc.column_sets.push(parse_columns(ch)?),
            "rowsItem" => doc.rows.push(parse_row_item(ch)?),
            "templateMode" => {
                if seen_template_mode {
                    return Err("макет SpreadsheetDocument: <templateMode> указан дважды".into());
                }
                doc.template_mode = parse_bool(&text(ch), "templateMode")?;
                seen_template_mode = true;
            }
            "defaultFormatIndex" => {
                if seen_default_format {
                    return Err(
                        "макет SpreadsheetDocument: <defaultFormatIndex> указан дважды".into(),
                    );
                }
                doc.default_format_index = parse_usize(&text(ch), "defaultFormatIndex")?;
                seen_default_format = true;
            }
            "height" => {
                if seen_height {
                    return Err("макет SpreadsheetDocument: <height> указан дважды".into());
                }
                doc.height = parse_usize(&text(ch), "height")?;
                seen_height = true;
            }
            "vgRows" => {
                // Число строк виртуальной сетки не влияет на бинарный документ
                // (проверено по эталону 8.3.20.2257).
                let _ = parse_usize(&text(ch), "vgRows")?;
            }
            "namedItem" => doc.named_items.push(parse_named_item(ch)?),
            "font" => doc.fonts.push(parse_font(ch)?),
            "format" => doc.formats.push(parse_format(ch)?),
            other => {
                return Err(format!(
                    "макет SpreadsheetDocument: элемент <{other}> не поддержан (fail-closed)"
                ));
            }
        }
    }
    Ok(())
}

fn parse_language_settings(el: &XNode, doc: &mut Doc) -> Result<(), String> {
    let mut seen_current = false;
    let mut seen_default = false;
    for ch in &el.children {
        match ch.local.as_str() {
            "currentLanguage" => {
                if seen_current {
                    return Err("languageSettings.currentLanguage указан дважды".into());
                }
                seen_current = true;
                doc.current_lang = Some(text(ch));
            }
            "defaultLanguage" => {
                if seen_default {
                    return Err("languageSettings.defaultLanguage указан дважды".into());
                }
                seen_default = true;
                doc.default_lang = Some(text(ch));
            }
            "languageInfo" => {
                let id = opt_text(ch, "id")?.unwrap_or_default();
                let code = opt_text(ch, "code")?.unwrap_or_default();
                let description = opt_text(ch, "description")?.unwrap_or_default();
                let mut seen = std::collections::HashSet::new();
                for c in &ch.children {
                    if !matches!(c.local.as_str(), "id" | "code" | "description") {
                        return Err(format!(
                            "languageSettings.languageInfo: элемент <{}> не поддержан",
                            c.local
                        ));
                    }
                    if !seen.insert(c.local.clone()) {
                        return Err(format!(
                            "languageSettings.languageInfo.{} указан дважды",
                            c.local
                        ));
                    }
                }
                doc.langs.push((id, code, description));
            }
            other => {
                return Err(format!(
                    "languageSettings: элемент <{other}> не поддержан (fail-closed)"
                ));
            }
        }
    }
    Ok(())
}

fn parse_columns(el: &XNode) -> Result<ColumnSet, String> {
    let mut cs = ColumnSet::default();
    let mut seen_size = false;
    let mut seen_id = false;
    let mut seen_format_index = false;
    for ch in &el.children {
        match ch.local.as_str() {
            "size" => {
                if seen_size {
                    return Err("columns.size указан дважды".into());
                }
                seen_size = true;
                cs.size = parse_usize(&text(ch), "columns.size")?;
            }
            "id" => {
                if seen_id {
                    return Err("columns.id указан дважды".into());
                }
                seen_id = true;
                let v = text(ch);
                if !v.is_empty() {
                    cs.id = Some(v);
                }
            }
            "formatIndex" => {
                if seen_format_index {
                    return Err("columns.formatIndex указан дважды".into());
                }
                seen_format_index = true;
                let v = parse_usize(&text(ch), "columns.formatIndex")?;
                if v != 0 {
                    cs.format_index = Some(v);
                }
            }
            "columnsItem" => {
                let mut seen_index = false;
                let mut seen_column = false;
                for c in &ch.children {
                    match c.local.as_str() {
                        "index" => {
                            if seen_index {
                                return Err("columns.columnsItem.index указан дважды".into());
                            }
                            seen_index = true;
                        }
                        "column" => {
                            if seen_column {
                                return Err("columns.columnsItem.column указан дважды".into());
                            }
                            seen_column = true;
                        }
                        other => {
                            return Err(format!(
                                "columns.columnsItem: элемент <{other}> не поддержан"
                            ));
                        }
                    }
                }
                let index = ch
                    .child("index")
                    .ok_or_else(|| "columns.columnsItem: нет index".to_string())
                    .and_then(|n| parse_usize(&text(n), "columns.columnsItem.index"))?;
                let col = ch
                    .child("column")
                    .ok_or("columns.columnsItem: нет column")?;
                let mut seen_col_format = false;
                for c in &col.children {
                    if c.local != "formatIndex" {
                        return Err(format!(
                            "columnsItem.column: элемент <{}> не поддержан",
                            c.local
                        ));
                    }
                    if seen_col_format {
                        return Err("columns.columnsItem.column.formatIndex указан дважды".into());
                    }
                    seen_col_format = true;
                }
                let fi = opt_text(col, "formatIndex")?
                    .map(|s| parse_usize(&s, "column.formatIndex"))
                    .transpose()?
                    .unwrap_or(0);
                cs.columns.push((index, fi));
            }
            other => {
                return Err(format!(
                    "columns: элемент <{other}> не поддержан (fail-closed)"
                ));
            }
        }
    }
    cs.columns.sort_by_key(|(i, _)| *i);
    Ok(cs)
}

fn parse_row_item(el: &XNode) -> Result<Row, String> {
    let mut row = Row::default();
    let index = el
        .child("index")
        .ok_or_else(|| "rowsItem: нет index".to_string())
        .and_then(|n| parse_usize(&text(n), "rowsItem.index"))?;
    if index > MAX_MXL_ROW_INDEX {
        return Err(format!(
            "rowsItem.index {index} превышает предел {MAX_MXL_ROW_INDEX} (fail-closed)"
        ));
    }
    row.index = index;
    let mut seen_index = false;
    let mut seen_row = false;
    for ch in &el.children {
        match ch.local.as_str() {
            "index" => {
                if seen_index {
                    return Err("rowsItem.index указан дважды".into());
                }
                seen_index = true;
            }
            "indexTo" => {
                if row.index_to.is_some() {
                    return Err("rowsItem.indexTo указан дважды".into());
                }
                let to = parse_usize(&text(ch), "rowsItem.indexTo")?;
                if to < row.index {
                    return Err(format!("rowsItem.indexTo {to} меньше index {}", row.index));
                }
                if to > MAX_MXL_ROW_INDEX {
                    return Err(format!(
                        "rowsItem.indexTo {to} превышает предел {MAX_MXL_ROW_INDEX} (fail-closed)"
                    ));
                }
                row.index_to = Some(to);
            }
            "row" => {
                if seen_row {
                    return Err("rowsItem.row указан дважды".into());
                }
                seen_row = true;
                parse_row(ch, &mut row)?;
            }
            other => {
                return Err(format!(
                    "rowsItem: элемент <{other}> не поддержан (fail-closed)"
                ));
            }
        }
    }
    Ok(row)
}

fn parse_row(el: &XNode, row: &mut Row) -> Result<(), String> {
    let mut prev_col: i64 = -1;
    let mut seen_columns_id = false;
    let mut seen_format_index = false;
    let mut seen_empty = false;
    for ch in &el.children {
        match ch.local.as_str() {
            "columnsID" => {
                if seen_columns_id {
                    return Err("row.columnsID указан дважды".into());
                }
                seen_columns_id = true;
                let v = text(ch);
                if !v.is_empty() {
                    row.columns_id = Some(v);
                }
            }
            "formatIndex" => {
                if seen_format_index {
                    return Err("row.formatIndex указан дважды".into());
                }
                seen_format_index = true;
                row.f = parse_usize(&text(ch), "row.formatIndex")?;
            }
            "empty" => {
                if seen_empty {
                    return Err("row.empty указан дважды".into());
                }
                seen_empty = true;
                row.empty = parse_bool(&text(ch), "row.empty")?;
            }
            "c" => {
                let mut seen_i = false;
                let mut seen_c = false;
                for c in &ch.children {
                    match c.local.as_str() {
                        "i" => {
                            if seen_i {
                                return Err("row.c.i указан дважды".into());
                            }
                            seen_i = true;
                        }
                        "c" => {
                            if seen_c {
                                return Err("row.c.c указан дважды".into());
                            }
                            seen_c = true;
                        }
                        other => {
                            return Err(format!("row.c: элемент <{other}> не поддержан"));
                        }
                    }
                }
                let col = match ch.child("i") {
                    Some(i) => parse_int(&text(i), "c.i")?,
                    None => prev_col + 1,
                };
                if col < 0 {
                    return Err(format!("row.c: отрицательный индекс колонки {col}"));
                }
                prev_col = col;
                let cell = match ch.child("c") {
                    Some(content) => parse_cell(content)?,
                    None => Cell::default(),
                };
                row.cells.push((col as usize, cell));
            }
            other => {
                return Err(format!("row: элемент <{other}> не поддержан (fail-closed)"));
            }
        }
    }
    Ok(())
}

fn parse_ml(el: &XNode, what: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for item in &el.children {
        if item.local != "item" {
            return Err(format!("{what}: элемент <{}> не поддержан", item.local));
        }
        let lang = opt_text(item, "lang")?.unwrap_or_default();
        let content = opt_text(item, "content")?.unwrap_or_default();
        let mut seen = std::collections::HashSet::new();
        for c in &item.children {
            if !matches!(c.local.as_str(), "lang" | "content") {
                return Err(format!("{what}.item: элемент <{}> не поддержан", c.local));
            }
            if !seen.insert(c.local.clone()) {
                return Err(format!("{what}.item.{} указан дважды", c.local));
            }
        }
        out.push((lang, content));
    }
    Ok(out)
}

fn parse_typed(el: &XNode, what: &str) -> Result<CellValue, String> {
    let xsi_type = el.attr("type").unwrap_or("");
    let raw = el.deep_text();
    match xsi_type {
        "xs:string" => Ok(CellValue::Typed("S".into(), raw)),
        "xs:decimal" => {
            let t = raw.trim();
            if t.is_empty() {
                return Err(format!("{what}: пустое значение xs:decimal"));
            }
            if let Ok(i) = t.parse::<i64>() {
                Ok(CellValue::Typed("N".into(), i.to_string()))
            } else if let Ok(f) = t.parse::<f64>() {
                if !f.is_finite() {
                    return Err(format!(
                        "{what}: xs:decimal '{raw}' не число (не конечное значение)"
                    ));
                }
                Ok(CellValue::Typed("N".into(), f.to_string()))
            } else {
                Err(format!("{what}: xs:decimal '{raw}' не число (fail-closed)"))
            }
        }
        "xs:boolean" => {
            let v = raw.trim();
            match v {
                "true" => Ok(CellValue::Typed("B".into(), "1".into())),
                "false" => Ok(CellValue::Typed("B".into(), "0".into())),
                other => Err(format!(
                    "{what}: xs:boolean '{other}' не true/false (fail-closed)"
                )),
            }
        }
        "xs:dateTime" => {
            let digits = crate::epf::parse_datetime_digits(&raw, what)?;
            Ok(CellValue::Typed("D".into(), digits))
        }
        other => Err(format!("{what}: xsi:type '{other}' не поддержан")),
    }
}

fn parse_cell(el: &XNode) -> Result<Cell, String> {
    let mut cell = Cell::default();
    let mut seen = std::collections::HashSet::new();
    for ch in &el.children {
        if !seen.insert(ch.local.clone()) {
            return Err(format!("cell.{} указан дважды (fail-closed)", ch.local));
        }
        match ch.local.as_str() {
            "f" => cell.f = parse_usize(&text(ch), "cell.f")?,
            "parameter" => cell.parameter = Some(ch.deep_text()),
            "detailParameter" => cell.detail_parameter = Some(ch.deep_text()),
            "tl" => cell.tl = Some(parse_ml(ch, "cell.tl")?),
            "v" => cell.value = parse_typed(ch, "cell.v")?,
            "d" => {
                let v = parse_typed(ch, "cell.d")?;
                cell.value = match v {
                    CellValue::Typed(k, val) => CellValue::DefaultVal(k, val),
                    CellValue::DefaultVal(k, val) => CellValue::DefaultVal(k, val),
                    _ => CellValue::DefaultVal("S".into(), String::new()),
                };
            }
            "r" => cell.value = CellValue::Ref(parse_int(&text(ch), "cell.r")?),
            other => {
                return Err(format!(
                    "cell: элемент <{other}> не поддержан (fail-closed)"
                ));
            }
        }
    }
    Ok(cell)
}

fn parse_named_item(el: &XNode) -> Result<NamedItem, String> {
    let ty = el.attr("type").unwrap_or("");
    if ty != "NamedItemCells" {
        return Err(format!(
            "namedItem: xsi:type '{ty}' не поддержан (только NamedItemCells)"
        ));
    }
    let mut item = NamedItem {
        begin_row: -1,
        end_row: -1,
        begin_column: -1,
        end_column: -1,
        ..NamedItem::default()
    };
    let mut seen_name = false;
    let mut seen_area = false;
    for ch in &el.children {
        match ch.local.as_str() {
            "name" => {
                if seen_name {
                    return Err("namedItem.name указан дважды".into());
                }
                seen_name = true;
                item.name = text(ch);
            }
            "area" => {
                if seen_area {
                    return Err("namedItem.area указан дважды".into());
                }
                seen_area = true;
                let mut seen = std::collections::HashSet::new();
                for a in &ch.children {
                    if !seen.insert(a.local.clone()) {
                        return Err(format!("namedItem.area.{} указан дважды", a.local));
                    }
                    match a.local.as_str() {
                        "type" => {
                            item.area_type = match text(a).as_str() {
                                "Rows" => 1,
                                "Columns" => 2,
                                "Rectangle" => 3,
                                other => {
                                    return Err(format!(
                                        "namedItem.area.type: '{other}' не поддержан"
                                    ));
                                }
                            }
                        }
                        "beginRow" => item.begin_row = parse_int(&text(a), "beginRow")?,
                        "endRow" => item.end_row = parse_int(&text(a), "endRow")?,
                        "beginColumn" => item.begin_column = parse_int(&text(a), "beginColumn")?,
                        "endColumn" => item.end_column = parse_int(&text(a), "endColumn")?,
                        "columnsID" => {
                            let v = text(a);
                            if !v.is_empty() {
                                item.columns_id = Some(v);
                            }
                        }
                        other => {
                            return Err(format!("namedItem.area: элемент <{other}> не поддержан"));
                        }
                    }
                }
            }
            other => {
                return Err(format!(
                    "namedItem: элемент <{other}> не поддержан (fail-closed)"
                ));
            }
        }
    }
    if item.name.is_empty() {
        return Err("namedItem: пустое имя".into());
    }
    if item.area_type == 0 {
        item.area_type = 1;
    }
    Ok(item)
}

fn parse_font(el: &XNode) -> Result<FontDef, String> {
    let kind = el.attr("kind").unwrap_or("Absolute");
    let attr_bool = |name: &str, default: bool| -> Result<bool, String> {
        match el.attr(name) {
            Some("true") => Ok(true),
            Some("false") => Ok(false),
            Some(other) => Err(format!("font.{name}: '{other}' не bool")),
            None => Ok(default),
        }
    };
    if kind == "Absolute" {
        let face = el.attr("faceName").unwrap_or("Arial").to_string();
        let height_raw = el.attr("height").unwrap_or("10");
        let height: f64 = height_raw
            .parse()
            .map_err(|_| "font.height: не число".to_string())?;
        if !height.is_finite() || height <= 0.0 || height > MAX_FONT_HEIGHT {
            return Err(format!(
                "font.height: '{height_raw}' вне допустимого диапазона (0 < height <= {MAX_FONT_HEIGHT})"
            ));
        }
        let scale = match el.attr("scale") {
            Some(s) => parse_int(s, "font.scale")?,
            None => 100,
        };
        // Проверяем, что неизвестных атрибутов нет (fail-closed).
        for a in &el.attrs {
            if !matches!(
                a.local.as_str(),
                "kind"
                    | "faceName"
                    | "height"
                    | "bold"
                    | "italic"
                    | "underline"
                    | "strikeout"
                    | "scale"
            ) {
                return Err(format!("font: атрибут '{}' не поддержан", a.local));
            }
        }
        Ok(FontDef::Absolute {
            face,
            height,
            bold: attr_bool("bold", false)?,
            italic: attr_bool("italic", false)?,
            underline: attr_bool("underline", false)?,
            strikeout: attr_bool("strikeout", false)?,
            scale,
        })
    } else if kind == "StyleItem" {
        if el.attr("ref") != Some("style:NormalTextFont") {
            return Err(format!(
                "font StyleItem: ref '{}' не поддержан (только style:NormalTextFont)",
                el.attr("ref").unwrap_or("")
            ));
        }
        for a in &el.attrs {
            if !matches!(
                a.local.as_str(),
                "kind" | "ref" | "bold" | "italic" | "underline" | "strikeout"
            ) {
                return Err(format!(
                    "font StyleItem: атрибут '{}' не поддержан",
                    a.local
                ));
            }
        }
        Ok(FontDef::StyleNormal {
            bold: attr_bool("bold", false)?,
            italic: attr_bool("italic", false)?,
            underline: attr_bool("underline", false)?,
            strikeout: attr_bool("strikeout", false)?,
        })
    } else {
        Err(format!(
            "font: kind '{kind}' не поддержан (только Absolute/StyleItem)"
        ))
    }
}

fn parse_format(el: &XNode) -> Result<FormatDef, String> {
    let mut fmt = FormatDef::default();
    for ch in &el.children {
        match ch.local.as_str() {
            "mask" => {
                if fmt.mask_present {
                    return Err("format.mask указан дважды".into());
                }
                if !ch.children.is_empty() || !ch.deep_text_trim().is_empty() {
                    return Err("format.mask: непустая маска не поддержана".into());
                }
                fmt.mask_present = true;
            }
            tag @ ("font"
            | "leftBorder"
            | "topBorder"
            | "rightBorder"
            | "bottomBorder"
            | "borderColor"
            | "height"
            | "width"
            | "horizontalAlignment"
            | "verticalAlignment"
            | "textColor"
            | "backColor"
            | "pattern"
            | "patternColor"
            | "textPlacement"
            | "fillType"
            | "protection"
            | "hidden"
            | "textOrientation"
            | "detailsUse"
            | "bySelectedColumns"
            | "markNegatives"
            | "hyperLink"
            | "autoMarkIncomplete"
            | "indent"
            | "autoIndent") => {
                if fmt.props.iter().any(|(k, _)| k == tag) {
                    return Err(format!("format: свойство <{tag}> указано дважды"));
                }
                fmt.props.push((tag.to_string(), ch.deep_text_trim()));
            }
            other => {
                return Err(format!(
                    "format: элемент <{other}> не поддержан (fail-closed)"
                ));
            }
        }
    }
    Ok(fmt)
}

fn color_add(colors: &mut Vec<String>, c: &str) -> Result<usize, String> {
    if let Some(pos) = colors.iter().position(|x| x == c) {
        return Ok(pos);
    }
    // Проверяем, что цвет вообще кодируемый.
    color_to_node(c)?;
    colors.push(c.to_string());
    Ok(colors.len() - 1)
}

fn color_to_node(c: &str) -> Result<Node, String> {
    if let Some(hex) = c.strip_prefix('#') {
        if hex.len() != 6 || !hex.is_ascii() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("цвет '{c}' не поддержан (ожидалось #RRGGBB)"));
        }
        let r = u32::from_str_radix(&hex[0..2], 16).map_err(|_| format!("цвет '{c}'"))?;
        let g = u32::from_str_radix(&hex[2..4], 16).map_err(|_| format!("цвет '{c}'"))?;
        let b = u32::from_str_radix(&hex[4..6], 16).map_err(|_| format!("цвет '{c}'"))?;
        let v = r | (g << 8) | (b << 16);
        return Ok(Node::List(vec![
            Node::atom("3"),
            Node::atom("0"),
            Node::List(vec![Node::atom(v.to_string())]),
        ]));
    }
    let sys = match c {
        "style:FormBackColor" => -1,
        "style:FormTextColor" => -3,
        "style:ButtonBackColor" => -7,
        "style:FieldBackColor" => -10,
        "style:FieldTextColor" => -11,
        "style:FieldAlternativeBackColor" => -13,
        "style:FieldSelectionBackColor" => -14,
        "style:FieldSelectedTextColor" => -15,
        "style:SpecialTextColor" => -16,
        "style:NegativeTextColor" => -17,
        "style:ButtonTextColor" => -21,
        "style:BorderColor" => -22,
        "style:ToolTipBackColor" => -23,
        "style:ToolTipTextColor" => -24,
        "style:ReportHeaderBackColor" => -25,
        "style:ReportGroup1BackColor" => -26,
        "style:ReportGroup2BackColor" => -27,
        "style:ReportLineColor" => -28,
        _ => return Err(format!("цвет '{c}' не поддержан (fail-closed)")),
    };
    Ok(Node::List(vec![
        Node::atom("3"),
        Node::atom("3"),
        Node::List(vec![Node::atom(sys.to_string())]),
    ]))
}

fn color_tag(tag: &str) -> bool {
    matches!(
        tag,
        "borderColor" | "textColor" | "backColor" | "patternColor"
    )
}

fn format_to_node(fmt: &FormatDef, colors: &mut Vec<String>) -> Result<Node, String> {
    let mut flags: u64 = 0;
    let mut values: Vec<Node> = Vec::new();
    // (bit, tag) в порядке возрастания битов
    const BITS: &[(u32, &str)] = &[
        (0, "font"),
        (1, "leftBorder"),
        (2, "topBorder"),
        (3, "rightBorder"),
        (4, "bottomBorder"),
        (5, "borderColor"),
        (6, "height"),
        (7, "width"),
        (8, "horizontalAlignment"),
        (9, "verticalAlignment"),
        (10, "textColor"),
        (11, "backColor"),
        (12, "pattern"),
        (13, "patternColor"),
        (14, "textPlacement"),
        (15, "fillType"),
        (16, "protection"),
        (17, "hidden"),
        (18, "textOrientation"),
        (19, "detailsUse"),
        (20, "bySelectedColumns"),
        (21, "markNegatives"),
        (26, "hyperLink"),
        (28, "autoMarkIncomplete"),
        (30, "indent"),
        (31, "autoIndent"),
    ];
    for (bit, tag) in BITS {
        let Some(raw) = fmt.get(tag) else { continue };
        let v: String = match *tag {
            "horizontalAlignment" => match raw {
                "Left" => "0".into(),
                "Right" => "2".into(),
                "Justify" => "4".into(),
                "Center" => "6".into(),
                other => return Err(format!("format.{tag}: '{other}' не поддержан")),
            },
            "verticalAlignment" => match raw {
                "Top" => "0".into(),
                "Bottom" => "8".into(),
                "Center" => "24".into(),
                other => return Err(format!("format.{tag}: '{other}' не поддержан")),
            },
            "textPlacement" => match raw {
                "Auto" => "0".into(),
                "Cut" => "1".into(),
                "Block" => "2".into(),
                "Wrap" => "3".into(),
                other => return Err(format!("format.{tag}: '{other}' не поддержан")),
            },
            "fillType" => match raw {
                "Text" => "0".into(),
                "Parameter" => "1".into(),
                "Template" => "2".into(),
                other => return Err(format!("format.{tag}: '{other}' не поддержан")),
            },
            "protection" => match raw {
                "true" => "0".into(),
                "false" => "1".into(),
                other => {
                    return Err(format!(
                        "format.protection: '{other}' не поддержан (ожидалось true/false)"
                    ));
                }
            },
            "bySelectedColumns" | "markNegatives" | "hyperLink" | "autoMarkIncomplete"
            | "hidden" => (if parse_bool(raw, "format.bool")? {
                "1"
            } else {
                "0"
            })
            .into(),
            "detailsUse" => match raw {
                "Cell" => "0".into(),
                "Row" => "1".into(),
                "WithoutProcessing" => "2".into(),
                other => return Err(format!("format.{tag}: '{other}' не поддержан")),
            },
            "pattern" => match raw {
                "" => "255".into(),
                "Solid" => "0".into(),
                other => return Err(format!("format.pattern: '{other}' не поддержан")),
            },
            tag if color_tag(tag) => color_add(colors, raw)?.to_string(),
            tag @ ("height" | "width") => {
                let v = parse_int(raw, &format!("format.{tag}"))?;
                if v < 0 {
                    return Err(format!(
                        "format.{tag}: '{raw}' вне допустимого диапазона (>= 0)"
                    ));
                }
                v.to_string()
            }
            _ => parse_int(raw, &format!("format.{tag}"))?.to_string(),
        };
        flags |= 1u64 << bit;
        values.push(Node::atom(v));
    }
    if fmt.mask_present {
        // По эталону 8.3.20.2257 наличие <mask/> добавляет бит 34 со значением 0.
        flags |= 1u64 << 34;
        values.push(Node::atom("0"));
    }
    let mut rec = vec![Node::atom(flags.to_string())];
    rec.extend(values);
    Ok(Node::List(rec))
}

fn collect_format_colors(fmt: &FormatDef, colors: &mut Vec<String>) -> Result<(), String> {
    for tag in ["borderColor", "textColor", "backColor", "patternColor"] {
        if let Some(c) = fmt.get(tag) {
            color_add(colors, c)?;
        }
    }
    Ok(())
}

fn cell_to_value(cell: &Cell) -> Result<Node, String> {
    let mut marker: u64 = 0;
    let mut out: Vec<Node> = Vec::new();
    match &cell.value {
        CellValue::None => {}
        CellValue::Typed(kind, val) => {
            marker |= 2;
            out.push(Node::List(vec![Node::string(kind), Node::atom(val)]));
        }
        CellValue::DefaultVal(kind, val) => {
            marker |= 4;
            out.push(Node::List(vec![Node::string(kind), Node::atom(val)]));
        }
        CellValue::Ref(r) => {
            marker |= 4;
            out.push(Node::List(vec![
                Node::string("#"),
                Node::atom(ZERO_UUID),
                Node::List(vec![Node::atom(r.to_string())]),
            ]));
        }
    }
    if let Some(detail) = &cell.detail_parameter {
        marker |= 8;
        out.push(Node::string(detail));
    }
    if let Some(param) = &cell.parameter {
        marker |= 16;
        let mut loc = vec![
            Node::atom("1"),
            Node::atom("1"),
            Node::List(vec![Node::string(""), Node::string(param)]),
        ];
        if let Some(tl) = &cell.tl
            && !tl.is_empty()
        {
            loc[1] = Node::atom((tl.len() + 1).to_string());
            for (lang, text) in tl {
                loc.push(Node::List(vec![Node::string(lang), Node::string(text)]));
            }
        }
        out.push(Node::List(loc));
        out.push(Node::atom("0"));
    } else if let Some(tl) = &cell.tl {
        marker |= 16;
        if tl.is_empty() {
            out.push(Node::List(vec![Node::atom("1"), Node::atom("0")]));
        } else {
            let mut loc = vec![Node::atom("1"), Node::atom(tl.len().to_string())];
            for (lang, text) in tl {
                loc.push(Node::List(vec![Node::string(lang), Node::string(text)]));
            }
            out.push(Node::List(loc));
        }
        out.push(Node::atom("0"));
    }
    let mut res = vec![
        Node::atom(marker.to_string()),
        Node::atom(cell.f.to_string()),
    ];
    res.extend(out);
    Ok(Node::List(res))
}

fn font_to_node(f: &FontDef, codec: MxlCodec) -> Node {
    match f {
        FontDef::Absolute {
            face,
            height,
            bold,
            italic,
            underline,
            strikeout,
            scale,
        } => Node::List(vec![
            Node::atom("7"),
            Node::atom("0"),
            Node::atom("3"),
            Node::atom(((height * 10.0).round() as i64).to_string()),
            Node::atom("0"),
            Node::atom("0"),
            Node::atom("0"),
            Node::atom(if *bold { "700" } else { "400" }),
            Node::atom(if *italic { "1" } else { "0" }),
            Node::atom(if *underline { "1" } else { "0" }),
            Node::atom(if *strikeout { "1" } else { "0" }),
            Node::atom("0"),
            Node::atom("0"),
            Node::atom("0"),
            Node::atom("0"),
            Node::atom("34"),
            Node::string(face.clone()),
            Node::atom("1"),
            Node::atom(scale.to_string()),
        ]),
        FontDef::StyleNormal {
            bold,
            italic,
            underline,
            strikeout,
        } => Node::List(vec![
            Node::atom(if codec.font_v8 { "8" } else { "7" }),
            Node::atom("2"),
            Node::atom("60"),
            Node::List(vec![Node::atom("-31")]),
            Node::atom(if *bold { "700" } else { "400" }),
            Node::atom(if *italic { "1" } else { "0" }),
            Node::atom(if *underline { "1" } else { "0" }),
            Node::atom(if *strikeout { "1" } else { "0" }),
            Node::atom("1"),
            Node::atom("100"),
        ]),
    }
}

fn serialize_mxl(doc: &Doc, codec: MxlCodec) -> Result<Vec<u8>, String> {
    let mut total_rows: usize = 0;
    for r in &doc.rows {
        let end = r.index_to.unwrap_or(r.index);
        let span = end
            .checked_sub(r.index)
            .and_then(|d| d.checked_add(1))
            .ok_or_else(|| "макет SpreadsheetDocument: некорректный диапазон строк".to_string())?;
        total_rows = total_rows
            .checked_add(span)
            .ok_or_else(|| "макет SpreadsheetDocument: переполнение числа строк".to_string())?;
        if total_rows > MAX_MXL_ROWS {
            return Err(format!(
                "макет SpreadsheetDocument: суммарное число строк {total_rows} превышает предел {MAX_MXL_ROWS} (fail-closed)"
            ));
        }
    }
    // Порядок палитры форматов: строки (формат строки, затем ячейки), затем
    // колонки (formatIndex и колонки по возрастанию индекса).
    let mut formats_order: Vec<usize> = Vec::new();
    let mut fmap: Vec<usize> = vec![0; doc.formats.len() + 1];
    fn take_fmt(idx: usize, formats_order: &mut Vec<usize>, fmap: &mut [usize], n: usize) -> usize {
        if idx == 0 || idx > n {
            return 0;
        }
        if fmap[idx] != 0 {
            return fmap[idx];
        }
        formats_order.push(idx);
        fmap[idx] = formats_order.len();
        fmap[idx]
    }
    type RowRef = (usize, usize, Vec<(usize, Cell)>);
    let mut row_refs: Vec<RowRef> = Vec::new();
    for r in &doc.rows {
        if r.empty && r.cells.is_empty() && r.f == 0 {
            continue;
        }
        let rf = if r.f != 0 {
            take_fmt(r.f, &mut formats_order, &mut fmap, doc.formats.len())
        } else {
            0
        };
        let mut cells = r.cells.clone();
        for (_, cell) in cells.iter_mut() {
            if cell.f != 0 {
                cell.f = take_fmt(cell.f, &mut formats_order, &mut fmap, doc.formats.len());
            }
        }
        let end = r.index_to.unwrap_or(r.index);
        for index in r.index..=end {
            row_refs.push((index, rf, cells.clone()));
        }
    }
    let main_cs = doc.column_sets.first().cloned().unwrap_or_default();
    let extra_cs: Vec<ColumnSet> = doc.column_sets.iter().skip(1).cloned().collect();
    let group_value = |cs: &ColumnSet,
                       formats_order: &mut Vec<usize>,
                       fmap: &mut [usize]|
     -> Result<Node, String> {
        let mut vals: Vec<(i64, usize)> = Vec::new();
        if let Some(fi) = cs.format_index {
            vals.push((-1, take_fmt(fi, formats_order, fmap, doc.formats.len())));
        }
        for (col, fi) in &cs.columns {
            let bfi = if *fi != 0 {
                take_fmt(*fi, formats_order, fmap, doc.formats.len())
            } else {
                0
            };
            vals.push((*col as i64, bfi));
        }
        let mut list = vec![
            Node::atom(cs.size.to_string()),
            Node::atom("0"),
            Node::atom(cs.id.clone().unwrap_or_else(|| ZERO_UUID.to_string())),
            Node::atom(vals.len().to_string()),
        ];
        for (col, bfi) in vals {
            list.push(Node::atom(col.to_string()));
            list.push(Node::atom(bfi.to_string()));
        }
        Ok(Node::List(list))
    };
    let default_group = group_value(&main_cs, &mut formats_order, &mut fmap)?;
    let mut extra_groups = Vec::new();
    for cs in &extra_cs {
        extra_groups.push(group_value(cs, &mut formats_order, &mut fmap)?);
    }
    let mut row_pairs: Vec<(usize, usize)> = Vec::new();
    for r in &doc.rows {
        if let Some(cid) = &r.columns_id
            && let Some(gid) = extra_cs.iter().position(|cs| cs.id.as_deref() == Some(cid))
        {
            let end = r.index_to.unwrap_or(r.index);
            for index in r.index..=end {
                row_pairs.push((index, gid));
            }
        }
    }

    // Цвета: палитра начинается с системных -1 и -3, затем цвета форматов.
    let mut colors: Vec<String> = vec!["style:FormBackColor".into(), "style:FormTextColor".into()];
    for &fi in &formats_order {
        collect_format_colors(&doc.formats[fi - 1], &mut colors)?;
    }
    let default_fmt = if doc.default_format_index > 0 {
        doc.formats.get(doc.default_format_index - 1).cloned()
    } else {
        None
    }
    .unwrap_or_else(|| FormatDef {
        props: vec![("width".into(), "72".into())],
        mask_present: false,
    });
    collect_format_colors(&default_fmt, &mut colors)?;

    let default_col_format = format_to_node(&default_fmt, &mut colors)?;
    let mut fmt_records = Vec::new();
    for &fi in &formats_order {
        fmt_records.push(format_to_node(&doc.formats[fi - 1], &mut colors)?);
    }

    let font_records: Vec<Node> = doc.fonts.iter().map(|f| font_to_node(f, codec)).collect();

    // Объединений нет (фаза A): пустые таблицы merge/unmerge.
    let empty_table = || Node::List(vec![Node::atom("0")]);

    // Именованные области: сортировка по имени без учёта регистра.
    let mut named: Vec<&NamedItem> = doc.named_items.iter().collect();
    named.sort_by_key(|n| n.name.to_lowercase());
    let mut named_table = vec![Node::atom(named.len().to_string())];
    for ni in named {
        named_table.push(Node::string(ni.name.clone()));
        named_table.push(Node::List(vec![
            Node::atom("1"),
            Node::List(vec![
                Node::atom(ni.area_type.to_string()),
                Node::atom(ni.begin_column.to_string()),
                Node::atom(ni.begin_row.to_string()),
                Node::atom(ni.end_column.to_string()),
                Node::atom(ni.end_row.to_string()),
                Node::atom(
                    ni.columns_id
                        .clone()
                        .unwrap_or_else(|| ZERO_UUID.to_string()),
                ),
            ]),
            Node::atom("0"),
        ]));
    }
    let named_table = Node::List(named_table);

    // Блок строк.
    let mut rows_block = vec![Node::atom(row_refs.len().to_string())];
    for (ridx, rf, cells) in &row_refs {
        rows_block.push(Node::atom(ridx.to_string()));
        rows_block.push(Node::atom(rf.to_string()));
        rows_block.push(Node::atom(cells.len().to_string()));
        for (col, cell) in cells {
            rows_block.push(Node::atom(col.to_string()));
            rows_block.push(cell_to_value(cell)?);
        }
    }

    // Язык: {current, default, 1, n, (id,code,desc)*, 0}.
    let default_lang = doc.default_lang.clone().unwrap_or_else(|| "ru".into());
    let current = doc
        .current_lang
        .clone()
        .unwrap_or_else(|| default_lang.clone());
    let mut lang = vec![
        Node::string(current),
        Node::string(default_lang),
        Node::atom("1"),
        Node::atom(doc.langs.len().to_string()),
    ];
    for (id, code, description) in &doc.langs {
        lang.push(Node::string(id.clone()));
        lang.push(Node::string(code.clone()));
        lang.push(Node::string(description.clone()));
    }
    lang.push(Node::atom("0"));

    let print_inner = Node::List(vec![
        Node::atom("0"),
        Node::atom("6"),
        Node::atom("6"),
        Node::List(vec![Node::string("N"), Node::atom("1000")]),
        Node::atom("7"),
        Node::List(vec![Node::string("N"), Node::atom("1000")]),
        Node::atom("8"),
        Node::List(vec![Node::string("N"), Node::atom("1000")]),
        Node::atom("9"),
        Node::List(vec![Node::string("N"), Node::atom("1000")]),
        Node::atom("10"),
        Node::List(vec![Node::string("N"), Node::atom("1000")]),
        Node::atom("11"),
        Node::List(vec![Node::string("N"), Node::atom("1000")]),
    ]);

    let mut root: Vec<Node> = vec![
        Node::atom("8"),
        Node::atom("1"),
        Node::atom(codec.version.to_string()),
        Node::List(lang),
        default_col_format,
        Node::List(vec![Node::atom("0")]), // таблица линий пуста
        Node::atom("0"),
    ];
    for _ in 0..6 {
        root.push(Node::List(vec![Node::atom("0"), Node::atom("0")]));
    }
    root.push(Node::atom(if doc.template_mode { "1" } else { "0" }));
    root.push(Node::atom("2"));
    root.extend(rows_block);
    root.push(default_group);
    root.push(Node::atom(doc.height.to_string()));
    root.push(Node::atom(extra_groups.len().to_string()));
    root.extend(extra_groups);
    root.push(Node::atom(row_pairs.len().to_string()));
    for (index, gid) in row_pairs {
        root.push(Node::atom(index.to_string()));
        root.push(Node::atom(gid.to_string()));
    }
    for _ in 0..6 {
        root.push(Node::atom("0")); // графические объекты пусты
    }
    root.push(empty_table());
    root.push(empty_table());
    root.push(empty_table());
    root.push(named_table);
    root.push(Node::string(""));
    root.push(Node::List(vec![print_inner]));
    root.push(Node::List(vec![
        Node::atom("0"),
        Node::atom("-1"),
        Node::atom("-1"),
        Node::atom("-1"),
        Node::atom("-1"),
        Node::atom(ZERO_UUID),
    ]));
    for v in ["0", "0", "0", "0", "0", "0", "0", "1", "0", "1"] {
        root.push(Node::atom(v));
    }
    root.push(Node::atom(fmt_records.len().to_string()));
    root.extend(fmt_records);
    root.push(Node::atom(font_records.len().to_string()));
    root.extend(font_records);
    // Таблицы числовых форматов/типов значений/элементов управления пусты.
    root.push(Node::atom("0"));
    root.push(Node::atom("0"));
    root.push(Node::atom("0"));
    root.push(Node::atom(colors.len().to_string()));
    for c in &colors {
        let node = color_to_node(c)?;
        if codec.color_v4 {
            if let Some(list) = node.as_list() {
                let mut items = list.to_vec();
                items[0] = Node::atom("4");
                items.push(Node::atom("3"));
                root.push(Node::List(items));
            } else {
                root.push(node);
            }
        } else {
            root.push(node);
        }
    }
    for v in ["0", "0", "0"] {
        root.push(Node::atom(v));
    }
    root.push(Node::string(""));
    root.push(Node::atom("0"));
    root.push(Node::List(vec![
        Node::atom("3"),
        Node::atom("0"),
        Node::atom("0"),
        Node::atom("100"),
        Node::atom("1"),
        Node::atom("1"),
        Node::atom("0"),
        Node::atom("1"),
        Node::atom("1"),
        Node::atom("0"),
        Node::atom("0"),
        Node::atom("0"),
        Node::atom("0"),
        Node::atom("0"),
        Node::atom("0"),
        Node::atom("0"),
        Node::atom("0"),
        Node::atom("0"),
        Node::atom("0"),
        Node::atom("0"),
        Node::atom("0"),
        Node::string(""),
        Node::atom("0"),
        Node::atom("0"),
        Node::atom("0"),
        Node::atom("0"),
        Node::atom("0"),
        Node::atom("0"),
        Node::atom("0"),
    ]));
    root.push(Node::List(vec![Node::atom("0")]));
    // Хвост версии 8.1.11 (эталон 8.3.20.2257).
    root.push(Node::atom("1"));
    root.push(Node::List(vec![Node::atom("1"), Node::atom("0")]));
    root.push(Node::atom("0"));
    root.push(Node::atom("0"));
    root.push(Node::atom("1"));
    root.push(Node::atom("0"));
    root.push(Node::atom("0"));
    if codec.tail_extra_zero {
        root.push(Node::atom("0"));
    }

    let node = Node::List(root);
    let body = brace::write(&node);
    let mut out = Vec::with_capacity(16 + body.len());
    out.extend_from_slice(b"MOXCEL\0");
    out.extend_from_slice(&8u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&codec.version.to_le_bytes());
    out.extend_from_slice(&[0xef, 0xbb, 0xbf]);
    out.extend_from_slice(body.as_bytes());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unknown_document_element() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<document xmlns="http://v8.1c.ru/8.2/data/spreadsheet"><unknown/></document>"#;
        let err = build_mxl_bytes(xml).unwrap_err();
        assert!(err.contains("не поддержан"), "{err}");
    }
}
