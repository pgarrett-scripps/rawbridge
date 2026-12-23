// Ported from ProteoWizard pwiz/data/vendor_readers/Waters/Reader_Waters.cpp and Reader_Waters.hpp
// at ed8dc8a (Apache-2.0). See NOTICE.

//! Waters MassLynx `.raw` reader (owner: S4-waters).
//!
//! A port of pwiz `Reader_Waters`, `SpectrumList_Waters` and `ChromatogramList_Waters` at
//! ed8dc8a onto the open sage-plus-waters decoder, a fork of openreadout-waters (MIT OR Apache-2.0). pwiz answers its
//! MassLynx API calls with the vendor library; `raw` reconstructs those answers from the
//! `.raw` directory files and from black-box study of msconvert output on the pwiz corpus.
//! Modes that are not reconstructed fail closed with a precise reason; the list is in
//! docs/differences/reader-waters.md.

mod chromatogram_list;
mod detail;
mod raw;
mod spectrum_list;

pub use chromatogram_list::ChromatogramListWaters;
pub use spectrum_list::SpectrumListWaters;

use raw::RawData;
use rawbridge_filters::chromatogram::lockmass_refiner::register_waters_chromatogram_list;
use rawbridge_filters::spectrum::lockmass_refiner::{
    WatersLockmassSpectrumList, register_waters_lockmass_downcast,
};
use rawbridge_msdata::io::{Error, Reader, ReaderConfig, Result};
use rawbridge_msdata::model::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// pwiz `Reader_Waters`.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReaderWaters;

/// True for `_FUNC*.DAT` (case-insensitive, as the Windows path mask matches).
fn is_function_dat(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    n.starts_with("_FUNC") && n.ends_with(".DAT")
}

/// Files of a directory sorted as NTFS lists them (ordinal comparison of the upper-cased
/// names), which is the order the oracle writes the source files in.
fn files_in_ntfs_order(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|d| {
            d.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| !p.is_dir())
                .collect()
        })
        .unwrap_or_default();
    files.sort_by_key(|p| {
        p.file_name()
            .map(|f| f.to_string_lossy().to_uppercase())
            .unwrap_or_default()
    });
    files
}

/// Registers the Waters spectrum and chromatogram lists with the `lockmassRefiner` filters
/// (pwiz's `dynamic_cast<SpectrumList_Waters*>` and `dynamic_cast<ChromatogramList_Waters*>`).
/// Call once at start-up, next to the reader registration.
pub fn register_lockmass_downcast() -> bool {
    fn downcast<'a>(
        list: &'a (dyn SpectrumList + 'static),
    ) -> Option<&'a dyn WatersLockmassSpectrumList> {
        list.as_any()
            .downcast_ref::<SpectrumListWaters>()
            .map(|w| w as &dyn WatersLockmassSpectrumList)
    }
    let chromatograms = register_waters_chromatogram_list(|list| {
        list.downcast_ref::<ChromatogramListWaters>().is_some()
    });
    register_waters_lockmass_downcast(downcast) && chromatograms
}

impl Reader for ReaderWaters {
    fn type_name(&self) -> &'static str {
        "Waters RAW"
    }

    /// pwiz `Reader_Waters::identify`: a directory holding at least one `_FUNC*.DAT`.
    fn identify(&self, path: &str, _head: &[u8]) -> Option<&'static str> {
        let p = Path::new(path);
        if !p.is_dir() {
            return None;
        }
        std::fs::read_dir(p)
            .ok()?
            .filter_map(|e| e.ok())
            .any(|e| is_function_dat(&e.file_name().to_string_lossy()))
            .then_some("Waters RAW")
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
                "[Reader_Waters::read] multiple runs not supported".into(),
            ));
        }
        if let Some(c) = path.chars().find(|c| !c.is_ascii() || c.is_ascii_control()) {
            return Err(Error::Malformed(format!(
                "[Reader_Waters::read()] Waters API does not support Unicode in filepaths ('{c}')"
            )));
        }
        let raw = Arc::new(RawData::open(Path::new(path))?);
        // SIR (code 1) and MS2 (code 11) are verified on negative-ion functions only (public
        // MTBLS209 QC10, ES-); a positive-ion one fails closed until an oracle shows it.
        if let Some(f) = raw
            .functions
            .iter()
            .find(|f| matches!(f.function_type(), 1 | 11) && !f.is_negative())
        {
            return Err(Error::Unsupported(format!(
                "[Reader_Waters] function {}: positive-ion {} functions are unverified (only negative-ion ones are)",
                f.number,
                if f.function_type() == 1 { "SIR" } else { "MS2" }
            )));
        }
        // pwiz 3.0.26121 itself fails --ddaProcessing on SONAR, MSe and HDMSe ("Incorrect
        // acquisition type"): only DDA acquisitions (a TOF MS/MS function, code 16) are read.
        // Ion-mobility DDA (HDDDA_Short_noLM) gives the drift-summed scans.
        if config.dda_processing
            && (raw.sonar || !raw.functions.iter().any(|f| f.function_type() == 16))
        {
            return Err(Error::Unsupported(
                "[Reader_Waters] --ddaProcessing: not a DDA acquisition (SONAR, or no TOF MS/MS function); pwiz fails with \"Incorrect acquisition type\"".into(),
            ));
        }
        if raw.sonar && config.report_sonar_bins {
            return Err(Error::Unsupported(
                "[Reader_Waters] --reportSonarBins is not supported: pwiz's bin-number array layout is unverified".into(),
            ));
        }
        let mut msd = MSData::new();
        let mut sl = SpectrumListWaters::new(raw.clone(), config)?;
        let mut cl = ChromatogramListWaters::new(raw.clone(), config)?;
        fill_in_metadata(Path::new(path), &raw, &mut msd, &mut sl, &mut cl)?;
        msd.run.spectrum_list_ptr = Some(Arc::new(sl));
        msd.run.chromatogram_list_ptr = Some(Arc::new(cl));
        Ok(msd)
    }
}

/// pwiz `fillInMetadata`.
fn fill_in_metadata(
    rawpath: &Path,
    raw: &RawData,
    msd: &mut MSData,
    sl: &mut SpectrumListWaters,
    cl: &mut ChromatogramListWaters,
) -> Result<()> {
    msd.cvs = default_cv_list();
    let abs = std::path::absolute(rawpath).unwrap_or_else(|_| rawpath.to_path_buf());
    let location = format!("file://{}", abs.display());
    let files = files_in_ntfs_order(rawpath);
    let name_of = |p: &Path| {
        p.file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default()
    };

    // first list all the function DAT files as sources
    let function_files: Vec<&PathBuf> = files
        .iter()
        .filter(|p| is_function_dat(&name_of(p)))
        .collect();
    for p in &function_files {
        let name = name_of(p);
        let mut sf = SourceFile::new(name.clone(), name, location.clone());
        sf.set_cv(MS_Waters_nativeID_format);
        sf.set_cv(MS_Waters_raw_format);
        msd.file_description.source_file_ptrs.push(Arc::new(sf));
    }
    if !function_files.is_empty() {
        msd.run.default_source_file_ptr = msd.file_description.source_file_ptrs.first().cloned();
    }

    // next iterate over any other files
    for p in &files {
        let name = name_of(p);
        if is_function_dat(&name) || name.eq_ignore_ascii_case("lmgt.inf") {
            continue;
        }
        let mut sf = SourceFile::new(name.clone(), name, location.clone());
        sf.set_cv(MS_no_nativeID_format);
        msd.file_description.source_file_ptrs.push(Arc::new(sf));
    }

    for f in &raw.functions {
        let (_, spectrum_type) = detail::translate_function_type(f.function_type(), f.number)?;
        if spectrum_type != CVID_Unknown {
            msd.file_description.file_content.set_cv(spectrum_type);
        }
    }

    let mut mass_lynx = Software::new("MassLynx");
    mass_lynx.set_cv(MS_MassLynx);
    mass_lynx.version = "4.1".into();
    msd.software_ptrs.push(Arc::new(mass_lynx));

    let mut pwiz = Software::new("pwiz_Reader_Waters");
    pwiz.set_cv(MS_pwiz);
    pwiz.version = "3.0.26121".into();
    let pwiz = Arc::new(pwiz);
    msd.software_ptrs.push(pwiz.clone());

    let mut dp = DataProcessing::new("pwiz_Reader_Waters_conversion");
    let mut pm = ProcessingMethod {
        software_ptr: Some(pwiz),
        ..Default::default()
    };
    pm.set_cv(MS_Conversion_to_mzML);
    dp.processing_methods.push(pm);
    let dp = Arc::new(dp);
    sl.set_data_processing_ptr(dp.clone());
    cl.set_data_processing_ptr(dp);

    let mut ic = InstrumentConfiguration::new("IC");
    ic.set_cv(MS_Waters_instrument_model);
    let ic = Arc::new(ic);
    msd.instrument_configuration_ptrs.push(ic.clone());
    msd.run.default_instrument_configuration_ptr = Some(ic.clone());
    sl.set_default_instrument_configuration(Some(ic));

    msd.id = rawpath
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    msd.run.id = msd.id.clone();
    msd.run.start_time_stamp = start_time_stamp(
        &raw.header_prop("Acquired Date"),
        &raw.header_prop("Acquired Time"),
    );
    Ok(())
}

/// `parse_date_time("%d-%b-%Y %H:%M:%S", date + " " + time)` then `encode_xml_datetime`: the
/// local acquisition time written with a "Z" (MSe_Short.raw: 16-May-2018 10:47:15 ->
/// 2018-05-16T10:47:15Z). An unparseable stamp gives no start time.
fn start_time_stamp(date: &str, time: &str) -> String {
    const MONTHS: [&str; 12] = [
        "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
    ];
    let parse = || -> Option<String> {
        let mut d = date.trim().split('-');
        let day: u32 = d.next()?.trim().parse().ok()?;
        let mon = d.next()?.trim();
        let month = MONTHS.iter().position(|m| m.eq_ignore_ascii_case(mon))? + 1;
        let year: u32 = d.next()?.trim().parse().ok()?;
        let mut t = time.trim().split(':');
        let h: u32 = t.next()?.trim().parse().ok()?;
        let mi: u32 = t.next()?.trim().parse().ok()?;
        let s: u32 = t.next()?.trim().parse().ok()?;
        if !(1..=31).contains(&day) || h > 23 || mi > 59 || s > 59 {
            return None;
        }
        Some(format!(
            "{year:04}-{month:02}-{day:02}T{h:02}:{mi:02}:{s:02}Z"
        ))
    };
    if date.trim().is_empty() || time.trim().is_empty() {
        return String::new();
    }
    parse().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_time_is_local_time_marked_z() {
        assert_eq!(
            start_time_stamp("16-May-2018", "10:47:15"),
            "2018-05-16T10:47:15Z"
        );
        assert_eq!(start_time_stamp("", ""), "");
        assert_eq!(start_time_stamp("16-Foo-2018", "10:47:15"), "");
    }

    #[test]
    fn identify_needs_a_function_dat() {
        let dir = std::env::temp_dir().join(format!("msc-waters-id-{}.raw", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.to_str().unwrap();
        assert_eq!(ReaderWaters.identify(p, &[]), None);
        std::fs::write(dir.join("_func001.dat"), b"").unwrap();
        assert_eq!(ReaderWaters.identify(p, &[]), Some("Waters RAW"));
        assert_eq!(
            ReaderWaters.identify(dir.join("_func001.dat").to_str().unwrap(), &[]),
            None
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn source_files_in_ntfs_order() {
        let dir = std::env::temp_dir().join(format!("msc-waters-order-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for n in [
            "_HEADER.TXT",
            "_func001.cdt",
            "_FUNC001.IDX",
            "mob_cal.csv",
            "_extern.inf",
            "_func001.ind",
        ] {
            std::fs::write(dir.join(n), b"").unwrap();
        }
        let names: Vec<String> = files_in_ntfs_order(&dir)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            [
                "mob_cal.csv",
                "_extern.inf",
                "_func001.cdt",
                "_FUNC001.IDX",
                "_func001.ind",
                "_HEADER.TXT"
            ]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
