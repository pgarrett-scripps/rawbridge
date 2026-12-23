//! The ProteoWizard `pwiz::msdata` layer of rawbridge's msconvert port.
//!
//! - [`model`]: the `MSData` model (formerly the crate `rawbridge-msc-model`).
//! - [`io`]: reader, writer and conversion-driver interfaces (formerly `rawbridge-msc-io`).
//! - [`warning`]: reader warnings, on stderr and for a caller to collect.
//! - [`numcodec`]: binary data array codecs (formerly `rawbridge-msc-numcodec`).
//!
//! An internal part of rawbridge: the API follows the pwiz code it ports and may change between
//! releases. Use the `rawbridge` library or the `rawbridge-cli` command line instead.

pub mod io;
pub mod model;
pub mod numcodec;
pub mod warning;
