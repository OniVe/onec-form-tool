//! Небольшая обёртка над roxmltree: DOM без привязки к времени жизни.

/// Максимальная глубина вложенности элементов XML (корень = 1).
pub const MAX_XML_DEPTH: usize = 512;

#[derive(Debug, Clone)]
pub struct XNode {
    pub local: String,
    pub attrs: Vec<XAttr>,
    /// Собственный текст элемента (без текста детей).
    pub text: String,
    pub children: Vec<XNode>,
}

#[derive(Debug, Clone)]
pub struct XAttr {
    pub ns: String,
    pub local: String,
    pub value: String,
}

impl XNode {
    pub fn attr(&self, local: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|a| a.local == local)
            .map(|a| a.value.as_str())
    }

    pub fn attr_ns(&self, ns: &str, local: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|a| a.local == local && a.ns == ns)
            .map(|a| a.value.as_str())
    }

    pub fn child(&self, local: &str) -> Option<&XNode> {
        self.children.iter().find(|c| c.local == local)
    }

    /// Текст элемента, включая текст вложенных элементов (нужен для простых leaf-полей).
    /// Обход итеративный (стек явный), без рекурсии по глубине дерева.
    pub fn deep_text(&self) -> String {
        let mut out = String::new();
        let mut stack: Vec<&XNode> = vec![self];
        while let Some(node) = stack.pop() {
            out.push_str(&node.text);
            for child in node.children.iter().rev() {
                stack.push(child);
            }
        }
        out
    }

    pub fn deep_text_trim(&self) -> String {
        self.deep_text().trim().to_string()
    }
}

fn depth_error() -> String {
    format!("XML: превышена максимальная глубина вложенности ({MAX_XML_DEPTH})")
}

pub fn parse(text: &str) -> Result<XNode, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let doc = roxmltree::Document::parse(text).map_err(|e| format!("XML: {e}"))?;
    convert(doc.root_element())
}

struct ConvertFrame<'a, 'input> {
    local: String,
    depth: usize,
    attrs: Vec<XAttr>,
    text: String,
    children: Vec<XNode>,
    /// Дочерние элементы в обратном порядке: `pop()` даёт следующий в документе.
    pending: Vec<roxmltree::Node<'a, 'input>>,
}

fn make_frame<'a, 'input>(
    node: roxmltree::Node<'a, 'input>,
    depth: usize,
) -> ConvertFrame<'a, 'input> {
    let attrs = node
        .attributes()
        .map(|a| XAttr {
            ns: a.namespace().unwrap_or("").to_string(),
            local: a.name().to_string(),
            value: a.value().to_string(),
        })
        .collect();
    let mut text = String::new();
    for c in node.children() {
        if c.is_text()
            && let Some(t) = c.text()
        {
            text.push_str(t);
        }
    }
    let mut pending: Vec<roxmltree::Node<'a, 'input>> =
        node.children().filter(|c| c.is_element()).collect();
    pending.reverse();
    ConvertFrame {
        local: node.tag_name().name().to_string(),
        depth,
        attrs,
        text,
        children: Vec::new(),
        pending,
    }
}

/// Итеративное преобразование дерева roxmltree в XNode с явным лимитом глубины.
fn convert<'a, 'input>(root: roxmltree::Node<'a, 'input>) -> Result<XNode, String> {
    if MAX_XML_DEPTH == 0 {
        return Err(depth_error());
    }
    let mut stack: Vec<ConvertFrame<'a, 'input>> = vec![make_frame(root, 1)];
    loop {
        let next = {
            let frame = stack.last_mut().expect("stack is not empty");
            frame.pending.pop().map(|child| (child, frame.depth + 1))
        };
        if let Some((child, depth)) = next {
            if depth > MAX_XML_DEPTH {
                return Err(depth_error());
            }
            stack.push(make_frame(child, depth));
            continue;
        }
        let frame = stack.pop().expect("stack is not empty");
        let node = XNode {
            local: frame.local,
            attrs: frame.attrs,
            text: frame.text,
            children: frame.children,
        };
        match stack.last_mut() {
            Some(parent) => parent.children.push(node),
            None => return Ok(node),
        }
    }
}

pub const NS_XSI: &str = "http://www.w3.org/2001/XMLSchema-instance";

#[cfg(test)]
mod tests {
    use super::*;

    fn nested_xml(depth: usize) -> String {
        let mut text = String::new();
        for _ in 0..depth {
            text.push_str("<a>");
        }
        text.push('x');
        for _ in 0..depth {
            text.push_str("</a>");
        }
        text
    }

    #[test]
    fn depth_limit_accepts_limit_and_rejects_deeper() {
        assert_eq!(MAX_XML_DEPTH, 512);
        let root = parse(&nested_xml(MAX_XML_DEPTH)).expect("глубина == лимиту допустима");
        assert_eq!(root.local, "a");
        assert_eq!(root.deep_text(), "x");

        for depth in [MAX_XML_DEPTH + 1, 10_000] {
            let err = parse(&nested_xml(depth)).unwrap_err();
            assert!(
                err.contains("превышена максимальная глубина вложенности"),
                "depth={depth}: {err}"
            );
            assert!(
                err.contains(&MAX_XML_DEPTH.to_string()),
                "depth={depth}: {err}"
            );
        }
    }

    #[test]
    fn deep_text_is_iterative_and_preserves_order() {
        let doc = parse("<a>1<b>2<c>3</c></b><d>5</d></a>").unwrap();
        assert_eq!(doc.deep_text(), "1235");
        assert_eq!(doc.deep_text_trim(), "1235");
    }
}
