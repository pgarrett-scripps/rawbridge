// Ported from ProteoWizard pwiz/utility/minimxml/XMLWriter.cpp, XMLWriter.hpp and
// SHA1OutputObserver.hpp at ed8dc8a (Apache-2.0). See NOTICE.

//! Tag-level XML writer with pwiz's layout: 2-space indentation per open element, one tag
//! per line, attribute order as added, and pwiz's escaping. pwiz: `minimxml::XMLWriter`.
//!
//! The writer counts the bytes it has written (pwiz `position()`, which is `tellp()` or the
//! uncompressed character count under gzip) and can feed every chunk to a SHA-1 before it
//! is written (pwiz `SHA1OutputObserver`), which is how the mzML `<fileChecksum>` is made.

use sha1::{Digest, Sha1};
use std::io::{self, Write};

/// pwiz `StyleFlag_InlineInner`: no whitespace within an element.
pub const STYLE_INLINE_INNER: u32 = 0x01;
/// pwiz `StyleFlag_InlineOuter`: no whitespace around an element.
pub const STYLE_INLINE_OUTER: u32 = 0x02;
/// pwiz `StyleFlag_Inline`.
pub const STYLE_INLINE: u32 = STYLE_INLINE_INNER | STYLE_INLINE_OUTER;
/// pwiz `StyleFlag_AttributesOnMultipleLines`.
pub const STYLE_ATTRIBUTES_ON_MULTIPLE_LINES: u32 = 0x04;

/// Ordered name/value pairs written as XML attributes. pwiz: `XMLWriter::Attributes`.
#[derive(Clone, Debug, Default)]
pub struct Attributes(pub Vec<(&'static str, String)>);

impl Attributes {
    /// Empty attribute list.
    pub fn new() -> Self {
        Attributes(Vec::new())
    }
    /// Append `name="value"` (pwiz `add` with a string, or `lexical_cast` of an integer).
    pub fn add(&mut self, name: &'static str, value: impl ToString) {
        self.0.push((name, value.to_string()));
    }
    /// Remove all attributes.
    pub fn clear(&mut self) {
        self.0.clear();
    }
}

/// Whether `start_element` writes `<x/>` or `<x>`. pwiz: `EmptyElementTag`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmptyElementTag {
    /// `<x ...>`; must be closed with `end_element`.
    NotEmpty,
    /// `<x .../>`.
    Empty,
}

/// pwiz `XMLWriter::Config`.
#[derive(Clone, Debug)]
pub struct XmlWriterConfig {
    /// Initial style flags.
    pub initial_style: u32,
    /// Spaces per nesting level.
    pub indentation_step: usize,
    /// Feed every chunk to a SHA-1 (pwiz `SHA1OutputObserver`).
    pub sha1_observer: bool,
}

impl Default for XmlWriterConfig {
    fn default() -> Self {
        XmlWriterConfig {
            initial_style: 0,
            indentation_step: 2,
            sha1_observer: false,
        }
    }
}

/// pwiz `minimxml::XMLWriter`.
pub struct XmlWriter<'a> {
    os: &'a mut dyn Write,
    config: XmlWriterConfig,
    element_stack: Vec<String>,
    style_stack: Vec<u32>,
    position: u64,
    sha1: Option<Sha1>,
    chunk: String,
}

/// Where a writer stands: its open elements and styles. A fragment written from here
/// ([`XmlWriter::fragment`]) is what the writer itself would write next.
#[derive(Clone, Debug)]
pub struct XmlContext {
    config: XmlWriterConfig,
    element_stack: Vec<String>,
    style_stack: Vec<u32>,
}

impl<'a> XmlWriter<'a> {
    /// The open elements and styles of this writer.
    pub fn context(&self) -> XmlContext {
        XmlContext {
            config: self.config.clone(),
            element_stack: self.element_stack.clone(),
            style_stack: self.style_stack.clone(),
        }
    }

    /// Writer of a fragment for [`Self::write_fragment`], for another thread to fill. Without a
    /// checksum; its positions count from the start of the fragment.
    pub fn fragment(os: &'a mut dyn Write, context: &XmlContext) -> Self {
        let context = context.clone();
        XmlWriter {
            os,
            config: context.config,
            element_stack: context.element_stack,
            style_stack: context.style_stack,
            position: 0,
            sha1: None,
            chunk: String::new(),
        }
    }

    /// Write whole elements made by a [`Self::fragment`] writer in this writer's context.
    pub fn write_fragment(&mut self, fragment: &[u8]) -> io::Result<()> {
        if let Some(h) = &mut self.sha1 {
            h.update(fragment);
        }
        self.os.write_all(fragment)?;
        self.position += fragment.len() as u64;
        Ok(())
    }

    /// Writer over `os`, counting positions from 0.
    pub fn new(os: &'a mut dyn Write, config: XmlWriterConfig) -> Self {
        let sha1 = config.sha1_observer.then(Sha1::new);
        XmlWriter {
            os,
            style_stack: vec![config.initial_style],
            config,
            element_stack: Vec::new(),
            position: 0,
            sha1,
            chunk: String::new(),
        }
    }

    /// pwiz `pushStyle`.
    pub fn push_style(&mut self, flags: u32) {
        self.style_stack.push(flags);
    }

    /// pwiz `popStyle`. Popping the initial style is a programming error, as in pwiz.
    pub fn pop_style(&mut self) {
        self.style_stack.pop();
        assert!(
            !self.style_stack.is_empty(),
            "[XMLWriter] Style stack underflow."
        );
    }

    fn style(&self, flag: u32) -> bool {
        self.style_stack.last().copied().unwrap_or(0) & flag != 0
    }

    fn indentation_len(&self, depth: usize) -> usize {
        depth * self.config.indentation_step
    }

    fn push_indentation(&mut self, depth: usize) {
        let n = self.indentation_len(depth);
        self.chunk.extend(std::iter::repeat_n(' ', n));
    }

    /// Send the pending chunk to the observer and the stream.
    fn flush_chunk(&mut self) -> io::Result<()> {
        if let Some(h) = &mut self.sha1 {
            h.update(self.chunk.as_bytes());
        }
        self.os.write_all(self.chunk.as_bytes())?;
        self.position += self.chunk.len() as u64;
        self.chunk.clear();
        Ok(())
    }

    /// pwiz `processingInstruction`: `<?name data?>` and a newline.
    pub fn processing_instruction(&mut self, name: &str, data: &str) -> io::Result<()> {
        self.push_indentation(self.element_stack.len());
        self.chunk.push_str("<?");
        self.chunk.push_str(name);
        self.chunk.push(' ');
        self.chunk.push_str(data);
        self.chunk.push_str("?>\n");
        self.flush_chunk()
    }

    /// pwiz `startElement`.
    pub fn start_element(
        &mut self,
        name: &str,
        attributes: &Attributes,
        empty: EmptyElementTag,
    ) -> io::Result<()> {
        if !self.style(STYLE_INLINE_OUTER) {
            self.push_indentation(self.element_stack.len());
        }
        self.chunk.push('<');
        self.chunk.push_str(name);
        let multi = self.style(STYLE_ATTRIBUTES_ON_MULTIPLE_LINES);
        let n = attributes.0.len();
        for (i, (k, v)) in attributes.0.iter().enumerate() {
            self.chunk.push(' ');
            self.chunk.push_str(k);
            self.chunk.push_str("=\"");
            escape_attribute_into(&mut self.chunk, v);
            self.chunk.push('"');
            if multi && i + 1 != n {
                self.chunk.push('\n');
                self.push_indentation(self.element_stack.len());
                self.chunk.extend(std::iter::repeat_n(' ', name.len() + 1));
            }
        }
        self.chunk.push_str(if empty == EmptyElementTag::Empty {
            "/>"
        } else {
            ">"
        });
        if !self.style(STYLE_INLINE_INNER)
            || (!self.style(STYLE_INLINE_OUTER) && empty == EmptyElementTag::Empty)
        {
            self.chunk.push('\n');
        }
        if empty == EmptyElementTag::NotEmpty {
            self.element_stack.push(name.to_string());
        }
        self.flush_chunk()
    }

    /// `startElement(name)` with no attributes.
    pub fn start(&mut self, name: &str) -> io::Result<()> {
        self.start_element(name, &Attributes::new(), EmptyElementTag::NotEmpty)
    }

    /// pwiz `endElement`. Closing with no open element is a programming error, as in pwiz.
    pub fn end_element(&mut self) -> io::Result<()> {
        let name = self
            .element_stack
            .pop()
            .expect("[XMLWriter] Element stack underflow.");
        if !self.style(STYLE_INLINE_INNER) {
            self.push_indentation(self.element_stack.len());
        }
        self.chunk.push_str("</");
        self.chunk.push_str(&name);
        self.chunk.push('>');
        if !self.style(STYLE_INLINE_OUTER) {
            self.chunk.push('\n');
        }
        self.flush_chunk()
    }

    /// pwiz `characters(text, autoEscape)`.
    pub fn characters(&mut self, text: &str, auto_escape: bool) -> io::Result<()> {
        let inline_inner = self.style(STYLE_INLINE_INNER);
        if !inline_inner {
            self.push_indentation(self.element_stack.len());
        }
        if auto_escape {
            escape_text_into(&mut self.chunk, text);
        } else {
            self.chunk.push_str(text);
        }
        if !inline_inner {
            self.chunk.push('\n');
        }
        self.flush_chunk()
    }

    /// Bytes written so far. pwiz `position()`.
    pub fn position(&self) -> u64 {
        self.position
    }

    /// Position of the `<` of the next start tag. pwiz `positionNext()`.
    pub fn position_next(&self) -> u64 {
        let mut offset = self.position;
        if !self.style(STYLE_INLINE_OUTER) {
            offset += self.indentation_len(self.element_stack.len()) as u64;
        }
        offset
    }

    /// Lowercase hex SHA-1 of everything written so far. pwiz `SHA1OutputObserver::hash()`.
    /// `None` without the observer.
    pub fn sha1_hex(&self) -> Option<String> {
        self.sha1.as_ref().map(|h| {
            h.clone()
                .finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect()
        })
    }

    /// Flush the underlying stream.
    pub fn flush(&mut self) -> io::Result<()> {
        self.os.flush()
    }
}

/// pwiz `writeEscapedAttributeXML`: escapes `& " ' < >`.
pub fn escape_attribute_into(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
}

/// pwiz `writeEscapedTextXML`: escapes `& < >`.
pub fn escape_text_into(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
}

fn is_ncname_start_char(c: u8) -> bool {
    c.is_ascii_uppercase() || c.is_ascii_lowercase() || c == b'_'
}

fn is_ncname_char(c: u8) -> bool {
    is_ncname_start_char(c) || c.is_ascii_digit() || c == b'.' || c == b'-'
}

/// pwiz `encode_xml_id_copy`: makes an xml:ID/IDREF from an arbitrary string by replacing
/// every byte that is not an ASCII NCName character (and a first byte that is not an
/// NCName start character) with `_xHHHH_`. Non-ASCII text is encoded byte by byte, as in
/// pwiz. Fails, as pwiz does, on an empty string.
pub fn encode_xml_id(s: &str) -> Result<String, String> {
    if s.is_empty() {
        return Err("[encode_xml_id] xml:IDs and xml:IDREFs cannot be empty strings".to_string());
    }
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for (i, &c) in bytes.iter().enumerate() {
        let ok = if i == 0 {
            is_ncname_start_char(c)
        } else {
            is_ncname_char(c)
        };
        if ok {
            out.push(c as char);
        } else {
            out.push_str("_x00");
            out.push(HEX[(c >> 4) as usize] as char);
            out.push(HEX[(c & 0x0f) as usize] as char);
            out.push('_');
        }
    }
    Ok(out)
}
