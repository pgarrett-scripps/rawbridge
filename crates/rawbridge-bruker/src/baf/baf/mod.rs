//! Bruker BAF (`analysis.baf` in a `.d` directory, written by otofControl, micrOTOFcontrol and
//! the FT-ICR control software): a chain of tagged records with per-spectrum headers,
//! centroid and profile blocks and calibrations. Layout and vocabulary:
//! `docs/formats/bruker-baf.md`. Provenance: `docs/provenance/bruker-baf.md`.

pub mod calibration;
pub mod dataset;
pub mod records;
pub mod spectrum;

/// Format id in error messages.
pub const FORMAT_ID: &str = "bruker-baf";
