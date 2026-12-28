// Ported from ProteoWizard pwiz/data/vendor_readers/Bruker/Reader_Bruker.cpp, Reader_Bruker.hpp and
// Reader_Bruker_Detail.cpp (format, createInstrumentConfigurations, translateAsInstrumentSeries,
// translateAsAcquisitionSoftware) at ed8dc8a (Apache-2.0). See NOTICE.

//! Bruker timsTOF TDF/TSF reader (owner: S4-bruker).
//!
//! A port of pwiz `Reader_Bruker` (TDF and TSF paths), `SpectrumList_Bruker` and
//! `ChromatogramList_Bruker` at ed8dc8a onto the open sage-plus-tdf reader. pwiz answers the
//! vendor-API calls with Bruker's timsdata SDK; `tims` reconstructs those answers from the
//! TDF/TSF tables and from black-box study of msconvert output. BAF, YEP, FID and U2
//! acquisitions are identified by pwiz's `Reader_Bruker::identify` but are not claimed here.

pub(crate) mod chromatogram_list;
mod spectrum;
mod spectrum_list;
pub(crate) mod tims;

pub use chromatogram_list::ChromatogramListBruker;
pub use spectrum_list::SpectrumListBruker;

use rawbridge_msdata::io::{Error, Reader, ReaderConfig, Result};
use rawbridge_msdata::model::*;
use rawbridge_msdata::warning::warn;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tims::{Backend, CompassData};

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

/// pwiz `detail::Bruker::format(path)`.
pub fn format(path: &str) -> BrukerFormat {
    let source = Path::new(path);
    if !source.is_dir() {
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

/// The TDF/TSF part of pwiz `Reader_Bruker` (pwiz registers it as `Reader_Bruker_BAF`, which
/// identifies every Bruker format; this reader claims only "Bruker TDF" and "Bruker TSF").
#[derive(Clone, Copy, Debug, Default)]
pub struct ReaderBruker;

impl Reader for ReaderBruker {
    fn type_name(&self) -> &'static str {
        "Bruker Analysis"
    }

    fn identify(&self, path: &str, _head: &[u8]) -> Option<&'static str> {
        match format(path) {
            BrukerFormat::Tdf => Some("Bruker TDF"),
            BrukerFormat::Tsf => Some("Bruker TSF"),
            _ => None,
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
        if !matches!(fmt, BrukerFormat::Tdf | BrukerFormat::Tsf) {
            return Err(Error::Unsupported(format!(
                "[Reader_Bruker::read] Path given ('{path}') is not a Bruker TDF or TSF acquisition"
            )));
        }
        let mut rootpath = PathBuf::from(path);
        if rootpath.is_file() {
            rootpath = rootpath.parent().map(Path::to_path_buf).unwrap_or_default();
        }
        let tdf = fmt == BrukerFormat::Tdf;
        let data = Arc::new(CompassData::open(
            &rootpath,
            tdf,
            config.combine_ion_mobility_spectra,
            config.prefer_only_ms_level,
            config.allow_ms_ms_without_precursor,
            config.pass_entire_dia_pasef_frame,
        )?);
        read_data(&rootpath, fmt, data, config)
    }
}

fn read_data(
    rootpath: &Path,
    fmt: BrukerFormat,
    data: Arc<CompassData>,
    config: &ReaderConfig,
) -> Result<MSData> {
    let mut msd = MSData::new();
    let mut sl = SpectrumListBruker::new(data.clone(), config.clone());
    let mut cl = ChromatogramListBruker::new(data.clone(), config.clone(), rootpath)?;

    // fillSourceList
    let leaf = rootpath
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let abs = std::path::absolute(rootpath).unwrap_or_else(|_| rootpath.to_path_buf());
    let location = format!("file://{}", abs.display());
    let (ext, nativeid, format_cv) = match fmt {
        BrukerFormat::Tdf => ("tdf", MS_Bruker_TDF_nativeID_format, MS_Bruker_TDF_format),
        _ => ("tsf", MS_Bruker_TSF_nativeID_format, MS_Bruker_TSF_format),
    };
    for (i, name) in [format!("Analysis.{ext}"), format!("Analysis.{ext}_bin")]
        .into_iter()
        .enumerate()
    {
        // pwiz builds "<dir>\Analysis.tdf" with the Windows separator.
        let mut sf = SourceFile::new(format!("{leaf}\\{name}"), name.clone(), location.clone());
        sf.set_cv(nativeid);
        sf.set_cv(format_cv);
        if let Some(sha1) = case_insensitive_sha1(rootpath, &name)? {
            sf.set_value(MS_SHA_1, sha1);
        }
        let sf = Arc::new(sf);
        msd.file_description.source_file_ptrs.push(sf.clone());
        if i == 0 {
            msd.run.default_source_file_ptr = Some(sf);
        }
    }

    // fillInMetadata
    msd.cvs = default_cv_list();
    msd.id = Path::new(&leaf)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();

    let mut api = Software::new("TIMS_SDK");
    api.set_cv(MS_Bruker_software);
    api.user_params.push(UserParam::new(
        "software name",
        "TIMS SDK",
        "",
        CVID_Unknown,
    ));
    api.version = "2.21.104.32".into();
    msd.software_ptrs.push(Arc::new(api));

    let acq_cvid = translate_as_acquisition_software(&data.global_text("AcquisitionSoftware"));
    let mut acq = Software::new(cv_term_info(acq_cvid).short_name());
    acq.set_cv(acq_cvid);
    acq.version = data.global_text("AcquisitionSoftwareVersion");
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
    for i in 0..data.spectrum_count() {
        if has_ms1 && has_msn {
            break;
        }
        let level = data.ms_level(i)?;
        if !has_ms1 && level == 1 {
            has_ms1 = true;
            msd.file_description.file_content.set_cv(MS_MS1_spectrum);
        } else if !has_msn && level > 1 {
            has_msn = true;
            msd.file_description.file_content.set_cv(MS_MSn_spectrum);
        }
    }

    // initializeInstrumentConfigurationPtrs
    let family = data.global_text("InstrumentFamily");
    if family.trim() != "9" {
        warn(&format!(
            "[Reader_Bruker] InstrumentFamily {family:?} is not timsTOF (9); the instrument is written as timsTOF, which alone writes TDF and TSF"
        ));
    }
    let mut common = ParamGroup::new("CommonInstrumentParams");
    common.set_cv(MS_Bruker_Daltonics_timsTOF_series);
    let common = Arc::new(common);
    msd.param_group_ptrs.push(common.clone());

    let mut ic = InstrumentConfiguration::new("IC1");
    if let Some(c) = source_component(&data)? {
        ic.component_list.push(c);
    }
    for (cvid, order) in [
        (MS_quadrupole, 2),
        (MS_time_of_flight, 3),
        (MS_multichannel_plate, 4),
        (MS_photomultiplier, 5),
    ] {
        ic.component_list
            .push(Component::from_cvid(cvid, order).map_err(Error::Model)?);
    }
    ic.params.param_group_ptrs.push(common);
    ic.software_ptr = Some(acq);
    let serial = data.global_text("InstrumentSerialNumber");
    if !serial.is_empty() {
        ic.set_value(MS_instrument_serial_number, serial);
    }
    // TimsDataImpl builds the table only for a diaPASEF run: windows left in a ddaPASEF file are
    // not written.
    if let Backend::Tdf(t) = &data.backend
        && t.kind == tims::PasefKind::Dia
        && !t.dia_windows.is_empty()
        && let Some(table) = dia_windows_table(&data)?
    {
        let mut lines = table.split(';');
        ic.user_params.push(UserParam::new(
            "DiaFrameMsMsWindowsTable",
            lines.next().unwrap_or(""),
            "",
            CVID_Unknown,
        ));
        for l in lines {
            ic.user_params
                .push(UserParam::new("WindowGroup", l, "", CVID_Unknown));
        }
    }
    let ic = Arc::new(ic);
    msd.instrument_configuration_ptrs.push(ic.clone());
    msd.run.default_instrument_configuration_ptr = Some(ic.clone());
    sl.set_default_instrument_configuration(Some(ic));

    msd.run.id = msd.id.clone();
    msd.run.start_time_stamp = start_time_stamp(&data.global_text("AcquisitionDateTime"));
    msd.run.spectrum_list_ptr = Some(Arc::new(sl));
    msd.run.chromatogram_list_ptr = Some(Arc::new(cl));
    Ok(msd)
}

/// SHA-1 of a source file whose pwiz name ("Analysis.tdf") differs in case from the file on a
/// case-sensitive file system ("analysis.tdf"). msconvert hashes source files by
/// location + name, which finds the file on Windows; here the reader supplies the hash. Files
/// found under their pwiz name are left to msconvert.
fn case_insensitive_sha1(dir: &Path, name: &str) -> Result<Option<String>> {
    if dir.join(name).is_file() {
        return Ok(None);
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(None);
    };
    let Some(actual) = entries.filter_map(|e| e.ok()).map(|e| e.path()).find(|p| {
        p.is_file()
            && p.file_name()
                .is_some_and(|f| f.to_string_lossy().eq_ignore_ascii_case(name))
    }) else {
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

/// pwiz `translateAsAcquisitionSoftware`.
fn translate_as_acquisition_software(name: &str) -> CVID {
    if name.is_empty() {
        // instrument family fallback; timsTOF is not listed there, so Compass.
        return MS_Compass;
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

/// `Frames.ScanMode` of a MALDI acquisition.
const SCAN_MODE_MALDI: u32 = 20;

/// The source component of `createInstrumentConfigurations` from GlobalMetadata
/// `InstrumentSourceType`. Codes follow the acquisition's own `Source_Type` property
/// definition ("1:ESI;2:APCI;3:Nano ESI Offline;...") plus 18, which the oracle writes as ESI for
/// TDF runs of a timsTOF HT and a timsTOF fleX MALDI 2 (MassIVE MSV000100748, MSV000100513). A
/// TSF whose first frame has ScanMode 20 is MALDI whatever the code (TsfDataImpl). Any other code
/// gives a warning and no source component.
fn source_component(data: &CompassData) -> Result<Option<Component>> {
    let code = data.global_text("InstrumentSourceType");
    let c = |cvid: CVID, inlet: Option<CVID>| -> Result<Option<Component>> {
        let mut comp = Component::from_cvid(cvid, 1).map_err(Error::Model)?;
        if let Some(i) = inlet {
            comp.set_cv(i);
        }
        Ok(Some(comp))
    };
    if let Backend::Tsf(t) = &data.backend
        && t.frames.first().and_then(|f| f.scan_mode) == Some(SCAN_MODE_MALDI)
    {
        return c(MS_MALDI, None);
    }
    match code.trim() {
        "1" | "6" | "13" | "18" => c(MS_ESI, Some(MS_electrospray_inlet)),
        "3" | "4" | "9" | "11" => c(MS_nanoelectrospray, Some(MS_nanospray_inlet)),
        "2" | "12" | "14" => c(MS_atmospheric_pressure_chemical_ionization, None),
        "5" => c(MS_atmospheric_pressure_photoionization, None),
        other => {
            warn(&format!(
                "[Reader_Bruker::createInstrumentConfigurations] ion source left out: InstrumentSourceType {other:?} has no known ion source"
            ));
            Ok(None)
        }
    }
}

/// `encode_xml_datetime(getAnalysisDateTime())`: the acquisition's local date and time,
/// truncated to seconds and marked "Z" (the oracle does not apply the recorded offset).
fn start_time_stamp(value: &str) -> String {
    let v = value.trim();
    v.get(..19).map(|v| format!("{v}Z")).unwrap_or_default()
}

/// `getDiaFrameMsMsWindowsTable()`: header plus one line per DiaFrameMsMsWindows row with
/// 1/K0 of the first and last scan, ';'-separated, numbers as `%.17g`.
fn dia_windows_table(data: &CompassData) -> Result<Option<String>> {
    let Backend::Tdf(t) = &data.backend else {
        return Ok(None);
    };
    let mut out =
        String::from("WindowGroup,invK0Begin,invK0End,IsolationMz,IsolationWidth,CollisionEnergy;");
    // The table is written with the first frame's mobility calibration; with several
    // TimsCalibration rows no single one describes the run, and the table is left out.
    if !t.dia_windows.is_empty() {
        let n = t.reader.tims_calibrations().map_err(tims::tdf_err)?.len();
        if n != 1 {
            warn(&format!(
                "[Reader_Bruker] diaPASEF window table left out: the file has {n} TimsCalibration rows"
            ));
            return Ok(None);
        }
    }
    for (group, w) in &t.dia_windows {
        let begin = t.one_over_k0(0, f64::from(w.begin))?;
        let end = t.one_over_k0(0, f64::from(w.end.saturating_sub(1)))?;
        out.push_str(&format!(
            "{group},{},{},{},{},{};",
            lexical::format_g(begin, 17),
            lexical::format_g(end, 17),
            lexical::format_g(w.isolation.isolation_mz, 17),
            lexical::format_g(w.isolation.isolation_width, 17),
            lexical::format_g(w.isolation.collision_energy, 17),
        ));
    }
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_time_stamp_drops_fraction_and_offset() {
        // oracle: 2017-09-27T01:05:30.879+02:00 -> 2017-09-27T01:05:30Z
        assert_eq!(
            start_time_stamp("2017-09-27T01:05:30.879+02:00"),
            "2017-09-27T01:05:30Z"
        );
        assert_eq!(start_time_stamp(""), "");
    }

    #[test]
    fn acquisition_software_mapping() {
        assert_eq!(
            translate_as_acquisition_software("Bruker otofControl"),
            MS_micrOTOFcontrol
        );
        assert_eq!(translate_as_acquisition_software("timsTOF"), MS_Compass);
        assert_eq!(translate_as_acquisition_software(""), MS_Compass);
        assert_eq!(
            translate_as_acquisition_software("HCTcontrol"),
            MS_HCTcontrol
        );
    }

    #[test]
    fn identifies_only_tdf_and_tsf() {
        let dir = std::env::temp_dir().join(format!("msc-bruker-id-{}", std::process::id()));
        let tdf = dir.join("a.d");
        let baf = dir.join("b.d");
        std::fs::create_dir_all(&tdf).unwrap();
        std::fs::create_dir_all(&baf).unwrap();
        std::fs::write(tdf.join("analysis.tdf"), b"").unwrap();
        std::fs::write(baf.join("analysis.baf"), b"").unwrap();
        assert_eq!(format(tdf.to_str().unwrap()), BrukerFormat::Tdf);
        assert_eq!(format(baf.to_str().unwrap()), BrukerFormat::Baf);
        assert_eq!(
            ReaderBruker.identify(tdf.to_str().unwrap(), &[]),
            Some("Bruker TDF")
        );
        assert_eq!(ReaderBruker.identify(baf.to_str().unwrap(), &[]), None);
        assert_eq!(
            format(tdf.join("analysis.tdf").to_str().unwrap()),
            BrukerFormat::Tdf
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn ccs_matches_oracle() {
        // Hela_QC_PASEF frame=1 scan=230: 1/K0 1.3961843052800458, m/z 1221.992746500243, z=1
        let ccs = tims::one_over_k0_to_ccs(1.3961843052800458, 1221.992746500243, 1);
        assert!((ccs - 282.771013392761).abs() < 1e-9, "{ccs}");
        let k = tims::ccs_to_one_over_k0(ccs, 1221.992746500243, 1);
        assert!((k - 1.3961843052800458).abs() < 1e-12);
    }
}
