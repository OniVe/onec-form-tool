//! Небольшая обёртка над roxmltree: DOM без привязки к времени жизни.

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
    pub fn deep_text(&self) -> String {
        if self.children.is_empty() {
            return self.text.clone();
        }
        let mut s = self.text.clone();
        for c in &self.children {
            s.push_str(&c.deep_text());
        }
        s
    }

    pub fn deep_text_trim(&self) -> String {
        self.deep_text().trim().to_string()
    }
}

pub fn parse(text: &str) -> Result<XNode, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let doc = roxmltree::Document::parse(text).map_err(|e| format!("XML: {e}"))?;
    let root = convert(doc.root_element());
    Ok(root)
}

fn convert(n: roxmltree::Node<'_, '_>) -> XNode {
    let attrs = n
        .attributes()
        .map(|a| XAttr {
            ns: a.namespace().unwrap_or("").to_string(),
            local: a.name().to_string(),
            value: a.value().to_string(),
        })
        .collect();
    let mut text = String::new();
    for c in n.children() {
        if c.is_text() {
            if let Some(t) = c.text() {
                text.push_str(t);
            }
        }
    }
    let children = n
        .children()
        .filter(|c| c.is_element())
        .map(convert)
        .collect();
    XNode {
        local: n.tag_name().name().to_string(),
        attrs,
        text,
        children,
    }
}

pub const NS_XSI: &str = "http://www.w3.org/2001/XMLSchema-instance";
