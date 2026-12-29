//! Pickling of the values a run returns. The state of a value is its CBOR, which keeps every bit of a
//! number, and its numpy arrays. `copy` uses it too.

use crate::{Chromatogram, IonMobilityArray, Precursor, QuadrupoleRangeArray, RunInfo, Spectrum};
use crate::{exceptions, value_named};
use numpy::PyArray1;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyTuple};
use serde::Serialize;
use serde::de::DeserializeOwned;

/// `__reduce__`: the function that makes the value again, and its arguments.
type Reduced<'py> = PyResult<(Bound<'py, PyAny>, Bound<'py, PyTuple>)>;

type Column = Py<PyArray1<f64>>;

fn reduced<'py>(
    py: Python<'py>,
    restore: &str,
    state: impl IntoPyObject<'py, Target = PyTuple, Output = Bound<'py, PyTuple>, Error = PyErr>,
) -> Reduced<'py> {
    let restore = py.import("rawbridge._rawbridge")?.getattr(restore)?;
    Ok((restore, state.into_pyobject(py)?))
}

fn failed(e: impl std::fmt::Display) -> PyErr {
    exceptions::Error::new_err(format!("pickling: {e}"))
}

fn save<'py>(py: Python<'py>, value: &impl Serialize) -> PyResult<Bound<'py, PyBytes>> {
    let mut bytes = Vec::new();
    ciborium::into_writer(value, &mut bytes).map_err(failed)?;
    Ok(PyBytes::new(py, &bytes))
}

fn load<T: DeserializeOwned>(bytes: &[u8]) -> PyResult<T> {
    ciborium::from_reader(bytes).map_err(failed)
}

impl Spectrum {
    pub(crate) fn reduce<'py>(&self, py: Python<'py>) -> Reduced<'py> {
        let mobility = self.ion_mobility.as_ref().map(|array| {
            let array = array.get();
            (array.values.clone_ref(py), crate::name(array.unit))
        });
        let range = self.quadrupole_range.as_ref().map(|array| {
            let array = array.get();
            (array.lower.clone_ref(py), array.upper.clone_ref(py))
        });
        let (mz, intensity) = (self.mz.clone_ref(py), self.intensity.clone_ref(py));
        let state = (save(py, &self.meta)?, mz, intensity, mobility, range);
        reduced(py, "_restore_spectrum", state)
    }
}

#[pyfunction]
fn _restore_spectrum(
    py: Python<'_>,
    meta: &[u8],
    mz: Column,
    intensity: Py<PyArray1<f32>>,
    mobility: Option<(Column, String)>,
    range: Option<(Column, Column)>,
) -> PyResult<Spectrum> {
    let mobility = mobility.map(|(values, unit)| {
        let unit = value_named(unit)?;
        Ok::<_, PyErr>(IonMobilityArray { values, unit })
    });
    let range = range.map(|(lower, upper)| QuadrupoleRangeArray { lower, upper });
    Spectrum::with_arrays(py, load(meta)?, mz, intensity, mobility.transpose()?, range)
}

impl Precursor {
    pub(crate) fn reduce<'py>(&self, py: Python<'py>) -> Reduced<'py> {
        reduced(py, "_restore_precursor", (save(py, &self.0)?,))
    }
}

#[pyfunction]
fn _restore_precursor(meta: &[u8]) -> PyResult<Precursor> {
    Ok(Precursor(load(meta)?))
}

impl Chromatogram {
    pub(crate) fn reduce<'py>(&self, py: Python<'py>) -> Reduced<'py> {
        let (time, values) = (self.time.clone_ref(py), self.values.clone_ref(py));
        let state = (save(py, &self.meta)?, time, values);
        reduced(py, "_restore_chromatogram", state)
    }
}

#[pyfunction]
fn _restore_chromatogram(meta: &[u8], time: Column, values: Column) -> PyResult<Chromatogram> {
    let meta = load(meta)?;
    Ok(Chromatogram { meta, time, values })
}

impl RunInfo {
    pub(crate) fn reduce<'py>(&self, py: Python<'py>) -> Reduced<'py> {
        reduced(py, "_restore_run_info", (save(py, &self.info)?,))
    }
}

#[pyfunction]
fn _restore_run_info(py: Python<'_>, info: &[u8]) -> PyResult<RunInfo> {
    RunInfo::new(py, load(info)?)
}

pub(crate) fn add_functions(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(_restore_spectrum, m)?)?;
    m.add_function(wrap_pyfunction!(_restore_precursor, m)?)?;
    m.add_function(wrap_pyfunction!(_restore_chromatogram, m)?)?;
    m.add_function(wrap_pyfunction!(_restore_run_info, m)?)
}
