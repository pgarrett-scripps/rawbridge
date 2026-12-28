//! What the readers return: runs of spectra, single spectra and sampled traces.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// A collection of mass spectra (one acquisition run).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SpectraInfo {
    /// Zero-based run index.
    pub index: u32,
    /// Run name, if the file records one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Number of spectra (scans) in the run.
    pub scan_count: u64,
    /// MS levels present (1 = full scans, 2 = MS/MS, ...).
    pub ms_levels: Vec<u32>,
    /// Retention-time range in seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rt_range_s: Option<[f64; 2]>,
    /// Format-specific run metadata in the reader's documented vocabulary.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// One mass spectrum.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Spectrum {
    /// Zero-based spectrum index within its run.
    pub index: u64,
    /// Scan number as the instrument counts it (1-based in most formats).
    pub scan_number: u64,
    /// MS level: 1 for a full scan, 2 for a fragment (MS/MS) scan, and so on.
    pub ms_level: u32,
    /// Retention time in seconds; null when the file states none for this spectrum (never an
    /// invented 0).
    #[serde(default)]
    pub rt_s: Option<f64>,
    /// `positive`, `negative` or `unknown`.
    pub polarity: String,
    /// True when the peaks are centroids (one point per peak) rather than a sampled profile.
    pub centroided: bool,
    /// m/z of the precursor ion that was isolated and fragmented (MS2 and above).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub precursor_mz: Option<f64>,
    /// Charge state of the precursor, when the instrument determined it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub precursor_charge: Option<i32>,
    /// Instrument scan filter or scan description string (e.g. Thermo `FTMS + p ESI Full ms`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scan_filter: Option<String>,
    /// Sum of all intensities in the spectrum (TIC).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_ion_current: Option<f64>,
    /// The spectrum's identifier in its file (mzML `id`, e.g. `controllerType=0 controllerNumber=1 scan=17`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_id: Option<String>,
    /// m/z of the most intense peak.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_peak_mz: Option<f64>,
    /// Intensity of the most intense peak.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_peak_intensity: Option<f64>,
    /// Intensity of the selected precursor ion, when recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub precursor_intensity: Option<f64>,
    /// Precursor isolation window `[lower, upper]` in m/z.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isolation_window_mz: Option<[f64; 2]>,
    /// Dissociation method: `CID`, `HCD`, `ETD`, `ECD`, `ETHCD`, `UVPD`, ... (upper case).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activation: Option<String>,
    /// Collision energy as recorded (usually eV, or % normalized for Thermo `@hcd35.00`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collision_energy: Option<f64>,
    /// Ion mobility of the precursor or scan, as inverse reduced mobility 1/K0 in V·s/cm².
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inverse_reduced_mobility: Option<f64>,
    /// Scan (acquisition) window `[lower, upper]` in m/z.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan_window_mz: Option<[f64; 2]>,
    /// Format-specific scan metadata in the reader's documented vocabulary.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, serde_json::Value>,
    /// Mass-to-charge ratios of the points, ascending.
    pub mz: Vec<f64>,
    /// Intensity of each point (same length as `mz`).
    pub intensity: Vec<f32>,
}

/// One channel of a sampled-signal dataset.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SignalChannelInfo {
    /// Zero-based channel index.
    pub index: u32,
    /// Channel name as recorded.
    pub name: String,
    /// Physical unit of the scaled values (`pA`, `mV`, `AU`, ...).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// NumPy-style dtype of the raw stored samples.
    pub dtype: String,
    /// `value = raw * scale + offset` when the file stores integers.
    pub scale: f64,
    /// Added after scaling; see `scale`.
    pub offset: f64,
    /// Format-specific channel metadata in the reader's documented vocabulary.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// A block of uniformly sampled signals (a sweep, a chromatogram run, an FID).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TraceInfo {
    /// Zero-based trace index.
    pub index: u32,
    /// Trace name, if the format has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Samples per second.
    pub sample_rate_hz: f64,
    /// Samples per sweep (the longest sweep when sweeps differ; see `extra.sweep_sample_counts`).
    pub sample_count: u64,
    /// Number of sweeps/episodes stored back to back (1 for continuous recordings).
    pub sweep_count: u32,
    /// One entry per channel.
    pub channels: Vec<SignalChannelInfo>,
    /// Time of the first sample relative to the recording start, seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_s: Option<f64>,
    /// Format-specific trace metadata in the reader's documented vocabulary.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// Samples of one trace: `channels[c][i]`, scaled to physical units as f64.
#[derive(Debug, Clone, Default)]
pub struct Trace {
    /// Trace index.
    pub trace: u32,
    /// Sweep index.
    pub sweep: u32,
    /// Index of the first sample in `channels` within the sweep.
    pub first_sample: u64,
    /// Scaled samples: `channels[c][i]`.
    pub channels: Vec<Vec<f64>>,
}

/// Which representation `read_spectrum_view` returns when a scan stores more than one
/// (Fourier-transform instruments typically keep a profile *and* the instrument's centroid list).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum SpectrumView {
    /// The scan's primary data: the profile when one was recorded, otherwise the centroids.
    #[default]
    Primary,
    /// The centroid list stored by the instrument software, when the scan has one; otherwise
    /// the same as `Primary`.
    Centroid,
}
