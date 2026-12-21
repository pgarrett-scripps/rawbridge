// Ported from ProteoWizard pwiz/data/msdata/Serializer_mzXML.cpp, SpectrumList_mzXML.cpp and
// DefaultReaderList.cpp (Reader_mzXML) at ed8dc8a (Apache-2.0). See NOTICE.

//! mzXML reader and writer (owner: S2-mzxml).
//!
//! | pwiz | here |
//! | --- | --- |
//! | `Serializer_mzXML::write` | [`MzXMLWriter`] ([`rawbridge_msdata::io::Writer`], [`rawbridge_msdata::io::Format::MzXML`]), [`write_mzxml`] |
//! | `Serializer_mzXML::Config` | [`SerializerConfig`] |
//! | `Serializer_mzXML::read` | [`serializer_read`] |
//! | `SpectrumList_mzXML` | [`SpectrumListMzXML`] |
//! | `Reader_mzXML` | [`MzXMLReader`] ([`rawbridge_msdata::io::Reader`]), [`read_mzxml`] |
//!
//! Known differences from pwiz are listed in `docs/differences/mzxml.md`.

mod common;
pub mod list;
pub mod read;
pub mod sax;
pub mod write;

pub use list::SpectrumListMzXML;
pub use read::{
    MzXMLReader, fill_in_common_metadata, read_mzxml, read_mzxml_source, serializer_read,
};
pub use sax::Source;
pub use write::{MzXMLWriter, SerializerConfig, write_mzxml, write_mzxml_with_log};
