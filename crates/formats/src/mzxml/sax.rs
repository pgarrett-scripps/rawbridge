// Ported from ProteoWizard pwiz/utility/minimxml/SAXParser.cpp and SAXParser.hpp at ed8dc8a
// (Apache-2.0). See NOTICE. The tokenizer is adapted from the msconvert-rs mzML reader's port
// of the same file (crates/formats/src/mzml/read/sax.rs on clone/s1-mzml-read).

//! Pull-style XML events with pwiz `SAXParser` semantics, plus the random-access byte
//! source the mzXML reader parses from.
//!
//! pwiz parses from an `istream` position: text up to the next `<` (trimmed of `" \n\r\t"`)
//! is a characters event, a tag is read up to the `>` outside quotes, a self-closing tag
//! gives a start then an end event, and the parse stops when a handler returns `Done` or
//! when the root handler's outermost element closes. [`Walker`] reproduces that: it checks
//! that end tags match (`Illegal end tag`) and reports [`Ev::Finished`] once the first
//! element it saw has closed. Positions are byte offsets of a tag's `<`.
//!
//! Differences from pwiz, all fail-closed: attribute syntax is checked strictly, a tag left
//! open at end of input is an error, and names and values must be UTF-8.

use rawbridge_msdata::io::{Error, Result};
use std::io::{BufRead, BufReader, Read};
use std::sync::Arc;

fn err(msg: impl Into<String>) -> Error {
    Error::Malformed(msg.into())
}

/// pwiz whitespace set `" \n\r\t"`.
fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\n' | b'\r' | b'\t')
}

// ---------------------------------------------------------------------------
// byte source
// ---------------------------------------------------------------------------

/// The (decompressed) bytes of an mzXML document, readable at any offset.
///
/// pwiz reads inputs through `random_access_compressed_ifstream`, so offsets always refer to
/// the uncompressed text. A gzip input is decompressed into memory here.
#[derive(Debug)]
pub enum Source {
    /// A plain file, read with positioned reads.
    File(std::fs::File, u64),
    /// In-memory bytes (gzip input, or a document built in memory).
    Memory(Arc<[u8]>),
}

impl Source {
    /// Opens `path`; gzip content (magic `1f 8b`) is decompressed into memory.
    pub fn open(path: &str) -> Result<Source> {
        let mut f = std::fs::File::open(path).map_err(|e| {
            Error::Io(std::io::Error::new(
                e.kind(),
                format!("[Reader_mzXML::read] Unable to open file {path} ({e})"),
            ))
        })?;
        let mut magic = [0u8; 2];
        let n = read_full(&mut f, &mut magic)?;
        if n == 2 && magic == [0x1f, 0x8b] {
            let f = std::fs::File::open(path)?;
            let mut out = Vec::new();
            flate2::read::MultiGzDecoder::new(f).read_to_end(&mut out)?;
            return Ok(Source::Memory(out.into()));
        }
        let len = f.metadata()?.len();
        Ok(Source::File(f, len))
    }

    /// A source over bytes in memory.
    pub fn from_bytes(bytes: impl Into<Arc<[u8]>>) -> Source {
        Source::Memory(bytes.into())
    }

    /// Length in bytes.
    pub fn len(&self) -> u64 {
        match self {
            Source::File(_, n) => *n,
            Source::Memory(b) => b.len() as u64,
        }
    }

    /// True iff the document is empty.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Reads up to `buf.len()` bytes at `offset`.
    pub fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize> {
        match self {
            Source::Memory(b) => {
                if offset >= b.len() as u64 {
                    return Ok(0);
                }
                let start = offset as usize;
                let n = buf.len().min(b.len() - start);
                buf[..n].copy_from_slice(&b[start..start + n]);
                Ok(n)
            }
            Source::File(f, _) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::FileExt;
                    Ok(f.read_at(buf, offset)?)
                }
                #[cfg(windows)]
                {
                    use std::os::windows::fs::FileExt;
                    Ok(f.seek_read(buf, offset)?)
                }
            }
        }
    }

    /// A buffered reader positioned at `offset`.
    pub(crate) fn reader_at(&self, offset: u64, capacity: usize) -> BufReader<At<'_>> {
        BufReader::with_capacity(
            capacity,
            At {
                src: self,
                pos: offset,
            },
        )
    }
}

fn read_full(f: &mut std::fs::File, buf: &mut [u8]) -> Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        let k = f.read(&mut buf[n..])?;
        if k == 0 {
            break;
        }
        n += k;
    }
    Ok(n)
}

/// Sequential reader over a [`Source`] from an offset.
pub(crate) struct At<'a> {
    src: &'a Source,
    pos: u64,
}

impl Read for At<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self
            .src
            .read_at(self.pos, buf)
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        self.pos += n as u64;
        Ok(n)
    }
}

// ---------------------------------------------------------------------------
// tags and escapes
// ---------------------------------------------------------------------------

/// A parsed start tag. Attribute values are kept raw and unescaped on access, as pwiz does.
#[derive(Clone, Debug)]
pub(crate) struct Tag {
    pub name: String,
    attrs: Vec<(String, Vec<u8>)>,
    pub empty: bool,
    pub pos: u64,
}

impl Tag {
    /// Unescaped value, or `None` if absent (pwiz `findValueByName`, XMLUnescapeDefault).
    pub fn get(&self, name: &str) -> Result<Option<String>> {
        match self.attrs.iter().find(|(n, _)| n == name) {
            None => Ok(None),
            Some((_, v)) => Ok(Some(to_utf8(unescape_xml(v)?, name)?)),
        }
    }

    /// pwiz `getAttribute(attributes, name, string&)`: "" if absent.
    pub fn string(&self, name: &str) -> Result<String> {
        Ok(self.get(name)?.unwrap_or_default())
    }

    /// pwiz `getAttribute(attributes, name, double&)`: `strtod` prefix value, 0 if absent.
    pub fn f64(&self, name: &str) -> Result<f64> {
        Ok(match self.get(name)? {
            None => 0.0,
            Some(s) => rawbridge_msdata::model::lexical::strtod(&s).0,
        })
    }

    /// pwiz `getAttribute(attributes, name, unsigned int&)`: `strtoul` prefix value, 0 if
    /// absent or not a number.
    pub fn u32(&self, name: &str) -> Result<u32> {
        Ok(match self.get(name)? {
            None => 0,
            Some(s) => {
                let t = s.trim_start_matches(|c: char| c.is_ascii_whitespace());
                let t = t.strip_prefix('+').unwrap_or(t);
                let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
                // strtoul saturates; the value is then narrowed to unsigned int
                digits
                    .parse::<u64>()
                    .map(|v| v as u32)
                    .unwrap_or(if digits.is_empty() { 0 } else { u32::MAX })
            }
        })
    }
}

fn to_utf8(v: Vec<u8>, what: &str) -> Result<String> {
    String::from_utf8(v).map_err(|_| err(format!("[SAXParser] {what}: text is not valid UTF-8")))
}

/// Text as UTF-8 (characters events are passed raw, as pwiz's handlers here ask).
pub(crate) fn text_utf8(v: &[u8]) -> Result<&str> {
    std::str::from_utf8(v).map_err(|_| err("[SAXParser] text is not valid UTF-8"))
}

/// pwiz `unescapeXML`: `&lt; &gt; &amp; &quot; &apos;` and numeric entities 0..127.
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
            return Err(invalid());
        }
        let rest = &s[i + 1..];
        let (ch, adjust) = if rest.starts_with(b"lt;") {
            (b'<', 3)
        } else if rest.starts_with(b"gt;") {
            (b'>', 3)
        } else if rest.starts_with(b"amp;") {
            (b'&', 4)
        } else if rest.starts_with(b"quot;") {
            (b'"', 5)
        } else if rest.starts_with(b"apos;") {
            (b'\'', 5)
        } else if rest[0] == b'#' {
            let Some(semi) = rest.iter().take(6).position(|&b| b == b';') else {
                return Err(invalid());
            };
            let body = &rest[1..semi];
            let (digits, base) = match body.first() {
                Some(b'x') => (&body[1..], 16),
                _ => (body, 10),
            };
            let s = std::str::from_utf8(digits).map_err(|_| invalid())?;
            let value = u32::from_str_radix(s, base).map_err(|_| invalid())?;
            if value > 127 {
                return Err(invalid());
            }
            (value as u8, semi)
        } else {
            return Err(invalid());
        };
        out.push(ch);
        i += adjust + 1;
    }
    Ok(out)
}

/// pwiz `xml_root_element(fileheader)`: the root element name in the first bytes of a file.
/// The header is cut at the first NUL and non-ASCII bytes are dropped, as pwiz does, then
/// matched like `(?:<\?xml.*?>)?.*?<([^?!]\S+?)[\s>]`.
pub fn xml_root_element(head: &[u8]) -> Option<String> {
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

// ---------------------------------------------------------------------------
// tokenizer
// ---------------------------------------------------------------------------

enum Token {
    Start(Tag),
    End(String, u64),
    Text(Vec<u8>),
    Eof,
}

struct Tokenizer<R: BufRead> {
    r: R,
    pos: u64,
    pending_tag: Option<u64>,
}

impl<R: BufRead> Tokenizer<R> {
    fn read_until(&mut self, delim: u8, out: &mut Vec<u8>) -> Result<bool> {
        let n = self.r.read_until(delim, out)?;
        self.pos += n as u64;
        Ok(n > 0 && out.last() == Some(&delim))
    }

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

    fn next(&mut self) -> Result<Token> {
        loop {
            if let Some(tag_pos) = self.pending_tag.take() {
                if let Some(t) = self.read_tag(tag_pos)? {
                    return Ok(t);
                }
                continue;
            }
            let mut text = Vec::new();
            if !self.read_until(b'<', &mut text)? {
                return Ok(Token::Eof); // pwiz drops trailing text at end of input
            }
            text.pop();
            self.pending_tag = Some(self.pos - 1);
            let lead = text.iter().take_while(|&&b| is_ws(b)).count();
            let trail = text[lead..].iter().rev().take_while(|&&b| is_ws(b)).count();
            if text.len() > lead + trail {
                let t = text[lead..text.len() - trail].to_vec();
                return Ok(Token::Text(t));
            }
        }
    }

    fn read_tag(&mut self, pos: u64) -> Result<Option<Token>> {
        let unterminated = || {
            err(format!(
                "[SAXParser::parse()] Unterminated tag at offset {pos}."
            ))
        };
        let mut t = Vec::new();
        let first = self.r.fill_buf()?.first().copied();
        match first {
            None => Err(unterminated()),
            Some(b'!') => {
                if !self.read_until(b'>', &mut t)? {
                    return Err(unterminated());
                }
                if t.starts_with(b"!--") {
                    if !t.ends_with(b"-->") && !self.read_through(b"-->", &mut t)? {
                        return Err(unterminated());
                    }
                    Ok(None)
                } else if t.starts_with(b"![CDATA[") {
                    if !t.ends_with(b"]]>") && !self.read_through(b"]]>", &mut t)? {
                        return Err(unterminated());
                    }
                    Ok(Some(Token::Text(t[8..t.len() - 3].to_vec())))
                } else if t.starts_with(b"!DOCTYPE") {
                    if t.contains(&b'[')
                        && !t.ends_with(b"]>")
                        && !self.read_through(b"]>", &mut t)?
                    {
                        return Err(unterminated());
                    }
                    Ok(None)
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
            Some(_) => self.read_element_tag(pos, t).map(Some),
        }
    }

    fn read_element_tag(&mut self, pos: u64, mut t: Vec<u8>) -> Result<Token> {
        // read to '>' outside quotes
        let mut quote: Option<u8> = None;
        let mut scanned = 0;
        loop {
            if !self.read_until(b'>', &mut t)? {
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
        if t.is_empty() {
            return Err(err(format!(
                "[SAXParser::parse()] Empty tag at offset {pos}."
            )));
        }
        if t[0] == b'/' {
            let name = to_utf8(t[1..].to_vec(), "end tag")?;
            return Ok(Token::End(name, pos));
        }
        let empty = t.last() == Some(&b'/');
        let body: &[u8] = if empty { &t[..t.len() - 1] } else { &t[..] };
        let name_end = body
            .iter()
            .position(|&b| is_ws(b) || b == b'/')
            .unwrap_or(body.len());
        let name = to_utf8(body[..name_end].to_vec(), "element name")?;
        let attrs = parse_attributes(&body[name_end..], &name, pos)?;
        Ok(Token::Start(Tag {
            name,
            attrs,
            empty,
            pos,
        }))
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

// ---------------------------------------------------------------------------
// walker: pwiz HandlerWrangler element bookkeeping
// ---------------------------------------------------------------------------

/// Events delivered to the ported handlers.
pub(crate) enum Ev {
    /// pwiz `startElement`.
    Start(Tag),
    /// pwiz `endElement` (also sent right after the start of a self-closing element).
    End(String),
    /// pwiz `characters` (trimmed, not unescaped).
    Text(Vec<u8>),
    /// The parse is over: the first element closed, or end of input.
    Finished,
}

/// pwiz `SAXParser::parse` from an offset, as an event stream.
pub(crate) struct Walker<'a> {
    tok: Tokenizer<BufReader<At<'a>>>,
    names: Vec<String>,
    pending_end: Option<String>,
    finished: bool,
}

impl<'a> Walker<'a> {
    /// Starts parsing `src` at byte `offset`, reading `capacity` bytes at a time.
    pub fn new(src: &'a Source, offset: u64, capacity: usize) -> Self {
        Walker {
            tok: Tokenizer {
                r: src.reader_at(offset, capacity),
                pos: offset,
                pending_tag: None,
            },
            names: Vec::new(),
            pending_end: None,
            finished: false,
        }
    }

    /// Current element depth (open elements).
    pub fn depth(&self) -> usize {
        self.names.len()
    }

    fn close(&mut self, name: String) -> Ev {
        if self.names.is_empty() {
            // the root handler's names are exhausted: pwiz returns Status::Done
            self.finished = true;
        }
        Ev::End(name)
    }

    /// Next event.
    pub fn next(&mut self) -> Result<Ev> {
        if let Some(name) = self.pending_end.take() {
            return Ok(self.close(name));
        }
        if self.finished {
            return Ok(Ev::Finished);
        }
        match self.tok.next()? {
            Token::Eof => {
                self.finished = true;
                Ok(Ev::Finished)
            }
            Token::Text(t) => Ok(Ev::Text(t)),
            Token::Start(tag) => {
                if tag.empty {
                    self.pending_end = Some(tag.name.clone());
                } else {
                    self.names.push(tag.name.clone());
                }
                Ok(Ev::Start(tag))
            }
            Token::End(name, pos) => {
                if self.names.last() != Some(&name) {
                    return Err(err(format!(
                        "[SAXParser::ParserWrangler::elementEnd()] Illegal end tag \"{name}\" at offset {pos}."
                    )));
                }
                self.names.pop();
                Ok(self.close(name))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walker_events_and_root_close() {
        let src = Source::from_bytes(
            b"<?xml version=\"1.0\"?>\n<a x=\"1&amp;2\">\n <b/> text <c>t</c></a><d/>".to_vec(),
        );
        let mut w = Walker::new(&src, 0, 16);
        let mut seen = Vec::new();
        loop {
            match w.next().unwrap() {
                Ev::Start(t) => seen.push(format!("<{}:{}", t.name, t.pos)),
                Ev::End(n) => seen.push(format!("</{n}")),
                Ev::Text(t) => seen.push(String::from_utf8(t).unwrap()),
                Ev::Finished => break,
            }
        }
        assert_eq!(
            seen,
            ["<a:22", "<b:39", "</b", "text", "<c:49", "t", "</c", "</a"]
        );
        let mut w = Walker::new(&src, 0, 16);
        match w.next().unwrap() {
            Ev::Start(t) => assert_eq!(t.string("x").unwrap(), "1&2"),
            _ => panic!(),
        }
    }

    #[test]
    fn illegal_end_tag() {
        let src = Source::from_bytes(b"<a><b></a>".to_vec());
        let mut w = Walker::new(&src, 0, 16);
        assert!(matches!(w.next().unwrap(), Ev::Start(_)));
        assert!(matches!(w.next().unwrap(), Ev::Start(_)));
        assert!(w.next().is_err());
    }

    #[test]
    fn root_element() {
        assert_eq!(
            xml_root_element(b"<?xml version=\"1.0\"?>\n<mzXML xmlns=\"x\">").as_deref(),
            Some("mzXML")
        );
        assert_eq!(xml_root_element(b"<msRun>").as_deref(), Some("msRun"));
        assert_eq!(xml_root_element(b"BEGIN IONS"), None);
    }
}
