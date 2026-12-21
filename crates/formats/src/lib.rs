//! Open mass-spectrometry formats of rawbridge's msconvert port, one module and one cargo
//! feature per format. Each module was its own crate before (`rawbridge-msc-<format>`).
//!
//! An internal part of rawbridge: the API follows the pwiz code it ports and may change between
//! releases. Use the `rawbridge` library or the `rawbridge-cli` command line instead.

#[cfg(feature = "hdf5fmt")]
pub mod hdf5fmt;
#[cfg(feature = "mgf")]
pub mod mgf;
#[cfg(feature = "ms12")]
pub mod ms12;
#[cfg(feature = "mzml")]
pub mod mzml;
#[cfg(feature = "mzpeak")]
pub mod mzpeak;
#[cfg(feature = "mzxml")]
pub mod mzxml;
#[cfg(feature = "text")]
pub mod text;
