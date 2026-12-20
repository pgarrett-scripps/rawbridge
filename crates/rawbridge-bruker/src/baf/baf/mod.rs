//! Bruker BAF (`analysis.baf` in a `.d` directory, written by otofControl, micrOTOFcontrol and
//! the FT-ICR control software): a chain of tagged records with per-spectrum headers,
//! centroid and profile blocks and calibrations. Layout and vocabulary:
//! `docs/formats/bruker-baf.md`. Provenance: `docs/provenance/bruker-baf.md`.

pub mod calibration;
pub mod dataset;
pub mod records;
pub mod spectrum;

use std::path::Path;

use crate::baf::common::Result;
use crate::baf::common::source::Input;

/// Format id (as OpenReadout names the format).
pub const FORMAT_ID: &str = "bruker-baf";

/// What this reader does not do, in plain words (from OpenReadout's format descriptor).
pub const KNOWN_GAPS: &[&str] = &[
    "No specification: the layout was derived from public files and checked against the depositors' vendor-library conversions",
    "m/z use the recalibration in Calibrator.ami when the directory holds one, found by scanning that file for a payload like the spectra's (its container is not decoded); without it, the acquisition calibration, which can differ from vendor exports of recalibrated runs by a few ppm",
    "Calibration kinds other than time of flight 3 and 10 and the FT-ICR form, and profile codings other than float32 (plain or zlib-compressed) and the packed delta coding, are refused (exit 6)",
    "Spectra are returned one by one as stored; vendor converters may combine repeated MS/MS of one precursor",
    "The third centroid array (read as peak widths), several list records and analysis.baf_xtr are not decoded",
];

/// The Bruker BAF reader.
#[derive(Debug, Default, Clone, Copy)]
pub struct BrukerBafReader;

/// Whether `head` starts with the BAF pointer record.
pub fn looks_like(head: &[u8]) -> bool {
    head.get(4..8) == Some(&records::TAG_POINTERS.to_le_bytes()[..])
}

impl BrukerBafReader {
    /// Whether `path` (a `.d` directory or its `analysis.baf`) holds a BAF acquisition whose
    /// first bytes are the BAF pointer record.
    pub fn sniff(&self, path: &Path) -> bool {
        let input = Input::local(path);
        let fs = input.fs();
        let Some((_, baf)) = dataset::locate(fs, path) else {
            return false;
        };
        let mut h = [0u8; 8];
        fs.open(&baf)
            .ok()
            .and_then(|f| f.read_exact_at(0, &mut h).ok())
            .is_some_and(|()| looks_like(&h))
    }

    /// Open a `.d` directory, or the `analysis.baf` inside one.
    pub fn open(&self, path: &Path) -> Result<dataset::BafDataset> {
        self.open_input(&Input::local(path))
    }

    /// Open a BAF acquisition from any [`Input`] (a local path or an in-memory file system).
    pub fn open_input(&self, input: &Input) -> Result<dataset::BafDataset> {
        dataset::BafDataset::open(input)
    }
}
