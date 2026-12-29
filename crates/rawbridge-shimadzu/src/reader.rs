//! One type over the readers of the four data kinds.

use std::path::Path;

use rawbridge_core::RunInfo;

use crate::{
    Error, LcdFile, LcdKind, Polarity, QtofSpectrum, QuadFile, Result, ScanFile, SrmFile,
    SrmTransition,
};

/// An open `.lcd` file: one of the four data kinds, with the same methods.
#[allow(clippy::large_enum_variant)] // made once per file
#[non_exhaustive]
pub enum Reader {
    /// LCMS-9030 Q-TOF.
    Qtof(LcdFile),
    /// Single quadrupole (LCMS-2020).
    Quad(QuadFile),
    /// Triple-quadrupole SRM.
    Srm(SrmFile),
    /// Triple-quadrupole scans.
    Scans(ScanFile),
}

impl Reader {
    /// Opens `path` with the decoder for its data kind.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        Ok(match crate::kind(path)? {
            LcdKind::SingleQuad => Reader::Quad(QuadFile::open(path)?),
            LcdKind::Srm => Reader::Srm(SrmFile::open(path)?),
            LcdKind::TripleQuadScans => Reader::Scans(ScanFile::open(path)?),
            LcdKind::Qtof | LcdKind::Other => Reader::Qtof(LcdFile::open(path)?),
        })
    }

    /// pwiz `getSystemName`.
    pub fn system_name(&self) -> &str {
        match self {
            Reader::Qtof(f) => f.system_name(),
            Reader::Quad(f) => f.system_name(),
            Reader::Scans(f) => f.system_name(),
            Reader::Srm(f) => f.system_name(),
        }
    }

    /// pwiz `getAnalysisDate`.
    pub fn analysis_date(&self) -> Option<i64> {
        match self {
            Reader::Qtof(f) => f.analysis_date(),
            Reader::Quad(f) => f.analysis_date(),
            Reader::Scans(f) => f.analysis_date(),
            Reader::Srm(f) => f.analysis_date(),
        }
    }

    /// Instrument, start time and acquisition type, as the file states them.
    pub fn info(&self) -> RunInfo {
        match self {
            Reader::Qtof(f) => f.info(),
            Reader::Quad(f) => f.info(),
            Reader::Srm(f) => f.info(),
            Reader::Scans(f) => f.info(),
        }
    }

    /// Number of scans: [`spectrum`](Self::spectrum) takes 1 to `len()`. 0 for SRM files, which
    /// hold chromatograms. This counts native reads, not the spectra of the `rawbridge` crate.
    pub fn len(&self) -> usize {
        match self {
            Reader::Qtof(f) => f.len(),
            Reader::Quad(f) => f.len(),
            Reader::Srm(f) => f.len(),
            Reader::Scans(f) => f.len(),
        }
    }

    /// True when there is no scan to read.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// pwiz `getMSLevels`.
    pub fn ms_levels(&self) -> Vec<i32> {
        match self {
            Reader::Qtof(f) => f.ms_levels(),
            Reader::Quad(f) => f.ms_levels(),
            Reader::Scans(f) => f.ms_levels(),
            Reader::Srm(_) => Vec::new(),
        }
    }

    /// pwiz `getSpectrumInfo(scan).msLevel`.
    pub fn ms_level(&self, scan: usize) -> i32 {
        match self {
            Reader::Qtof(f) => f.ms_level(scan),
            Reader::Quad(f) => f.ms_level(scan),
            Reader::Scans(f) => f.ms_level(scan),
            Reader::Srm(_) => 0,
        }
    }

    /// pwiz `getPolarity`.
    pub fn polarity(&self, scan: usize) -> Polarity {
        match self {
            Reader::Qtof(f) => f.polarity(scan),
            Reader::Quad(f) => f.polarity(scan),
            Reader::Scans(f) => f.polarity(scan),
            Reader::Srm(_) => Polarity::Positive,
        }
    }

    /// pwiz `getSpectrum(scan)`.
    pub fn spectrum(&self, scan: usize) -> Result<QtofSpectrum> {
        match self {
            Reader::Qtof(f) => f.spectrum(scan),
            Reader::Quad(f) => f.spectrum(scan),
            Reader::Scans(f) => f.spectrum(scan),
            Reader::Srm(_) => Err(Error::Malformed(format!(
                "[Reader_Shimadzu] scan {scan}: SRM files have no spectra"
            ))),
        }
    }

    /// What was wrong, lost or left out, as far as it is known once the file is open.
    pub fn warnings(&self) -> &[String] {
        match self {
            Reader::Qtof(f) => f.warnings(),
            Reader::Quad(f) => f.warnings(),
            Reader::Srm(f) => f.warnings(),
            Reader::Scans(f) => f.warnings(),
        }
    }

    /// pwiz `getTransitions`.
    pub fn transitions(&self) -> &[SrmTransition] {
        match self {
            Reader::Srm(f) => f.transitions(),
            _ => &[],
        }
    }
}
