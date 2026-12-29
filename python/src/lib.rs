//! Python bindings of [`rawbridge`]. The Python side is documented in `python/rawbridge/_rawbridge.pyi`.
//!
//! Every read runs without the GIL. A panic becomes a `rawbridge.Error`, never an interpreter crash.

mod guard;
mod tdf;

use numpy::{PyArray1, PyArrayMethods};
use pyo3::exceptions::{PyIndexError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyString, PyTuple};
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

/// An ion mobility value and its unit.
#[pyclass(module = "rawbridge", frozen, eq)]
#[derive(Clone, PartialEq)]
struct IonMobility {
    #[pyo3(get)]
    value: f64,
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
    #[pyo3(get)]
    values: Py<PyArray1<f64>>,
    unit: rawbridge::IonMobilityUnit,
}

#[pymethods]
impl IonMobilityArray {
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
    lower: Py<PyArray1<f64>>,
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
    #[getter]
    fn accession(&self) -> &str {
        self.0.accession()
    }

    #[getter]
    fn name(&self) -> &str {
        self.0.name()
    }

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
    #[getter]
    fn mz(&self) -> Option<f64> {
        self.0.mz()
    }

    #[getter]
    fn isolation_window(&self) -> Option<(f64, f64)> {
        self.0.isolation_window()
    }

    #[getter]
    fn selected_mz(&self) -> Option<f64> {
        self.0.selected_mz
    }

    #[getter]
    fn isolation_target_mz(&self) -> Option<f64> {
        self.0.isolation_target_mz
    }

    #[getter]
    fn isolation_lower_offset(&self) -> Option<f64> {
        self.0.isolation_lower_offset
    }

    #[getter]
    fn isolation_upper_offset(&self) -> Option<f64> {
        self.0.isolation_upper_offset
    }

    #[getter]
    fn charge(&self) -> Option<i32> {
        self.0.charge
    }

    #[getter]
    fn intensity(&self) -> Option<f64> {
        self.0.intensity
    }

    #[getter]
    fn ion_mobility(&self) -> Option<IonMobility> {
        self.0.ion_mobility.map(Into::into)
    }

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

    #[getter]
    fn collision_energy(&self) -> Option<f64> {
        self.0.collision_energy
    }

    #[getter]
    fn collision_energy_is_normalized(&self) -> bool {
        self.0.collision_energy_is_normalized
    }

    #[getter]
    fn spectrum_ref(&self) -> Option<&str> {
        self.0.spectrum_ref.as_deref()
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

/// One spectrum. `meta` has everything but the arrays, which numpy owns.
#[pyclass(module = "rawbridge", frozen)]
struct Spectrum {
    meta: rawbridge::Spectrum,
    #[pyo3(get)]
    mz: Py<PyArray1<f64>>,
    #[pyo3(get)]
    intensity: Py<PyArray1<f32>>,
    #[pyo3(get)]
    ion_mobility: Option<Py<IonMobilityArray>>,
    #[pyo3(get)]
    quadrupole_range: Option<Py<QuadrupoleRangeArray>>,
    #[pyo3(get)]
    precursors: Py<PyTuple>,
}

impl Spectrum {
    /// Move the arrays of `s` into numpy; nothing is copied.
    fn new(py: Python<'_>, mut s: rawbridge::Spectrum) -> PyResult<Self> {
        let mz = PyArray1::from_vec(py, std::mem::take(&mut s.mz)).unbind();
        let intensity = PyArray1::from_vec(py, std::mem::take(&mut s.intensity)).unbind();
        let ion_mobility = s
            .ion_mobility
            .take()
            .map(|array| {
                let values = PyArray1::from_vec(py, array.values).unbind();
                let unit = array.unit;
                Py::new(py, IonMobilityArray { values, unit })
            })
            .transpose()?;
        let quadrupole_range = s
            .quadrupole_range
            .take()
            .map(|array| {
                let lower = PyArray1::from_vec(py, array.lower).unbind();
                let upper = PyArray1::from_vec(py, array.upper).unbind();
                Py::new(py, QuadrupoleRangeArray { lower, upper })
            })
            .transpose()?;
        let precursors = s
            .precursors
            .iter()
            .map(|p| Py::new(py, Precursor(p.clone())))
            .collect::<PyResult<Vec<_>>>()?;
        Ok(Spectrum {
            meta: s,
            mz,
            intensity,
            ion_mobility,
            quadrupole_range,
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
    #[getter]
    fn index(&self) -> usize {
        self.meta.index
    }

    #[getter]
    fn native_id(&self) -> &str {
        &self.meta.native_id
    }

    #[getter]
    fn ms_level(&self) -> u8 {
        self.meta.ms_level
    }

    #[getter]
    fn spectrum_type(&self) -> Option<String> {
        self.meta.spectrum_type.as_ref().map(|kind| match kind {
            rawbridge::SpectrumType::Other(name) => name.clone(),
            known => name(known),
        })
    }

    #[getter]
    fn rt(&self) -> f64 {
        self.meta.rt
    }

    #[getter]
    fn rt_minutes(&self) -> f64 {
        self.meta.rt_minutes()
    }

    #[getter]
    fn polarity(&self) -> String {
        name(self.meta.polarity)
    }

    #[getter]
    fn centroided(&self) -> bool {
        self.meta.centroided
    }

    #[getter]
    fn scan_ion_mobility(&self) -> Option<IonMobility> {
        self.meta.scan_ion_mobility.map(Into::into)
    }

    #[getter]
    fn ion_mobility_range(&self) -> Option<(f64, f64)> {
        self.meta.ion_mobility_range
    }

    #[getter]
    fn faims_cv(&self) -> Option<f64> {
        self.meta.faims_cv
    }

    #[getter]
    fn injection_time_ms(&self) -> Option<f64> {
        self.meta.injection_time_ms
    }

    #[getter]
    fn tic(&self) -> Option<f64> {
        self.meta.tic
    }

    #[getter]
    fn base_peak_mz(&self) -> Option<f64> {
        self.meta.base_peak_mz
    }

    #[getter]
    fn base_peak_intensity(&self) -> Option<f64> {
        self.meta.base_peak_intensity
    }

    #[getter]
    fn scan_window(&self) -> Option<(f64, f64)> {
        self.meta.scan_window
    }

    #[getter]
    fn filter_string(&self) -> Option<&str> {
        self.meta.filter_string.as_deref()
    }

    #[getter]
    fn mass_analyzer(&self) -> Option<MassAnalyzer> {
        self.meta.mass_analyzer.clone().map(MassAnalyzer)
    }

    #[getter]
    fn metadata_only(&self) -> bool {
        self.meta.metadata_only
    }

    /// A copy of this spectrum without its points of zero intensity.
    fn drop_zero_intensity(&self, py: Python<'_>) -> PyResult<Spectrum> {
        let mut s = self.copied(py)?;
        s.drop_zero_intensity();
        Spectrum::new(py, s)
    }

    /// A copy of this spectrum with its peaks in m/z order.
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

/// What a run has read so far.
#[pyclass(module = "rawbridge", frozen, get_all)]
struct ReadReport {
    format: Option<String>,
    spectra: usize,
    read: usize,
    metadata_only: usize,
    by_ms_level: BTreeMap<u8, usize>,
    failed: usize,
    failures: BTreeMap<String, usize>,
    centroided: usize,
    dropped_peaks: usize,
    denoised_peaks: usize,
    empty_profile_only: usize,
    msn_without_precursor_mz: usize,
    excluded: BTreeMap<String, usize>,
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
            "{} spectra in the run; {} reads with peaks, {} without, {} failed",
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

/// An open acquisition.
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

    /// `index` as Python counts: a negative one from the end.
    fn position(&self, index: isize) -> PyResult<usize> {
        position(index, self.get_open()?.len(), "spectr", ("um", "a"))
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
    #[getter]
    fn path(&self) -> PathBuf {
        self.path.clone()
    }

    #[getter]
    fn format(&self) -> String {
        self.format.to_string()
    }

    #[getter]
    fn info(&self, py: Python<'_>) -> PyResult<RunInfo> {
        let info = self.read(py, |run| run.info().cloned())?;
        let software = info.software.into_iter().map(|s| Software {
            name: s.name,
            version: s.version,
        });
        let software: Vec<_> = software.map(|s| Py::new(py, s)).collect::<PyResult<_>>()?;
        Ok(RunInfo {
            instrument_model: info.instrument_model,
            serial_number: info.serial_number,
            start_time: info.start_time,
            software: PyTuple::new(py, software)?.unbind(),
            acquisition: name(info.acquisition),
        })
    }

    #[getter]
    fn closed(&self) -> bool {
        self.get_open().is_err()
    }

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

    fn __getitem__(&self, py: Python<'_>, index: isize) -> PyResult<Spectrum> {
        let index = self.position(index)?;
        let s = self.read(py, |run| run.get(index))?;
        Spectrum::new(py, s)
    }

    fn get_metadata(&self, py: Python<'_>, index: isize) -> PyResult<Spectrum> {
        let index = self.position(index)?;
        let s = self.read(py, |run| run.get_metadata(index))?;
        Spectrum::new(py, s)
    }

    fn __iter__(run: Bound<'_, Self>) -> PyResult<Spectra> {
        Self::iterate(run, What::All)
    }

    fn ms_level(run: Bound<'_, Self>, ms_level: u8) -> PyResult<Spectra> {
        Self::iterate(run, What::Level(ms_level))
    }

    fn headers(run: Bound<'_, Self>) -> PyResult<Spectra> {
        Self::iterate(run, What::Headers)
    }

    /// The chromatograms. A run that has none gives an empty sequence.
    fn chromatograms(run: Bound<'_, Self>) -> PyResult<Chromatograms> {
        let count = |run: &rawbridge::Run| Ok(run.chromatograms()?.len());
        let len = run.get().read(run.py(), count)?;
        Ok(Chromatograms {
            run: run.unbind(),
            len,
        })
    }

    fn tdf(run: Bound<'_, Self>) -> PyResult<tdf::TdfReader> {
        tdf::TdfReader::new(run)
    }

    fn find(&self, py: Python<'_>, native_id: &str) -> PyResult<Option<usize>> {
        self.read(py, |run| Ok(run.find(native_id)))
    }

    /// The settings the run was opened with, as the dictionary `open` takes.
    fn settings_used<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let run = self.get_open()?;
        let json = serde_json::to_string(run.settings_used())
            .map_err(|e| exceptions::Error::new_err(e.to_string()))?;
        py.import("json")?.call_method1("loads", (json,))
    }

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

/// An iterator over a run. It holds no spectrum, only the next index, so threads can share it.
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

/// Instrument, software, start time and acquisition type of a run, as the file states them.
#[pyclass(module = "rawbridge", frozen, get_all)]
struct RunInfo {
    instrument_model: Option<String>,
    serial_number: Option<String>,
    start_time: Option<String>,
    software: Py<PyTuple>,
    acquisition: String,
}

#[pymethods]
impl RunInfo {
    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        let model = self.instrument_model.as_ref().into_pyobject(py)?.repr()?;
        let start = self.start_time.as_ref().into_pyobject(py)?.repr()?;
        Ok(format!(
            "RunInfo(instrument_model={model}, start_time={start}, acquisition='{}')",
            self.acquisition
        ))
    }
}

/// A program and its version.
#[pyclass(module = "rawbridge", frozen, get_all)]
struct Software {
    name: String,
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

/// One chromatogram. `meta` has everything but the arrays, which numpy owns.
#[pyclass(module = "rawbridge", frozen)]
struct Chromatogram {
    meta: rawbridge::Chromatogram,
    #[pyo3(get)]
    time: Py<PyArray1<f64>>,
    #[pyo3(get)]
    values: Py<PyArray1<f64>>,
}

#[pymethods]
impl Chromatogram {
    #[getter]
    fn index(&self) -> usize {
        self.meta.index
    }

    #[getter]
    fn native_id(&self) -> &str {
        &self.meta.native_id
    }

    #[getter]
    fn kind(&self) -> String {
        match &self.meta.kind {
            rawbridge::ChromatogramKind::Other(name) => name.clone(),
            known => name(known),
        }
    }

    #[getter]
    fn unit(&self) -> Option<String> {
        self.meta.unit.as_ref().map(|unit| match unit {
            rawbridge::ChromatogramUnit::Other(name) => name.clone(),
            known => name(known),
        })
    }

    #[getter]
    fn polarity(&self) -> String {
        name(self.meta.polarity)
    }

    #[getter]
    fn precursor_mz(&self) -> Option<f64> {
        self.meta.precursor_mz
    }

    #[getter]
    fn product_mz(&self) -> Option<f64> {
        self.meta.product_mz
    }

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

/// The chromatograms of a run, a sequence that reads each when asked for.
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

    fn __getitem__(&self, py: Python<'_>, index: isize) -> PyResult<Chromatogram> {
        self.read(py, position(index, self.len, "chromatogram", ("", "s"))?)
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

/// An iterator over chromatograms. A failed one raises, and the next call goes on after it.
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

/// `index` as Python counts, a negative one from the end, among `len` items called `stem` with the
/// singular or plural ending.
fn position(index: isize, len: usize, stem: &str, ending: (&str, &str)) -> PyResult<usize> {
    let from_start = if index < 0 {
        len.checked_sub(index.unsigned_abs())
    } else {
        Some(index.unsigned_abs())
    };
    let (one, many) = ending;
    from_start.filter(|&i| i < len).ok_or_else(|| {
        PyIndexError::new_err(format!(
            "{stem}{one} index {index} is out of range: the run has {len} {stem}{many}"
        ))
    })
}

/// Take the next index below `len`; it stays at the end, however often it is called after it.
fn advance(next: &AtomicUsize, len: usize) -> Option<usize> {
    let step = |i| (i < len).then_some(i + 1);
    next.try_update(Ordering::Relaxed, Ordering::Relaxed, step)
        .ok()
}

/// `settings` (a dictionary) as the Rust settings. An unknown key or a wrong value is a ValueError.
fn settings(settings: Option<&Bound<'_, PyDict>>) -> PyResult<rawbridge::Settings> {
    let Some(settings) = settings else {
        return Ok(rawbridge::Settings::default());
    };
    let json: String = settings
        .py()
        .import("json")?
        .call_method1("dumps", (settings,))?
        .extract()?;
    serde_json::from_str(&json).map_err(|e| {
        // serde names the key; the position in the JSON made here means nothing to the user
        let text = e.to_string();
        let what = text.split(" at line ").next().unwrap_or(&text);
        PyValueError::new_err(format!("settings: {what}"))
    })
}

/// Open an acquisition.
#[pyfunction]
#[pyo3(signature = (path, *, settings = None))]
fn open(py: Python<'_>, path: PathBuf, settings: Option<&Bound<'_, PyDict>>) -> PyResult<Run> {
    let settings = self::settings(settings)?;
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

/// The format of a path, from its content.
#[pyfunction]
fn detect(py: Python<'_>, path: PathBuf) -> PyResult<String> {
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
    m.add_function(wrap_pyfunction!(detect, m)?)
}
