// Ported from ProteoWizard pwiz/data/msdata/Serializer_MGF.cpp, SpectrumList_MGF.cpp and
// DefaultReaderList.cpp (Reader_MGF) at ed8dc8a (Apache-2.0). See NOTICE.

//! MGF reader and writer (owner: S2-mgf).
//!
//! | pwiz | here |
//! | --- | --- |
//! | `Serializer_MGF::write` | [`MgfWriter`] ([`rawbridge_msdata::io::Writer`], [`rawbridge_msdata::io::Format::Mgf`]), [`write_mgf`] |
//! | `Serializer_MGF::read` | [`read_mgf_stream`] |
//! | `SpectrumList_MGF` | [`SpectrumListMgf`] |
//! | `Reader_MGF` ("Mascot Generic") | [`MgfReader`] ([`rawbridge_msdata::io::Reader`]), [`read_mgf`] |
//! | `nosci10_policy`, `os << setprecision(10)` | [`format::nosci10`], [`format::ostream_g10`] |
//!
//! Deviations from pwiz are listed in `docs/differences/mgf.md`.

pub mod format;
mod read;
mod write;

pub use read::{MgfReader, PWIZ_VERSION, ReadSeek, SpectrumListMgf, read_mgf, read_mgf_stream};
pub use write::{MgfWriter, write_mgf, write_mgf_threaded, write_mgf_with_log};
