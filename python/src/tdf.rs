//! timsTOF frames, tables and merged ddaPASEF precursors: `Run.tdf()`.

use crate::{Run, arguments, detached, exceptions};
use numpy::{AllowTypeChange, PyArray1, PyArrayLike1, PyArrayMethods};
use pyo3::exceptions::{PyKeyError, PyOverflowError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict};
use rawbridge::bruker::tdf::{Error, ErrorKind, MobilityModel, MzModel, Polarity, SqlValue};
use rawbridge::bruker::{
    AcquisitionType, Frame, FrameInfo, PasefFrameMsMsInfo, PrecursorMerging,
    PrecursorSpectra as Spectra, PrecursorSpectrum as Merged, TdfReader as Reader,
};
use std::borrow::Borrow;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

type TdfResult<T> = Result<T, Error>;

fn exception(error: &Error) -> PyErr {
    let text = error.to_string();
    match error.kind() {
        ErrorKind::Io => exceptions::IoError::new_err(text),
        ErrorKind::Unsupported | ErrorKind::ResourceLimit => {
            exceptions::UnsupportedError::new_err(text)
        }
        ErrorKind::Database | ErrorKind::CorruptData => exceptions::CorruptError::new_err(text),
        _ => exceptions::Error::new_err(text),
    }
}

/// Read from the timsTOF reader of `run` without the GIL.
fn read<T: Send>(
    py: Python<'_>,
    run: &Run,
    f: impl FnOnce(&Reader) -> TdfResult<T> + Send,
) -> PyResult<T> {
    run.read(py, |run| Ok(f(run.tdf()?)))?
        .map_err(|e| exception(&e))
}

/// Compute without the GIL.
fn compute<T: Send>(py: Python<'_>, f: impl FnOnce() -> TdfResult<T> + Send) -> PyResult<T> {
    detached(py, || Ok(f())).0?.map_err(|e| exception(&e))
}

/// A dictionary of numpy columns, one per expression over the rows.
macro_rules! columns {
    ($py:expr, $rows:expr, { $($name:literal: $type:ty = $value:expr,)+ }) => {{
        let rows = $rows;
        let columns = PyDict::new($py);
        $(
            let column: Vec<$type> = rows.iter().map($value).collect();
            columns.set_item($name, PyArray1::from_vec($py, column))?;
        )+
        Ok(columns)
    }};
}

/// A number that can be missing, as numpy has it.
fn number(value: Option<f64>) -> f64 {
    value.unwrap_or(f64::NAN)
}

fn windows<'py>(py: Python<'py>, rows: &[PasefFrameMsMsInfo]) -> PyResult<Bound<'py, PyDict>> {
    columns!(py, rows, {
        "frame": u64 = |r| r.frame,
        "scan_num_begin": u32 = |r| r.scan_num_begin,
        "scan_num_end": u32 = |r| r.scan_num_end,
        "isolation_mz": f64 = |r| r.isolation_mz,
        "isolation_width": f64 = |r| r.isolation_width,
        "collision_energy": f64 = |r| r.collision_energy,
        "precursor": f64 = |r| number(r.precursor.map(|id| id as f64)),
    })
}

fn no_frame(id: impl std::fmt::Display) -> PyErr {
    PyKeyError::new_err(format!("the run has no frame {id}"))
}

/// The timsTOF frames and tables of a run, as stored. Made by `Run.tdf`.
///
/// It reads through the run: once that is closed, reading is a `ValueError`. Scans count from 0 and
/// scan ranges leave their end out. Tables are dictionaries of numpy columns, ready for a data
/// frame, with the names of the Rust structs. A column whose values can be missing is float64, with
/// NaN for a missing one.
#[pyclass(module = "rawbridge", frozen)]
pub(crate) struct TdfReader {
    run: Py<Run>,
}

impl TdfReader {
    pub(crate) fn new(run: Bound<'_, Run>) -> PyResult<Self> {
        run.get().read(run.py(), |run| run.tdf().map(|_| ()))?;
        Ok(Self { run: run.unbind() })
    }

    fn frame_of(&self, py: Python<'_>, id: u64) -> PyResult<TdfFrame> {
        let (info, frame, mz, mobility) = read(py, self.run.get(), |tdf| {
            let frame = match tdf.frame(id) {
                Some(_) => Some(tdf.read_frame(id)?),
                None => None,
            };
            let info = tdf.frame(id).cloned();
            Ok((info, frame, tdf.mz_model(id), tdf.mobility_model(id)))
        })?;
        let (Some(info), Some(frame)) = (info, frame) else {
            return Err(no_frame(id));
        };
        TdfFrame::new(py, info, frame, mz, mobility)
    }
}

#[pymethods]
impl TdfReader {
    /// The acquisition type, from the MS/MS types of the frames.
    #[getter]
    fn acquisition_type(&self, py: Python<'_>) -> PyResult<&'static str> {
        Ok(
            match read(py, self.run.get(), |tdf| Ok(tdf.acquisition_type()))? {
                AcquisitionType::DdaPasef => "dda_pasef",
                AcquisitionType::DiaPasef => "dia_pasef",
                AcquisitionType::PrmPasef => "prm_pasef",
                _ => "unknown",
            },
        )
    }

    /// The `GlobalMetadata` table.
    #[getter]
    fn metadata<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let entries: Vec<(String, SqlValue)> = read(py, self.run.get(), |tdf| {
            let entries = tdf.global_metadata().iter();
            Ok(entries.map(|(k, v)| (k.to_string(), v.clone())).collect())
        })?;
        let metadata = PyDict::new(py);
        for (key, value) in entries {
            match value {
                SqlValue::Null => metadata.set_item(key, py.None())?,
                SqlValue::Integer(value) => metadata.set_item(key, value)?,
                SqlValue::Real(value) => metadata.set_item(key, value)?,
                SqlValue::Text(value) => metadata.set_item(key, value)?,
                SqlValue::Blob(value) => metadata.set_item(key, PyBytes::new(py, &value))?,
            }
        }
        Ok(metadata)
    }

    /// Read the frame with this `Frames.Id`. `KeyError` when the run has none.
    fn frame(&self, py: Python<'_>, id: &Bound<'_, PyAny>) -> PyResult<TdfFrame> {
        match id.extract() {
            Ok(id) => self.frame_of(py, id),
            Err(e) if e.is_instance_of::<PyOverflowError>(py) => Err(no_frame(id)),
            Err(e) => Err(e),
        }
    }

    /// Iterate over the frames by id, or over those of one MS level.
    #[pyo3(signature = (*, ms_level = None))]
    fn frames(slf: Bound<'_, Self>, ms_level: Option<&Bound<'_, PyAny>>) -> PyResult<TdfFrames> {
        let ms_level = ms_level.map(arguments::ms_level).transpose()?;
        let ids = read(slf.py(), slf.get().run.get(), |tdf| {
            let wanted = |info: &&FrameInfo| ms_level.is_none() || info.ms_level() == ms_level;
            Ok(tdf.frames().filter(wanted).map(|info| info.id).collect())
        })?;
        Ok(TdfFrames {
            tdf: slf.unbind(),
            ids,
            next: AtomicUsize::new(0),
        })
    }

    /// Return the `Frames` table: `id`, `rt` in seconds, `msms_type`, `ms_level`, `polarity`
    /// (1 or -1), `scan_count`, `peak_count`, `max_intensity`, `summed_intensities`,
    /// `accumulation_time_ms` and `ramp_time_ms`.
    fn frame_table<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let rows: Vec<FrameInfo> = read(py, self.run.get(), |tdf| {
            Ok(tdf.frames().cloned().collect())
        })?;
        columns!(py, rows, {
            "id": u64 = |r| r.id,
            "rt": f64 = |r| r.retention_time_seconds,
            "msms_type": u32 = |r| r.msms_type,
            "ms_level": f64 = |r| number(r.ms_level().map(f64::from)),
            "polarity": f64 = |r| match r.polarity {
                Polarity::Positive => 1.0,
                Polarity::Negative => -1.0,
                Polarity::Unknown => f64::NAN,
            },
            "scan_count": usize = |r| r.scan_count,
            "peak_count": usize = |r| r.peak_count,
            "max_intensity": f64 = |r| number(r.max_intensity.map(|i| i as f64)),
            "summed_intensities": f64 = |r| number(r.summed_intensities.map(|i| i as f64)),
            "accumulation_time_ms": f64 = |r| number(r.accumulation_time_ms),
            "ramp_time_ms": f64 = |r| number(r.ramp_time_ms),
        })
    }

    /// Return `PasefFrameMsMsInfo`, the isolations of a ddaPASEF run: `frame`, `scan_num_begin`,
    /// `scan_num_end`, `isolation_mz`, `isolation_width`, `collision_energy` and `precursor`.
    fn pasef_windows<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let rows = read(py, self.run.get(), Reader::pasef_frame_msms_info)?;
        windows(py, &rows)
    }

    /// Return `Precursors` of a ddaPASEF run: `id`, `largest_peak_mz`, `average_mz`,
    /// `monoisotopic_mz`, `charge`, `scan_number` (the apex, with a fraction), `intensity` and
    /// `parent`, the survey frame.
    fn precursors<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let rows = read(py, self.run.get(), Reader::precursors)?;
        columns!(py, rows, {
            "id": u64 = |r| r.id,
            "largest_peak_mz": f64 = |r| r.largest_peak_mz,
            "average_mz": f64 = |r| r.average_mz,
            "monoisotopic_mz": f64 = |r| number(r.monoisotopic_mz),
            "charge": f64 = |r| number(r.charge.map(|z| z as f64)),
            "scan_number": f64 = |r| number(r.scan_number),
            "intensity": f64 = |r| r.intensity,
            "parent": f64 = |r| number(r.parent.map(|id| id as f64)),
        })
    }

    /// Return `DiaFrameMsMsInfo` of a diaPASEF run: `frame` and `window_group`.
    fn dia_frames<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let rows = read(py, self.run.get(), Reader::dia_frame_msms_info)?;
        columns!(py, rows, {
            "frame": u64 = |r| r.frame,
            "window_group": u32 = |r| r.window_group,
        })
    }

    /// Return `DiaFrameMsMsWindows` of a diaPASEF run: `window_group`, `scan_num_begin`,
    /// `scan_num_end`, `isolation_mz`, `isolation_width` and `collision_energy`.
    fn dia_windows<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let rows = read(py, self.run.get(), Reader::dia_frame_msms_windows)?;
        columns!(py, rows, {
            "window_group": u32 = |r| r.window_group,
            "scan_num_begin": u32 = |r| r.scan_num_begin,
            "scan_num_end": u32 = |r| r.scan_num_end,
            "isolation_mz": f64 = |r| r.isolation_mz,
            "isolation_width": f64 = |r| r.isolation_width,
            "collision_energy": f64 = |r| r.collision_energy,
        })
    }

    /// Return the MS2 spectra of a ddaPASEF run, merged per precursor over its frames.
    ///
    /// The points of equal TOF index are summed, every sum gets those up to `smoothing_window` TOF
    /// indices away added, and of two peaks up to `centroiding_window` apart the more intense one
    /// is kept. 0 turns a step off. `UnsupportedError` for another acquisition type.
    ///
    /// A mobility calibration that is not supported is an `UnsupportedError` when a spectrum is
    /// read. With `ion_mobility=False` the calibration is not read, and `one_over_k0` and
    /// `precursor_one_over_k0` are `None`.
    #[pyo3(
        signature = (*, smoothing_window = None, centroiding_window = None, ion_mobility = true),
        text_signature = "($self, *, smoothing_window=1, centroiding_window=1, ion_mobility=True)"
    )]
    fn precursor_spectra(
        &self,
        py: Python<'_>,
        smoothing_window: Option<&Bound<'_, PyAny>>,
        centroiding_window: Option<&Bound<'_, PyAny>>,
        ion_mobility: bool,
    ) -> PyResult<PrecursorSpectra> {
        let window = |name, given: Option<&Bound<'_, PyAny>>| match given {
            Some(given) => arguments::number(name, "from 0 to 4294967295", given),
            None => Ok(1),
        };
        let mut merging = PrecursorMerging::default();
        merging.smoothing_window = window("smoothing_window", smoothing_window)?;
        merging.centroiding_window = window("centroiding_window", centroiding_window)?;
        merging.ion_mobility = ion_mobility;
        let open = OpenRun(self.run.get().get_open()?);
        Ok(PrecursorSpectra {
            run: self.run.clone_ref(py),
            spectra: compute(py, || Spectra::new(open, merging))?,
        })
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        let kind = self.acquisition_type(py)?;
        let frames = read(py, self.run.get(), |tdf| Ok(tdf.frames().count()))?;
        Ok(format!("<rawbridge.TdfReader {kind}, {frames} frames>"))
    }
}

/// An iterator over the frames of a run, one in memory at a time.
#[pyclass(module = "rawbridge", frozen)]
pub(crate) struct TdfFrames {
    tdf: Py<TdfReader>,
    ids: Vec<u64>,
    next: AtomicUsize,
}

#[pymethods]
impl TdfFrames {
    fn __iter__(iterator: Bound<'_, Self>) -> Bound<'_, Self> {
        iterator
    }

    fn __next__(&self, py: Python<'_>) -> PyResult<Option<TdfFrame>> {
        match self.ids.get(self.next.fetch_add(1, Ordering::Relaxed)) {
            Some(&id) => self.tdf.get().frame_of(py, id).map(Some),
            None => {
                // stay at the end however often it is called
                self.next.store(self.ids.len(), Ordering::Relaxed);
                Ok(None)
            }
        }
    }
}

/// One timsTOF frame. The arrays belong to it and outlive the run.
///
/// The points of scan `i` are `scan_offsets[i]:scan_offsets[i + 1]`.
#[pyclass(module = "rawbridge", frozen)]
pub(crate) struct TdfFrame {
    info: FrameInfo,
    /// Where each scan starts in the point arrays; one entry more than there are scans.
    #[pyo3(get)]
    scan_offsets: Py<PyArray1<usize>>,
    /// The TOF index of every point, ascending within a scan.
    #[pyo3(get)]
    tof_indices: Py<PyArray1<u32>>,
    /// The counts of every point as stored, not normalized to an accumulation time.
    #[pyo3(get)]
    intensities: Py<PyArray1<u32>>,
    /// Return the calibrated m/z of TOF indices, by default of every point of the frame.
    mz: PyResult<MzModel>,
    mobility: PyResult<MobilityModel>,
}

fn model<T: Copy>(py: Python<'_>, model: &PyResult<T>) -> PyResult<T> {
    model.as_ref().copied().map_err(|e| e.clone_ref(py))
}

impl TdfFrame {
    fn new(
        py: Python<'_>,
        info: FrameInfo,
        frame: Frame,
        mz: TdfResult<MzModel>,
        mobility: TdfResult<MobilityModel>,
    ) -> PyResult<Self> {
        Ok(Self {
            info,
            scan_offsets: PyArray1::from_vec(py, frame.scan_offsets).unbind(),
            tof_indices: PyArray1::from_vec(py, frame.tof_indices).unbind(),
            intensities: PyArray1::from_vec(py, frame.intensities).unbind(),
            mz: mz.map_err(|e| exception(&e)),
            mobility: mobility.map_err(|e| exception(&e)),
        })
    }

    fn scan_count(&self, py: Python<'_>) -> PyResult<usize> {
        Ok(self.scan_offsets.bind(py).len()?.saturating_sub(1))
    }
}

/// Numbers from Python: an array of any numeric type, or a list.
type Numbers<'py> = PyArrayLike1<'py, f64, AllowTypeChange>;

/// `f` of every value, as a new array.
fn convert<'py>(
    py: Python<'py>,
    values: Numbers<'py>,
    f: impl Fn(f64) -> TdfResult<f64> + Send,
) -> PyResult<Bound<'py, PyArray1<f64>>> {
    let values = values.as_array().to_vec();
    let converted = compute(py, || values.into_iter().map(f).collect())?;
    Ok(PyArray1::from_vec(py, converted))
}

#[pymethods]
impl TdfFrame {
    /// `Frames.Id`.
    #[getter]
    fn id(&self) -> u64 {
        self.info.id
    }

    /// Retention time in seconds.
    #[getter]
    fn rt(&self) -> f64 {
        self.info.retention_time_seconds
    }

    /// 1, or 2 for an MS/MS frame, with or without PASEF; `None` for an unknown type.
    #[getter]
    fn ms_level(&self) -> Option<u8> {
        self.info.ms_level()
    }

    /// Accumulation time in milliseconds.
    #[getter]
    fn accumulation_time_ms(&self) -> Option<f64> {
        self.info.accumulation_time_ms
    }

    /// Return the scan of every point.
    fn scan_indices<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyArray1<u32>>> {
        let offsets = self.scan_offsets.bind(py).to_vec()?;
        let points = self.tof_indices.bind(py).len()?;
        let mut scans = Vec::with_capacity(points);
        for (scan, range) in offsets.windows(2).enumerate() {
            // numpy lets a caller write to the offsets
            let end = range[1].min(points);
            scans.resize(end.max(scans.len()), scan as u32);
        }
        Ok(PyArray1::from_vec(py, scans))
    }

    /// Return the calibrated m/z of TOF indices, by default of every point of the frame.
    #[pyo3(signature = (tof_indices = None))]
    fn mz<'py>(
        &self,
        py: Python<'py>,
        tof_indices: Option<Numbers<'py>>,
    ) -> PyResult<Bound<'py, PyArray1<f64>>> {
        let model = model(py, &self.mz)?;
        if let Some(tof_indices) = tof_indices {
            return convert(py, tof_indices, move |tof| model.mz(tof));
        }
        let tof_indices = self.tof_indices.bind(py).to_vec()?;
        let mz = compute(py, || {
            let mz = tof_indices.into_iter().map(|tof| model.mz(f64::from(tof)));
            mz.collect()
        })?;
        Ok(PyArray1::from_vec(py, mz))
    }

    /// Return the calibrated 1/K0 of scans in V·s/cm², by default of every scan of the frame.
    ///
    /// `frame.one_over_k0()[frame.scan_indices()]` has one value per point.
    #[pyo3(signature = (scans = None))]
    fn one_over_k0<'py>(
        &self,
        py: Python<'py>,
        scans: Option<Numbers<'py>>,
    ) -> PyResult<Bound<'py, PyArray1<f64>>> {
        let model = model(py, &self.mobility)?;
        if let Some(scans) = scans {
            return convert(py, scans, move |scan| model.one_over_k0(scan));
        }
        let scans = 0..self.scan_count(py)?;
        let k0 = compute(py, || {
            scans.map(|scan| model.one_over_k0(scan as f64)).collect()
        })?;
        Ok(PyArray1::from_vec(py, k0))
    }

    /// Return the TOF indices, with a fraction, of m/z values.
    fn tof_index<'py>(
        &self,
        py: Python<'py>,
        mz: Numbers<'py>,
    ) -> PyResult<Bound<'py, PyArray1<f64>>> {
        let model = model(py, &self.mz)?;
        convert(py, mz, move |mz| model.tof_index(mz))
    }

    /// Return the scans, with a fraction, of 1/K0 values.
    fn scan_number<'py>(
        &self,
        py: Python<'py>,
        one_over_k0: Numbers<'py>,
    ) -> PyResult<Bound<'py, PyArray1<f64>>> {
        let model = model(py, &self.mobility)?;
        convert(py, one_over_k0, move |k0| model.scan_number(k0))
    }

    fn __len__(&self, py: Python<'_>) -> PyResult<usize> {
        self.tof_indices.bind(py).len()
    }

    fn __bool__(&self) -> bool {
        true
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!(
            "<rawbridge.TdfFrame {}, {} scans, {} points>",
            self.info.id,
            self.scan_count(py)?,
            self.__len__(py)?
        ))
    }
}

/// Keeps the run of [`PrecursorSpectra`] open. `TdfReader::new` has checked that it has a reader.
struct OpenRun(Arc<rawbridge::Run>);

impl Borrow<Reader> for OpenRun {
    fn borrow(&self) -> &Reader {
        self.0.tdf().expect("a timsTOF run")
    }
}

/// The merged MS2 spectra of a ddaPASEF run, by precursor id. Each is read when asked for.
#[pyclass(module = "rawbridge", frozen)]
pub(crate) struct PrecursorSpectra {
    run: Py<Run>,
    spectra: Spectra<OpenRun>,
}

#[pymethods]
impl PrecursorSpectra {
    fn __len__(&self) -> usize {
        self.spectra.len()
    }

    fn __getitem__<'py>(&self, index: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        self.run.get().get_open()?;
        let py = index.py();
        let names = ("precursor spectrum", "precursor spectra");
        arguments::items(index, self.spectra.len(), names, |at| {
            let (spectrum, mz) = compute(py, || {
                let spectrum = self.spectra.get(at)?;
                let mz = self.spectra.mz(&spectrum)?;
                Ok((spectrum, mz))
            })?;
            PrecursorSpectrum::new(py, spectrum, mz)
        })
    }

    /// `Precursors.Id` of every spectrum.
    #[getter]
    fn precursor_ids<'py>(&self, py: Python<'py>) -> Bound<'py, PyArray1<u64>> {
        let ids = (0..self.spectra.len()).filter_map(|at| self.spectra.precursor_id(at));
        PyArray1::from_vec(py, ids.collect())
    }

    /// Return the index of the spectrum of this precursor. None when it was not isolated.
    fn find(&self, precursor_id: &Bound<'_, PyAny>) -> PyResult<Option<usize>> {
        match precursor_id.extract() {
            Ok(id) => Ok(self.spectra.find(id)),
            // a number no id can be
            Err(e) if e.is_instance_of::<PyOverflowError>(precursor_id.py()) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn __repr__(&self) -> String {
        format!("<rawbridge.PrecursorSpectra {}>", self.spectra.len())
    }
}

/// The MS2 spectrum of one ddaPASEF precursor, merged over its frames.
#[pyclass(module = "rawbridge", frozen, get_all)]
pub(crate) struct PrecursorSpectrum {
    /// `Precursors.Id`.
    precursor_id: u64,
    /// The precursor's monoisotopic m/z as recorded, when it was found.
    monoisotopic_mz: Option<f64>,
    /// The precursor's charge state, when known.
    charge: Option<i64>,
    /// The scan of the precursor's apex, with a fraction.
    scan_number: Option<f64>,
    /// The precursor's intensity in the survey frame.
    precursor_intensity: f64,
    /// The survey frame.
    parent: Option<u64>,
    /// The retention time of the survey frame in seconds, when the file has the frame.
    rt: Option<f64>,
    /// The polarity of the precursor's MS2 frames.
    polarity: &'static str,
    /// The 1/K0 of the precursor's apex in V·s/cm².
    ///
    /// `None` when the file has no apex, or when read with `ion_mobility=False`.
    precursor_one_over_k0: Option<f64>,
    /// The precursor's isolations, with the columns of `TdfReader.pasef_windows`: scans,
    /// isolation window and collision energy.
    windows: Py<PyDict>,
    /// The frame of each isolation, without the frames that have no points.
    frames: Py<PyArray1<u64>>,
    /// The TOF index of every peak, ascending.
    tof_indices: Py<PyArray1<u32>>,
    /// The summed stored counts of every peak, not normalized to an accumulation time.
    ///
    /// A run opened with `ddapasef_ms2` normalizes every frame to 100 ms before it merges. That can
    /// change the more intense of two neighbouring points, so a few peaks can differ.
    intensities: Py<PyArray1<u64>>,
    /// The calibrated m/z of every peak.
    mz: Py<PyArray1<f64>>,
    /// The 1/K0 of every peak in V·s/cm², the mean over its points weighted by
    /// their intensities.
    ///
    /// `None` when read with `ion_mobility=False`.
    one_over_k0: Option<Py<PyArray1<f64>>>,
}

impl PrecursorSpectrum {
    fn new(py: Python<'_>, spectrum: Merged, mz: Vec<f64>) -> PyResult<Self> {
        let precursor = spectrum.precursor;
        Ok(Self {
            precursor_id: precursor.id,
            monoisotopic_mz: precursor.monoisotopic_mz,
            charge: precursor.charge,
            scan_number: precursor.scan_number,
            precursor_intensity: precursor.intensity,
            parent: precursor.parent,
            rt: spectrum.rt,
            polarity: match spectrum.polarity {
                Polarity::Positive => "positive",
                Polarity::Negative => "negative",
                Polarity::Unknown => "unknown",
            },
            precursor_one_over_k0: spectrum.precursor_one_over_k0,
            windows: windows(py, &spectrum.windows)?.unbind(),
            frames: PyArray1::from_vec(py, spectrum.frames).unbind(),
            tof_indices: PyArray1::from_vec(py, spectrum.tof_indices).unbind(),
            intensities: PyArray1::from_vec(py, spectrum.intensities).unbind(),
            mz: PyArray1::from_vec(py, mz).unbind(),
            one_over_k0: spectrum
                .one_over_k0
                .map(|k0| PyArray1::from_vec(py, k0).unbind()),
        })
    }
}

#[pymethods]
impl PrecursorSpectrum {
    fn __len__(&self, py: Python<'_>) -> PyResult<usize> {
        self.mz.bind(py).len()
    }

    fn __bool__(&self) -> bool {
        true
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!(
            "<rawbridge.PrecursorSpectrum precursor={}, {} peaks>",
            self.precursor_id,
            self.__len__(py)?
        ))
    }
}
