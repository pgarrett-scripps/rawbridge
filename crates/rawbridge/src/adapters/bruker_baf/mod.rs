// Ported from ProteoWizard pwiz/data/vendor_readers/Bruker/Reader_Bruker.cpp, Reader_Bruker.hpp and
// Reader_Bruker_Detail.cpp (format, createInstrumentConfigurations, translateAsInstrumentSeries,
// translateAsAcquisitionSoftware) at ed8dc8a (Apache-2.0). See NOTICE.

//! Bruker BAF reader (owner: S4-bruker-baf).
//!
//! A port of pwiz `Reader_Bruker_BAF` (the BAF code path of `Reader_Bruker`,
//! `SpectrumList_Bruker` and `ChromatogramList_Bruker`) at ed8dc8a onto the open BAF decoder in
//! `sage-plus-baf`, a fork of OpenReadout `openreadout-bruker-tims` (MIT OR Apache-2.0). pwiz answers its vendor-API
//! calls with Bruker's BAF2SQL; `baf` reconstructs those answers from the file and from
//! black-box study of msconvert output.
//!
//! | pwiz | here |
//! | --- | --- |
//! | `Reader_Bruker_BAF` (identify, read) | [`ReaderBrukerBaf`] |
//! | `detail::Bruker::format` | [`format`] |
//! | `SpectrumList_Bruker` (BAF path) | [`SpectrumListBrukerBaf`] |
//! | `ChromatogramList_Bruker` (BAF path) | [`ChromatogramListBrukerBaf`] |
//!
//! pwiz registers `Reader_Bruker_BAF` first among the Bruker readers and its `identify`
//! recognises every Bruker format. This reader identifies BAF, BAF+U2, YEP, FID and U2 sources
//! with pwiz's names and leaves TDF and TSF to `rawbridge::adapters::bruker` (whose `identify` claims only
//! those two), so the two readers never claim the same input. BAF is read, and BAF+U2 when the
//! `.u2` is a HyStar trace file (pwiz reports nothing from it); YEP, FID and U2 alone fail
//! closed (no open decoder verified against oracle output). Within BAF, only what the oracle
//! fixtures verified is written (the apex FT-ICR CsI_Pos_0_G1_000003.d; maXis plus, compact and
//! impact II DDA from PRIDE PXD078006, PXD073886 and PXD071586; maXis negative MTBLS7727,
//! micrOTOF-Q II MTBLS2, solariX 2xR MTBLS14041 and maXis 4G PXD013039), and Q-TOF runs of other
//! writers that confirm their own decoding (`self_check`), with a warning; everything else fails
//! closed with the reason (docs/differences/reader-bruker-baf.md).

mod baf;
mod chromatogram_list;
mod self_check;
mod spectrum_list;

pub use chromatogram_list::ChromatogramListBrukerBaf;
pub use spectrum_list::SpectrumListBrukerBaf;

use crate::adapters::bruker::chromatogram_list::read_chromatography_data_sqlite;
use baf::BafData;
use rawbridge_msdata::io::{Error, Reader, ReaderConfig, Result};
use rawbridge_msdata::model::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// pwiz `Reader_Bruker_Format`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrukerFormat {
    Unknown,
    Fid,
    Yep,
    Baf,
    U2,
    BafAndU2,
    Tdf,
    Tsf,
}

fn exists_ci(dir: &Path, names: &[&str]) -> bool {
    names.iter().any(|n| dir.join(n).exists())
}

/// pwiz `detail::Bruker::format(path)`. pwiz walks the directory in file-system order; here
/// the subdirectories are visited sorted by name (as in `rawbridge::adapters::bruker`).
pub fn format(path: &str) -> BrukerFormat {
    let source = Path::new(path);
    if !source.is_dir() {
        // Special cases for direct paths to fid/Analysis.yep/Analysis.baf/.U2.
        let leaf = source
            .file_name()
            .map(|f| f.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let parent = source.parent().unwrap_or(Path::new(""));
        let ext = source
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        return if leaf == "fid" && !parent.join("analysis.baf").exists() {
            BrukerFormat::Fid
        } else if ext == ".u2" {
            BrukerFormat::U2
        } else if leaf == "analysis.yep" {
            BrukerFormat::Yep
        } else if leaf == "analysis.baf" {
            BrukerFormat::Baf
        } else if leaf == "analysis.tdf" || leaf == "analysis.tdf_bin" {
            BrukerFormat::Tdf
        } else if leaf == "analysis.tsf" || leaf == "analysis.tsf_bin" {
            BrukerFormat::Tsf
        } else {
            BrukerFormat::Unknown
        };
    }
    if exists_ci(source, &["Analysis.tdf", "analysis.tdf"]) {
        return BrukerFormat::Tdf;
    }
    if exists_ci(source, &["Analysis.tsf", "analysis.tsf"]) {
        return BrukerFormat::Tsf;
    }
    // fid-based data: the first non-dotted subdirectory decides.
    if let Ok(entries) = std::fs::read_dir(source) {
        let mut dirs: Vec<PathBuf> = entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        dirs.sort();
        for d in dirs {
            if d.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with('.'))
            {
                continue;
            }
            let fid = |p: &Path| p.join("fid").exists();
            let no_baf = |p: &Path| !exists_ci(p, &["Analysis.baf", "analysis.baf"]);
            if [
                "1/1SRef", "1SRef", "1/1SLin", "1SLin", "1/1Ref", "1Ref", "1/1Lin", "1Lin",
            ]
            .iter()
            .any(|s| fid(&d.join(s)))
                || (fid(&d) && no_baf(&d))
                || (fid(source) && no_baf(source))
            {
                return BrukerFormat::Fid;
            }
            break;
        }
    }
    if exists_ci(source, &["Analysis.yep", "analysis.yep"]) {
        return BrukerFormat::Yep;
    }
    let u2 = source
        .file_name()
        .map(|n| source.join(Path::new(n).with_extension("u2")))
        .is_some_and(|p| p.exists());
    if exists_ci(source, &["Analysis.baf", "analysis.baf"]) {
        return if u2 {
            BrukerFormat::BafAndU2
        } else {
            BrukerFormat::Baf
        };
    }
    if u2 {
        return BrukerFormat::U2;
    }
    BrukerFormat::Unknown
}

/// pwiz `Reader_Bruker_BAF` for the non-timsTOF Bruker formats.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReaderBrukerBaf;

impl Reader for ReaderBrukerBaf {
    fn type_name(&self) -> &'static str {
        "Bruker BAF"
    }

    /// pwiz `Reader_Bruker::identify`, except TDF and TSF (claimed by `rawbridge::adapters::bruker`).
    fn identify(&self, path: &str, _head: &[u8]) -> Option<&'static str> {
        match format(path) {
            BrukerFormat::Fid => Some("Bruker FID"),
            BrukerFormat::Yep => Some("Bruker YEP"),
            BrukerFormat::Baf | BrukerFormat::BafAndU2 => Some("Bruker BAF"),
            BrukerFormat::U2 => Some("Bruker U2"),
            BrukerFormat::Tdf | BrukerFormat::Tsf | BrukerFormat::Unknown => None,
        }
    }

    fn read(
        &self,
        path: &str,
        _head: &[u8],
        run_index: usize,
        config: &ReaderConfig,
    ) -> Result<MSData> {
        if run_index != 0 {
            return Err(Error::Malformed(
                "[Reader_Bruker::read] multiple runs not supported".into(),
            ));
        }
        let fmt = format(path);
        match fmt {
            // BAF+U2: read when the .u2 is the empty HyStar trace file (BafData::open checks).
            BrukerFormat::Baf | BrukerFormat::BafAndU2 => {}
            BrukerFormat::Unknown => {
                return Err(Error::Unsupported(format!(
                    "[Reader_Bruker::read] Path given ('{path}') is not a recognized Bruker format"
                )));
            }
            BrukerFormat::Tdf | BrukerFormat::Tsf => {
                return Err(Error::Unsupported(format!(
                    "[Reader_Bruker::read] '{path}' is a timsTOF acquisition; it is read by the TDF/TSF reader"
                )));
            }
            BrukerFormat::Fid => {
                return Err(Error::Unsupported(
                    "[Reader_Bruker::read] Bruker FID (flex series MALDI) is not supported: no open FID decoder has been verified against msconvert output".into(),
                ));
            }
            BrukerFormat::Yep => {
                return Err(Error::Unsupported(
                    "[Reader_Bruker::read] Bruker YEP (esquire/HCT ion trap) is not supported: no open YEP decoder exists".into(),
                ));
            }
            BrukerFormat::U2 => {
                return Err(Error::Unsupported(
                    "[Reader_Bruker::read] Bruker U2 (LC trace) sources are not supported: no open U2 decoder exists".into(),
                ));
            }
        }
        // Reader::Config settings that reach the vendor API (CompassData::create) or change
        // the BAF output, without oracle output to verify them.
        if config.prefer_only_ms_level != 0 {
            return Err(Error::Unsupported(format!(
                "[Reader_Bruker] Bruker BAF with preferOnlyMsLevel={} is unverified",
                config.prefer_only_ms_level
            )));
        }
        if config.global_chromatograms_are_ms1_only {
            return Err(Error::Unsupported(
                "[Reader_Bruker] Bruker BAF with globalChromatogramsAreMs1Only is unverified"
                    .into(),
            ));
        }
        let mut rootpath = PathBuf::from(path);
        if rootpath.is_file() {
            rootpath = rootpath.parent().map(Path::to_path_buf).unwrap_or_default();
        }
        let data = Arc::new(BafData::open(&rootpath)?);
        read_data(&rootpath, data, config)
    }
}

fn read_data(rootpath: &Path, data: Arc<BafData>, config: &ReaderConfig) -> Result<MSData> {
    let mut msd = MSData::new();
    let mut sl = SpectrumListBrukerBaf::new(data.clone(), config.clone());
    let mut cl =
        ChromatogramListBrukerBaf::new(data.clone(), read_chromatography_data_sqlite(rootpath))?;

    // fillSourceList (BAF): "<dir>\Analysis.baf" with the Windows separator, as pwiz builds it.
    let leaf = rootpath
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let abs = std::path::absolute(rootpath).unwrap_or_else(|_| rootpath.to_path_buf());
    let location = format!("file://{}", abs.display());
    let name = "Analysis.baf";
    let mut sf = SourceFile::new(format!("{leaf}\\{name}"), name, location);
    sf.set_cv(MS_Bruker_BAF_nativeID_format);
    sf.set_cv(MS_Bruker_BAF_format);
    if let Some(sha1) = case_insensitive_sha1(rootpath, name)? {
        sf.set_value(MS_SHA_1, sha1);
    }
    let sf = Arc::new(sf);
    msd.file_description.source_file_ptrs.push(sf.clone());
    msd.run.default_source_file_ptr = Some(sf);
    // BAF+U2: pwiz adds `change_extension(rootpath, ".u2")`, i.e. `<parent>/<name>.u2` beside
    // the .d (not the file inside it), with the .d's parent as location; createIndex then
    // declares EMR spectra in the file content (the empty trace file has no LC spectra).
    if let Some(u2) = &data.u2_name {
        let parent = abs.parent().unwrap_or(Path::new(""));
        let mut sf = SourceFile::new(
            u2.clone(),
            u2.clone(),
            format!("file://{}", parent.display()),
        );
        sf.set_cv(MS_Bruker_U2_nativeID_format);
        sf.set_cv(MS_Bruker_U2_format);
        msd.file_description.source_file_ptrs.push(Arc::new(sf));
        msd.file_description.file_content.set_cv(MS_EMR_spectrum);
    }

    // fillInMetadata
    msd.cvs = default_cv_list();
    msd.id = Path::new(&leaf)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();

    let mut api = Software::new("BAF2SQL");
    api.set_cv(MS_Bruker_software);
    api.user_params
        .push(UserParam::new("software name", "BAF2SQL", "", CVID_Unknown));
    api.version = "2.7.300.20-112".into();
    msd.software_ptrs.push(Arc::new(api));

    let acq_cvid = translate_as_acquisition_software(&data.acquisition_software);
    let mut acq = Software::new(cv_term_info(acq_cvid).short_name());
    acq.set_cv(acq_cvid);
    acq.version = data.acquisition_software_version.clone();
    let acq = Arc::new(acq);
    msd.software_ptrs.push(acq.clone());

    let mut pwiz = Software::new("pwiz_Reader_Bruker");
    pwiz.set_cv(MS_pwiz);
    pwiz.version = "3.0.26121".into();
    let pwiz = Arc::new(pwiz);
    msd.software_ptrs.push(pwiz.clone());

    let mut dp = DataProcessing::new("pwiz_Reader_Bruker_conversion");
    let mut pm = ProcessingMethod {
        software_ptr: Some(pwiz),
        ..Default::default()
    };
    pm.set_cv(MS_Conversion_to_mzML);
    dp.processing_methods.push(pm);
    let dp = Arc::new(dp);
    sl.set_data_processing_ptr(dp.clone());
    cl.set_data_processing_ptr(dp);

    let (mut has_ms1, mut has_msn) = (false, false);
    for s in &data.spectra {
        if has_ms1 && has_msn {
            break;
        }
        if !has_ms1 && s.ms_level == 1 {
            has_ms1 = true;
            msd.file_description.file_content.set_cv(MS_MS1_spectrum);
        } else if !has_msn && s.ms_level > 1 {
            has_msn = true;
            msd.file_description.file_content.set_cv(MS_MSn_spectrum);
        }
    }

    // initializeInstrumentConfigurationPtrs. BafData::open admits apex and solariX acquisitions
    // (vendor API FTMS, SOLARIX), maXis/impact/compact and micrOTOF-Q II ones; the description is empty
    // for all of them (no `instrument model` userParam in any oracle output).
    let family = match data.family {
        baf::Family::Ftms => InstrumentFamily::Ftms,
        baf::Family::SolariX => InstrumentFamily::SolariX,
        baf::Family::MaxisImpactCompact => InstrumentFamily::MaXis,
        baf::Family::MicrOtofQ => InstrumentFamily::Otofq,
        baf::Family::Unknown => InstrumentFamily::Unknown,
    };
    let mut common = ParamGroup::new("CommonInstrumentParams");
    common.set_cv(translate_as_instrument_series(family));
    let common = Arc::new(common);
    msd.param_group_ptrs.push(common.clone());

    // createInstrumentConfigurations: the source, then the family's analyzers and detectors.
    let mut ic = InstrumentConfiguration::new("IC1");
    if let Some((source_cvid, inlet)) = data.source.map(|s| match s {
        baf::IonSource::Esi => (MS_ESI, MS_electrospray_inlet),
        baf::IonSource::NanoEsi => (MS_nanoelectrospray, MS_nanospray_inlet),
    }) {
        let mut source = Component::from_cvid(source_cvid, 1).map_err(Error::Model)?;
        source.set_cv(inlet);
        ic.component_list.push(source);
    }
    let rest: &[(CVID, i32)] = match family {
        InstrumentFamily::Ftms | InstrumentFamily::SolariX => {
            &[(MS_FT_ICR, 2), (MS_inductive_detector, 3)]
        }
        // pwiz createInstrumentConfigurations leaves an unknown family with its source alone.
        InstrumentFamily::Unknown => &[],
        _ => &[
            (MS_quadrupole, 2),
            (MS_time_of_flight, 3),
            (MS_multichannel_plate, 4),
            (MS_photomultiplier, 5),
        ],
    };
    for &(cvid, order) in rest {
        ic.component_list
            .push(Component::from_cvid(cvid, order).map_err(Error::Model)?);
    }
    ic.params.param_group_ptrs.push(common);
    ic.software_ptr = Some(acq);
    if !data.serial_number.is_empty() {
        ic.set_value(MS_instrument_serial_number, data.serial_number.as_str());
    }
    let ic = Arc::new(ic);
    msd.instrument_configuration_ptrs.push(ic.clone());
    msd.run.default_instrument_configuration_ptr = Some(ic.clone());
    sl.set_default_instrument_configuration(Some(ic));

    msd.run.id = msd.id.clone();
    msd.run.start_time_stamp = data.start_time_stamp.clone();
    msd.run.spectrum_list_ptr = Some(Arc::new(sl));
    msd.run.chromatogram_list_ptr = Some(Arc::new(cl));
    Ok(msd)
}

/// SHA-1 of a source file whose pwiz name ("Analysis.baf") differs in case from the file on a
/// case-sensitive file system ("analysis.baf"). msconvert hashes source files by
/// location + name, which finds the file on Windows; here the reader supplies the hash. Files
/// found under their pwiz name are left to msconvert.
fn case_insensitive_sha1(dir: &Path, name: &str) -> Result<Option<String>> {
    if dir.join(name).is_file() {
        return Ok(None);
    }
    let Some(actual) = baf::find_ci(dir, name) else {
        return Ok(None);
    };
    use sha1::{Digest, Sha1};
    use std::io::Read;
    let mut f = std::fs::File::open(&actual)?;
    let mut h = Sha1::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(Some(
        h.finalize().iter().map(|b| format!("{b:02x}")).collect(),
    ))
}

/// pwiz vendor_api `InstrumentFamily` values that `translateAsInstrumentSeries` distinguishes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
enum InstrumentFamily {
    Trap,
    Otof,
    Otofq,
    BioTof,
    BioTofq,
    MaldiTof,
    Ftms,
    SolariX,
    TimsTof,
    MaXis,
    Compact,
    Impact,
    Unknown,
}

/// pwiz `translateAsInstrumentSeries`.
fn translate_as_instrument_series(family: InstrumentFamily) -> CVID {
    use InstrumentFamily::*;
    match family {
        Trap => MS_Bruker_Daltonics_HCT_Series,
        Otof | Otofq => MS_Bruker_Daltonics_micrOTOF_series,
        BioTof | BioTofq => MS_Bruker_Daltonics_BioTOF_series,
        MaldiTof => MS_Bruker_Daltonics_flex_series,
        Ftms => MS_Bruker_Daltonics_apex_series,
        SolariX => MS_Bruker_Daltonics_solarix_series,
        TimsTof => MS_Bruker_Daltonics_timsTOF_series,
        MaXis | Compact | Impact => MS_Bruker_Daltonics_maXis_series,
        Unknown => MS_Bruker_Daltonics_instrument_model,
    }
}

/// pwiz `translateAsAcquisitionSoftware` for a non-empty name (the family fallback for an
/// empty name is FTMS -> apexControl under the open data gate).
fn translate_as_acquisition_software(name: &str) -> CVID {
    if name.is_empty() {
        return MS_apexControl;
    }
    let n = name.to_lowercase();
    if n.contains("hct") {
        MS_HCTcontrol
    } else if n.contains("otofcontrol") {
        MS_micrOTOFcontrol
    } else if n.contains("compass") {
        MS_Compass
    } else if n.contains("apex") {
        MS_apexControl
    } else if n.contains("flex") {
        MS_FlexControl
    } else {
        MS_Compass
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acquisition_software_mapping() {
        assert_eq!(
            translate_as_acquisition_software("Apex Control"),
            MS_apexControl
        );
        assert_eq!(
            translate_as_acquisition_software("micrOTOFcontrol"),
            MS_micrOTOFcontrol
        );
        assert_eq!(
            translate_as_acquisition_software("FlexControl"),
            MS_FlexControl
        );
        assert_eq!(translate_as_acquisition_software("other"), MS_Compass);
    }

    #[test]
    fn instrument_series_mapping() {
        assert_eq!(
            translate_as_instrument_series(InstrumentFamily::Ftms),
            MS_Bruker_Daltonics_apex_series
        );
        assert_eq!(
            translate_as_instrument_series(InstrumentFamily::Impact),
            MS_Bruker_Daltonics_maXis_series
        );
    }

    #[test]
    fn identify_follows_pwiz_format_and_leaves_tims_alone() {
        let dir = std::env::temp_dir().join(format!("msc-bruker-baf-id-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mk = |name: &str, files: &[&str]| {
            let d = dir.join(name);
            std::fs::create_dir_all(&d).unwrap();
            for f in files {
                let p = d.join(f);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, b"").unwrap();
            }
            d.to_str().unwrap().to_string()
        };
        let baf = mk("b.d", &["analysis.baf", "fid"]);
        let baf_u2 = mk("c.d", &["analysis.baf", "c.u2"]);
        let tdf = mk("t.d", &["analysis.tdf"]);
        let tsf = mk("s.d", &["analysis.tsf"]);
        let yep = mk("y.d", &["Analysis.yep"]);
        let fid = mk("maldi", &["0_A1/1/1SRef/fid"]);
        let none = mk("e.d", &[]);
        let r = ReaderBrukerBaf;
        assert_eq!(r.identify(&baf, &[]), Some("Bruker BAF"));
        assert_eq!(r.identify(&baf_u2, &[]), Some("Bruker BAF"));
        assert_eq!(format(&baf_u2), BrukerFormat::BafAndU2);
        assert_eq!(r.identify(&tdf, &[]), None);
        assert_eq!(r.identify(&tsf, &[]), None);
        assert_eq!(r.identify(&yep, &[]), Some("Bruker YEP"));
        assert_eq!(r.identify(&fid, &[]), Some("Bruker FID"));
        assert_eq!(r.identify(&none, &[]), None);
        // direct file paths
        assert_eq!(
            r.identify(&format!("{baf}/analysis.baf"), &[]),
            Some("Bruker BAF")
        );
        // a fid beside analysis.baf is not an FID source
        assert_eq!(r.identify(&format!("{baf}/fid"), &[]), None);
        for p in [&yep, &fid] {
            let e = r.read(p, &[], 0, &ReaderConfig::default()).unwrap_err();
            assert!(matches!(e, Error::Unsupported(_)), "{e}");
        }
        // BAF+U2 is read like BAF (here an empty analysis.baf, so it fails as malformed).
        let e = r
            .read(&baf_u2, &[], 0, &ReaderConfig::default())
            .unwrap_err();
        assert!(matches!(e, Error::Malformed(_)), "{e}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
