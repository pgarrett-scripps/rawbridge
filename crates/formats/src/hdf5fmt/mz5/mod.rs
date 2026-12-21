//! mz5 (`--mz5`): MSData as HDF5 compound datasets. pwiz: `pwiz/data/msdata/mz5/*`,
//! `Serializer_mz5`, `SpectrumList_mz5`, `ChromatogramList_mz5`, `Reader_mz5`.

pub(crate) mod connection;
pub mod read;
pub(crate) mod types;
#[cfg(feature = "hdf5-c-write")]
pub mod write;

pub use read::{ChromatogramListMz5, ReaderMz5, SpectrumListMz5, read_mz5};
#[cfg(feature = "hdf5-c-write")]
pub use write::{write_mz5, write_mz5_with_log};
