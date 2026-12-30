// Ported from ProteoWizard pwiz/utility/minimxml/SAXParser.cpp and SAXParser.hpp at ed8dc8a
// (Apache-2.0). See NOTICE.

//! Pull-style events over the mzML reader's tokenizer (`XmlReader`), plus the random-access
//! byte source the mzXML reader parses from.
//!
//! pwiz parses from an `istream` position and stops when a handler returns `Done` or when the
//! root handler's outermost element closes. `Walker` reproduces that: it checks that end tags
//! match (`Illegal end tag`) and reports `Ev::Finished` once the first element it saw has
//! closed. Positions are byte offsets of a tag's `<`.

use crate::mzml::read::io_error;
use crate::mzml::read::sax::{self, Encoding, Event, XmlReader};
use rawbridge_msdata::io::{Error, Result};
use std::io::{BufReader, Read};
use std::sync::Arc;

fn err(msg: impl Into<String>) -> Error {
    Error::Malformed(msg.into())
}

// ---------------------------------------------------------------------------
// byte source
// ---------------------------------------------------------------------------

/// The (decompressed) bytes of an mzXML document, readable at any offset.
///
/// pwiz reads inputs through `random_access_compressed_ifstream`, so offsets always refer to
/// the uncompressed text. A gzip input is decompressed into memory here.
#[derive(Debug)]
pub struct Source {
    data: Data,
    encoding: Encoding,
}

#[derive(Debug)]
enum Data {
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
            return Ok(Source::from_bytes(out));
        }
        let len = f.metadata()?.len();
        let mut source = Source {
            data: Data::File(f, len),
            encoding: Encoding::Utf8,
        };
        let mut head = [0; 512];
        let n = source.read_at(0, &mut head)?;
        source.encoding = Encoding::of(&head[..n]);
        Ok(source)
    }

    /// A source over bytes in memory.
    pub fn from_bytes(bytes: impl Into<Arc<[u8]>>) -> Source {
        let bytes = bytes.into();
        Source {
            encoding: Encoding::of(&bytes[..bytes.len().min(512)]),
            data: Data::Memory(bytes),
        }
    }

    /// Length in bytes.
    pub fn len(&self) -> u64 {
        match &self.data {
            Data::File(_, n) => *n,
            Data::Memory(b) => b.len() as u64,
        }
    }

    /// True iff the document is empty.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Reads up to `buf.len()` bytes at `offset`.
    pub fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize> {
        match &self.data {
            Data::Memory(b) => {
                if offset >= b.len() as u64 {
                    return Ok(0);
                }
                let start = offset as usize;
                let n = buf.len().min(b.len() - start);
                buf[..n].copy_from_slice(&b[start..start + n]);
                Ok(n)
            }
            Data::File(f, _) => {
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
// tags
// ---------------------------------------------------------------------------

/// A start tag, with pwiz's lenient attribute conversions and this reader's error type.
#[derive(Clone, Debug)]
pub(crate) struct Tag(sax::Tag);

impl std::ops::Deref for Tag {
    type Target = sax::Tag;
    fn deref(&self) -> &sax::Tag {
        &self.0
    }
}

impl Tag {
    /// Unescaped value, or `None` if absent (pwiz `findValueByName`, XMLUnescapeDefault).
    pub fn get(&self, name: &str) -> Result<Option<String>> {
        self.0.get(name).map_err(io_error)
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

/// Text as UTF-8 (characters events are passed raw, as pwiz's handlers here ask).
pub(crate) fn text_utf8(v: &[u8]) -> Result<&str> {
    std::str::from_utf8(v).map_err(|_| err("[SAXParser] text is not valid UTF-8"))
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
    tok: XmlReader<BufReader<At<'a>>>,
    names: Vec<String>,
    pending_end: Option<String>,
    finished: bool,
}

impl<'a> Walker<'a> {
    /// Starts parsing `src` at byte `offset`, reading `capacity` bytes at a time.
    pub fn new(src: &'a Source, offset: u64, capacity: usize) -> Self {
        Walker {
            tok: XmlReader::new(src.reader_at(offset, capacity), offset, src.encoding),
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
        match self.tok.next().map_err(io_error)? {
            Event::Eof => {
                self.finished = true;
                Ok(Ev::Finished)
            }
            Event::Text(t, _) => Ok(Ev::Text(t)),
            Event::Start(tag) => {
                if tag.empty {
                    self.pending_end = Some(tag.name.clone());
                } else {
                    self.names.push(tag.name.clone());
                }
                Ok(Ev::Start(Tag(tag)))
            }
            Event::End(name, pos) => {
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
}
