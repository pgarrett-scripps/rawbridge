//! Writers and filters go through a list without making it keep an identity per spectrum
//! (`SpectrumList::make_spectrum_identity`): an ion mobility run has 12 million spectra, and the
//! lists of such runs keep every identity they give a reference to.

#![allow(missing_docs)]

use rawbridge_cli::report::list::StatsSpectrumList;
use rawbridge_formats::{hdf5fmt, mgf, mzml, mzxml};
use rawbridge_msdata::io::{Format, WriteConfig};
use rawbridge_msdata::model::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Counts the identities asked for by reference. `broken` spectra cannot be read.
struct Counting {
    inner: SpectrumListPtr,
    references: Arc<AtomicUsize>,
    broken: Option<usize>,
}

impl SpectrumList for Counting {
    fn size(&self) -> usize {
        self.inner.size()
    }
    fn spectrum_identity(&self, index: usize) -> Result<&SpectrumIdentity> {
        self.references.fetch_add(1, Ordering::Relaxed);
        self.inner.spectrum_identity(index)
    }
    fn make_spectrum_identity(&self, index: usize) -> Result<SpectrumIdentity> {
        self.inner.make_spectrum_identity(index)
    }
    fn spectrum(&self, index: usize, get_binary_data: bool) -> Result<SpectrumPtr> {
        if self.broken == Some(index) {
            return Err(Error::runtime("broken"));
        }
        self.inner.spectrum(index, get_binary_data)
    }
    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.inner.data_processing_ptr()
    }
}

fn run(broken: Option<usize>) -> (MSData, Arc<AtomicUsize>) {
    let mut msd = MSData::new();
    examples::initialize_tiny(&mut msd);
    let references = Arc::new(AtomicUsize::new(0));
    let list = Counting {
        inner: msd.run.spectrum_list_ptr.take().unwrap(),
        references: references.clone(),
        broken,
    };
    msd.run.spectrum_list_ptr = Some(StatsSpectrumList::wrap(Arc::new(list)).0);
    (msd, references)
}

#[test]
fn writers() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    for broken in [None, Some(1)] {
        for name in ["mzML", "mzXML", "mgf", "mzMLb", "mz5"] {
            if name == "mz5" && !cfg!(feature = "hdf5-c-write") {
                continue;
            }
            let (msd, references) = run(broken);
            let mut out = Vec::new();
            let progress = &mut rawbridge_msdata::io::NoProgress;
            let path = dir.join(format!("identities-{}.{name}", broken.is_some()));
            let path = path.to_str().unwrap();
            let hdf5 = |format| WriteConfig {
                format,
                continue_on_error: true,
                ..Default::default()
            };
            match name {
                "mzML" => {
                    let config = mzml::write::SerializerConfig {
                        indexed: true,
                        continue_on_error: true,
                        ..Default::default()
                    };
                    mzml::write::write_mzml(&msd, &mut out, &config, progress).unwrap();
                }
                "mzXML" => {
                    let config = mzxml::SerializerConfig {
                        continue_on_error: true,
                        ..Default::default()
                    };
                    mzxml::write_mzxml(&msd, &mut out, &config, progress).unwrap();
                }
                "mgf" => mgf::write_mgf(&msd, &mut out, true, progress).unwrap(),
                "mzMLb" => {
                    hdf5fmt::write_to_path(&msd, path, &hdf5(Format::MzMLb), progress).unwrap();
                }
                _ => hdf5fmt::write_to_path(&msd, path, &hdf5(Format::Mz5), progress).unwrap(),
            }
            assert!(!out.is_empty() || std::fs::metadata(path).unwrap().len() > 0);
            assert_eq!(references.load(Ordering::Relaxed), 0, "{name} {broken:?}");
        }
    }
}

#[test]
fn filters() {
    for filter in [
        "peakPicking cwt",
        "zeroSamples removeExtra",
        "threshold count 10 most-intense",
        "mzWindow [0,2000]",
        "titleMaker <RunId>.<ScanNumber>",
        "metadataFixer",
        "chargeStatePredictor",
        "msLevel 1-",
        "scanSumming",
        "sortByScanTime",
    ] {
        let (mut msd, references) = run(None);
        rawbridge_filters::wrap(&mut msd, filter).unwrap_or_else(|e| panic!("{filter}: {e}"));
        let list = msd.run.spectrum_list_ptr.unwrap();
        for i in 0..list.size() {
            let made = list.make_spectrum_identity(i).unwrap();
            assert_eq!(references.load(Ordering::Relaxed), 0, "{filter}");
            assert_eq!(&made, list.spectrum_identity(i).unwrap(), "{filter}");
            references.store(0, Ordering::Relaxed);
        }
        assert!(
            list.make_spectrum_identity(list.size()).is_err(),
            "{filter}"
        );
    }
}
