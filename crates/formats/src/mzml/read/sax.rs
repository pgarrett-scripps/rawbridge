// Ported from ProteoWizard pwiz/utility/minimxml/SAXParser.cpp and SAXParser.hpp at ed8dc8a (Apache-2.0). See NOTICE.

//! A minimal SAX parser with pwiz `SAXParser` semantics.
//!
//! Parsing starts at the reader's current byte offset and stops when the root
//! handler's outermost element closes, when a handler returns [`Status::Done`],
//! or at end of input; the reader is left just after the last tag consumed, so a
//! following parse continues from there (pwiz parses an `istream` the same way).
//!
//! Handler semantics follow pwiz's `HandlerWrangler`: a handler sees every start
//! tag inside the element it was given unless it delegates that element to a
//! sub-handler, which then owns the element's whole subtree. End tags must match
//! (`Illegal end tag`). Positions are byte offsets of the tag's `<`.
//!
//! Differences from pwiz, all fail-closed or more permissive only for legal XML:
//! comments may contain `>` (pwiz rejects them), a start tag left open at end of
//! input is an error (pwiz stops silently), attribute syntax is checked strictly,
//! and names, values and text must be UTF-8, or in the single-byte [`Encoding`] the XML
//! declaration names.

use rawbridge_msdata::model::{Error, Result};
use std::io::BufRead;

/// pwiz whitespace set `" \n\r\t"`.
fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\n' | b'\r' | b'\t')
}

fn err(msg: impl Into<String>) -> Error {
    Error::Runtime(msg.into())
}

/// Converts I/O errors to the model's runtime error.
pub(crate) fn io_err(e: std::io::Error) -> Error {
    Error::Runtime(format!("[SAXParser] I/O error: {e}"))
}

/// What bytes that are not UTF-8 mean, from the XML declaration.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Encoding {
    /// Nothing: they are an error.
    #[default]
    Utf8,
    Latin1,
    Windows1252,
}

impl Encoding {
    /// From the first bytes of a document.
    pub fn of(head: &[u8]) -> Encoding {
        let declaration = || {
            let head = head.strip_prefix(b"\xef\xbb\xbf").unwrap_or(head);
            let end = head.windows(2).position(|w| w == b"?>")?;
            let text = std::str::from_utf8(head[..end].strip_prefix(b"<?xml")?).ok()?;
            let (_, rest) = text.split_once("encoding")?;
            let rest = rest.trim_start().strip_prefix('=')?.trim_start();
            let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            let (name, _) = rest[1..].split_once(quote)?;
            Some(name.to_ascii_lowercase())
        };
        match declaration().as_deref() {
            Some("iso-8859-1" | "latin1") => Encoding::Latin1,
            Some("windows-1252" | "cp1252") => Encoding::Windows1252,
            _ => Encoding::Utf8,
        }
    }

    /// Turns `text` into UTF-8. Text that is UTF-8 already stays as it is whatever the document
    /// declares: msconvert and `rawbridge convert` write UTF-8 into an mzXML file that says
    /// ISO-8859-1.
    fn decode(self, text: &mut Vec<u8>) {
        if self == Encoding::Utf8 || std::str::from_utf8(text).is_ok() {
            return;
        }
        let decoded: String = text
            .iter()
            .map(|&b| match (self, b) {
                (Encoding::Windows1252, 0x80..=0x9f) => WINDOWS_1252_80_9F[usize::from(b - 0x80)],
                _ => char::from(b),
            })
            .collect();
        *text = decoded.into_bytes();
    }
}

/// The characters of the bytes 0x80 to 0x9F in windows-1252. The five bytes without a character
/// keep their value, as the WHATWG encoding standard has it.
const WINDOWS_1252_80_9F: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}',
    '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
];

/// A parsed start tag. Attribute values are kept raw and unescaped on access, as
/// pwiz does (an invalid escape is an error only for attributes that are read).
#[derive(Clone, Debug)]
pub(crate) struct Tag {
    pub name: String,
    attrs: Vec<(String, Vec<u8>)>,
    pub empty: bool,
    pub pos: u64,
}

impl Tag {
    fn raw(&self, name: &str) -> Option<&[u8]> {
        // pwiz findAttributeByName returns the first match
        self.attrs
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_slice())
    }

    /// Unescaped value, or `None` if absent. pwiz: `getAttribute` (XMLUnescapeDefault).
    pub fn get(&self, name: &str) -> Result<Option<String>> {
        match self.raw(name) {
            None => Ok(None),
            Some(v) => Ok(Some(to_utf8(unescape_xml(v)?, name)?)),
        }
    }

    /// Unescaped value, or "" if absent (pwiz `getAttribute(attrs, name, string&)`).
    pub fn string(&self, name: &str) -> Result<String> {
        Ok(self.get(name)?.unwrap_or_default())
    }

    /// Raw value without unescaping (pwiz `NoXMLUnescape`).
    pub fn raw_string(&self, name: &str) -> Result<Option<String>> {
        self.raw(name)
            .map(|v| to_utf8(v.to_vec(), name))
            .transpose()
    }

    /// `decode_xml_id(getAttribute(...))`: "" if absent.
    pub fn xml_id(&self, name: &str) -> Result<String> {
        decode_xml_id(&self.string(name)?)
    }

    /// Unsigned integer attribute (pwiz `strtoul`), `default` if absent. Unlike pwiz's
    /// lenient conversion, text that is not an integer is an error (fail closed); an
    /// empty value is 0 as in pwiz.
    pub fn usize_or(&self, name: &str, default: usize, unescape: bool) -> Result<usize> {
        let v = if unescape {
            self.get(name)?
        } else {
            self.raw_string(name)?
        };
        match v {
            None => Ok(default),
            Some(s) => parse_int::<usize>(&s).ok_or_else(|| {
                err(format!(
                    "[SAXParser] attribute {name}=\"{s}\" of <{}> is not an unsigned integer",
                    self.name
                ))
            }),
        }
    }

    /// Signed integer attribute (pwiz `atoi`), 0 if absent; strict as [`Tag::usize_or`].
    pub fn i32_or_zero(&self, name: &str) -> Result<i32> {
        match self.get(name)? {
            None => Ok(0),
            Some(s) => parse_int::<i32>(&s).ok_or_else(|| {
                err(format!(
                    "[SAXParser] attribute {name}=\"{s}\" of <{}> is not an integer",
                    self.name
                ))
            }),
        }
    }
}

fn parse_int<T: std::str::FromStr + Default>(s: &str) -> Option<T> {
    let t = s.trim_matches(|c: char| c.is_ascii_whitespace());
    if t.is_empty() {
        return Some(T::default());
    }
    t.strip_prefix('+').unwrap_or(t).parse::<T>().ok()
}

fn to_utf8(v: Vec<u8>, what: &str) -> Result<String> {
    String::from_utf8(v).map_err(|_| err(format!("[SAXParser] {what}: text is not valid UTF-8")))
}

/// pwiz `unescapeXML`: `&lt; &gt; &amp; &quot; &apos;` and numeric entities 0..127
/// written with at most 3 characters; anything else is an error.
pub(crate) fn unescape_xml(s: &[u8]) -> Result<Vec<u8>> {
    if !s.contains(&b'&') {
        return Ok(s.to_vec());
    }
    let invalid = || err("[SAXParser::unescapeXML] Invalid escape sequence.");
    let mut out = Vec::with_capacity(s.len());
    let end = s.len();
    let mut i = 0;
    while i < end {
        if s[i] != b'&' {
            out.push(s[i]);
            i += 1;
            continue;
        }
        if i + 3 >= end {
            return Err(err(format!(
                "[SAXParser::unescapeXML] Invalid escape sequence \"{}\".",
                String::from_utf8_lossy(s)
            )));
        }
        let rest = &s[i + 1..];
        let (ch, adjust) = if rest.starts_with(b"lt;") {
            (b'<', 3)
        } else if rest.starts_with(b"gt;") {
            (b'>', 3)
        } else if i + 4 < end && rest.starts_with(b"amp;") {
            (b'&', 4)
        } else if i + 5 < end && rest.starts_with(b"quot;") {
            (b'"', 5)
        } else if i + 5 < end && rest.starts_with(b"apos;") {
            (b'\'', 5)
        } else if rest[0] == b'#' {
            let mut j = i + 3;
            while s[j] != b';' {
                j += 1;
                if j >= i + 6 || j >= end {
                    return Err(invalid());
                }
            }
            let (digits, base) = if s[i + 2] == b'x' {
                (&s[i + 3..j], 16)
            } else {
                (&s[i + 2..j], 10)
            };
            // strtol: leading digits, success if at least one was read
            let mut value: i64 = 0;
            let mut n = 0;
            for &d in digits {
                let v = match (d as char).to_digit(base) {
                    Some(v) => v as i64,
                    None => break,
                };
                value = value * base as i64 + v;
                n += 1;
            }
            if n == 0 || !(0..=127).contains(&value) {
                return Err(invalid());
            }
            (value as u8, j - i)
        } else {
            return Err(invalid());
        };
        out.push(ch);
        i += adjust + 1;
    }
    Ok(out)
}

/// pwiz `decode_xml_id`: replaces leading-found `_x00HH_` escapes, stopping at the
/// first `_x00` that is not a valid escape.
pub(crate) fn decode_xml_id(s: &str) -> Result<String> {
    if !s.contains("_x00") {
        return Ok(s.to_string());
    }
    let mut b = s.as_bytes().to_vec();
    let mut i = 0;
    while i < b.len() {
        let Some(found) = b.windows(4).position(|w| w == b"_x00") else {
            break;
        };
        if found + 6 < b.len()
            && b[found + 4].is_ascii_alphanumeric()
            && b[found + 5].is_ascii_alphanumeric()
            && b[found + 6] == b'_'
        {
            // istringstream >> std::hex: leading hex digits, 0 if none
            let mut value: u32 = 0;
            for &d in &b[found + 4..found + 6] {
                match (d as char).to_digit(16) {
                    Some(v) => value = value * 16 + v,
                    None => break,
                }
            }
            b.splice(found..found + 7, [value as u8]);
        } else {
            break;
        }
        i += 1;
    }
    to_utf8(b, "decoded XML id")
}

/// pwiz `xml_root_element(fileheader)`: the root element name in the first bytes of a
/// file. The header is cut at the first NUL and non-ASCII bytes are dropped, as pwiz
/// does, then matched like `(?:<\?xml.*?>)?.*?<([^?!]\S+?)[\s>]`.
pub fn xml_root_element(head: &[u8]) -> Option<String> {
    let head = &head[..head.len().min(512)];
    let cut = head.iter().position(|&b| b == 0).unwrap_or(head.len());
    let s: Vec<u8> = head[..cut].iter().copied().filter(|&b| b < 0x80).collect();
    let space = |b: u8| matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r');
    for i in 0..s.len() {
        if s[i] != b'<' || i + 2 >= s.len() {
            continue;
        }
        if s[i + 1] == b'?' || s[i + 1] == b'!' || space(s[i + 2]) {
            continue;
        }
        // lazy \S+? then [\s>]: stop at the first whitespace or '>' after at least one char
        let mut m = i + 3;
        while m < s.len() && !(space(s[m]) || s[m] == b'>') {
            m += 1;
        }
        if m < s.len() {
            return Some(String::from_utf8_lossy(&s[i + 1..m]).into_owned());
        }
    }
    None
}

/// Parser events.
pub(crate) enum Event {
    Start(Tag),
    End(String, u64),
    Text(Vec<u8>, u64),
    Eof,
}

/// Pull tokenizer over a buffered byte stream, tracking byte offsets.
pub(crate) struct XmlReader<R: BufRead> {
    r: R,
    pos: u64,
    buf: Vec<u8>,
    /// Offset of a `<` already consumed whose tag is still to be read.
    pending_tag: Option<u64>,
    /// Whether the current handler wants character data; when false, text is
    /// skipped without being copied (most of an mzML file is base64 text).
    want_text: bool,
    encoding: Encoding,
}

impl<R: BufRead> XmlReader<R> {
    /// `start` is the byte offset of the reader's first byte.
    pub fn new(r: R, start: u64, encoding: Encoding) -> Self {
        XmlReader {
            r,
            pos: start,
            buf: Vec::with_capacity(1 << 12),
            pending_tag: None,
            want_text: true,
            encoding,
        }
    }

    fn read_until(&mut self, delim: u8, out: &mut Vec<u8>) -> Result<bool> {
        let n = self.r.read_until(delim, out).map_err(io_err)?;
        self.pos += n as u64;
        Ok(n > 0 && out.last() == Some(&delim))
    }

    /// Appends through `terminator` (inclusive); false at end of input.
    fn read_through(&mut self, terminator: &[u8], out: &mut Vec<u8>) -> Result<bool> {
        let last = *terminator.last().expect("non-empty terminator");
        loop {
            if !self.read_until(last, out)? {
                return Ok(false);
            }
            if out.ends_with(terminator) {
                return Ok(true);
            }
        }
    }

    /// Next event.
    pub fn next(&mut self) -> Result<Event> {
        loop {
            if let Some(tag_pos) = self.pending_tag.take() {
                if let Some(e) = self.read_tag(tag_pos)? {
                    return Ok(e);
                }
                continue;
            }
            if !self.want_text {
                if !self.skip_until_lt()? {
                    return Ok(Event::Eof);
                }
                self.pending_tag = Some(self.pos - 1);
                continue;
            }
            // text up to the next tag
            let text_start = self.pos;
            let mut text = std::mem::take(&mut self.buf);
            text.clear();
            let found = self.read_until(b'<', &mut text)?;
            if !found {
                // pwiz drops trailing text at end of input
                self.buf = text;
                return Ok(Event::Eof);
            }
            text.pop();
            self.pending_tag = Some(self.pos - 1);
            let lead = text.iter().take_while(|&&b| is_ws(b)).count();
            let trail = text[lead..].iter().rev().take_while(|&&b| is_ws(b)).count();
            let event = (text.len() > lead + trail).then(|| {
                let mut shown = text[lead..text.len() - trail].to_vec();
                self.encoding.decode(&mut shown);
                Event::Text(shown, text_start + lead as u64)
            });
            self.buf = text;
            if let Some(e) = event {
                return Ok(e);
            }
        }
    }

    /// Consumes input through the next `<` without copying; false at end of input.
    fn skip_until_lt(&mut self) -> Result<bool> {
        loop {
            let (found, n) = {
                let b = self.r.fill_buf().map_err(io_err)?;
                if b.is_empty() {
                    return Ok(false);
                }
                match b.iter().position(|&c| c == b'<') {
                    Some(i) => (true, i + 1),
                    None => (false, b.len()),
                }
            };
            self.r.consume(n);
            self.pos += n as u64;
            if found {
                return Ok(true);
            }
        }
    }

    /// Reads the tag after a consumed `<`. `None` for comments, PIs and DOCTYPE.
    fn read_tag(&mut self, pos: u64) -> Result<Option<Event>> {
        let mut t = std::mem::take(&mut self.buf);
        t.clear();
        let unterminated = || {
            err(format!(
                "[SAXParser::parse()] Unterminated tag at offset {pos}."
            ))
        };
        // peek enough to classify
        let first = {
            let b = self.r.fill_buf().map_err(io_err)?;
            b.first().copied()
        };
        let result = match first {
            None => Err(unterminated()),
            Some(b'!') => {
                // comment, CDATA or DOCTYPE
                if !self.read_until(b'>', &mut t)? {
                    Err(unterminated())
                } else if t.starts_with(b"!--") {
                    if !t.ends_with(b"-->") && !self.read_through(b"-->", &mut t)? {
                        Err(unterminated())
                    } else {
                        Ok(None)
                    }
                } else if t.starts_with(b"![CDATA[") {
                    if !t.ends_with(b"]]>") && !self.read_through(b"]]>", &mut t)? {
                        Err(unterminated())
                    } else {
                        let mut shown = t[8..t.len() - 3].to_vec();
                        self.encoding.decode(&mut shown);
                        Ok(Some(Event::Text(shown, pos)))
                    }
                } else if t.starts_with(b"!DOCTYPE") {
                    // internal subset: read through the closing "]>"
                    if t.contains(&b'[')
                        && !t.ends_with(b"]>")
                        && !self.read_through(b"]>", &mut t)?
                    {
                        Err(unterminated())
                    } else {
                        Ok(None)
                    }
                } else {
                    Err(err(format!(
                        "[SAXParser::parse()] Illegal comment \"{}\" at offset {pos}.",
                        String::from_utf8_lossy(&t[..t.len() - 1])
                    )))
                }
            }
            Some(b'?') => {
                if self.read_through(b"?>", &mut t)? {
                    Ok(None)
                } else {
                    Err(unterminated())
                }
            }
            Some(_) => self.read_element_tag(pos, &mut t),
        };
        self.buf = t;
        result
    }

    fn read_element_tag(&mut self, pos: u64, t: &mut Vec<u8>) -> Result<Option<Event>> {
        // read to '>' outside quotes
        let mut quote: Option<u8> = None;
        let mut scanned = 0;
        loop {
            if !self.read_until(b'>', t)? {
                return Err(err(format!(
                    "[SAXParser::parse()] Unterminated tag at offset {pos}."
                )));
            }
            for &b in &t[scanned..t.len() - 1] {
                match quote {
                    Some(q) if b == q => quote = None,
                    None if b == b'"' || b == b'\'' => quote = Some(b),
                    _ => {}
                }
            }
            if quote.is_none() {
                break;
            }
            scanned = t.len();
        }
        t.pop(); // '>'
        while t.last().is_some_and(|&b| is_ws(b)) {
            t.pop();
        }
        self.encoding.decode(t);
        if t.is_empty() {
            return Err(err(format!(
                "[SAXParser::parse()] Empty tag at offset {pos}."
            )));
        }
        if t[0] == b'/' {
            let name = to_utf8(t[1..].to_vec(), "end tag")?;
            return Ok(Some(Event::End(name, pos)));
        }
        let empty = t.last() == Some(&b'/');
        let body: &[u8] = if empty { &t[..t.len() - 1] } else { &t[..] };
        let name_end = body
            .iter()
            .position(|&b| is_ws(b) || b == b'/')
            .unwrap_or(body.len());
        let name = to_utf8(body[..name_end].to_vec(), "element name")?;
        let attrs = parse_attributes(&body[name_end..], &name, pos)?;
        Ok(Some(Event::Start(Tag {
            name,
            attrs,
            empty,
            pos,
        })))
    }
}

fn parse_attributes(s: &[u8], element: &str, pos: u64) -> Result<Vec<(String, Vec<u8>)>> {
    let bad = || {
        err(format!(
            "[SAXParser::parseAttribute()] Malformed attributes in <{element}> at offset {pos}: {}",
            String::from_utf8_lossy(s)
        ))
    };
    let mut attrs = Vec::new();
    let mut i = 0;
    loop {
        while i < s.len() && is_ws(s[i]) {
            i += 1;
        }
        if i >= s.len() {
            return Ok(attrs);
        }
        let name_start = i;
        while i < s.len() && s[i] != b'=' && !is_ws(s[i]) {
            i += 1;
        }
        let name = to_utf8(s[name_start..i].to_vec(), "attribute name")?;
        while i < s.len() && is_ws(s[i]) {
            i += 1;
        }
        if name.is_empty() || i >= s.len() || s[i] != b'=' {
            return Err(bad());
        }
        i += 1;
        while i < s.len() && is_ws(s[i]) {
            i += 1;
        }
        if i >= s.len() || (s[i] != b'"' && s[i] != b'\'') {
            return Err(bad());
        }
        let q = s[i];
        i += 1;
        let v_start = i;
        while i < s.len() && s[i] != q {
            i += 1;
        }
        if i >= s.len() {
            return Err(bad());
        }
        attrs.push((name, s[v_start..i].to_vec()));
        i += 1;
        if i < s.len() && !is_ws(s[i]) {
            return Err(bad());
        }
    }
}

/// What a handler did with a start tag (pwiz `Handler::Status`).
pub(crate) enum Status {
    /// The element is handled here; its children come to this handler too.
    Ok,
    /// The element and its subtree were handled by a delegate (pwiz `Status::Delegate`).
    Delegated,
    /// Stop parsing (pwiz `Status::Done`).
    Done,
}

/// pwiz `SAXParser::Handler`.
pub(crate) trait Handler<R: BufRead> {
    fn start(&mut self, x: &mut XmlReader<R>, tag: &Tag) -> Result<Status>;
    /// pwiz `parseCharacters`.
    fn parse_characters(&self) -> bool {
        false
    }
    fn characters(&mut self, _text: &[u8], _pos: u64) -> Result<Status> {
        Ok(Status::Ok)
    }
}

/// Outcome of running a handler over a subtree.
#[derive(PartialEq, Eq)]
pub(crate) enum Flow {
    Continue,
    Done,
}

/// pwiz `SAXParser::parse(is, handler)`: run `handler` as the root handler from the
/// reader's position. True if a handler asked to stop (`Status::Done`).
pub(crate) fn parse<R: BufRead, H: Handler<R>>(
    x: &mut XmlReader<R>,
    handler: &mut H,
) -> Result<()> {
    run(x, handler, None).map(|_| ())
}

/// Delegate `tag`'s element to `sub` (pwiz `Status::Delegate`).
pub(crate) fn delegate<R: BufRead, H: Handler<R>>(
    x: &mut XmlReader<R>,
    sub: &mut H,
    tag: &Tag,
) -> Result<Status> {
    Ok(match run(x, sub, Some(tag))? {
        Flow::Done => Status::Done,
        Flow::Continue => Status::Delegated,
    })
}

fn run<R: BufRead, H: Handler<R>>(
    x: &mut XmlReader<R>,
    h: &mut H,
    first: Option<&Tag>,
) -> Result<Flow> {
    let mut names: Vec<String> = Vec::new();
    let mut owned;
    let mut next_tag = first;
    loop {
        x.want_text = h.parse_characters();
        let tag: &Tag = match next_tag.take() {
            Some(t) => t,
            None => match x.next()? {
                Event::Eof => {
                    if names.is_empty() {
                        return Ok(Flow::Done);
                    }
                    return Err(err(format!(
                        "[SAXParser::parse()] Unexpected end of input inside <{}>.",
                        names.last().expect("non-empty")
                    )));
                }
                Event::Text(t, pos) => {
                    if h.parse_characters()
                        && let Status::Done = h.characters(&t, pos)?
                    {
                        return Ok(Flow::Done);
                    }
                    continue;
                }
                Event::End(name, pos) => {
                    if names.last() != Some(&name) {
                        return Err(err(format!(
                            "[SAXParser::ParserWrangler::elementEnd()] Illegal end tag \"{name}\" at offset {pos}."
                        )));
                    }
                    names.pop();
                    if names.is_empty() {
                        return Ok(Flow::Continue);
                    }
                    continue;
                }
                Event::Start(t) => {
                    owned = t;
                    &owned
                }
            },
        };
        match h.start(x, tag)? {
            Status::Done => return Ok(Flow::Done),
            Status::Delegated => {}
            Status::Ok => {
                if !tag.empty {
                    names.push(tag.name.clone());
                } else if names.is_empty() {
                    // a self-closing element opened and closed this handler's subtree
                    return Ok(Flow::Continue);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_element() {
        for (head, want) in [
            (
                "<?xml version=\"1.0\"?>\n<mzXML xmlns=\"x\">",
                Some("mzXML"),
            ),
            ("<msRun>", Some("msRun")),
            ("<!-- c --><indexedmzML>", Some("indexedmzML")),
            ("BEGIN IONS", None),
        ] {
            assert_eq!(xml_root_element(head.as_bytes()).as_deref(), want, "{head}");
        }
        // only the first 512 bytes count
        let after = |n: usize| format!("{}<mzML>", " ".repeat(n));
        assert_eq!(
            xml_root_element(after(506).as_bytes()).as_deref(),
            Some("mzML")
        );
        assert_eq!(xml_root_element(after(507).as_bytes()), None);
    }
}
