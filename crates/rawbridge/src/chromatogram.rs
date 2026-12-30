//! The chromatograms of a run: total ion current, SRM transitions, and what other devices recorded.

use crate::Result;
use crate::spectrum::Polarity;
use serde::{Deserialize, Serialize};

/// What a chromatogram shows.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ChromatogramKind {
    /// Total ion current.
    Tic,
    /// Base peak intensity.
    BasePeak,
    /// Selected reaction monitoring: one transition.
    Srm,
    /// Selected ion monitoring: one ion.
    Sim,
    /// Absorption of light (UV, diode array detector).
    Absorption,
    /// Emission of light (fluorescence).
    Emission,
    /// Pressure.
    Pressure,
    /// Flow rate.
    FlowRate,
    /// Temperature.
    Temperature,
    /// Another kind, by its PSI-MS name; `chromatogram` when the file does not say more.
    Other(String),
}

/// The unit of [`Chromatogram::values`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ChromatogramUnit {
    /// Intensity, in detector counts.
    Counts,
    /// Absorbance units.
    AbsorbanceUnit,
    /// Pascal.
    Pascal,
    /// Bar.
    Bar,
    /// Pounds per square inch.
    Psi,
    /// Microliters per minute.
    MicrolitersPerMinute,
    /// Degrees Celsius.
    DegreeCelsius,
    /// Percent.
    Percent,
    /// Another unit, by its name.
    Other(String),
}

/// One chromatogram. Times are in **seconds**, for every format.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Chromatogram {
    /// Position in the run, `0..Chromatograms::len()`.
    pub index: usize,
    /// Native id, as msconvert writes it (e.g. `TIC`, `SRM SIC Q1=500.2 Q3=614.3 ...`).
    pub native_id: String,
    /// What it shows.
    pub kind: ChromatogramKind,
    /// Times in **seconds**.
    pub time: Vec<f64>,
    /// Intensities or measured values, parallel to `time`, in `unit`.
    pub values: Vec<f64>,
    /// The unit of `values`, as the file has it; nothing is converted. `None` when it does not say.
    /// `rawbridge convert` writes msconvert's numbers and units, which differ for Agilent pump and
    /// detector traces.
    pub unit: Option<ChromatogramUnit>,
    /// Polarity.
    pub polarity: Polarity,
    /// Q1 m/z of an SRM transition, or the m/z of a SIM ion.
    pub precursor_mz: Option<f64>,
    /// Q3 m/z of an SRM transition.
    pub product_mz: Option<f64>,
    /// Collision energy in eV. `None` when it is not known, where msconvert writes 0.
    pub collision_energy: Option<f64>,
}

/// Where a run's chromatograms come from.
pub(crate) trait Source: Send + Sync {
    fn len(&self) -> usize;
    fn get(&self, index: usize) -> Result<Chromatogram>;
}

/// The chromatograms of a [`Run`](crate::Run), read one at a time;
/// see [`Run::chromatograms`](crate::Run::chromatograms).
#[derive(Clone, Copy)]
pub struct Chromatograms<'a> {
    pub(crate) run: &'a crate::Run,
    pub(crate) source: &'a dyn Source,
}

impl std::fmt::Debug for Chromatograms<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Chromatograms")
            .field("len", &self.len())
            .finish_non_exhaustive()
    }
}

impl<'a> Chromatograms<'a> {
    /// Number of chromatograms.
    pub fn len(&self) -> usize {
        self.source.len()
    }

    /// True when the run has none.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The chromatogram at `index < len`.
    pub fn get(&self, index: usize) -> Result<Chromatogram> {
        let len = self.len();
        if index >= len {
            return Err(crate::Error::IndexOutOfRange { index, len });
        }
        self.run.collecting_warnings(|| self.source.get(index))
    }

    /// Every chromatogram in order. One that cannot be read is an `Err`, and the iterator goes on.
    pub fn iter(&self) -> impl Iterator<Item = Result<Chromatogram>> + use<'a> {
        let all = *self;
        (0..all.len()).map(move |i| all.get(i))
    }
}
