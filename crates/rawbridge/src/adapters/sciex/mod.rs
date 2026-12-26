// Ported from ProteoWizard pwiz/data/vendor_readers/ABI/Reader_ABI.cpp and Reader_ABI.hpp at
// ed8dc8a (Apache-2.0). See NOTICE.

//! SCIEX WIFF reader (owner: S4-sciex).
//!
//! A port of pwiz `Reader_ABI`, `SpectrumList_ABI` and `ChromatogramList_ABI` at ed8dc8a onto
//! the open decoder `sage-plus-sciex` (a fork of OpenReadout `openreadout-sciex`, MIT OR Apache-2.0). pwiz answers its
//! vendor-API calls with the SCIEX WIFF SDK; `wiff` reconstructs those answers from the file's
//! streams and from black-box comparison with msconvert output, for the acquisitions verified
//! against oracle fixtures only: single-period, single-experiment, positive MRM from Analyst
//! QTRAP instruments, unscheduled or scheduled (sMRM), with LC pressure and flow traces;
//! positive SWATH (one TOF MS experiment then TOF product-ion windows, ZenoTOF 7600, SCIEX OS);
//! and data-dependent (IDA) TOF in either polarity (TripleTOF 5600, 5600+ and 6600, ZenoTOF 7600), in
//! profile. Everything else (ion trap and quadrupole scans, SIM, DynaMRM, negative MRM,
//! polarity switching, vendor centroiding of TOF data, `.wiff2`) fails closed with the mode
//! named.
//! See docs/differences/reader-sciex.md.

mod chromatogram_list;
pub mod detail;
mod spectrum_list;
mod wiff;

pub use chromatogram_list::ChromatogramListABI;
pub use spectrum_list::SpectrumListABI;

use detail::{InstrumentModel, IonSourceType, translate_as_instrument_configuration};
use rawbridge_msdata::io::{Error, Reader, ReaderConfig, Result};
use rawbridge_msdata::model::*;
use rawbridge_msdata::warning::warn;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use wiff::{GridScan, Instrument, ScanData, WiffFile};

fn iends_with(path: &str, ext: &str) -> bool {
    path.len() >= ext.len()
        && path.as_bytes()[path.len() - ext.len()..].eq_ignore_ascii_case(ext.as_bytes())
}

/// pwiz `Reader_ABI` ("Sciex WIFF", `.wiff`).
#[derive(Clone, Copy, Debug, Default)]
pub struct ReaderABI;

/// pwiz `Reader_ABI_WIFF2` ("Sciex WIFF2", `.wiff2`). WIFF2 files are encrypted; this reader
/// identifies them and refuses to read them.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReaderABIWiff2;

const WIFF2_REFUSED: &str = "[Reader_ABI::read()] ABSciex WIFF2 reader not implemented: .wiff2 files are encrypted and are not read; convert them with SCIEX software or point at the .wiff file instead";

impl Reader for ReaderABIWiff2 {
    fn type_name(&self) -> &'static str {
        "Sciex WIFF2"
    }

    fn identify(&self, path: &str, _head: &[u8]) -> Option<&'static str> {
        iends_with(path, ".wiff2").then_some("Sciex WIFF2")
    }

    fn run_count(&self, _path: &str, _head: &[u8]) -> Result<usize> {
        Err(Error::Unsupported(WIFF2_REFUSED.into()))
    }

    fn read(&self, _: &str, _: &[u8], _: usize, _: &ReaderConfig) -> Result<MSData> {
        Err(Error::Unsupported(WIFF2_REFUSED.into()))
    }

    fn read_ids(&self, _path: &str, _head: &[u8]) -> Result<Vec<String>> {
        Err(Error::Unsupported(WIFF2_REFUSED.into()))
    }
}

impl Reader for ReaderABI {
    fn type_name(&self) -> &'static str {
        "Sciex WIFF"
    }

    /// pwiz `Reader_ABI::identify`: the extension only.
    fn identify(&self, path: &str, _head: &[u8]) -> Option<&'static str> {
        iends_with(path, ".wiff").then_some("Sciex WIFF")
    }

    /// pwiz `read(filename, head, results)`: one run per sample.
    fn run_count(&self, path: &str, _head: &[u8]) -> Result<usize> {
        Ok(WiffFile::sample_names(Path::new(path))?.len())
    }

    /// pwiz `Reader_ABI::read(filename, head, result, runIndex, config)`.
    fn read(
        &self,
        path: &str,
        _head: &[u8],
        run_index: usize,
        config: &ReaderConfig,
    ) -> Result<MSData> {
        check_config(config)?;
        let wiff = Arc::new(WiffFile::open_run(Path::new(path), run_index)?);
        if wiff.swath.is_some() {
            check_swath_config(config)?;
        }
        let mut msd = MSData::new();
        let sl = SpectrumListABI::new(wiff.clone(), run_index, config.clone())?;
        let cl = ChromatogramListABI::new(wiff.clone(), config.clone());
        fill_in_metadata(path, &mut msd, &wiff, config, sl, cl)?;
        Ok(msd)
    }

    /// pwiz `readIds`: the sample names.
    fn read_ids(&self, path: &str, _head: &[u8]) -> Result<Vec<String>> {
        WiffFile::sample_names(Path::new(path))
    }
}

/// Reader::Config settings whose effect on SCIEX data is unverified fail closed.
fn check_config(config: &ReaderConfig) -> Result<()> {
    if config.srm_as_spectra && config.accept_zero_length_spectra {
        return Err(Error::Unsupported(
            "[Reader_ABI] srmAsSpectra with acceptZeroLengthSpectra is not supported: the spectra pwiz lists from the vendor TIC are unverified".into(),
        ));
    }
    if config.srm_as_spectra && config.ignore_zero_intensity_points {
        return Err(Error::Unsupported(
            "[Reader_ABI] srmAsSpectra with ignoreZeroIntensityPoints is not supported: the vendor's zero filtering of SRM spectra is unverified".into(),
        ));
    }
    if !config.adjust_unknown_time_zones_to_host_time_zone {
        return Err(Error::Unsupported(
            "[Reader_ABI] adjustUnknownTimeZonesToHostTimeZone=false is not supported: only the default acquisition time handling is verified".into(),
        ));
    }
    Ok(())
}

/// Reader::Config settings whose effect on SWATH spectra is unverified fail closed.
fn check_swath_config(config: &ReaderConfig) -> Result<()> {
    if config.ignore_zero_intensity_points {
        return Err(Error::Unsupported(
            "[Reader_ABI] ignoreZeroIntensityPoints on SWATH TOF spectra is not supported: the vendor's zero filtering of profile TOF spectra is unverified".into(),
        ));
    }
    if config.accept_zero_length_spectra {
        return Err(Error::Unsupported(
            "[Reader_ABI] acceptZeroLengthSpectra on SWATH TOF data is not supported: the spectra pwiz lists for scans without data are unverified".into(),
        ));
    }
    Ok(())
}

/// SHA-1 of a source file whose pwiz name differs in case from the file on a case-sensitive
/// file system (`X_AQ.wiff.scan` vs `X_aq.wiff.scan`). msconvert hashes source files by
/// location + name, which finds the file on Windows; here the reader supplies the hash.
fn sha1_of(path: &Path) -> Result<String> {
    use sha1::{Digest, Sha1};
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha1::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// The model of `instrument`, `Unknown` where it cannot be told. As pwiz's `instrumentMetadataError`, a
/// name that is not known is an error with `unknown_instrument_is_error` (msconvert's default) and a
/// warning without; a log that names no mass spectrometer is never an error.
fn instrument_model(instrument: &Instrument, config: &ReaderConfig) -> Result<InstrumentModel> {
    if let Some(model) = instrument.model() {
        return Ok(model);
    }
    let Some(name) = &instrument.name else {
        warn(
            "[Reader_ABI::fillInMetadata] the sample log names no mass spectrometer; the instrument model is unknown",
        );
        return Ok(InstrumentModel::Unknown);
    };
    let msg = format!(
        "[Reader_ABI::fillInMetadata] unable to determine instrument model (unknown instrument type: {name})"
    );
    if config.unknown_instrument_is_error {
        return Err(Error::Malformed(format!(
            "{msg}; if you want to convert the file anyway, use the ignoreUnknownInstrumentError flag"
        )));
    }
    warn(&msg);
    Ok(InstrumentModel::Unknown)
}

/// pwiz `fillInMetadata`.
fn fill_in_metadata(
    wiffpath: &str,
    msd: &mut MSData,
    wiff: &WiffFile,
    config: &ReaderConfig,
    mut sl: SpectrumListABI,
    mut cl: ChromatogramListABI,
) -> Result<()> {
    msd.cvs = default_cv_list();
    let sample = &wiff.sample;
    let sample_name = sample.name.clone();

    // The experiments' spectrum types: MRM alone, or SWATH's TOF MS then TOF product ion.
    if wiff.swath.is_some() {
        msd.file_description.file_content.set_cv(MS_MS1_spectrum);
        msd.file_description.file_content.set_cv(MS_MSn_spectrum);
    } else {
        // MRM experiments give SRM chromatograms; grid scans (Q1, product ion, EPI) MS1 or MSn
        // spectra (PXD009850: SRM then MSn; MTBLS15115: MS1 alone for a Q1 run).
        if wiff.experiments.iter().any(|e| e.product_ion.is_none()) {
            msd.file_description
                .file_content
                .set_cv(MS_SRM_chromatogram);
        }
        // Precursor ion and neutral loss scans give their own spectrum types (MTBLS143 SGN).
        let grid_level = |l: i32| {
            wiff.experiments.iter().any(|e| {
                e.product_ion
                    .as_ref()
                    .is_some_and(|p| p.ms_level == l && p.scan == GridScan::Other)
            })
        };
        let grid_scan = |k: GridScan| {
            wiff.experiments
                .iter()
                .any(|e| e.product_ion.as_ref().is_some_and(|p| p.scan == k))
        };
        if grid_scan(GridScan::PrecursorIon) {
            msd.file_description
                .file_content
                .set_cv(MS_precursor_ion_spectrum);
        }
        if grid_scan(GridScan::NeutralLoss) {
            msd.file_description
                .file_content
                .set_cv(MS_constant_neutral_loss_spectrum);
        }
        if grid_level(1) {
            msd.file_description.file_content.set_cv(MS_MS1_spectrum);
        }
        if grid_level(2) {
            msd.file_description.file_content.set_cv(MS_MSn_spectrum);
        }
    }

    let p = PathBuf::from(wiffpath);
    let file_name = p
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let parent = match p.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let location = std::path::absolute(&parent)
        .unwrap_or(parent)
        .display()
        .to_string();
    let location = if location.is_empty() {
        ".".to_string()
    } else {
        location
    };
    let location = format!("file://{location}");

    let mut sf = SourceFile::new("WIFF", file_name.clone(), location.clone());
    sf.set_cv(MS_WIFF_nativeID_format);
    sf.set_cv(MS_ABI_WIFF_format);
    let sf = Arc::new(sf);
    msd.file_description.source_file_ptrs.push(sf.clone());
    msd.run.default_source_file_ptr = Some(sf);

    // A SourceFile for the .scan file (pwiz: if `wiffpath + ".scan"` exists, which on Windows
    // matches case-insensitively).
    // None where the scans are in the `.wiff` itself (MTBLS664).
    if let ScanData::File(scan_path) = &wiff.scan_data {
        let scan_name = format!("{file_name}.scan");
        let mut scan_sf = SourceFile::new("WIFFSCAN", scan_name.clone(), location);
        scan_sf.set_cv(MS_WIFF_nativeID_format);
        scan_sf.set_cv(MS_ABI_WIFF_format);
        if scan_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            != Some(scan_name)
        {
            scan_sf.set_value(MS_SHA_1, sha1_of(scan_path)?);
        }
        msd.file_description
            .source_file_ptrs
            .push(Arc::new(scan_sf));
    }

    // bfs::basename: the file name without its extension.
    msd.id = p
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !sample_name.is_empty() {
        let sample_count = wiff.sample_count;
        if sample_count == 1 && sample_name.contains(&msd.id) {
            msd.id = sample_name;
        } else if sample_count > 1 || !msd.id.contains(&sample_name) {
            msd.id = format!("{}-{sample_name}", msd.id);
        }
    }

    let mut acquisition_software = Software::new("Analyst");
    acquisition_software.set_cv(MS_Analyst);
    acquisition_software.version = "unknown".into();
    let acquisition_software = Arc::new(acquisition_software);
    msd.software_ptrs.push(acquisition_software.clone());

    let mut software_pwiz = Software::new("pwiz_Reader_ABI");
    software_pwiz.set_cv(MS_pwiz);
    software_pwiz.version = "3.0.26121".into();
    let software_pwiz = Arc::new(software_pwiz);
    msd.software_ptrs.push(software_pwiz.clone());

    let mut dp = DataProcessing::new("pwiz_Reader_ABI_conversion");
    let mut pm = ProcessingMethod {
        software_ptr: Some(software_pwiz),
        ..Default::default()
    };
    pm.set_cv(MS_Conversion_to_mzML);
    dp.processing_methods.push(pm);
    let dp = Arc::new(dp);
    sl.set_data_processing_ptr(dp.clone());
    cl.set_data_processing_ptr(dp);

    // pwiz passes IonSpray whatever the source.
    let model = instrument_model(&sample.instrument, config)?;
    let mut ic = translate_as_instrument_configuration(model, IonSourceType::IonSpray)?;
    ic.software_ptr = Some(acquisition_software);
    // "N/A" is pwiz's value for a sample without one.
    let serial_number = sample.instrument.serial_number.as_deref().unwrap_or("N/A");
    if !serial_number.is_empty() {
        ic.set_value(MS_instrument_serial_number, serial_number.to_string());
    }
    let ic = Arc::new(ic);
    msd.instrument_configuration_ptrs.push(ic.clone());
    msd.run.default_instrument_configuration_ptr = Some(ic.clone());
    sl.set_default_instrument_configuration(Some(ic));

    msd.run.id = msd.id.clone();
    msd.run.start_time_stamp = sample.start_time_stamp.clone();
    msd.run.spectrum_list_ptr = Some(Arc::new(sl));
    msd.run.chromatogram_list_ptr = Some(Arc::new(cl));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_by_extension_only() {
        assert_eq!(ReaderABI.identify("a/B.WIFF", &[]), Some("Sciex WIFF"));
        assert_eq!(ReaderABI.identify("a/b.wiff.scan", &[]), None);
        assert_eq!(ReaderABI.identify("a/b.wiff2", &[]), None);
        assert_eq!(
            ReaderABIWiff2.identify("a/b.wiff2", &[]),
            Some("Sciex WIFF2")
        );
        assert_eq!(ReaderABIWiff2.identify("a/b.wiff", &[]), None);
    }

    #[test]
    fn wiff2_is_refused() {
        let e = ReaderABIWiff2
            .read("x.wiff2", &[], 0, &ReaderConfig::default())
            .unwrap_err();
        assert!(matches!(e, Error::Unsupported(_)), "{e}");
    }

    #[test]
    fn unverified_configs_fail_closed() {
        let cfg = ReaderConfig {
            srm_as_spectra: true,
            accept_zero_length_spectra: true,
            ..Default::default()
        };
        assert!(check_config(&cfg).is_err());
        assert!(check_config(&ReaderConfig::default()).is_ok());
    }
}
