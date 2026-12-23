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
    list.push(Box::new(rawbridge::adapters::uimf::ReaderUimf));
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

#[cfg(test)]
mod tests {
    // Ported from ProteoWizard pwiz/data/msdata/ReaderTest.cpp (testIdentifyFileFormat) at ed8dc8a
    // (Apache-2.0). See NOTICE. Differences: rawbridge's Reader has no file extension list, so
    // those assertions have no counterpart, and mz5 (an HDF5 file, identified by content) is
    // covered in crates/formats/src/hdf5fmt/tests.rs.
    use super::readers;
    use rawbridge_msdata::io::read_head;
    use std::collections::BTreeSet;

    /// The type name the reader list gives the input.
    fn identify(path: &std::path::Path) -> Option<&'static str> {
        let path = path.to_str().unwrap();
        let head = read_head(path, 512).unwrap();
        let list = readers();
        list.identify(path, &head)
            .and_then(|r| r.identify(path, &head))
    }

    #[test]
    fn identify_file_format() {
        let dir = std::env::temp_dir().join(format!("rawbridge-readertest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, content, expected) in [
            ("testSpectraDataFile.mzedML", "<?xml?><mzML>", "mzML"),
            ("testSpectraDataFile.mzedXML", "<?xml?><mzXML>", "mzXML"),
            ("testSpectraDataFile.mGF", "MGF", "Mascot Generic"),
            ("testSpectraDataFile.Ms2", "MS2", "MS2"),
            ("testSpectraDataFile.wiFF", "WIFF", "Sciex WIFF"),
        ] {
            let path = dir.join(name);
            std::fs::write(&path, content).unwrap();
            assert_eq!(identify(&path), Some(expected), "{name}");
            std::fs::remove_file(&path).unwrap();
        }
        assert_eq!(identify(&dir), None);
        std::fs::write(
            dir.join("_FUNC42.DAT"),
            "Life, the Universe, and Everything",
        )
        .unwrap();
        assert_eq!(identify(&dir), Some("Waters RAW"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// pwiz's reader types, less the ones rawbridge does not read (T2D, UNIFI,
    /// Bruker Data Exchange XML), plus mzPeak. One reader answers for the Bruker TDF and TSF types
    /// and one for BAF, YEP, FID and U2.
    #[test]
    fn reader_types() {
        let list = readers();
        let types: Vec<&str> = list.readers().map(|r| r.type_name()).collect();
        let set: BTreeSet<&str> = types.iter().copied().collect();
        assert_eq!(set.len(), types.len(), "a type is registered twice");
        let expected: BTreeSet<&str> = [
            "mzML",
            "mzXML",
            "Mascot Generic",
            "MS1",
            "MS2",
            "mzMLb",
            "MZ5",
            "Sciex WIFF",
            "Sciex WIFF2",
            "Agilent MassHunter",
            "Shimadzu LCD",
            "Mobilion MBI",
            "UIMF",
            "Thermo RAW",
            "Waters RAW",
            "Bruker BAF",
            "Bruker Analysis",
            "mzPeak",
        ]
        .into_iter()
        .collect();
        assert_eq!(set, expected);
    }
}
