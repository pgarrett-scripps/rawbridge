// Ported from ProteoWizard pwiz/data/msdata/Index_mzML.cpp and Index_mzML.hpp at ed8dc8a (Apache-2.0). See NOTICE.

//! Spectrum and chromatogram offsets: pwiz `Index_mzML`.
//!
//! [`Index::read_or_build`] reads `<indexList>` through `<indexListOffset>` in the
//! last 512 bytes, as pwiz does, and falls back to scanning the file for
//! `<spectrum>` and `<chromatogram>` start tags when that fails.
//! [`Index::scan`] is the scan alone (pwiz `recreate()` after a bad offset).

use crate::mzml::read::sax::{Handler, Status, Tag, XmlReader, delegate, parse};
use crate::mzml::read::source::Source;
use rawbridge_msdata::model::{ChromatogramIdentity, Error, IndexList, Result, SpectrumIdentity};
use std::collections::HashMap;
use std::io::BufRead;
use std::sync::OnceLock;

fn index_error(msg: impl Into<String>) -> Error {
    Error::Runtime(msg.into())
}

/// pwiz `Index_mzML` contents.
#[derive(Debug, Default)]
pub(crate) struct Index {
    pub spectra: Vec<SpectrumIdentity>,
    pub chromatograms: Vec<ChromatogramIdentity>,
    /// mzML 1.0: `idRef` to native id (pwiz `legacyIdRefToNativeId`).
    pub legacy_id_ref_to_native_id: HashMap<String, String>,
    /// True if built from `<indexList>` rather than by scanning.
    pub from_index_list: bool,
    spectrum_id_to_index: OnceLock<HashMap<String, usize>>,
    spot_id_to_index_list: OnceLock<HashMap<String, IndexList>>,
    chromatogram_id_to_index: OnceLock<HashMap<String, usize>>,
}

/// pwiz's mzML 1.0 nativeID rule: an integer becomes `scan=N`.
fn legacy_native_id(id_ref: &str, native_id: &str, legacy: &mut HashMap<String, String>) -> String {
    if native_id.is_empty() {
        return id_ref.to_string();
    }
    let id = if native_id.parse::<i32>().is_ok() {
        format!("scan={native_id}")
    } else {
        native_id.to_string()
    };
    legacy.insert(id_ref.to_string(), id.clone());
    id
}

fn parse_offset(text: &[u8]) -> Result<i64> {
    std::str::from_utf8(text)
        .ok()
        .and_then(|s| s.parse::<i64>().ok())
        .ok_or_else(|| {
            index_error(format!(
                "[Index_mzML] bad offset \"{}\"",
                String::from_utf8_lossy(text)
            ))
        })
}

struct HIndexListOffset {
    offset: i64,
}

impl<R: BufRead> Handler<R> for HIndexListOffset {
    fn parse_characters(&self) -> bool {
        true
    }
    fn start(&mut self, _x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        if tag.name != "indexListOffset" {
            return Err(index_error(format!(
                "[Index_mzML::HandlerIndexOffset] Unexpected element name: {}",
                tag.name
            )));
        }
        Ok(Status::Ok)
    }
    fn characters(&mut self, text: &[u8], _pos: u64) -> Result<Status> {
        self.offset = parse_offset(text)?;
        Ok(Status::Ok)
    }
}

enum Target<'a> {
    Spectrum(&'a mut SpectrumIdentity),
    Chromatogram(&'a mut ChromatogramIdentity),
}

struct HOffset<'a> {
    target: Target<'a>,
    version: i32,
    legacy: &'a mut HashMap<String, String>,
}

impl<R: BufRead> Handler<R> for HOffset<'_> {
    fn parse_characters(&self) -> bool {
        true
    }
    fn start(&mut self, _x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        if tag.name != "offset" {
            return Err(index_error(format!(
                "[Index_mzML::HandlerOffset] Unexpected element name: {}",
                tag.name
            )));
        }
        match &mut self.target {
            Target::Spectrum(si) => {
                si.id = tag.string("idRef")?;
                si.spot_id = tag.string("spotID")?;
                // mzML 1.0
                if self.version == 1 {
                    let id_ref = tag.string("idRef")?;
                    let native_id = tag.string("nativeID")?;
                    si.id = legacy_native_id(&id_ref, &native_id, self.legacy);
                }
            }
            Target::Chromatogram(ci) => ci.id = tag.string("idRef")?,
        }
        Ok(Status::Ok)
    }
    fn characters(&mut self, text: &[u8], _pos: u64) -> Result<Status> {
        let offset = parse_offset(text)?;
        match &mut self.target {
            Target::Spectrum(si) => si.source_file_position = offset,
            Target::Chromatogram(ci) => ci.source_file_position = offset,
        }
        Ok(Status::Ok)
    }
}

struct HIndexList<'a> {
    index: &'a mut Index,
    version: i32,
    valid_index_offset: bool,
    in_spectrum_index: bool,
}

impl<R: BufRead> Handler<R> for HIndexList<'_> {
    fn start(&mut self, x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        if tag.name == "indexList" {
            self.valid_index_offset = true;
            return Ok(Status::Ok);
        }
        if !self.valid_index_offset {
            return Err(index_error(
                "[Index_mzML::HandlerIndex] element \"indexList\" not found at expected offset - bad indexOffset value, probably",
            ));
        }
        match tag.name.as_str() {
            "index" => {
                let name = tag.string("name")?;
                self.in_spectrum_index = match name.as_str() {
                    "spectrum" => true,
                    "chromatogram" => false,
                    _ => {
                        return Err(index_error(format!(
                            "[Index_mzML::HandlerIndex] Unexpected index name: {name}"
                        )));
                    }
                };
                Ok(Status::Ok)
            }
            "offset" => {
                let idx = &mut *self.index;
                let target = if self.in_spectrum_index {
                    let index = idx.spectra.len();
                    idx.spectra.push(SpectrumIdentity {
                        index,
                        ..Default::default()
                    });
                    Target::Spectrum(idx.spectra.last_mut().expect("just pushed"))
                } else {
                    let index = idx.chromatograms.len();
                    idx.chromatograms.push(ChromatogramIdentity {
                        index,
                        ..Default::default()
                    });
                    Target::Chromatogram(idx.chromatograms.last_mut().expect("just pushed"))
                };
                delegate(
                    x,
                    &mut HOffset {
                        target,
                        version: self.version,
                        legacy: &mut idx.legacy_id_ref_to_native_id,
                    },
                    tag,
                )
            }
            other => Err(index_error(format!(
                "[Index_mzML::HandlerIndex] Unexpected element name: {other}"
            ))),
        }
    }
}

/// pwiz `HandlerIndexCreator`: records every `<spectrum>` and `<chromatogram>` start
/// tag until `<indexList>`.
struct HIndexCreator<'a> {
    index: &'a mut Index,
    version: i32,
}

impl<R: BufRead> Handler<R> for HIndexCreator<'_> {
    fn start(&mut self, _x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        let idx = &mut *self.index;
        match tag.name.as_str() {
            "spectrum" => {
                let mut si = SpectrumIdentity {
                    id: tag.string("id")?,
                    spot_id: tag.string("spotID")?,
                    ..Default::default()
                };
                // mzML 1.0
                if self.version == 1 {
                    let id_ref = tag.string("id")?;
                    let native_id = tag.string("nativeID")?;
                    si.id =
                        legacy_native_id(&id_ref, &native_id, &mut idx.legacy_id_ref_to_native_id);
                }
                si.index = idx.spectra.len();
                si.source_file_position = tag.pos as i64;
                idx.spectra.push(si);
            }
            "chromatogram" => {
                let ci = ChromatogramIdentity {
                    id: tag.string("id")?,
                    index: idx.chromatograms.len(),
                    source_file_position: tag.pos as i64,
                };
                idx.chromatograms.push(ci);
            }
            "indexList" => return Ok(Status::Done),
            _ => {}
        }
        Ok(Status::Ok)
    }
}

impl Index {
    /// pwiz `Index_mzML::Impl::readIndex`.
    fn read_index_list(source: &Source, version: i32) -> Result<Index> {
        const BUFFER_SIZE: u64 = 512;
        let len = source.len();
        let tail_start = len.saturating_sub(BUFFER_SIZE);
        let mut buf = vec![0u8; (len - tail_start) as usize];
        source.read_at(tail_start, &mut buf)?;
        let needle = b"<indexListOffset>";
        let at = buf
            .windows(needle.len())
            .position(|w| w == needle)
            .ok_or_else(|| index_error("Index_mzML::readIndex()] <indexListOffset> not found."))?;
        let mut x = XmlReader::new(
            source.reader_at(tail_start + at as u64),
            tail_start + at as u64,
        );
        let mut h = HIndexListOffset { offset: 0 };
        parse(&mut x, &mut h)?;
        if h.offset <= 0 || h.offset as u64 >= len {
            return Err(index_error(
                "Index_mzML::readIndex()] Error parsing <indexListOffset>.",
            ));
        }
        let mut index = Index {
            from_index_list: true,
            ..Default::default()
        };
        let mut x = XmlReader::new(source.reader_at(h.offset as u64), h.offset as u64);
        parse(
            &mut x,
            &mut HIndexList {
                index: &mut index,
                version,
                valid_index_offset: false,
                in_spectrum_index: false,
            },
        )?;
        if !index_offsets_plausible(&index, len) {
            return Err(index_error("[Index_mzML] index offset out of range"));
        }
        Ok(index)
    }

    /// pwiz `HandlerIndexCreator` scan from the start of the file.
    pub fn scan(source: &Source, version: i32) -> Result<Index> {
        let mut index = Index::default();
        let mut x = XmlReader::new(source.reader_at(0), 0);
        parse(
            &mut x,
            &mut HIndexCreator {
                index: &mut index,
                version,
            },
        )?;
        Ok(index)
    }

    /// pwiz `Index_mzML::Impl::createIndex`: the `<indexList>` if it can be read, else a scan.
    pub fn read_or_build(source: &Source, version: i32) -> Result<Index> {
        match Self::read_index_list(source, version) {
            Ok(i) => Ok(i),
            Err(_) => Self::scan(source, version),
        }
    }

    /// pwiz `findSpectrumId` (`size()` if absent; the last duplicate wins).
    pub fn find_spectrum_id(&self, id: &str) -> usize {
        let map = self.spectrum_id_to_index.get_or_init(|| {
            self.spectra
                .iter()
                .map(|s| (s.id.clone(), s.index))
                .collect()
        });
        map.get(id).copied().unwrap_or(self.spectra.len())
    }

    /// pwiz `findSpectrumBySpotID`.
    pub fn find_spectrum_by_spot_id(&self, spot_id: &str) -> IndexList {
        let map = self.spot_id_to_index_list.get_or_init(|| {
            let mut m: HashMap<String, IndexList> = HashMap::new();
            for s in &self.spectra {
                if !s.spot_id.is_empty() {
                    m.entry(s.spot_id.clone()).or_default().push(s.index);
                }
            }
            m
        });
        map.get(spot_id).cloned().unwrap_or_default()
    }

    /// pwiz `findChromatogramId`.
    pub fn find_chromatogram_id(&self, id: &str) -> usize {
        let map = self.chromatogram_id_to_index.get_or_init(|| {
            self.chromatograms
                .iter()
                .map(|c| (c.id.clone(), c.index))
                .collect()
        });
        map.get(id).copied().unwrap_or(self.chromatograms.len())
    }
}

fn index_offsets_plausible(index: &Index, len: u64) -> bool {
    let ok = |p: i64| p >= 0 && (p as u64) < len;
    index.spectra.iter().all(|s| ok(s.source_file_position))
        && index
            .chromatograms
            .iter()
            .all(|c| ok(c.source_file_position))
}
