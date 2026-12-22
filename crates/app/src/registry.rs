//! Composition root registries. Owner: coordinator. One line per reader/writer.
//! Reader order is pwiz `ExtendedReaderList` order: `DefaultReaderList` (mzML, mzXML, MGF,
//! MS1, MS2, BTDX, mzMLb, mz5) then the vendor readers (ABI, ABI WIFF2, ABI T2D, Agilent,
//! Bruker BAF/TDF/TSF/FID/YEP/U2, Mobilion, Shimadzu, Thermo, UIMF, UNIFI, Waters).

use rawbridge_msdata::io::{ReaderList, Writer};

/// Readers in pwiz identification order.
pub fn readers() -> ReaderList {
    let mut list = ReaderList::new();
    list.push(Box::new(rawbridge_formats::mzml::read::ReaderMzML));
    list.push(Box::new(rawbridge_formats::mzxml::MzXMLReader));
    list.push(Box::new(rawbridge_formats::mgf::MgfReader));
    list.push(Box::new(rawbridge_formats::ms12::ReaderMS1));
    list.push(Box::new(rawbridge_formats::ms12::ReaderMS2));
    // BTDX: S5
    list.push(Box::new(rawbridge_formats::hdf5fmt::ReaderMzMLb));
    list.push(Box::new(rawbridge_formats::hdf5fmt::ReaderMz5));
    // vendor readers: S4
    list.push(Box::new(rawbridge::adapters::sciex::ReaderABI));
    list.push(Box::new(rawbridge::adapters::sciex::ReaderABIWiff2));
    list.push(Box::new(rawbridge::adapters::agilent::ReaderAgilent));
    list.push(Box::new(rawbridge::adapters::mobilion::ReaderMobilion));
    list.push(Box::new(rawbridge::adapters::shimadzu::ReaderShimadzu));
    list.push(Box::new(rawbridge::adapters::thermo::ReaderThermo));
    rawbridge::adapters::register_stored_centroids();
    rawbridge::adapters::waters::register_lockmass_downcast();
    list.push(Box::new(rawbridge::adapters::waters::ReaderWaters));
    list.push(Box::new(rawbridge::adapters::bruker_baf::ReaderBrukerBaf));
    list.push(Box::new(rawbridge::adapters::bruker::ReaderBruker));
    // msconvert-rs extra (not in pwiz): last, so it only sees inputs no pwiz reader accepts
    list.push(Box::new(rawbridge_formats::mzpeak::ReaderMzPeak));
    list
}

/// Writers, one per output format.
pub fn writers() -> Vec<Box<dyn Writer>> {
    let mut list: Vec<Box<dyn Writer>> = vec![
        Box::new(rawbridge_formats::mzml::write::MzMLWriter),
        Box::new(rawbridge_formats::mzxml::MzXMLWriter),
        Box::new(rawbridge_formats::mgf::MgfWriter),
        Box::new(rawbridge_formats::text::TextSerializer),
    ];
    for w in rawbridge_formats::ms12::MSnWriter::all() {
        list.push(Box::new(w));
    }
    // Without feature `hdf5-c-write`: `--mz5` fails before writing, naming the feature, and
    // mzMLb is written by hdf5-pure (HDF5 1.10 format, a note on stderr)
    list.push(Box::new(rawbridge_formats::hdf5fmt::Mz5Writer));
    list.push(Box::new(rawbridge_formats::hdf5fmt::MzMLbWriter));
    // msconvert-rs extra (experimental, not in pwiz): --mzPeak
    list.push(Box::new(rawbridge_formats::mzpeak::MzPeakWriter));
    list
}
