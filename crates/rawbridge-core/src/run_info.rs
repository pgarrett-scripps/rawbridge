//! What a file says about its run.

use serde::{Deserialize, Serialize};

/// Instrument, software, start time and acquisition type of a run, as the file states them.
///
/// A value the file does not hold is `None` (or an empty list, or
/// [`AcquisitionType::Unknown`]), never a stand-in.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct RunInfo {
    /// Instrument model as the file names it.
    pub instrument_model: Option<String>,
    /// The PSI-MS term of the instrument model. `None` when no term is known for it, or only a
    /// manufacturer's general one. It can name a series ("Bruker Daltonics timsTOF series").
    ///
    /// Set by the `rawbridge` crate; the reader crates leave it `None`.
    #[serde(default)]
    pub instrument_model_term: Option<CvTerm>,
    /// Instrument serial number.
    pub serial_number: Option<String>,
    /// Start of the acquisition, ISO 8601. It has a time zone only when the file states one;
    /// without one it is the instrument computer's clock.
    pub start_time: Option<String>,
    /// The acquisition software.
    pub software: Vec<Software>,
    /// The kind of acquisition, from what the file states.
    pub acquisition: AcquisitionType,
    /// Id of the sample: of a Thermo file the sample id of the sequence row, of an Agilent file the
    /// sample name, of an mzML file the id of the run's sample.
    #[serde(default)]
    pub sample_id: Option<String>,
    /// The ways the instrument can measure a spectrum: an Orbitrap Fusion has one that ends in the
    /// Orbitrap and one that ends in the ion trap. Empty when the instrument is not known well
    /// enough.
    ///
    /// Set by the `rawbridge` crate; the reader crates leave it empty.
    #[serde(default)]
    pub instrument_configurations: Vec<InstrumentConfiguration>,
    /// The kind of ion mobility value the spectra of the file have: "ion mobility drift time",
    /// "inverse reduced ion mobility" (timsTOF) or "FAIMS compensation voltage". `None` for a file
    /// without ion mobility, and for mzML, MGF, mzMLb and mz5, where only the spectra tell.
    ///
    /// Set by the `rawbridge` crate; the reader crates leave it `None`.
    #[serde(default)]
    pub ion_mobility_type: Option<CvTerm>,
}

/// A term of a controlled vocabulary (PSI-MS).
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub struct CvTerm {
    /// Accession, for example `MS:1001911`.
    pub accession: String,
    /// Name, for example `Q Exactive`.
    pub name: String,
}

impl CvTerm {
    /// The term `accession` with its name.
    pub fn new(accession: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            accession: accession.into(),
            name: name.into(),
        }
    }
}

/// Ion source, mass analyzers and detectors, in the order the ions pass them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct InstrumentConfiguration {
    /// The ionization, as the file states it. `None` when it does not, also where msconvert then
    /// writes electrospray ionization.
    pub ion_source: Option<CvTerm>,
    /// Mass analyzers. A triple quadrupole has three.
    pub analyzers: Vec<CvTerm>,
    /// Detectors.
    pub detectors: Vec<CvTerm>,
}

/// A program and its version.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Software {
    /// Name of the program.
    pub name: String,
    /// Version, when the file states one.
    pub version: Option<String>,
}

impl Software {
    /// The program `name` with its version, if known.
    pub fn new(name: impl Into<String>, version: Option<String>) -> Self {
        Self {
            name: name.into(),
            version,
        }
    }
}

/// The kind of acquisition.
///
/// It is set only from what the file states, never guessed from the isolation windows. A run
/// that mixes kinds, or a file that does not say, is `Unknown`. That includes ordinary
/// data-independent runs of Thermo instruments: look at the isolation windows of the spectra.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AcquisitionType {
    /// Data-dependent: precursors chosen from the survey scan.
    Dda,
    /// Data-independent: a fixed set of isolation windows, or all ions.
    Dia,
    /// Parallel reaction monitoring: full product-ion scans of listed precursors.
    Prm,
    /// Selected (multiple) reaction monitoring.
    Srm,
    /// Not stated by the file.
    #[default]
    Unknown,
}
