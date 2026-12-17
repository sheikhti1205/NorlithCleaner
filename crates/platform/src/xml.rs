//! A small XML reader and writer for Task Scheduler task definitions.
//!
//! Task Scheduler hands back the task it stored, which is not byte-for-byte what was
//! registered, so the definition is matched by reading its elements. The reader keeps
//! names, attributes, children and text; it is not a general validating parser.

use std::fmt::Write as _;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlElement {
    pub name: String,
    pub attributes: Vec<(String, String)>,
    pub children: Vec<XmlElement>,
    pub text: String,
}

impl XmlElement {
    /// The element's name without any namespace prefix.
    pub fn local_name(&self) -> &str {
        local_name(&self.name)
    }

    /// Direct children with the given local name.
    pub fn children_named<'a>(&'a self, name: &'a str) -> Vec<&'a XmlElement> {
        self.children
            .iter()
            .filter(|child| child.local_name() == name)
            .collect()
    }

    /// The first direct child with the given local name.
    pub fn child(&self, name: &str) -> Option<&XmlElement> {
        self.children
            .iter()
            .find(|child| child.local_name() == name)
    }

    /// This element and every element beneath it, in document order.
    pub fn descendants(&self) -> Vec<&XmlElement> {
        let mut all = Vec::new();
        collect_descendants(self, &mut all);
        all
    }

    /// Every descendant (not this element) with the given local name.
    pub fn descendants_named<'a>(&'a self, name: &str) -> Vec<&'a XmlElement> {
        self.descendants()
            .into_iter()
            .filter(|element| element.local_name() == name)
            .collect()
    }

    /// Reads one element inside the first named section, the way the sign-in check does:
    /// the section may sit at any depth and the element must be its direct child.
    pub fn value_in_section(&self, section: &str, element: &str) -> Option<&str> {
        let section_element = self
            .descendants()
            .into_iter()
            .find(|candidate| candidate.local_name() == section)?;
        section_element
            .child(element)
            .map(|child| child.text.as_str())
    }

    /// Sets the text of one element inside a section, adding the element when the stored
    /// definition left it out because it held a default value.
    pub fn set_section_flag(&mut self, section: &str, flag: &str, enabled: bool) -> bool {
        let Some(section_element) = self.find_mut(section) else {
            return false;
        };

        let value = if enabled { "true" } else { "false" };

        if let Some(existing) = section_element
            .children
            .iter_mut()
            .find(|child| child.local_name() == flag)
        {
            existing.text = value.to_string();
        } else {
            section_element.children.insert(
                0,
                XmlElement {
                    name: flag.to_string(),
                    attributes: Vec::new(),
                    children: Vec::new(),
                    text: value.to_string(),
                },
            );
        }

        true
    }

    /// Sets a flag inside a section nested under the root, adding the element if needed.
    pub fn set_nested_flag(&mut self, path: &[&str], flag: &str, enabled: bool) -> bool {
        let Some((first, rest)) = path.split_first() else {
            return self.set_flag_here(flag, enabled);
        };

        let Some(child) = self
            .children
            .iter_mut()
            .find(|child| child.local_name() == *first)
        else {
            return false;
        };

        child.set_nested_flag(rest, flag, enabled)
    }

    fn set_flag_here(&mut self, flag: &str, enabled: bool) -> bool {
        let value = if enabled { "true" } else { "false" };

        if let Some(existing) = self
            .children
            .iter_mut()
            .find(|child| child.local_name() == flag)
        {
            existing.text = value.to_string();
        } else {
            self.children.insert(
                0,
                XmlElement {
                    name: flag.to_string(),
                    attributes: Vec::new(),
                    children: Vec::new(),
                    text: value.to_string(),
                },
            );
        }

        true
    }

    fn find_mut(&mut self, name: &str) -> Option<&mut XmlElement> {
        if self.local_name() == name {
            return Some(self);
        }

        for child in &mut self.children {
            if let Some(found) = child.find_mut(name) {
                return Some(found);
            }
        }

        None
    }
}

fn collect_descendants<'a>(element: &'a XmlElement, all: &mut Vec<&'a XmlElement>) {
    for child in &element.children {
        all.push(child);
        collect_descendants(child, all);
    }
}

pub fn local_name(name: &str) -> &str {
    match name.rsplit_once(':') {
        Some((_, local)) => local,
        None => name,
    }
}

/// Parses one XML document and returns its root element.
pub fn parse(text: &str) -> Result<XmlElement, String> {
    let mut parser = Parser {
        chars: text.chars().collect(),
        position: 0,
    };
    parser.skip_prologue();
    let root = parser.parse_element()?;
    Ok(root)
}

struct Parser {
    chars: Vec<char>,
    position: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.position).copied()
    }

    fn starts_with(&self, text: &str) -> bool {
        let mut index = self.position;
        for expected in text.chars() {
            if self.chars.get(index).copied() != Some(expected) {
                return false;
            }
            index += 1;
        }
        true
    }

    fn advance(&mut self, count: usize) {
        self.position = (self.position + count).min(self.chars.len());
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek(), Some(c) if c.is_whitespace()) {
            self.position += 1;
        }
    }

    /// Skips declarations, comments and doctypes before the root element.
    fn skip_prologue(&mut self) {
        loop {
            self.skip_whitespace();

            if self.starts_with("<?") {
                self.advance(2);
                self.skip_until("?>");
            } else if self.starts_with("<!--") {
                self.advance(4);
                self.skip_until("-->");
            } else if self.starts_with("<!") {
                self.advance(2);
                self.skip_until(">");
            } else {
                break;
            }
        }
    }

    fn skip_until(&mut self, marker: &str) {
        while self.position < self.chars.len() {
            if self.starts_with(marker) {
                self.advance(marker.chars().count());
                return;
            }
            self.position += 1;
        }
    }

    fn parse_name(&mut self) -> Result<String, String> {
        let start = self.position;

        while let Some(c) = self.peek() {
            if c.is_whitespace() || c == '>' || c == '/' || c == '=' {
                break;
            }
            self.position += 1;
        }

        if self.position == start {
            return Err("an XML name was expected".to_string());
        }

        Ok(self.chars[start..self.position].iter().collect())
    }

    fn parse_element(&mut self) -> Result<XmlElement, String> {
        self.skip_whitespace();

        if self.peek() != Some('<') {
            return Err("an XML element was expected".to_string());
        }
        self.position += 1;

        let name = self.parse_name()?;
        let mut attributes = Vec::new();

        loop {
            self.skip_whitespace();

            match self.peek() {
                Some('/') => {
                    self.position += 1;
                    if self.peek() == Some('>') {
                        self.position += 1;
                    }
                    return Ok(XmlElement {
                        name,
                        attributes,
                        children: Vec::new(),
                        text: String::new(),
                    });
                }
                Some('>') => {
                    self.position += 1;
                    break;
                }
                Some(_) => {
                    let attribute_name = self.parse_name()?;
                    self.skip_whitespace();

                    if self.peek() == Some('=') {
                        self.position += 1;
                    }

                    self.skip_whitespace();
                    let quote = match self.peek() {
                        Some(quote @ ('"' | '\'')) => {
                            self.position += 1;
                            quote
                        }
                        _ => return Err("an attribute value was expected".to_string()),
                    };

                    let start = self.position;
                    while let Some(c) = self.peek() {
                        if c == quote {
                            break;
                        }
                        self.position += 1;
                    }

                    let raw: String = self.chars[start..self.position].iter().collect();
                    if self.peek() == Some(quote) {
                        self.position += 1;
                    }

                    attributes.push((attribute_name, decode_entities(&raw)));
                }
                None => return Err("the element ended without a closing bracket".to_string()),
            }
        }

        let mut element = XmlElement {
            name,
            attributes,
            children: Vec::new(),
            text: String::new(),
        };

        loop {
            if self.position >= self.chars.len() {
                return Err("the element ended without a closing tag".to_string());
            }

            if self.starts_with("</") {
                self.position += 2;
                let closing = self.parse_name()?;
                self.skip_whitespace();
                if self.peek() == Some('>') {
                    self.position += 1;
                }

                if local_name(&closing) != element.local_name() {
                    return Err(format!(
                        "the closing tag {closing} does not match {}",
                        element.name
                    ));
                }

                break;
            } else if self.starts_with("<!--") {
                self.position += 4;
                self.skip_until("-->");
            } else if self.starts_with("<![CDATA[") {
                self.position += 9;
                let start = self.position;
                let mut raw = String::new();
                while self.position < self.chars.len() && !self.starts_with("]]>") {
                    raw.push(self.chars[self.position]);
                    self.position += 1;
                }
                let _ = start;
                self.skip_until("]]>");
                element.text.push_str(&raw);
            } else if self.peek() == Some('<') {
                let child = self.parse_element()?;
                element.children.push(child);
            } else {
                let start = self.position;
                while let Some(c) = self.peek() {
                    if c == '<' {
                        break;
                    }
                    self.position += 1;
                }
                let raw: String = self.chars[start..self.position].iter().collect();
                if !raw.trim().is_empty() {
                    element.text.push_str(&decode_entities(raw.trim()));
                }
            }
        }

        Ok(element)
    }
}

/// Decodes the five predefined XML entities and numeric character references.
pub fn decode_entities(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;

    while index < chars.len() {
        if chars[index] == '&' {
            if let Some(semicolon) = (index + 1..chars.len()).find(|index| chars[*index] == ';') {
                let entity: String = chars[index + 1..semicolon].iter().collect();
                let decoded = match entity.as_str() {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                        u32::from_str_radix(&entity[2..], 16)
                            .ok()
                            .and_then(char::from_u32)
                    }
                    _ if entity.starts_with('#') => {
                        entity[1..].parse::<u32>().ok().and_then(char::from_u32)
                    }
                    _ => None,
                };

                if let Some(decoded) = decoded {
                    result.push(decoded);
                    index = semicolon + 1;
                    continue;
                }
            }
        }

        result.push(chars[index]);
        index += 1;
    }

    result
}

/// Escapes text for an element body.
pub fn escape_text(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => result.push_str("&amp;"),
            '<' => result.push_str("&lt;"),
            '>' => result.push_str("&gt;"),
            _ => result.push(c),
        }
    }
    result
}

/// Escapes text for a quoted attribute value.
pub fn escape_attribute(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => result.push_str("&amp;"),
            '<' => result.push_str("&lt;"),
            '>' => result.push_str("&gt;"),
            '"' => result.push_str("&quot;"),
            '\'' => result.push_str("&apos;"),
            _ => result.push(c),
        }
    }
    result
}

impl XmlElement {
    /// Writes the element as an indented XML document without a declaration.
    pub fn write_to(&self, out: &mut String, depth: usize) {
        for _ in 0..depth {
            out.push_str("  ");
        }

        out.push('<');
        out.push_str(&self.name);
        for (name, value) in &self.attributes {
            out.push(' ');
            out.push_str(name);
            out.push_str("=\"");
            out.push_str(&escape_attribute(value));
            out.push('"');
        }

        if self.children.is_empty() && self.text.is_empty() {
            out.push_str(" />");
            return;
        }

        if self.children.is_empty() {
            out.push('>');
            out.push_str(&escape_text(&self.text));
            out.push_str("</");
            out.push_str(&self.name);
            out.push('>');
            return;
        }

        out.push_str(">\r\n");
        for child in &self.children {
            child.write_to(out, depth + 1);
            out.push_str("\r\n");
        }
        for _ in 0..depth {
            out.push_str("  ");
        }
        let _ = write!(out, "</{}>", self.name);
    }

    /// Writes a complete UTF-16-intended XML document.
    pub fn to_document_string(&self) -> String {
        let mut out = String::new();
        out.push_str("<?xml version=\"1.0\" encoding=\"utf-16\"?>\r\n");
        self.write_to(&mut out, 0);
        out.push_str("\r\n");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Principals>
    <Principal id="Author">
      <UserId>S-1-5-21-1</UserId>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>PC\jdoe</UserId>
    </LogonTrigger>
  </Triggers>
  <Settings>
    <Enabled>true</Enabled>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>"C:\Program Files\R&amp;D\NorlithCleaner.exe"</Command>
    </Exec>
  </Actions>
</Task>"#;

    #[test]
    fn reads_sections_and_elements_from_a_task_definition() {
        let root = parse(SAMPLE).unwrap();
        assert_eq!(root.local_name(), "Task");
        assert_eq!(
            root.value_in_section("Principal", "RunLevel"),
            Some("HighestAvailable")
        );
        assert_eq!(
            root.value_in_section("Principal", "UserId"),
            Some("S-1-5-21-1")
        );
        assert_eq!(
            root.value_in_section("LogonTrigger", "UserId"),
            Some("PC\\jdoe")
        );
        assert_eq!(
            root.value_in_section("Exec", "Command"),
            Some("\"C:\\Program Files\\R&D\\NorlithCleaner.exe\"")
        );
    }

    #[test]
    fn namespaced_names_use_their_local_part() {
        let root = parse("<ns:Task xmlns:ns=\"urn:x\"><ns:Settings><ns:Enabled>false</ns:Enabled></ns:Settings></ns:Task>").unwrap();
        assert_eq!(root.value_in_section("Settings", "Enabled"), Some("false"));
    }

    #[test]
    fn setting_a_flag_updates_an_existing_element() {
        let mut root = parse(SAMPLE).unwrap();
        assert!(root.set_nested_flag(&["Triggers", "LogonTrigger"], "Enabled", false));
        assert_eq!(
            root.value_in_section("LogonTrigger", "Enabled"),
            Some("false")
        );
    }

    #[test]
    fn setting_a_flag_adds_an_element_the_stored_task_left_out() {
        let mut root = parse("<Task><Settings /></Task>").unwrap();
        assert!(root.set_section_flag("Settings", "Enabled", false));
        assert_eq!(root.value_in_section("Settings", "Enabled"), Some("false"));
    }

    #[test]
    fn setting_a_flag_in_a_missing_section_reports_false() {
        let mut root = parse("<Task><Settings /></Task>").unwrap();
        assert!(!root.set_section_flag("Triggers", "Enabled", false));
    }

    #[test]
    fn writing_then_reading_round_trips_text_and_attributes() {
        let root = parse(SAMPLE).unwrap();
        let written = root.to_document_string();
        let again = parse(&written).unwrap();
        assert_eq!(root, again);
        assert!(written.contains("&amp;"));
        assert!(written.contains("Context=\"Author\""));
    }

    #[test]
    fn entities_and_numeric_references_decode() {
        assert_eq!(
            decode_entities("a&amp;b&lt;c&gt;d&quot;e&apos;f&#65;&#x42;"),
            "a&b<c>d\"e'fAB"
        );
    }
}
