// Ported from ProteoWizard pwiz/data/msdata/SpectrumList_mzML.cpp and ChromatogramList_mzML.cpp
// at ed8dc8a (Apache-2.0). See NOTICE.

//! Lazy, index-driven spectrum and chromatogram lists over an mzML file.
//!
//! Each `spectrum(i)` seeks to the indexed offset and parses that one element.
//! As in pwiz, if the parse fails or lands on the wrong element, the index is
//! rebuilt by scanning the file and the read is retried once. Unlike pwiz (whose
//! `recreate()` re-reads the same `<indexList>` and so repeats a bad offset), the
//! rebuilt index is always a scan, and the identity check also compares the
//! native id. As in pwiz, the `index` attribute must match the position only
//! when the offsets come from `<indexList>`; with a scanned index (unindexed
//! files, or after a rescan) the native id alone is checked, and the returned
//! identity always carries the list position. The scanned index replaces the
//! original for every later call; identities handed out before stay valid (both
//! indexes are kept).

use crate::mzml::read::handlers::{BinaryDataFlag, HChromatogram, HSpectrum, resolve_spectrum};
use crate::mzml::read::index::Index;
use crate::mzml::read::sax::parse;
use crate::mzml::read::source::Source;
use rawbridge_msdata::model::references::Resolve;
use rawbridge_msdata::model::*;
use std::sync::{Arc, Mutex, OnceLock};

/// State shared by the spectrum and chromatogram lists of one file.
#[derive(Debug)]
pub(crate) struct Shared {
    pub source: Source,
    pub version: i32,
    pub referents: Referents,
    primary: Index,
    scanned: OnceLock<Index>,
    rescan_lock: Mutex<()>,
    beyond_pwiz: bool,
}

impl Shared {
    pub fn new(
        source: Source,
        version: i32,
        referents: Referents,
        primary: Index,
        beyond_pwiz: bool,
    ) -> Self {
        Shared {
            source,
            version,
            referents,
            primary,
            scanned: OnceLock::new(),
            rescan_lock: Mutex::new(()),
            beyond_pwiz,
        }
    }

    /// The index in use: the scanned one once a rescan happened.
    pub fn index(&self) -> &Index {
        self.scanned.get().unwrap_or(&self.primary)
    }

    /// pwiz `Index_mzML::recreate()`, as a scan. Returns false if the current index
    /// is already a scan (retrying would read the same bytes again).
    fn rescan(&self) -> Result<bool> {
        let _guard = self.rescan_lock.lock().unwrap_or_else(|e| e.into_inner());
        if self.scanned.get().is_some() {
            return Ok(true);
        }
        if !self.primary.from_index_list {
            return Ok(false);
        }
        let index = Index::scan(&self.source, self.version)?;
        let _ = self.scanned.set(index);
        Ok(true)
    }

    /// The lists keep the length they were opened with, so a scan that finds more or fewer
    /// elements than the index has cannot repair them: their readers would miss some.
    fn check_length(&self, element: &str, len: impl Fn(&Index) -> usize) -> Result<()> {
        let (listed, found) = (len(&self.primary), len(self.index()));
        if listed == found {
            return Ok(());
        }
        Err(Error::runtime(format!(
            "[Index_mzML] The index of the file is damaged: it lists {listed} {element}, and the file has {found}."
        )))
    }

    fn read_spectrum(&self, identity: &SpectrumIdentity, flag: BinaryDataFlag) -> Result<Spectrum> {
        let offset = u64::try_from(identity.source_file_position).map_err(|_| {
            Error::runtime("[SpectrumList_mzML::spectrum()] Error seeking to <spectrum>.")
        })?;
        let mut x = self.source.xml_at(offset);
        let mut s = Spectrum::default();
        let index = self.index();
        parse(
            &mut x,
            &mut HSpectrum {
                spectrum: &mut s,
                flag,
                version: self.version,
                legacy: Some(&index.legacy_id_ref_to_native_id),
                referents: Some(&self.referents),
            },
        )?;
        Ok(s)
    }

    fn read_chromatogram(
        &self,
        identity: &ChromatogramIdentity,
        flag: BinaryDataFlag,
    ) -> Result<Chromatogram> {
        let offset = u64::try_from(identity.source_file_position).map_err(|_| {
            Error::runtime(
                "[ChromatogramList_mzML::chromatogram()] Error seeking to <chromatogram>.",
            )
        })?;
        let mut x = self.source.xml_at(offset);
        let mut c = Chromatogram::default();
        parse(
            &mut x,
            &mut HChromatogram {
                chromatogram: &mut c,
                flag,
                referents: self.beyond_pwiz.then_some(&self.referents),
            },
        )?;
        Ok(c)
    }

    /// pwiz `SpectrumList_mzMLImpl::spectrum(index, binaryDataFlag, NULL)`.
    pub fn spectrum(&self, index: usize, flag: BinaryDataFlag) -> Result<Spectrum> {
        self.check_length("spectra", |i| i.spectra.len())?;
        let was_scanned = self.scanned.get().is_some();
        let first = {
            let idx = self.index();
            let identity = idx.spectra.get(index).ok_or_else(|| {
                Error::runtime("[SpectrumList_mzML::spectrum()] Index out of bounds.")
            })?;
            self.read_spectrum(identity, flag).and_then(|s| {
                if (s.identity.index != index && idx.from_index_list)
                    || s.identity.id != identity.id
                {
                    Err(Error::runtime(
                        "[SpectrumList_mzML::spectrum()] Index entry points to the wrong spectrum.",
                    ))
                } else {
                    Ok(s)
                }
            })
        };
        let mut s = match first {
            Ok(s) => s,
            Err(e) => {
                // pwiz: recreate the index and read again
                if was_scanned || !self.rescan()? {
                    return Err(e);
                }
                self.check_length("spectra", |i| i.spectra.len())?;
                let idx = self.index();
                let identity = idx.spectra.get(index).ok_or_else(|| {
                    Error::runtime("[SpectrumList_mzML::spectrum()] Index out of bounds.")
                })?;
                let s = self.read_spectrum(identity, flag)?;
                if s.identity.id != identity.id {
                    return Err(Error::runtime(
                        "[SpectrumList_mzML::spectrum()] Index entry points to the wrong spectrum.",
                    ));
                }
                s
            }
        };
        // the list position is the index (the attribute may be 1-based or have gaps)
        s.identity.index = index;
        resolve_spectrum(&mut s, &self.referents)?;
        Ok(s)
    }

    /// pwiz `ChromatogramList_mzMLImpl::chromatogram`.
    pub fn chromatogram(&self, index: usize, flag: BinaryDataFlag) -> Result<Chromatogram> {
        self.check_length("chromatograms", |i| i.chromatograms.len())?;
        let was_scanned = self.scanned.get().is_some();
        let first = {
            let idx = self.index();
            let identity = idx.chromatograms.get(index).ok_or_else(|| {
                Error::runtime("[ChromatogramList_mzML::chromatogram()] Index out of bounds.")
            })?;
            self.read_chromatogram(identity, flag).and_then(|c| {
                if (c.identity.index != index && idx.from_index_list)
                    || c.identity.id != identity.id
                {
                    Err(Error::runtime(
                        "[ChromatogramList_mzML::chromatogram()] Index entry points to the wrong chromatogram.",
                    ))
                } else {
                    Ok(c)
                }
            })
        };
        let mut c = match first {
            Ok(c) => c,
            Err(e) => {
                if was_scanned || !self.rescan()? {
                    return Err(e);
                }
                self.check_length("chromatograms", |i| i.chromatograms.len())?;
                let idx = self.index();
                let identity = idx.chromatograms.get(index).ok_or_else(|| {
                    Error::runtime("[ChromatogramList_mzML::chromatogram()] Index out of bounds.")
                })?;
                let c = self.read_chromatogram(identity, flag)?;
                if c.identity.id != identity.id {
                    return Err(Error::runtime(
                        "[ChromatogramList_mzML::chromatogram()] Index entry points to the wrong chromatogram.",
                    ));
                }
                c
            }
        };
        c.identity.index = index;
        c.resolve(&self.referents)?;
        Ok(c)
    }
}

/// pwiz `SpectrumList_mzML`: lazy spectra from an mzML file.
pub struct SpectrumListMzML {
    shared: Arc<Shared>,
    base: SpectrumListBase,
}

impl SpectrumListMzML {
    pub(crate) fn new(shared: Arc<Shared>, dp: Option<DataProcessingPtr>) -> Self {
        let mut base = SpectrumListBase::default();
        base.set_data_processing_ptr(dp);
        SpectrumListMzML { shared, base }
    }

    /// True if the offsets came from the file's `<indexList>` (and no rescan happened).
    pub fn uses_index_list(&self) -> bool {
        self.shared.index().from_index_list
    }
}

impl SpectrumList for SpectrumListMzML {
    fn size(&self) -> usize {
        self.shared.primary.spectra.len()
    }

    fn spectrum_identity(&self, index: usize) -> Result<&SpectrumIdentity> {
        self.shared.index().spectra.get(index).ok_or_else(|| {
            Error::runtime("[SpectrumList_mzML::spectrumIdentity()] Index out of bounds.")
        })
    }

    fn find(&self, id: &str) -> usize {
        let result = self.shared.index().find_spectrum_id(id);
        self.base.check_native_id_find_result(self, result, id)
    }

    fn find_spot_id(&self, spot_id: &str) -> IndexList {
        self.shared.index().find_spectrum_by_spot_id(spot_id)
    }

    fn spectrum(&self, index: usize, get_binary_data: bool) -> Result<SpectrumPtr> {
        let flag = if get_binary_data {
            BinaryDataFlag::ReadBinaryData
        } else {
            BinaryDataFlag::IgnoreBinaryData
        };
        Ok(Arc::new(self.shared.spectrum(index, flag)?))
    }

    /// pwiz reads full metadata at every detail level (no empty spectrum for
    /// Instant/FastMetadata); binary data only for FullData.
    fn spectrum_with_detail(&self, index: usize, detail_level: DetailLevel) -> Result<SpectrumPtr> {
        self.spectrum(index, detail_level == DetailLevel::FullData)
    }

    /// pwiz `spectrum(seed, getBinaryData)` (`ReadBinaryDataOnly`): the seed with its
    /// binary arrays filled from the file. Arrays are matched by binary data array
    /// type; arrays not in the seed are appended. Without binary data the seed is
    /// returned as is.
    fn spectrum_from_seed(&self, seed: &SpectrumPtr, get_binary_data: bool) -> Result<SpectrumPtr> {
        if !get_binary_data {
            return Ok(seed.clone());
        }
        let full = self
            .shared
            .spectrum(seed.identity.index, BinaryDataFlag::ReadBinaryData)?;
        let mut result = (**seed).clone();
        merge_arrays(
            &mut result.binary_data_array_ptrs,
            full.binary_data_array_ptrs,
            |a| &a.params,
            |dst, src| Arc::make_mut(dst).data = src.data.clone(),
        );
        merge_arrays(
            &mut result.integer_data_array_ptrs,
            full.integer_data_array_ptrs,
            |a| &a.params,
            |dst, src| Arc::make_mut(dst).data = src.data.clone(),
        );
        Ok(Arc::new(result))
    }

    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.base.data_processing_ptr()
    }

    fn warn_once(&self, msg: &str) {
        self.base.warn_once(msg);
    }
}

fn merge_arrays<T>(
    dst: &mut Vec<Arc<T>>,
    src: Vec<Arc<T>>,
    params: impl Fn(&T) -> &ParamContainer,
    fill: impl Fn(&mut Arc<T>, &T),
) {
    for s in src {
        let kind = params(&s).cv_param_child(MS_binary_data_array).cvid;
        match dst.iter_mut().find(|d| params(d).has_cv_param(kind)) {
            Some(d) => fill(d, &s),
            None => dst.push(s),
        }
    }
}

/// pwiz `ChromatogramList_mzML`: lazy chromatograms from an mzML file.
pub struct ChromatogramListMzML {
    shared: Arc<Shared>,
    base: ChromatogramListBase,
}

impl ChromatogramListMzML {
    pub(crate) fn new(shared: Arc<Shared>, dp: Option<DataProcessingPtr>) -> Self {
        let mut base = ChromatogramListBase::default();
        base.set_data_processing_ptr(dp);
        ChromatogramListMzML { shared, base }
    }
}

impl ChromatogramList for ChromatogramListMzML {
    fn size(&self) -> usize {
        self.shared.primary.chromatograms.len()
    }

    fn chromatogram_identity(&self, index: usize) -> Result<&ChromatogramIdentity> {
        self.shared.index().chromatograms.get(index).ok_or_else(|| {
            Error::runtime("[ChromatogramList_mzML::chromatogramIdentity()] Index out of bounds.")
        })
    }

    fn find(&self, id: &str) -> usize {
        self.shared.index().find_chromatogram_id(id)
    }

    fn chromatogram(&self, index: usize, get_binary_data: bool) -> Result<ChromatogramPtr> {
        let flag = if get_binary_data {
            BinaryDataFlag::ReadBinaryData
        } else {
            BinaryDataFlag::IgnoreBinaryData
        };
        Ok(Arc::new(self.shared.chromatogram(index, flag)?))
    }

    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.base.data_processing_ptr()
    }

    fn warn_once(&self, msg: &str) {
        self.base.warn_once(msg);
    }
}
