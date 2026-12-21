// Ported from ProteoWizard pwiz/data/msdata/Serializer_MSn.cpp, SpectrumList_MSn.cpp and
// DefaultReaderList.cpp (Reader_MSn) at ed8dc8a (Apache-2.0). See NOTICE.

//! MS1, CMS1, MS2 and CMS2 (plus the binary BMS1/BMS2 variants pwiz can read) readers and
//! writers (owner: S2-ms12).
//!
//! | pwiz | here |
//! | --- | --- |
//! | `MSn_Type` | [`MSnType`] |
//! | `MSnHeader` | [`MSnHeader`] |
//! | `Serializer_MSn` | [`SerializerMSn`] |
//! | `SpectrumList_MSn` | [`SpectrumListMSn`] |
//! | `Reader_MS1`, `Reader_MS2` (`Reader_MSn`) | [`ReaderMS1`], [`ReaderMS2`] |
//! | `MSDataFile::write` for `Format_MS1/CMS1/MS2/CMS2` | [`MSnWriter`] |
//!
//! Which spectra go where (pwiz `Serializer_MSn::Impl::write`): MS1 and CMS1 files take
//! spectra with ms level 1; MS2 and CMS2 files take ms level 2 spectra that have a precursor
//! with at least one selected ion. Every other spectrum is skipped.

#![warn(missing_docs)]

mod cstr;
mod header;
mod reader;
mod serializer;
mod spectrum_list;

pub use header::{MSnHeader, ctime_now};
pub use reader::{ReaderMS1, ReaderMS2, fill_in_common_metadata};
pub use serializer::{MSnWriter, SerializerMSn};
pub use spectrum_list::SpectrumListMSn;

/// pwiz `MSn_Type`. The discriminants are the values written as the binary file type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MSnType {
    /// `MSn_Type_UNKNOWN`
    Unknown = 0,
    /// `.bms1`: binary MS1
    Bms1 = 1,
    /// `.cms1`: compressed binary MS1
    Cms1 = 2,
    /// `.bms2`: binary MS2
    Bms2 = 3,
    /// `.cms2`: compressed binary MS2
    Cms2 = 4,
    /// `.ms1`: text MS1
    Ms1 = 5,
    /// `.ms2`: text MS2
    Ms2 = 6,
}

impl MSnType {
    /// True for the MS1 family (`.ms1`, `.cms1`, `.bms1`).
    pub fn is_ms1(self) -> bool {
        matches!(self, MSnType::Ms1 | MSnType::Bms1 | MSnType::Cms1)
    }

    /// True for the text formats (`.ms1`, `.ms2`).
    pub fn is_text(self) -> bool {
        matches!(self, MSnType::Ms1 | MSnType::Ms2)
    }

    /// True for the zlib-compressed binary formats (`.cms1`, `.cms2`).
    pub fn is_compressed(self) -> bool {
        matches!(self, MSnType::Cms1 | MSnType::Cms2)
    }

    /// The msconvert output format, if msconvert can write this type.
    pub fn format(self) -> Option<rawbridge_msdata::io::Format> {
        match self {
            MSnType::Ms1 => Some(rawbridge_msdata::io::Format::Ms1),
            MSnType::Cms1 => Some(rawbridge_msdata::io::Format::Cms1),
            MSnType::Ms2 => Some(rawbridge_msdata::io::Format::Ms2),
            MSnType::Cms2 => Some(rawbridge_msdata::io::Format::Cms2),
            _ => None,
        }
    }

    /// The type for an msconvert output format.
    pub fn from_format(format: rawbridge_msdata::io::Format) -> Option<MSnType> {
        match format {
            rawbridge_msdata::io::Format::Ms1 => Some(MSnType::Ms1),
            rawbridge_msdata::io::Format::Cms1 => Some(MSnType::Cms1),
            rawbridge_msdata::io::Format::Ms2 => Some(MSnType::Ms2),
            rawbridge_msdata::io::Format::Cms2 => Some(MSnType::Cms2),
            _ => None,
        }
    }

    /// The type from a file name (pwiz `Reader_MSn::read`'s `has_extension` chain:
    /// case-insensitive, a trailing `.gz` is ignored).
    pub fn from_filename(filename: &str) -> MSnType {
        for (ext, t) in [
            (".ms1", MSnType::Ms1),
            (".cms1", MSnType::Cms1),
            (".bms1", MSnType::Bms1),
            (".ms2", MSnType::Ms2),
            (".cms2", MSnType::Cms2),
            (".bms2", MSnType::Bms2),
        ] {
            if has_extension(filename, ext) {
                return t;
            }
        }
        MSnType::Unknown
    }
}

/// pwiz `has_extension` (DefaultReaderList.cpp): true if the name ends with `ext` or
/// `ext.gz`, case-insensitively.
pub(crate) fn has_extension(filename: &str, ext: &str) -> bool {
    let lower = filename.to_ascii_lowercase();
    let name = lower.strip_suffix(".gz").unwrap_or(&lower);
    name.ends_with(&ext.to_ascii_lowercase())
}

/// The proton mass pwiz uses (`pwiz::chemistry::Proton`).
pub const PROTON: f64 = 1.00727646688;

// Fixed field sizes of the binary formats (pwiz `sizeIntMSn` and friends).
pub(crate) const SIZE_INT: usize = 4;
pub(crate) const SIZE_FLOAT: usize = 4;
pub(crate) const SIZE_DOUBLE: usize = 8;
pub(crate) const SIZE_CHARGE: usize = 12;
pub(crate) const SIZE_EZ: usize = 20;
pub(crate) const SIZE_PEAK: usize = 12;
