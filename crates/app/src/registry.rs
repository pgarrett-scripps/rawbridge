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
    list.push(Box::new(msc_hdf5fmt::ReaderMzMLb));
    list.push(Box::new(msc_hdf5fmt::ReaderMz5));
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
    // Without feature `hdf5-c-write`: `--mz5` fails before writing, naming the feature, and
    // mzMLb is written by hdf5-pure (HDF5 1.10 format, a note on stderr)
    list.push(Box::new(msc_hdf5fmt::Mz5Writer));
    list.push(Box::new(msc_hdf5fmt::MzMLbWriter));
    // msconvert-rs extra (experimental, not in pwiz): --mzPeak
    list.push(Box::new(msc_mzpeak::MzPeakWriter));
    list
}
