// Original work (no pwiz code): a minimal non-validating XML
// event reader with the attribute unescaping of pwiz's SAXParser
// (pwiz/utility/minimxml/SAXParser.cpp at ed8dc8a, Apache-2.0, see NOTICE),
// enough for the mzIdentML and pepXML subsets mzRefiner reads.

//! Pull parser over a whole document in memory: start tags (with
//! attributes), end tags and character data. Comments, processing
//! instructions, CDATA (as text) and a DOCTYPE are handled; malformed markup
//! is an error naming the byte offset.

use crate::error::{FilterError, Result};

/// One XML event.
#[derive(Debug, PartialEq)]
pub(crate) enum Event<'a> {
    /// `<name a="v">` (also emitted for `<name/>`, followed by `End`).
    Start {
        name: &'a str,
        attrs: Vec<(&'a str, String)>,
    },
    /// `</name>` or the end of `<name/>`.
    End { name: &'a str },
    /// Character data between tags (raw, not unescaped; may be whitespace).
    Text(&'a str),
}

/// Streaming reader over `text`.
pub(crate) struct Reader<'a> {
    text: &'a str,
    pos: usize,
    pending_end: Option<&'a str>,
    context: &'a str,
}

/// Replaces the five predefined entities and numeric character references.
pub(crate) fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(p) = rest.find('&') {
        out.push_str(&rest[..p]);
        let tail = &rest[p..];
        let Some(semi) = tail.find(';') else {
            out.push_str(tail);
            return out;
        };
        let ent = &tail[1..semi];
        let replacement = match ent {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                u32::from_str_radix(&ent[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        match replacement {
            Some(c) => {
                out.push(c);
                rest = &tail[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn is_name_end(b: u8) -> bool {
    b.is_ascii_whitespace() || b == b'>' || b == b'/' || b == b'='
}

impl<'a> Reader<'a> {
    /// Reader over a document; `context` names the file in errors.
    pub(crate) fn new(text: &'a str, context: &'a str) -> Self {
        Reader {
            text,
            pos: 0,
            pending_end: None,
            context,
        }
    }

    fn err(&self, what: &str) -> FilterError {
        FilterError::runtime(format!(
            "[mzRefiner] malformed XML in \"{}\" at byte {}: {}",
            self.context, self.pos, what
        ))
    }

    fn skip_past(&mut self, needle: &str, what: &str) -> Result<()> {
        match self.text[self.pos..].find(needle) {
            Some(p) => {
                self.pos += p + needle.len();
                Ok(())
            }
            None => Err(self.err(what)),
        }
    }

    /// Next event, or `None` at the end of the document.
    pub(crate) fn next_event(&mut self) -> Result<Option<Event<'a>>> {
        if let Some(name) = self.pending_end.take() {
            return Ok(Some(Event::End { name }));
        }
        loop {
            let bytes = self.text.as_bytes();
            if self.pos >= bytes.len() {
                return Ok(None);
            }
            if bytes[self.pos] != b'<' {
                let start = self.pos;
                let end = self.text[start..]
                    .find('<')
                    .map_or(bytes.len(), |p| start + p);
                self.pos = end;
                return Ok(Some(Event::Text(&self.text[start..end])));
            }
            let rest = &self.text[self.pos..];
            if rest.starts_with("<?") {
                self.skip_past("?>", "unterminated processing instruction")?;
                continue;
            }
            if rest.starts_with("<!--") {
                self.skip_past("-->", "unterminated comment")?;
                continue;
            }
            if rest.starts_with("<![CDATA[") {
                let start = self.pos + 9;
                self.skip_past("]]>", "unterminated CDATA section")?;
                return Ok(Some(Event::Text(&self.text[start..self.pos - 3])));
            }
            if rest.starts_with("<!") {
                // DOCTYPE (an internal subset with '>' inside brackets is skipped too)
                let mut depth = 0i32;
                let mut i = self.pos + 2;
                while i < bytes.len() {
                    match bytes[i] {
                        b'[' => depth += 1,
                        b']' => depth -= 1,
                        b'>' if depth <= 0 => break,
                        _ => {}
                    }
                    i += 1;
                }
                if i >= bytes.len() {
                    return Err(self.err("unterminated declaration"));
                }
                self.pos = i + 1;
                continue;
            }
            if rest.starts_with("</") {
                let start = self.pos + 2;
                let mut i = start;
                while i < bytes.len() && !is_name_end(bytes[i]) {
                    i += 1;
                }
                let name = &self.text[start..i];
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                if i >= bytes.len() || bytes[i] != b'>' {
                    return Err(self.err("malformed end tag"));
                }
                self.pos = i + 1;
                return Ok(Some(Event::End { name }));
            }
            return self.start_tag().map(Some);
        }
    }

    fn start_tag(&mut self) -> Result<Event<'a>> {
        let bytes = self.text.as_bytes();
        let start = self.pos + 1;
        let mut i = start;
        while i < bytes.len() && !is_name_end(bytes[i]) {
            i += 1;
        }
        let name = &self.text[start..i];
        if name.is_empty() {
            return Err(self.err("empty element name"));
        }
        let mut attrs = Vec::new();
        loop {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= bytes.len() {
                self.pos = i;
                return Err(self.err("unterminated start tag"));
            }
            match bytes[i] {
                b'>' => {
                    self.pos = i + 1;
                    return Ok(Event::Start { name, attrs });
                }
                b'/' => {
                    if bytes.get(i + 1) != Some(&b'>') {
                        self.pos = i;
                        return Err(self.err("malformed empty-element tag"));
                    }
                    self.pos = i + 2;
                    self.pending_end = Some(name);
                    return Ok(Event::Start { name, attrs });
                }
                _ => {}
            }
            let a_start = i;
            while i < bytes.len() && !is_name_end(bytes[i]) {
                i += 1;
            }
            let a_name = &self.text[a_start..i];
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if a_name.is_empty() || i >= bytes.len() || bytes[i] != b'=' {
                self.pos = i;
                return Err(self.err("malformed attribute"));
            }
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            let quote = match bytes.get(i) {
                Some(&q @ (b'"' | b'\'')) => q,
                _ => {
                    self.pos = i;
                    return Err(self.err("unquoted attribute value"));
                }
            };
            let v_start = i + 1;
            let Some(len) = bytes[v_start..].iter().position(|&b| b == quote) else {
                self.pos = i;
                return Err(self.err("unterminated attribute value"));
            };
            attrs.push((a_name, unescape(&self.text[v_start..v_start + len])));
            i = v_start + len + 1;
        }
    }
}

/// Value of attribute `name` (pwiz `getAttribute`).
pub(crate) fn attr<'b>(attrs: &'b [(&str, String)], name: &str) -> Option<&'b str> {
    attrs
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, v)| v.as_str())
}

/// pwiz `xml_root_element(head)`: name of the first element in the first
/// 512 bytes (`(?:<\?xml.*?>)?.*?<([^?!]\S+?)[\s>]`), if any.
pub(crate) fn xml_root_element(head: &[u8]) -> Option<String> {
    // convert Unicode to ASCII: keep bytes with the sign bit clear (and non-zero)
    let ascii: Vec<u8> = head
        .iter()
        .copied()
        .filter(|&c| c > 0 && c < 0x80)
        .collect();
    let mut i = 0;
    while i < ascii.len() {
        if ascii[i] == b'<' && i + 1 < ascii.len() && ascii[i + 1] != b'?' && ascii[i + 1] != b'!' {
            let start = i + 1;
            if ascii[start].is_ascii_whitespace() {
                i += 1;
                continue;
            }
            // \S+? then [\s>]: shortest run of non-space ending before whitespace or '>'
            let mut j = start + 1;
            while j < ascii.len() {
                let c = ascii[j];
                if c.is_ascii_whitespace() || c == b'>' {
                    return Some(String::from_utf8_lossy(&ascii[start..j]).into_owned());
                }
                j += 1;
            }
            return None;
        }
        i += 1;
    }
    None
}
