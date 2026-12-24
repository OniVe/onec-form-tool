//! Текстовый скобочный формат 1С (`{...}`) — минимальный парсер и писатель.
//!
//! Значения: `List` (скобки), `Str` (строка в кавычках; кавычки удвоены),
//! `Atom` (сырой токен: числа, UUID, `#base64:...`). Пустой элемент между
//! запятыми хранится как `Atom("")` — так его видит разбор 1С.

use std::fmt::Write as _;

/// Максимальная глубина вложенности списков `{...}` (корневой список = 1).
pub const MAX_BRACE_DEPTH: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    List(Vec<Node>),
    Str(String),
    Atom(String),
}

impl Node {
    pub fn atom<S: Into<String>>(s: S) -> Node {
        Node::Atom(s.into())
    }
    pub fn string<S: Into<String>>(s: S) -> Node {
        Node::Str(s.into())
    }
    pub fn as_list(&self) -> Option<&[Node]> {
        match self {
            Node::List(v) => Some(v),
            _ => None,
        }
    }
    pub fn as_list_mut(&mut self) -> Option<&mut Vec<Node>> {
        match self {
            Node::List(v) => Some(v),
            _ => None,
        }
    }
}

pub fn parse(text: &str) -> Result<Node, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let bytes = text.as_bytes();
    let mut pos = 0usize;
    parse_value(bytes, &mut pos, 0).map_err(|e| format!("скобочный формат: {e} в позиции {pos}"))
}

fn parse_value(bytes: &[u8], pos: &mut usize, depth: usize) -> Result<Node, String> {
    skip_ws(bytes, pos);
    match bytes.get(*pos) {
        Some(b'{') => parse_list(bytes, pos, depth + 1),
        Some(b'"') => parse_quoted(bytes, pos).map(Node::Str),
        None => Err("неожиданный конец файла".into()),
        _ => parse_atom(bytes, pos),
    }
}

fn parse_list(bytes: &[u8], pos: &mut usize, depth: usize) -> Result<Node, String> {
    if depth > MAX_BRACE_DEPTH {
        return Err(format!(
            "превышена максимальная глубина вложенности ({MAX_BRACE_DEPTH})"
        ));
    }
    debug_assert_eq!(bytes[*pos], b'{');
    *pos += 1;
    let mut out = Vec::new();
    loop {
        // Пустой список/элемент после запятой.
        skip_ws(bytes, pos);
        match bytes.get(*pos) {
            None => return Err("нет закрывающей скобки".into()),
            Some(b'}') => {
                *pos += 1;
                return Ok(Node::List(out));
            }
            Some(b',') => {
                out.push(Node::Atom(String::new()));
                *pos += 1;
                continue;
            }
            _ => {}
        }
        let value = parse_value(bytes, pos, depth)?;
        out.push(value);
        skip_ws(bytes, pos);
        match bytes.get(*pos) {
            Some(b',') => {
                *pos += 1;
                // После запятой перед `}` — пустой элемент (как в `{2,uuid,}`).
                skip_ws(bytes, pos);
                if bytes.get(*pos) == Some(&b'}') {
                    out.push(Node::Atom(String::new()));
                    *pos += 1;
                    return Ok(Node::List(out));
                }
            }
            Some(b'}') => {
                *pos += 1;
                return Ok(Node::List(out));
            }
            _ => return Err("ожидалась запятая или закрывающая скобка".into()),
        }
    }
}

fn parse_quoted(bytes: &[u8], pos: &mut usize) -> Result<String, String> {
    debug_assert_eq!(bytes[*pos], b'"');
    *pos += 1;
    let start = *pos;
    let mut out = Vec::new();
    let mut segment = start;
    while *pos < bytes.len() {
        if bytes[*pos] == b'"' {
            out.extend_from_slice(&bytes[segment..*pos]);
            if bytes.get(*pos + 1) == Some(&b'"') {
                out.push(b'"');
                *pos += 2;
                segment = *pos;
                continue;
            }
            *pos += 1;
            return String::from_utf8(out).map_err(|e| format!("не UTF-8: {e}"));
        }
        *pos += 1;
    }
    Err("незакрытая строка".into())
}

fn parse_atom(bytes: &[u8], pos: &mut usize) -> Result<Node, String> {
    let start = *pos;
    while let Some(&b) = bytes.get(*pos) {
        if matches!(b, b',' | b'{' | b'}') {
            break;
        }
        *pos += 1;
    }
    let raw = &bytes[start..*pos];
    let s = String::from_utf8(raw.to_vec()).map_err(|e| format!("не UTF-8: {e}"))?;
    // Переносы строк внутри base64 — часть токена, вокруг атома — пробелы.
    let is_base64 = s.trim_start().starts_with("#base64:");
    let cleaned = if is_base64 {
        s.chars()
            .filter(|c| !matches!(c, '\r' | '\n'))
            .collect::<String>()
    } else {
        s.trim().to_string()
    };
    Ok(Node::Atom(cleaned))
}

fn skip_ws(bytes: &[u8], pos: &mut usize) {
    while let Some(&b) = bytes.get(*pos) {
        if b.is_ascii_whitespace() {
            *pos += 1;
        } else {
            break;
        }
    }
}

pub fn write(node: &Node) -> String {
    let mut out = String::new();
    write_node(node, &mut out);
    out
}

fn write_node(node: &Node, out: &mut String) {
    match node {
        Node::List(items) => {
            out.push('{');
            for (i, item) in items.iter().enumerate() {
                if matches!(item, Node::List(_)) {
                    out.push_str("\r\n");
                }
                write_node(item, out);
                if matches!(item, Node::List(_)) && i + 1 == items.len() {
                    out.push_str("\r\n");
                }
                if i + 1 < items.len() {
                    out.push(',');
                }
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
        Node::Atom(s) => {
            if let Some(b64) = s.strip_prefix("#base64:")
                && b64.len() > 64
            {
                let _ = write!(out, "#base64:{}", &b64[..64]);
                let mut rest = &b64[64..];
                while !rest.is_empty() {
                    let n = 64.min(rest.len());
                    // 1С переносит длинные base64-строки через CR CR LF.
                    out.push_str("\r\r\n");
                    out.push_str(&rest[..n]);
                    rest = &rest[n..];
                }
                return;
            }
            out.push_str(s);
        }
    }
}

/// Файл скобочного формата: UTF-8 BOM + дерево.
pub fn write_file(node: &Node) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(64);
    bytes.extend_from_slice(&[0xef, 0xbb, 0xbf]);
    bytes.extend_from_slice(write(node).as_bytes());
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_simple() {
        let src = "\u{feff}{2,b3ef9ecf-ba0a-4982-976b-ef1259f657d9,}";
        let n = parse(src).unwrap();
        assert_eq!(
            n,
            Node::List(vec![
                Node::atom("2"),
                Node::atom("b3ef9ecf-ba0a-4982-976b-ef1259f657d9"),
                Node::atom(""),
            ])
        );
        let text = write(&n);
        assert_eq!(text, "{2,b3ef9ecf-ba0a-4982-976b-ef1259f657d9,}");
        assert_eq!(parse(&text).unwrap(), n);
    }

    #[test]
    fn quoted_and_multiline() {
        let src = "{4,\"a\"\"b\",\r\n\"line1\r\nline2\",\r\n#base64:QUJD\r\nREVG}";
        let n = parse(src).unwrap();
        let list = n.as_list().unwrap();
        assert_eq!(list[1], Node::string("a\"b"));
        assert_eq!(list[2], Node::string("line1\r\nline2"));
        assert_eq!(list[3], Node::atom("#base64:QUJDREVG"));
    }

    #[test]
    fn depth_limit_accepts_limit_and_rejects_deeper() {
        let at_limit = format!(
            "{}{}",
            "{".repeat(MAX_BRACE_DEPTH),
            "}".repeat(MAX_BRACE_DEPTH)
        );
        let node = parse(&at_limit).expect("глубина == лимиту допустима");
        assert!(matches!(node, Node::List(_)));

        for depth in [MAX_BRACE_DEPTH + 1, 10_000] {
            let too_deep = format!("{}{}", "{".repeat(depth), "}".repeat(depth));
            let err = parse(&too_deep).unwrap_err();
            assert!(
                err.contains("превышена максимальная глубина вложенности"),
                "depth={depth}: {err}"
            );
            assert!(
                err.contains(&MAX_BRACE_DEPTH.to_string()),
                "depth={depth}: {err}"
            );
        }
    }
}
