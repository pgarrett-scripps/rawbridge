//! Composition root registries. Owner: coordinator. One line per reader/writer.
//! Reader order is pwiz `ExtendedReaderList` order: `DefaultReaderList` (mzML, mzXML, MGF,
//! MS1, MS2, BTDX, mzMLb, mz5) then the vendor readers (ABI, ABI WIFF2, ABI T2D, Agilent,
//! Bruker BAF/TDF/TSF/FID/YEP/U2, Mobilion, Shimadzu, Thermo, UIMF, UNIFI, Waters).

use msc_io::{ReaderList, Writer};

/// Readers in pwiz identification order.
pub fn readers() -> ReaderList {
    let mut list = ReaderList::new();
    list.push(Box::new(msc_mzml::read::ReaderMzML));
    list.push(Box::new(msc_mzxml::MzXMLReader));
    list.push(Box::new(msc_mgf::MgfReader));
    list.push(Box::new(msc_ms12::ReaderMS1));
    list.push(Box::new(msc_ms12::ReaderMS2));
    // BTDX: S5
    #[cfg(feature = "mzmlb")]
    {
        list.push(Box::new(msc_hdf5fmt::ReaderMzMLb));
        list.push(Box::new(msc_hdf5fmt::ReaderMz5));
    }
    #[cfg(not(feature = "mzmlb"))]
    list.push(Box::new(no_hdf5::Reader));
    // vendor readers: S4
    list.push(Box::new(msc_reader_sciex::ReaderABI));
    list.push(Box::new(msc_reader_sciex::ReaderABIWiff2));
    list.push(Box::new(msc_reader_agilent::ReaderAgilent));
    list.push(Box::new(msc_reader_shimadzu::ReaderShimadzu));
    list.push(Box::new(msc_reader_thermo::ReaderThermo));
    msc_reader_waters::register_lockmass_downcast();
    list.push(Box::new(msc_reader_waters::ReaderWaters));
    list.push(Box::new(msc_reader_bruker_baf::ReaderBrukerBaf));
    list.push(Box::new(msc_reader_bruker::ReaderBruker));
    // msconvert-rs extra (not in pwiz): last, so it only sees inputs no pwiz reader accepts
    list.push(Box::new(msc_mzpeak::ReaderMzPeak));
    list
}

/// Writers, one per output format.
pub fn writers() -> Vec<Box<dyn Writer>> {
    let mut list: Vec<Box<dyn Writer>> = vec![
        Box::new(msc_mzml::write::MzMLWriter),
        Box::new(msc_mzxml::MzXMLWriter),
        Box::new(msc_mgf::MgfWriter),
        Box::new(msc_text::TextSerializer),
    ];
    for w in msc_ms12::MSnWriter::all() {
        list.push(Box::new(w));
    }
    #[cfg(feature = "mzmlb")]
    {
        list.push(Box::new(msc_hdf5fmt::Mz5Writer));
        list.push(Box::new(msc_hdf5fmt::MzMLbWriter));
    }
    #[cfg(not(feature = "mzmlb"))]
    {
        list.push(Box::new(no_hdf5::Writer(msc_io::Format::Mz5)));
        list.push(Box::new(no_hdf5::Writer(msc_io::Format::MzMLb)));
    }
    // msconvert-rs extra (experimental, not in pwiz): --mzPeak
    list.push(Box::new(msc_mzpeak::MzPeakWriter));
    list
}

/// Stand-ins for the mzMLb and mz5 reader and writers when the HDF5 C library is not built in
/// (cargo feature `mzmlb` off): they claim HDF5 input and mzMLb/mz5 output so the user gets an
/// error naming the feature, not "unknown format".
#[cfg(not(feature = "mzmlb"))]
mod no_hdf5 {
    use msc_io::{Error, Format, Progress, ReaderConfig, Result, WriteConfig};
    use msc_model::MSData;
    use std::io::Write;

    /// The HDF5 file signature (mzMLb and mz5 both start with it).
    const HDF5_SIGNATURE: [u8; 8] = [0x89, b'H', b'D', b'F', b'\r', b'\n', 0x1a, b'\n'];

    pub(crate) fn unavailable(what: &str) -> Error {
        Error::Unsupported(format!(
            "{what} needs the HDF5 library, which this rawbridge was built without: \
             rebuild with --features mzmlb (cargo install rawbridge-cli --features mzmlb)"
        ))
    }

    /// Accepts any HDF5 file (mzMLb or mz5) and fails on read.
    pub(crate) struct Reader;

    impl msc_io::Reader for Reader {
        fn type_name(&self) -> &'static str {
            "mzMLb/mz5"
        }
        fn identify(&self, _path: &str, head: &[u8]) -> Option<&'static str> {
            head.starts_with(&HDF5_SIGNATURE).then_some("mzMLb/mz5")
        }
        fn read(
            &self,
            path: &str,
            _head: &[u8],
            _run_index: usize,
            _config: &ReaderConfig,
        ) -> Result<MSData> {
            Err(unavailable(&format!("reading {path} (HDF5: mzMLb or mz5)")))
        }
    }

    /// `--mzMLb` or `--mz5` output; fails before writing anything.
    pub(crate) struct Writer(pub(crate) Format);

    impl msc_io::Writer for Writer {
        fn format(&self) -> Format {
            self.0
        }
        fn write(
            &self,
            _msd: &MSData,
            _out: &mut dyn Write,
            _config: &WriteConfig,
            _progress: &mut dyn Progress,
        ) -> Result<()> {
            Err(unavailable(&format!("writing {} output", self.0)))
        }
    }
}
