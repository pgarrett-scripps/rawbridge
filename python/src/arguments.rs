//! Arguments from Python: paths, numbers with a range, indices and slices.

use crate::exceptions::MissingFileError;
use pyo3::IntoPyObjectExt;
use pyo3::exceptions::{PyIndexError, PyOverflowError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyList, PySlice};
use std::path::PathBuf;

/// ENOENT, the same number on every platform.
const NOT_FOUND: i32 = 2;

/// A path given as text, bytes or a path object.
pub(crate) fn path(given: &Bound<'_, PyAny>) -> PyResult<PathBuf> {
    let text = given
        .py()
        .import("os")?
        .call_method1("fsdecode", (given,))?;
    let path: PathBuf = text.extract()?;
    let why = if path.as_os_str().is_empty() {
        "the path is empty"
    } else if path.starts_with("~") && path.symlink_metadata().is_err() {
        "no such file: ~ is not expanded, give pathlib.Path(path).expanduser()"
    } else {
        return Ok(path);
    };
    Err(MissingFileError::new_err((NOT_FOUND, why, text.unbind())))
}

/// The number `given` for `name`. One out of its range is a ValueError that states the range.
pub(crate) fn number<'py, T>(name: &str, range: &str, given: &Bound<'py, PyAny>) -> PyResult<T>
where
    T: for<'a> FromPyObject<'a, 'py, Error = PyErr>,
{
    given.extract().map_err(|e: PyErr| {
        if e.is_instance_of::<PyOverflowError>(given.py()) {
            PyValueError::new_err(format!("{name} must be {range}, got {given}"))
        } else {
            e
        }
    })
}

/// `ms_level` as an argument.
pub(crate) fn ms_level(given: &Bound<'_, PyAny>) -> PyResult<u8> {
    number("ms_level", "from 0 to 255", given)
}

/// `index` as Python counts, a negative one from the end, among `len` items called `names` (one and
/// many).
pub(crate) fn position(
    index: &Bound<'_, PyAny>,
    len: usize,
    names: (&str, &str),
) -> PyResult<usize> {
    let position = match index.extract::<isize>() {
        Ok(at) if at < 0 => len.checked_sub(at.unsigned_abs()),
        Ok(at) => Some(at.unsigned_abs()),
        Err(e) if e.is_instance_of::<PyOverflowError>(index.py()) => None,
        Err(e) => return Err(e),
    };
    let (one, many) = names;
    position.filter(|&at| at < len).ok_or_else(|| {
        PyIndexError::new_err(format!(
            "{one} index {index} is out of range: the run has {len} {many}"
        ))
    })
}

/// The item at `index`, or a list of those in a slice.
pub(crate) fn items<'py, T>(
    index: &Bound<'py, PyAny>,
    len: usize,
    names: (&str, &str),
    read: impl Fn(usize) -> PyResult<T>,
) -> PyResult<Bound<'py, PyAny>>
where
    T: IntoPyObject<'py>,
{
    let py = index.py();
    let Ok(slice) = index.cast::<PySlice>() else {
        return read(position(index, len, names)?)?.into_bound_py_any(py);
    };
    let slice = slice.indices(len.try_into()?)?;
    let list = PyList::empty(py);
    let mut at = slice.start;
    for _ in 0..slice.slicelength {
        list.append(read(at.unsigned_abs())?)?;
        at += slice.step;
        py.check_signals()?;
    }
    Ok(list.into_any())
}
