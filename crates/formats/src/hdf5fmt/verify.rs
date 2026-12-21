//! Round-trip guard for the HDF5 files this crate writes.
//!
//! [`read_pure`] reads every dataset of an HDF5 file's root group with `hdf5-pure`, decoding
//! every element and resolving every variable-length member from the global heap: a heap
//! reference that names no object (the dangling references `hdf5-pure` 0.48 writes for
//! vlen members of compounds) is an error. With feature `hdf5-c-write`, [`read_libhdf5`] reads
//! the same file with the HDF5 C library, independently, and [`compare`] checks the two
//! readings value for value: every element, every compound and vlen member, every
//! attribute.
//!
//! Not part of the stable API (tests use it).

use crate::hdf5fmt::pure::{H5File, Value};
use rawbridge_msdata::io::Result;
use std::collections::BTreeMap;

/// One dataset: its elements and its attributes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DatasetDump {
    /// Every element, decoded.
    pub values: Vec<Value>,
    /// Attributes by name.
    pub attributes: BTreeMap<String, Value>,
}

/// Every dataset of a file's root group, by name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dump {
    /// Datasets by name.
    pub datasets: BTreeMap<String, DatasetDump>,
}

impl Dump {
    /// Number of variable-length members (strings and sequences) resolved.
    pub fn vlen_count(&self) -> usize {
        fn count(v: &Value) -> usize {
            match v {
                Value::VStr(_) => 1,
                Value::Seq(s) => 1 + s.iter().map(count).sum::<usize>(),
                Value::Array(s) => s.iter().map(count).sum(),
                Value::Compound(m) => m.iter().map(|(_, v)| count(v)).sum(),
                _ => 0,
            }
        }
        self.datasets
            .values()
            .flat_map(|d| d.values.iter().chain(d.attributes.values()))
            .map(count)
            .sum()
    }
}

/// Reads every dataset and attribute of `path` with `hdf5-pure`, resolving every
/// variable-length member (an error names any dangling heap reference).
pub fn read_pure(path: &str) -> Result<Dump> {
    let file = H5File::open(path, None)?;
    let mut out = Dump::default();
    for name in file.root_names()? {
        let d = file.dataset(&name)?;
        let values = d
            .read_values(&file)
            .map_err(|e| rawbridge_msdata::io::Error::Malformed(format!("dataset {name}: {e}")))?;
        let attributes = d
            .attribute_values()?
            .into_iter()
            .collect::<BTreeMap<_, _>>();
        out.datasets
            .insert(name, DatasetDump { values, attributes });
    }
    Ok(out)
}

/// Reads every dataset and attribute of `path` with the HDF5 C library.
#[cfg(feature = "hdf5-c-write")]
pub fn read_libhdf5(path: &str) -> Result<Dump> {
    crate::hdf5fmt::h5::dump(path)
}

/// The first difference between two readings, or `None` when they are equal.
pub fn compare(a: &Dump, b: &Dump) -> Option<String> {
    let names = |d: &Dump| d.datasets.keys().cloned().collect::<Vec<_>>();
    if names(a) != names(b) {
        return Some(format!("datasets differ: {:?} vs {:?}", names(a), names(b)));
    }
    for (name, x) in &a.datasets {
        let y = &b.datasets[name];
        if x.values.len() != y.values.len() {
            return Some(format!(
                "{name}: {} vs {} elements",
                x.values.len(),
                y.values.len()
            ));
        }
        if let Some(i) = (0..x.values.len()).find(|&i| x.values[i] != y.values[i]) {
            return Some(format!(
                "{name}[{i}]: {:?} vs {:?}",
                x.values[i], y.values[i]
            ));
        }
        if x.attributes != y.attributes {
            return Some(format!(
                "{name} attributes: {:?} vs {:?}",
                x.attributes, y.attributes
            ));
        }
    }
    None
}
