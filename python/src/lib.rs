//! Python bindings of [`rawbridge`]. The Python side is documented in `python/rawbridge/_rawbridge.pyi`.
//!
//! Every read runs without the GIL. A panic becomes a `rawbridge.Error`, never an interpreter crash.

mod arguments;
mod guard;
mod pickling;
mod settings;
mod tdf;

use numpy::{PyArray1, PyArrayMethods};
use pyo3::exceptions::{PyIndexError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyString, PyTuple};
use std::collections::{BTreeMap, HashSet};
use std::ffi::CString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

/// The exception classes, defined in Python so that they can also be `OSError` or `ValueError`.
mod exceptions {
    pyo3::import_exception!(rawbridge._errors, Error);
    pyo3::import_exception!(rawbridge._errors, IoError);
    pyo3::import_exception!(rawbridge._errors, MissingFileError);
    pyo3::import_exception!(rawbridge._errors, CorruptError);
    pyo3::import_exception!(rawbridge._errors, UnsupportedError);
    pyo3::import_exception!(rawbridge._errors, InvalidInputError);
    pyo3::import_exception!(rawbridge._errors, ReaderWarning);
}

/// A rawbridge error as the exception of its kind.
fn exception(error: &rawbridge::Error) -> PyErr {
    let text = error.to_string();
    if let rawbridge::Error::Io { path, source } = error {
        // OSError's own arguments, so that `errno` and `filename` are set
        let arguments = (source.raw_os_error(), source.to_string(), path.clone());
        return if source.kind() == std::io::ErrorKind::NotFound {
            exceptions::MissingFileError::new_err(arguments)
        } else {
            exceptions::IoError::new_err(arguments)
        };
    }
    if let rawbridge::Error::IndexOutOfRange { .. } = error {
        return PyIndexError::new_err(text);
    }
    match error.kind() {
        rawbridge::ErrorKind::Io => exceptions::IoError::new_err(text),
        rawbridge::ErrorKind::Corrupt => exceptions::CorruptError::new_err(text),
        rawbridge::ErrorKind::Unsupported => exceptions::UnsupportedError::new_err(text),
        rawbridge::ErrorKind::InvalidInput => exceptions::InvalidInputError::new_err(text),
        _ => exceptions::Error::new_err(text),
    }
}

/// Run `f` without the GIL. Returns its value and the warnings the readers gave meanwhile.
fn detached<T: Send>(
    py: Python<'_>,
    f: impl FnOnce() -> rawbridge::Result<T> + Send,
) -> (PyResult<T>, Vec<String>) {
    match py.detach(|| guard::guarded(|| rawbridge_msdata::warning::capture(f))) {
        Ok((result, warnings)) => {
            let plain = |w: &String| rawbridge_msdata::warning::without_source(w).to_string();
            let warnings = warnings.iter().map(plain).collect();
            (result.map_err(|e| exception(&e)), warnings)
        }
        Err(panic) => {
            let text = format!("rawbridge failed internally, please report this: {panic}");
            (Err(exceptions::Error::new_err(text)), Vec::new())
        }
    }
}

/// Give `message` to Python's `warnings`. An `Err` when the user made it an exception.
fn warn(py: Python<'_>, message: &str) -> PyResult<()> {
    let text = CString::new(message.trim_end().replace('\0', " "))?;
    PyErr::warn(py, &py.get_type::<exceptions::ReaderWarning>(), &text, 1)
}

/// The name serde gives a unit variant (`"inverse_k0_vs_per_cm2"`).
fn name(value: impl serde::Serialize) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(name)) => name,
        _ => "other".into(),
    }
}

/// The unit variant with this name, the reverse of [`name`].
fn value_named<T: serde::de::DeserializeOwned>(name: String) -> PyResult<T> {
    let value = serde_json::from_value(serde_json::Value::String(name));
    value.map_err(|e| exceptions::Error::new_err(e.to_string()))
}

/// An ion mobility value and its unit.
#[pyclass(module = "rawbridge", frozen, eq)]
#[derive(Clone, PartialEq)]
struct IonMobility {
    /// The value, in `unit`.
    #[pyo3(get)]
    value: f64,
    /// 1/K0 in V·s/cm² (timsTOF), or drift time in milliseconds.
    #[pyo3(get)]
    unit: String,
}

#[pymethods]
impl IonMobility {
    fn __repr__(&self) -> String {
        format!("IonMobility(value={}, unit='{}')", self.value, self.unit)
    }
}

impl From<rawbridge::IonMobility> for IonMobility {
    fn from(mobility: rawbridge::IonMobility) -> Self {
        IonMobility {
            value: mobility.value,
            unit: name(mobility.unit),
        }
    }
}

/// The ion mobility of every peak and their unit.
#[pyclass(module = "rawbridge", frozen)]
struct IonMobilityArray {
    /// One value per peak, in `unit`.
    #[pyo3(get)]
    values: Py<PyArray1<f64>>,
    unit: rawbridge::IonMobilityUnit,
}

#[pymethods]
impl IonMobilityArray {
    /// 1/K0 in V·s/cm² (timsTOF), or drift time in milliseconds.
    #[getter]
    fn unit(&self) -> String {
        name(self.unit)
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        let n = self.values.bind(py).len()?;
        Ok(format!(
            "IonMobilityArray({n} values, unit='{}')",
            name(self.unit)
        ))
    }
}

/// The m/z range a scanning quadrupole passed for each peak.
#[pyclass(module = "rawbridge", frozen, get_all)]
struct QuadrupoleRangeArray {
    /// Lower end of the range in m/z, one per peak.
    lower: Py<PyArray1<f64>>,
    /// Upper end of the range in m/z, one per peak.
    upper: Py<PyArray1<f64>>,
}

#[pymethods]
impl QuadrupoleRangeArray {
    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        let n = self.lower.bind(py).len()?;
        Ok(format!("QuadrupoleRangeArray({n} ranges)"))
    }
}

/// A PSI-MS mass analyzer type.
#[pyclass(module = "rawbridge", frozen, eq, hash)]
#[derive(Clone, PartialEq, Eq, Hash)]
struct MassAnalyzer(rawbridge::MassAnalyzer);

#[pymethods]
impl MassAnalyzer {
    /// The PSI-MS accession, such as `MS:1000484`.
    #[getter]
    fn accession(&self) -> &str {
        self.0.accession()
    }

    /// The PSI-MS name, such as `orbitrap`.
    #[getter]
    fn name(&self) -> &str {
        self.0.name()
    }

    /// Whether it is an ion trap. An Orbitrap or an FT-ICR cell is not one here.
    #[getter]
    fn is_ion_trap(&self) -> bool {
        self.0.is_ion_trap()
    }

    fn __repr__(&self) -> String {
        format!(
            "MassAnalyzer('{}', '{}')",
            self.0.accession(),
            self.0.name()
        )
    }
}

/// One precursor of an MSn spectrum.
#[pyclass(module = "rawbridge", frozen, eq)]
#[derive(Clone, PartialEq)]
struct Precursor(rawbridge::Precursor);

#[pymethods]
impl Precursor {
    /// The selected ion's m/z, else the target of the isolation window.
    #[getter]
    fn mz(&self) -> Option<f64> {
        self.0.mz()
    }

    /// The isolation window as an m/z range (lower, upper); `None` when it is not known.
    #[getter]
    fn isolation_window(&self) -> Option<(f64, f64)> {
        self.0.isolation_window()
    }

    /// The selected ion's m/z.
    ///
    /// `None` for all-ion fragmentation and for precursor ion and neutral loss scans.
    #[getter]
    fn selected_mz(&self) -> Option<f64> {
        self.0.selected_mz
    }

    /// The target m/z of the isolation window.
    #[getter]
    fn isolation_target_mz(&self) -> Option<f64> {
        self.0.isolation_target_mz
    }

    /// Distance from the target to the lower end of the window, a positive number.
    #[getter]
    fn isolation_lower_offset(&self) -> Option<f64> {
        self.0.isolation_lower_offset
    }

    /// Distance from the target to the upper end of the window, a positive number.
    #[getter]
    fn isolation_upper_offset(&self) -> Option<f64> {
        self.0.isolation_upper_offset
    }

    /// The charge state, when known.
    #[getter]
    fn charge(&self) -> Option<i32> {
        self.0.charge
    }

    /// The precursor's intensity, when the file has it. Always None for Thermo files.
    #[getter]
    fn intensity(&self) -> Option<f64> {
        self.0.intensity
    }

    /// The precursor's ion mobility, when the file has it.
    ///
    /// timsTOF: 1/K0 of the precursor's apex (ddaPASEF), or the value the method states for the
    /// target (prmPASEF). None for diaPASEF.
    #[getter]
    fn ion_mobility(&self) -> Option<IonMobility> {
        self.0.ion_mobility.map(Into::into)
    }

    /// The dissociation methods in file order: `"cid"`, `"hcd"`, `"etd"`, `"ecd"`, ...
    #[getter]
    fn activation<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(
            py,
            self.0.activation.iter().map(|method| match method {
                rawbridge::Dissociation::Other(name) => name.clone(),
                known => name(known),
            }),
        )
    }

    /// Collision energy in eV, or normalized (see `collision_energy_is_normalized`).
    #[getter]
    fn collision_energy(&self) -> Option<f64> {
        self.0.collision_energy
    }

    /// Whether `collision_energy` is a normalized collision energy (Thermo NCE).
    ///
    /// False also when a Thermo file does not say: ion trap CID (35) and HCD of older instruments.
    #[getter]
    fn collision_energy_is_normalized(&self) -> bool {
        self.0.collision_energy_is_normalized
    }

    /// The native id of the precursor's spectrum, for `Run.find`.
    #[getter]
    fn spectrum_ref(&self) -> Option<&str> {
        self.0.spectrum_ref.as_deref()
    }

    fn __reduce__<'py>(
        &self,
        py: Python<'py>,
    ) -> PyResult<(Bound<'py, PyAny>, Bound<'py, PyTuple>)> {
        self.reduce(py)
    }

    fn __repr__(&self) -> String {
        format!(
            "Precursor(mz={}, charge={}, isolation_window={})",
            text(self.0.mz()),
            text(self.0.charge),
            self.0
                .isolation_window()
                .map_or("None".into(), |(low, high)| format!("({low}, {high})")),
        )
    }
}

/// A value as Python writes it.
fn text(value: Option<impl std::fmt::Display>) -> String {
    value.map_or("None".into(), |v| v.to_string())
}

/// One spectrum. The arrays belong to it and outlive the run.
#[pyclass(module = "rawbridge", frozen)]
struct Spectrum {
    /// Everything but the arrays, which numpy owns.
    meta: rawbridge::Spectrum,
    /// m/z values, ascending. With `ion_mobility` they are not in m/z order: see `sorted_by_mz`.
    ///
    /// For a spectrum of a diode array detector (`ms_level` 0) these are wavelengths in nm.
    #[pyo3(get)]
    mz: Py<PyArray1<f64>>,
    /// Intensities, one per m/z value.
    ///
    /// timsTOF: normalized to an accumulation time of 100 ms, frame by frame. The intensities of
    /// `Run.tdf()` are stored counts, not normalized.
    #[pyo3(get)]
    intensity: Py<PyArray1<f32>>,
    /// The ion mobility of every peak, when the spectrum has one.
    #[pyo3(get)]
    ion_mobility: Option<Py<IonMobilityArray>>,
    /// The m/z range a scanning quadrupole passed for each peak.
    ///
    /// Combined Waters SONAR and Bruker Synchro-PASEF frames have it.
    #[pyo3(get)]
    quadrupole_range: Option<Py<QuadrupoleRangeArray>>,
    /// The precursors, empty for MS1.
    ///
    /// A Thermo MS3 or higher scan has one, the ion isolated for its last stage.
    #[pyo3(get)]
    precursors: Py<PyTuple>,
}

impl Spectrum {
    /// Move the arrays of `s` into numpy; nothing is copied.
    fn new(py: Python<'_>, mut s: rawbridge::Spectrum) -> PyResult<Self> {
        let mz = PyArray1::from_vec(py, std::mem::take(&mut s.mz)).unbind();
        let intensity = PyArray1::from_vec(py, std::mem::take(&mut s.intensity)).unbind();
        let ion_mobility = s.ion_mobility.take().map(|array| IonMobilityArray {
            values: PyArray1::from_vec(py, array.values).unbind(),
            unit: array.unit,
        });
        let quadrupole_range = s.quadrupole_range.take().map(|array| QuadrupoleRangeArray {
            lower: PyArray1::from_vec(py, array.lower).unbind(),
            upper: PyArray1::from_vec(py, array.upper).unbind(),
        });
        Self::with_arrays(py, s, mz, intensity, ion_mobility, quadrupole_range)
    }

    fn with_arrays(
        py: Python<'_>,
        meta: rawbridge::Spectrum,
        mz: Py<PyArray1<f64>>,
        intensity: Py<PyArray1<f32>>,
        ion_mobility: Option<IonMobilityArray>,
        quadrupole_range: Option<QuadrupoleRangeArray>,
    ) -> PyResult<Self> {
        let precursors = meta
            .precursors
            .iter()
            .map(|p| Py::new(py, Precursor(p.clone())))
            .collect::<PyResult<Vec<_>>>()?;
        Ok(Spectrum {
            meta,
            mz,
            intensity,
            ion_mobility: ion_mobility.map(|a| Py::new(py, a)).transpose()?,
            quadrupole_range: quadrupole_range.map(|a| Py::new(py, a)).transpose()?,
            precursors: PyTuple::new(py, precursors)?.unbind(),
        })
    }

    /// The spectrum as the library has it, with a copy of the arrays.
    fn copied(&self, py: Python<'_>) -> PyResult<rawbridge::Spectrum> {
        let mut s = self.meta.clone();
        s.mz = self.mz.bind(py).to_vec()?;
        s.intensity = self.intensity.bind(py).to_vec()?;
        if let Some(array) = &self.ion_mobility {
            let array = array.get();
            s.ion_mobility = Some(rawbridge::IonMobilityArray {
                values: array.values.bind(py).to_vec()?,
                unit: array.unit,
            });
        }
        if let Some(array) = &self.quadrupole_range {
            let array = array.get();
            let mut ranges = rawbridge::QuadrupoleRangeArray::default();
            ranges.lower = array.lower.bind(py).to_vec()?;
            ranges.upper = array.upper.bind(py).to_vec()?;
            s.quadrupole_range = Some(ranges);
        }
        Ok(s)
    }
}

#[pymethods]
impl Spectrum {
    /// Position in the run, from 0.
    #[getter]
    fn index(&self) -> usize {
        self.meta.index
    }

    /// The id msconvert writes, such as `controllerType=0 controllerNumber=1 scan=17`.
    #[getter]
    fn native_id(&self) -> &str {
        &self.meta.native_id
    }

    /// The MS level, 1 for a survey spectrum.
    ///
    /// 0 only for what is not a mass spectrum: a spectrum of a diode array detector, whose `mz`
    /// holds wavelengths. A mass spectrum whose file states no level, or 0, has 1. A SIM scan has 1
    /// too: see `spectrum_type`.
    #[getter]
    fn ms_level(&self) -> u8 {
        self.meta.ms_level
    }

    /// The PSI-MS spectrum type; `None` when the file does not say.
    ///
    /// `"ms1"`, `"msn"`, `"sim"`, `"srm"`, `"crm"`, `"precursor_ion"`, `"constant_neutral_loss"`,
    /// `"constant_neutral_gain"`, `"calibration"`, `"electromagnetic_radiation"`, `"absorption"`,
    /// `"emission"`, or the PSI-MS name of another type.
    #[getter]
    fn spectrum_type(&self) -> Option<String> {
        self.meta.spectrum_type.as_ref().map(|kind| match kind {
            rawbridge::SpectrumType::Other(name) => name.clone(),
            known => name(known),
        })
    }

    /// Retention time in seconds.
    #[getter]
    fn rt(&self) -> f64 {
        self.meta.rt
    }

    /// Retention time in minutes.
    #[getter]
    fn rt_minutes(&self) -> f64 {
        self.meta.rt_minutes()
    }

    /// The polarity of the scan.
    #[getter]
    fn polarity(&self) -> String {
        name(self.meta.polarity)
    }

    /// Whether the peaks are centroids; false for profile data.
    #[getter]
    fn centroided(&self) -> bool {
        self.meta.centroided
    }

    /// The ion mobility of the whole scan; `None` for a combined frame.
    #[getter]
    fn scan_ion_mobility(&self) -> Option<IonMobility> {
        self.meta.scan_ion_mobility.map(Into::into)
    }

    /// The mobility range (lower, upper) a combined timsTOF spectrum covers, as 1/K0 in V·s/cm².
    /// For PASEF MS2 it is the range of the isolation.
    #[getter]
    fn ion_mobility_range(&self) -> Option<(f64, f64)> {
        self.meta.ion_mobility_range
    }

    /// FAIMS compensation voltage in volts.
    #[getter]
    fn faims_cv(&self) -> Option<f64> {
        self.meta.faims_cv
    }

    /// Ion injection time in milliseconds.
    #[getter]
    fn injection_time_ms(&self) -> Option<f64> {
        self.meta.injection_time_ms
    }

    /// Total ion current, from before `denoise`: the peaks can add up to less. `None` for a part
    /// of a timsTOF frame (a PASEF isolation window, a single mobility scan) or a drift
    /// or SONAR bin of a Waters scan: the file has the values of the whole only.
    #[getter]
    fn tic(&self) -> Option<f64> {
        self.meta.tic
    }

    /// m/z of the most intense peak, from before `denoise`. `None` where `tic` is.
    #[getter]
    fn base_peak_mz(&self) -> Option<f64> {
        self.meta.base_peak_mz
    }

    /// Intensity of the most intense peak, from before `denoise`. `None` where `tic` is.
    #[getter]
    fn base_peak_intensity(&self) -> Option<f64> {
        self.meta.base_peak_intensity
    }

    /// The scanned m/z range (lower, upper).
    ///
    /// `None` when the file gives none or an impossible one.
    #[getter]
    fn scan_window(&self) -> Option<(f64, f64)> {
        self.meta.scan_window
    }

    /// The Thermo filter string, as in msconvert, or another vendor's scan description.
    #[getter]
    fn filter_string(&self) -> Option<&str> {
        self.meta.filter_string.as_deref()
    }

    /// The analyzer that recorded the spectrum; `None` when the file does not say.
    #[getter]
    fn mass_analyzer(&self) -> Option<MassAnalyzer> {
        self.meta.mass_analyzer.clone().map(MassAnalyzer)
    }

    /// Whether the peaks were left out on purpose.
    #[getter]
    fn metadata_only(&self) -> bool {
        self.meta.metadata_only
    }

    /// Return a copy without the points of zero intensity.
    ///
    /// m/z, ion mobility and quadrupole range stay in step. `tic` and the base peak are unchanged.
    fn drop_zero_intensity(&self, py: Python<'_>) -> PyResult<Spectrum> {
        let mut s = self.copied(py)?;
        s.drop_zero_intensity();
        Spectrum::new(py, s)
    }

    /// Return a copy with the peaks in m/z order, for example for `numpy.searchsorted`.
    ///
    /// Intensity, ion mobility and quadrupole range stay in step. Peaks of equal m/z keep their
    /// order.
    fn sorted_by_mz(&self, py: Python<'_>) -> PyResult<Spectrum> {
        let mut s = self.copied(py)?;
        s.sort_by_mz();
        Spectrum::new(py, s)
    }

    fn __len__(&self, py: Python<'_>) -> PyResult<usize> {
        self.mz.bind(py).len()
    }

    /// A spectrum without peaks is still a spectrum: `if spectrum:` must not be false for it.
    fn __bool__(&self) -> bool {
        true
    }

    fn __reduce__<'py>(
        &self,
        py: Python<'py>,
    ) -> PyResult<(Bound<'py, PyAny>, Bound<'py, PyTuple>)> {
        self.reduce(py)
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!(
            "Spectrum(index={}, native_id={}, ms_level={}, rt={}, {} peaks)",
            self.meta.index,
            PyString::new(py, &self.meta.native_id).repr()?,
            self.meta.ms_level,
            self.meta.rt,
            self.mz.bind(py).len()?,
        ))
    }
}

/// What a run has read so far. `str` gives the counts and the notes.
///
/// Every spectrum counts once, at the best it was read: with peaks, else without, else failed.
#[pyclass(module = "rawbridge", frozen, get_all)]
struct ReadReport {
    /// The detected format.
    format: Option<String>,
    /// Spectra in the run.
    spectra: usize,
    /// Spectra read with peaks.
    read: usize,
    /// Spectra read only without peaks.
    metadata_only: usize,
    /// Spectra read with or without peaks, by MS level.
    by_ms_level: BTreeMap<u8, usize>,
    /// Spectra that could not be read.
    failed: usize,
    /// Each kind of failure (digits masked) and how often it happened.
    failures: BTreeMap<String, usize>,
    /// Spectra that `peak_picking` centroided. The notes name the algorithm.
    centroided: usize,
    /// Peaks left out for an invalid m/z or intensity.
    dropped_peaks: usize,
    /// Peaks removed by the `denoise` rules.
    denoised_peaks: usize,
    /// Spectra returned without peaks because the file has only a profile of them (Thermo).
    ///
    /// With `{"peak_picking": {"enabled": True}}` they are centroided instead.
    empty_profile_only: usize,
    /// MSn spectra without a selected ion m/z.
    msn_without_precursor_mz: usize,
    /// What the file has that is not a spectrum of this run, why, and how many.
    excluded: BTreeMap<String, usize>,
    /// How the file was read, and every warning once.
    notes: Vec<String>,
}

#[pymethods]
impl ReadReport {
    fn __repr__(&self) -> String {
        format!(
            "ReadReport(spectra={}, read={}, metadata_only={}, failed={}, {} notes)",
            self.spectra,
            self.read,
            self.metadata_only,
            self.failed,
            self.notes.len()
        )
    }

    /// The counts, then a line for everything left out or failed and for every note.
    fn __str__(&self) -> String {
        let mut text = format!(
            "{} spectra in the run; read: {} with peaks, {} without; {} failed",
            self.spectra, self.read, self.metadata_only, self.failed
        );
        for (kind, n) in &self.failures {
            text += &format!("\nfailed: {kind} ({n})");
        }
        for (why, n) in &self.excluded {
            text += &format!("\nnot in the run: {why} ({n})");
        }
        for note in &self.notes {
            text += &format!("\n{note}");
        }
        text
    }
}

/// What the items of a run are called.
const SPECTRA: (&str, &str) = ("spectrum", "spectra");

/// An open acquisition. Only the index is in memory; spectra are read when asked for.
///
/// One run can be read from several threads at once: reading does not hold the GIL. A run cannot
/// be pickled: open the path in each process. Its spectra can be.
#[pyclass(module = "rawbridge", frozen)]
struct Run {
    /// `None` once closed. A read in another thread keeps the run alive until it returns.
    open: RwLock<Option<Arc<rawbridge::Run>>>,
    path: PathBuf,
    format: rawbridge::Format,
    /// The warnings already given to Python.
    warned: Mutex<HashSet<String>>,
}

impl Run {
    fn get_open(&self) -> PyResult<Arc<rawbridge::Run>> {
        self.open
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or_else(|| PyValueError::new_err("the run is closed"))
    }

    /// Warn about each of `messages` that this run has not warned about yet.
    fn warn(&self, py: Python<'_>, messages: Vec<String>) -> PyResult<()> {
        for message in messages {
            // The lock is not held while Python runs: `warnings` may call back into this run.
            let new = self
                .warned
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(message.clone());
            if new {
                warn(py, &message)?;
            }
        }
        Ok(())
    }

    fn read<T: Send>(
        &self,
        py: Python<'_>,
        f: impl FnOnce(&rawbridge::Run) -> rawbridge::Result<T> + Send,
    ) -> PyResult<T> {
        let run = self.get_open()?;
        let (value, warnings) = detached(py, || f(&run));
        self.warn(py, warnings)?;
        value
    }

    fn iterate(run: Bound<'_, Self>, what: What) -> PyResult<Spectra> {
        run.get().get_open()?;
        Ok(Spectra {
            run: run.unbind(),
            what,
            next: AtomicUsize::new(0),
        })
    }
}

#[pymethods]
impl Run {
    /// The path that was opened (for a Bruker `analysis.tdf`, its `.d` directory).
    #[getter]
    fn path(&self) -> PathBuf {
        self.path.clone()
    }

    /// The detected format, such as `"Thermo RAW"`, `"Bruker TDF"` or `"mzML"`.
    #[getter]
    fn format(&self) -> String {
        self.format.to_string()
    }

    /// What the file says about the run: instrument, software, start time, acquisition type.
    #[getter]
    fn info(&self, py: Python<'_>) -> PyResult<RunInfo> {
        RunInfo::new(py, self.read(py, |run| run.info().cloned())?)
    }

    /// Whether the run was closed. Reading a closed run is a `ValueError`.
    #[getter]
    fn closed(&self) -> bool {
        self.get_open().is_err()
    }

    /// Close the file. Spectra already read keep their arrays.
    fn close(&self, py: Python<'_>) {
        let run = self
            .open
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        py.detach(|| drop(run));
    }

    fn __enter__(run: Bound<'_, Self>) -> PyResult<Bound<'_, Self>> {
        run.get().get_open()?;
        Ok(run)
    }

    #[pyo3(signature = (*_exception))]
    fn __exit__(&self, py: Python<'_>, _exception: &Bound<'_, PyTuple>) {
        self.close(py);
    }

    fn __len__(&self) -> PyResult<usize> {
        Ok(self.get_open()?.len())
    }

    /// A run without spectra is still a run.
    fn __bool__(&self) -> bool {
        true
    }

    fn __getitem__<'py>(&self, index: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let py = index.py();
        arguments::items(index, self.get_open()?.len(), SPECTRA, |at| {
            Spectrum::new(py, self.read(py, |run| run.get(at))?)
        })
    }

    /// Read the spectrum at `index` without its peaks (`metadata_only` is set).
    fn header(&self, py: Python<'_>, index: &Bound<'_, PyAny>) -> PyResult<Spectrum> {
        let index = arguments::position(index, self.get_open()?.len(), SPECTRA)?;
        let s = self.read(py, |run| run.get_metadata(index))?;
        Spectrum::new(py, s)
    }

    fn __iter__(run: Bound<'_, Self>) -> PyResult<Spectra> {
        Self::iterate(run, What::All)
    }

    /// Iterate over the spectra of one MS level, with peaks.
    ///
    /// The peaks of other levels are not decoded. Level 1 includes SIM scans, which
    /// `Spectrum.spectrum_type` tells from survey scans. Level 0 holds the spectra that are not
    /// mass spectra: those of a diode array detector (Waters, Agilent, mzML), with wavelengths in
    /// `mz`.
    fn ms_level(run: Bound<'_, Self>, ms_level: &Bound<'_, PyAny>) -> PyResult<Spectra> {
        Self::iterate(run, What::Level(arguments::ms_level(ms_level)?))
    }

    /// Iterate over the spectra without their peaks: `header` of each.
    fn headers(run: Bound<'_, Self>) -> PyResult<Spectra> {
        Self::iterate(run, What::Headers)
    }

    /// Return the chromatograms: TIC, SRM transitions, SIM ions, pump and detector traces.
    ///
    /// SRM data are chromatograms unless a setting of the vendor says otherwise, so such a run
    /// can have no spectra at all.
    ///
    /// A Thermo SRM transition measured in both polarities has one chromatogram for each.
    /// msconvert puts the negative scans in the positive one as well: add the points of the
    /// negative chromatogram of the same `precursor_mz` and `product_mz`, and sort by time.
    fn chromatograms(run: Bound<'_, Self>) -> PyResult<Chromatograms> {
        let count = |run: &rawbridge::Run| Ok(run.chromatograms()?.len());
        let len = run.get().read(run.py(), count)?;
        Ok(Chromatograms {
            run: run.unbind(),
            len,
        })
    }

    /// Return the frames and tables of a timsTOF run. `UnsupportedError` for other formats.
    fn tdf(run: Bound<'_, Self>) -> PyResult<tdf::TdfReader> {
        tdf::TdfReader::new(run)
    }

    /// Return the index of the spectrum with this native id, `None` when there is none.
    ///
    /// The whole id must match. If several spectra have it, the first one is returned.
    fn find(&self, py: Python<'_>, native_id: &str) -> PyResult<Option<usize>> {
        self.read(py, |run| Ok(run.find(native_id)))
    }

    /// Return the settings the run was opened with, defaults included.
    fn settings_used<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let run = self.get_open()?;
        let json = serde_json::to_string(run.settings_used())
            .map_err(|e| exceptions::Error::new_err(e.to_string()))?;
        py.import("json")?.call_method1("loads", (json,))
    }

    /// Return what has been read so far: counts, failures and warnings.
    fn read_report(&self) -> PyResult<ReadReport> {
        let report = self.get_open()?.read_report();
        Ok(ReadReport {
            format: report.format.map(|format| format.to_string()),
            spectra: report.spectra,
            read: report.read,
            metadata_only: report.metadata_only,
            by_ms_level: report.by_ms_level,
            failed: report.failed,
            failures: report.failures,
            centroided: report.centroided,
            dropped_peaks: report.dropped_peaks,
            denoised_peaks: report.denoised_peaks,
            empty_profile_only: report.empty_profile_only,
            msn_without_precursor_mz: report.msn_without_precursor_mz,
            excluded: report.excluded,
            notes: report.notes,
        })
    }

    fn __reduce__(&self) -> PyResult<()> {
        Err(PyTypeError::new_err(
            "an open run cannot be pickled: open the path in each process, rawbridge.open(run.path)",
        ))
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        let path = self.path.display().to_string();
        let path = PyString::new(py, &path).repr()?.to_string();
        Ok(match self.get_open() {
            Ok(run) => format!(
                "<rawbridge.Run {path}, {}, {} spectra>",
                self.format,
                run.len()
            ),
            Err(_) => format!("<rawbridge.Run {path}, {}, closed>", self.format),
        })
    }
}

/// Which spectra an iterator yields.
#[derive(Clone, Copy)]
enum What {
    All,
    Level(u8),
    Headers,
}

/// An iterator over the spectra of a run, one in memory at a time.
///
/// A spectrum that cannot be read raises. The iterator stays usable: `next` goes on with the
/// spectrum after it. Threads may share one iterator; each spectrum goes to one of them.
#[pyclass(module = "rawbridge", frozen)]
struct Spectra {
    run: Py<Run>,
    what: What,
    next: AtomicUsize,
}

#[pymethods]
impl Spectra {
    fn __iter__(iterator: Bound<'_, Self>) -> Bound<'_, Self> {
        iterator
    }

    fn __next__(&self, py: Python<'_>) -> PyResult<Option<Spectrum>> {
        let run = self.run.get();
        loop {
            let len = run.get_open()?.len();
            let Some(index) = advance(&self.next, len) else {
                return Ok(None);
            };
            let what = self.what;
            let s = run.read(py, |run| match what {
                What::All => run.get(index).map(Some),
                What::Headers => run.get_metadata(index).map(Some),
                What::Level(level) => run.get_at_level(index, level),
            })?;
            if let Some(s) = s {
                return Spectrum::new(py, s).map(Some);
            }
            // a long search for the next spectrum of a level can be interrupted
            py.check_signals()?;
        }
    }
}

/// What a file says about its run. A value it does not hold is `None`, never a stand-in.
#[pyclass(module = "rawbridge", frozen)]
struct RunInfo {
    info: rawbridge::RunInfo,
    /// The acquisition software.
    #[pyo3(get)]
    software: Py<PyTuple>,
    /// The ways the instrument can measure a spectrum.
    ///
    /// An Orbitrap Fusion has one that ends in the Orbitrap and one that ends in the ion trap.
    /// Empty when the instrument is not known well enough.
    #[pyo3(get)]
    instrument_configurations: Py<PyTuple>,
}

impl RunInfo {
    fn new(py: Python<'_>, info: rawbridge::RunInfo) -> PyResult<Self> {
        let software = info.software.iter().map(|s| Software {
            name: s.name.clone(),
            version: s.version.clone(),
        });
        let software: Vec<_> = software.map(|s| Py::new(py, s)).collect::<PyResult<_>>()?;
        let software = PyTuple::new(py, software)?.unbind();
        let configurations = info.instrument_configurations.iter();
        let configurations: Vec<_> = configurations
            .map(|c| Py::new(py, InstrumentConfiguration::new(py, c)?))
            .collect::<PyResult<_>>()?;
        let instrument_configurations = PyTuple::new(py, configurations)?.unbind();
        Ok(RunInfo {
            info,
            software,
            instrument_configurations,
        })
    }
}

#[pymethods]
impl RunInfo {
    /// Instrument model as the file names it.
    #[getter]
    fn instrument_model(&self) -> Option<&str> {
        self.info.instrument_model.as_deref()
    }

    /// The PSI-MS term of the instrument model.
    ///
    /// `None` when no term is known for it, or only a manufacturer's general one. It can name a
    /// series.
    #[getter]
    fn instrument_model_term(&self) -> Option<CvTerm> {
        self.info.instrument_model_term.as_ref().map(CvTerm::from)
    }

    /// Id of the sample.
    ///
    /// Of a Thermo file it is the sample id of the sequence row, of an Agilent file the sample
    /// name, of an mzML file the id of the run's sample.
    #[getter]
    fn sample_id(&self) -> Option<&str> {
        self.info.sample_id.as_deref()
    }

    /// The kind of ion mobility value the spectra of the file have.
    ///
    /// Drift time, inverse reduced ion mobility (timsTOF) or FAIMS compensation voltage. `None` for
    /// a file without ion mobility, and for mzML and MGF, where only the spectra tell.
    #[getter]
    fn ion_mobility_type(&self) -> Option<CvTerm> {
        self.info.ion_mobility_type.as_ref().map(CvTerm::from)
    }

    /// Instrument serial number.
    #[getter]
    fn serial_number(&self) -> Option<&str> {
        self.info.serial_number.as_deref()
    }

    /// Start of the acquisition, ISO 8601. It has a time zone only when the file states one.
    #[getter]
    fn start_time(&self) -> Option<&str> {
        self.info.start_time.as_deref()
    }

    /// The kind of acquisition, from what the file states.
    ///
    /// Ordinary data-independent runs of Thermo instruments are `"unknown"`: look at the isolation
    /// windows of the spectra.
    #[getter]
    fn acquisition(&self) -> String {
        name(self.info.acquisition)
    }

    fn __reduce__<'py>(
        &self,
        py: Python<'py>,
    ) -> PyResult<(Bound<'py, PyAny>, Bound<'py, PyTuple>)> {
        self.reduce(py)
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        let model = self.instrument_model().into_pyobject(py)?.repr()?;
        let start = self.start_time().into_pyobject(py)?.repr()?;
        Ok(format!(
            "RunInfo(instrument_model={model}, start_time={start}, acquisition='{}')",
            self.acquisition()
        ))
    }
}

/// A term of the PSI-MS vocabulary.
#[pyclass(module = "rawbridge", frozen, get_all, eq, hash)]
#[derive(PartialEq, Eq, Hash)]
struct CvTerm {
    /// Accession, for example `MS:1001911`.
    accession: String,
    /// Name, for example `Q Exactive`.
    name: String,
}

impl From<&rawbridge::CvTerm> for CvTerm {
    fn from(term: &rawbridge::CvTerm) -> Self {
        CvTerm {
            accession: term.accession.clone(),
            name: term.name.clone(),
        }
    }
}

#[pymethods]
impl CvTerm {
    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        let accession = PyString::new(py, &self.accession).repr()?;
        let name = PyString::new(py, &self.name).repr()?;
        Ok(format!("CvTerm(accession={accession}, name={name})"))
    }
}

/// Ion source, mass analyzers and detectors, in the order the ions pass them.
#[pyclass(module = "rawbridge", frozen, get_all)]
struct InstrumentConfiguration {
    /// The ionization, `None` when the file does not state it.
    ion_source: Option<Py<CvTerm>>,
    /// Mass analyzers. A triple quadrupole has three.
    analyzers: Py<PyTuple>,
    /// Detectors.
    detectors: Py<PyTuple>,
}

impl InstrumentConfiguration {
    fn new(py: Python<'_>, from: &rawbridge::InstrumentConfiguration) -> PyResult<Self> {
        let terms = |terms: &[rawbridge::CvTerm]| {
            let terms = terms.iter().map(|t| Py::new(py, CvTerm::from(t)));
            let terms: Vec<_> = terms.collect::<PyResult<_>>()?;
            PyResult::Ok(PyTuple::new(py, terms)?.unbind())
        };
        let ion_source = from.ion_source.as_ref();
        Ok(InstrumentConfiguration {
            ion_source: ion_source
                .map(|t| Py::new(py, CvTerm::from(t)))
                .transpose()?,
            analyzers: terms(&from.analyzers)?,
            detectors: terms(&from.detectors)?,
        })
    }
}

#[pymethods]
impl InstrumentConfiguration {
    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        let source = self.ion_source.as_ref().map(|t| t.bind(py));
        let source = source.into_pyobject(py)?.repr()?;
        let (analyzers, detectors) = (self.analyzers.bind(py), self.detectors.bind(py));
        Ok(format!(
            "InstrumentConfiguration(ion_source={source}, analyzers={}, detectors={})",
            analyzers.repr()?,
            detectors.repr()?
        ))
    }
}

/// A program and its version.
#[pyclass(module = "rawbridge", frozen, get_all)]
struct Software {
    /// Name of the program.
    name: String,
    /// Version, when the file states one.
    version: Option<String>,
}

#[pymethods]
impl Software {
    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        let name = PyString::new(py, &self.name);
        let version = self.version.as_ref().into_pyobject(py)?.repr()?;
        Ok(format!(
            "Software(name={}, version={version})",
            name.repr()?
        ))
    }
}

/// One chromatogram. The arrays belong to it and outlive the run.
#[pyclass(module = "rawbridge", frozen)]
struct Chromatogram {
    /// Everything but the arrays, which numpy owns.
    meta: rawbridge::Chromatogram,
    /// Times in seconds.
    #[pyo3(get)]
    time: Py<PyArray1<f64>>,
    /// Intensities or measured values in `unit`, one per time.
    #[pyo3(get)]
    values: Py<PyArray1<f64>>,
}

#[pymethods]
impl Chromatogram {
    /// Position in the run, from 0.
    #[getter]
    fn index(&self) -> usize {
        self.meta.index
    }

    /// The id msconvert writes, such as `TIC` or `SRM SIC Q1=500.2 Q3=614.3`.
    #[getter]
    fn native_id(&self) -> &str {
        &self.meta.native_id
    }

    /// What it shows.
    ///
    /// `"tic"`, `"base_peak"`, `"srm"`, `"sim"`, `"absorption"`, `"emission"`, `"pressure"`,
    /// `"flow_rate"`, `"temperature"`, or the PSI-MS name of another kind.
    #[getter]
    fn kind(&self) -> String {
        match &self.meta.kind {
            rawbridge::ChromatogramKind::Other(name) => name.clone(),
            known => name(known),
        }
    }

    /// The unit of `values` as the file has it, `None` when it does not say.
    ///
    /// `"counts"`, `"absorbance_unit"`, `"pascal"`, `"bar"`, `"psi"`, `"microliters_per_minute"`,
    /// `"degree_celsius"`, `"percent"`, or the name of another unit.
    #[getter]
    fn unit(&self) -> Option<String> {
        self.meta.unit.as_ref().map(|unit| match unit {
            rawbridge::ChromatogramUnit::Other(name) => name.clone(),
            known => name(known),
        })
    }

    /// The polarity.
    #[getter]
    fn polarity(&self) -> String {
        name(self.meta.polarity)
    }

    /// Q1 m/z of an SRM transition, or the m/z of a SIM ion.
    #[getter]
    fn precursor_mz(&self) -> Option<f64> {
        self.meta.precursor_mz
    }

    /// Q3 m/z of an SRM transition.
    #[getter]
    fn product_mz(&self) -> Option<f64> {
        self.meta.product_mz
    }

    /// Collision energy in eV.
    #[getter]
    fn collision_energy(&self) -> Option<f64> {
        self.meta.collision_energy
    }

    fn __len__(&self, py: Python<'_>) -> PyResult<usize> {
        self.time.bind(py).len()
    }

    /// A chromatogram without points is still a chromatogram.
    fn __bool__(&self) -> bool {
        true
    }

    fn __reduce__<'py>(
        &self,
        py: Python<'py>,
    ) -> PyResult<(Bound<'py, PyAny>, Bound<'py, PyTuple>)> {
        self.reduce(py)
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!(
            "Chromatogram(index={}, native_id={}, kind='{}', {} points)",
            self.meta.index,
            PyString::new(py, &self.meta.native_id).repr()?,
            self.kind(),
            self.time.bind(py).len()?,
        ))
    }
}

/// The chromatograms of a run, a sequence that reads each one when asked for.
#[pyclass(module = "rawbridge", frozen, sequence)]
struct Chromatograms {
    run: Py<Run>,
    len: usize,
}

impl Chromatograms {
    fn read(&self, py: Python<'_>, index: usize) -> PyResult<Chromatogram> {
        let get = |run: &rawbridge::Run| run.chromatograms()?.get(index);
        let mut c = self.run.get().read(py, get)?;
        Ok(Chromatogram {
            time: PyArray1::from_vec(py, std::mem::take(&mut c.time)).unbind(),
            values: PyArray1::from_vec(py, std::mem::take(&mut c.values)).unbind(),
            meta: c,
        })
    }
}

#[pymethods]
impl Chromatograms {
    fn __len__(&self) -> usize {
        self.len
    }

    fn __getitem__<'py>(&self, index: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let names = ("chromatogram", "chromatograms");
        arguments::items(index, self.len, names, |at| self.read(index.py(), at))
    }

    fn __iter__(list: Bound<'_, Self>) -> ChromatogramIterator {
        ChromatogramIterator {
            list: list.unbind(),
            next: AtomicUsize::new(0),
        }
    }

    fn __repr__(&self) -> String {
        format!("<rawbridge.Chromatograms, {}>", self.len)
    }
}

/// An iterator over chromatograms. One that cannot be read raises; `next` goes on after it.
#[pyclass(module = "rawbridge", frozen)]
struct ChromatogramIterator {
    list: Py<Chromatograms>,
    next: AtomicUsize,
}

#[pymethods]
impl ChromatogramIterator {
    fn __iter__(iterator: Bound<'_, Self>) -> Bound<'_, Self> {
        iterator
    }

    fn __next__(&self, py: Python<'_>) -> PyResult<Option<Chromatogram>> {
        let list = self.list.get();
        match advance(&self.next, list.len) {
            Some(index) => list.read(py, index).map(Some),
            None => Ok(None),
        }
    }
}

/// Take the next index below `len`; it stays at the end, however often it is called after it.
fn advance(next: &AtomicUsize, len: usize) -> Option<usize> {
    let step = |i| (i < len).then_some(i + 1);
    next.try_update(Ordering::Relaxed, Ordering::Relaxed, step)
        .ok()
}

/// Open an acquisition. The format is detected from the content, not the file name.
///
/// `settings` has the keys of the Rust `Settings`, for example
/// `{"peak_picking": {"enabled": True}, "denoise": [{"ms_levels": "2-", "top_n": 150}]}`.
/// What is not named keeps its default. An unknown key or a wrong value is an `InvalidInputError`,
/// also a `ValueError`, that names the setting. Numbers and booleans of numpy are accepted.
#[pyfunction]
#[pyo3(signature = (path, *, settings = None))]
fn open(
    py: Python<'_>,
    path: &Bound<'_, PyAny>,
    settings: Option<&Bound<'_, PyAny>>,
) -> PyResult<Run> {
    let path = arguments::path(path)?;
    let settings = settings::settings(settings)?;
    let (run, warnings) = detached(py, || rawbridge::open_with(&path, &settings));
    let opened = run.map(|run| Run {
        path: run.path().to_path_buf(),
        format: run.format(),
        open: RwLock::new(Some(Arc::new(run))),
        warned: Mutex::default(),
    });
    match opened {
        Ok(run) => {
            run.warn(py, warnings)?;
            Ok(run)
        }
        Err(e) => {
            for message in warnings {
                warn(py, &message)?;
            }
            Err(e)
        }
    }
}

/// Return the format of a path, as `Run.format` names it, without opening it.
#[pyfunction]
fn detect(py: Python<'_>, path: &Bound<'_, PyAny>) -> PyResult<String> {
    let path = arguments::path(path)?;
    let (format, _) = detached(py, || rawbridge::detect(&path));
    Ok(format?.to_string())
}

#[pymodule]
fn _rawbridge(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add_class::<Run>()?;
    m.add_class::<Spectra>()?;
    m.add_class::<Spectrum>()?;
    m.add_class::<Precursor>()?;
    m.add_class::<IonMobility>()?;
    m.add_class::<IonMobilityArray>()?;
    m.add_class::<QuadrupoleRangeArray>()?;
    m.add_class::<RunInfo>()?;
    m.add_class::<CvTerm>()?;
    m.add_class::<InstrumentConfiguration>()?;
    m.add_class::<Software>()?;
    m.add_class::<Chromatogram>()?;
    m.add_class::<Chromatograms>()?;
    m.add_class::<ChromatogramIterator>()?;
    m.add_class::<MassAnalyzer>()?;
    m.add_class::<ReadReport>()?;
    m.add_class::<tdf::TdfReader>()?;
    m.add_class::<tdf::TdfFrames>()?;
    m.add_class::<tdf::TdfFrame>()?;
    m.add_class::<tdf::PrecursorSpectra>()?;
    m.add_class::<tdf::PrecursorSpectrum>()?;
    m.add_function(wrap_pyfunction!(open, m)?)?;
    m.add_function(wrap_pyfunction!(detect, m)?)?;
    pickling::add_functions(m)
}
