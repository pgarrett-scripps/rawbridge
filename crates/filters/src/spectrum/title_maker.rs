// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumList_TitleMaker.hpp/.cpp,
// SpectrumListFactory.cpp (filterCreator_titleMaker) and pwiz/utility/minimxml/SAXParser.cpp
// (decode_xml_id) at ed8dc8a (Apache-2.0). See NOTICE.

//! `titleMaker <format_string>`: sets each spectrum's "spectrum title" cvParam
//! from a format string with `<Token>` keywords. Adds no processing method
//! (pwiz: "title adding isn't really worth a processingMethod").

use crate::args;
use crate::error::Result;
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use rawbridge_msdata::model::lexical::LexicalString;
use rawbridge_msdata::model::{
    CVID, MS_ABI_WIFF_format, MS_Agilent_MassHunter_format, MS_Bruker_Agilent_YEP_format,
    MS_Bruker_BAF_format, MS_Bruker_FID_format, MS_Bruker_TDF_format, MS_ISB_mzXML_format,
    MS_Mascot_MGF_format, MS_PSI_mzData_format, MS_SCIEX_TOF_TOF_T2D_format, MS_TIC,
    MS_Thermo_RAW_format, MS_Waters_raw_format, MS_base_peak_intensity, MS_base_peak_m_z,
    MS_charge_state, MS_dissociation_method, MS_inverse_reduced_ion_mobility,
    MS_ion_mobility_drift_time, MS_isolation_window_target_m_z, MS_mass_spectrometer_file_format,
    MS_ms_level, MS_scan_start_time, MS_selected_ion_m_z, MS_spectrum_title, MS_spectrum_type,
    SourceFile, SourceFilePtr, Spectrum, SpectrumIdentity, SpectrumList, SpectrumListPtr,
    SpectrumListWrapper, SpectrumPtr, cv_term_info, id,
};
use std::sync::Arc;

/// pwiz `SpectrumList_TitleMaker`. pwiz keeps a reference to the whole
/// `MSData`; the parts it reads (run id, source files) are copied here.
pub struct SpectrumListTitleMaker {
    base: SpectrumListWrapper,
    format: String,
    native_id_format: CVID,
    run_id: String,
    source_file_ptrs: Vec<SourceFilePtr>,
    default_source_file_ptr: Option<SourceFilePtr>,
}

impl SpectrumListTitleMaker {
    /// pwiz `SpectrumList_TitleMaker(msd, format)`; `inner` is `msd.run.spectrumListPtr`.
    pub fn new(
        msd: &rawbridge_msdata::model::MSData,
        inner: SpectrumListPtr,
        format: &str,
    ) -> Self {
        SpectrumListTitleMaker {
            base: SpectrumListWrapper::new(inner),
            format: format.to_string(),
            native_id_format: id::get_default_native_id_format(msd),
            run_id: msd.run.id.clone(),
            source_file_ptrs: msd.file_description.source_file_ptrs.clone(),
            default_source_file_ptr: msd.run.default_source_file_ptr.clone(),
        }
    }

    /// pwiz anonymous `spectrumSourceFilePtr`.
    fn spectrum_source_file_ptr(
        &self,
        s: &Spectrum,
    ) -> rawbridge_msdata::model::Result<Option<SourceFilePtr>> {
        if let Some(sf) = &s.source_file_ptr {
            return Ok(Some(sf.clone()));
        }
        if let Some(rest) = s.id().strip_prefix("file=") {
            let source_file_id = decode_xml_id(rest);
            return match self
                .source_file_ptrs
                .iter()
                .find(|sf| sf.id == source_file_id)
            {
                Some(sf) => Ok(Some(sf.clone())),
                None => Err(rawbridge_msdata::model::Error::runtime(format!(
                    "id \"{}\" does not match the id of a source file",
                    s.id()
                ))),
            };
        }
        Ok(self.default_source_file_ptr.clone())
    }
}

/// pwiz `minimxml::decode_xml_id`: up to `len` passes, each replacing the first
/// `_x00HH_` (two alphanumerics) with the byte `0xHH`.
pub fn decode_xml_id(s: &str) -> String {
    let mut bytes = s.as_bytes().to_vec();
    let mut i = 0;
    while i < bytes.len() {
        let found = bytes.windows(4).position(|w| w == b"_x00");
        match found {
            Some(f)
                if f + 6 < bytes.len()
                    && bytes[f + 4].is_ascii_alphanumeric()
                    && bytes[f + 5].is_ascii_alphanumeric()
                    && bytes[f + 6] == b'_' =>
            {
                // `parser >> std::hex >> value`: leading hex digits, 0 on failure
                let mut value: u32 = 0;
                for &c in &bytes[f + 4..f + 6] {
                    match (c as char).to_digit(16) {
                        Some(d) => value = value * 16 + d,
                        None => break,
                    }
                }
                bytes.splice(f..f + 7, [value as u8]);
            }
            _ => break,
        }
        i += 1;
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Windows boost::filesystem path separator test (the oracle is a Windows build).
fn is_sep(c: char) -> bool {
    c == '/' || c == '\\'
}

/// `bfs::path(p).filename()` (Windows, filesystem v3: a trailing separator gives ".").
fn path_filename(p: &str) -> &str {
    if p.is_empty() {
        return "";
    }
    if p.ends_with(is_sep) && p.len() > 1 {
        return ".";
    }
    match p.rfind(is_sep) {
        Some(i) => &p[i + 1..],
        None => p,
    }
}

/// `bfs::path(p).parent_path()` for a path that does not end in a separator.
fn path_parent(p: &str) -> &str {
    match p.rfind(is_sep) {
        Some(i) => p[..i].trim_end_matches(is_sep),
        None => "",
    }
}

/// `bfs::extension(p)`: from the last '.' of the filename ("" for "." and "..").
fn path_extension(p: &str) -> &str {
    let name = path_filename(p);
    if name == "." || name == ".." {
        return "";
    }
    match name.rfind('.') {
        Some(i) => &name[i..],
        None => "",
    }
}

/// `(bfs::path(location) / name).string().substr(7)` (Windows: '\' is inserted).
fn joined_without_scheme(sf: &SourceFile) -> rawbridge_msdata::model::Result<String> {
    let mut joined = sf.location.clone();
    if !joined.is_empty()
        && !sf.name.is_empty()
        && !joined.ends_with(is_sep)
        && !joined.ends_with(':')
        && !sf.name.starts_with(is_sep)
    {
        joined.push('\\');
    }
    joined.push_str(&sf.name);
    match joined.get(7..) {
        Some(rest) => Ok(rest.to_string()),
        None if joined.len() == 7 => Ok(String::new()),
        // std::string::substr past the end throws std::out_of_range
        None => Err(rawbridge_msdata::model::Error::OutOfRange(
            "invalid string position".into(),
        )),
    }
}

/// pwiz anonymous `translate_SourceFileTypeToRunID`.
fn translate_source_file_type_to_run_id(
    sf: &SourceFile,
    source_file_type: CVID,
) -> rawbridge_msdata::model::Result<String> {
    let name_extension = path_extension(&sf.name).to_ascii_lowercase();
    let location_extension = path_extension(&sf.location).to_ascii_lowercase();
    let location_filename = || path_filename(&sf.location).to_string();
    let t = source_file_type;
    let r = if t == MS_Thermo_RAW_format {
        if name_extension == ".raw" {
            sf.name.clone()
        } else {
            String::new()
        }
    } else if t == MS_Waters_raw_format {
        if name_extension == ".dat" && location_extension == ".raw" {
            location_filename()
        } else if name_extension == ".raw" {
            sf.name.clone()
        } else {
            String::new()
        }
    } else if t == MS_Bruker_Agilent_YEP_format {
        if name_extension == ".yep" && location_extension == ".d" {
            location_filename()
        } else {
            String::new()
        }
    } else if t == MS_Bruker_BAF_format {
        if name_extension == ".baf" && location_extension == ".d" {
            location_filename()
        } else {
            String::new()
        }
    } else if t == MS_Bruker_TDF_format {
        if name_extension == ".tdf" && location_extension == ".d" {
            location_filename()
        } else {
            String::new()
        }
    } else if t == MS_Agilent_MassHunter_format {
        if name_extension == ".bin" && path_filename(&sf.location) == "AcqData" {
            path_filename(path_parent(&sf.location)).to_string()
        } else {
            String::new()
        }
    } else if t == MS_ISB_mzXML_format {
        if name_extension == ".mzxml" || name_extension == ".d" {
            sf.name.clone()
        } else if sf.name.to_ascii_lowercase().ends_with(".mz.xml") {
            sf.name[..sf.name.len() - 7].to_string()
        } else {
            String::new()
        }
    } else if t == MS_PSI_mzData_format {
        if name_extension == ".mzdata" {
            sf.name.clone()
        } else {
            String::new()
        }
    } else if t == MS_Mascot_MGF_format {
        if name_extension == ".mgf" {
            sf.name.clone()
        } else {
            String::new()
        }
    } else if t == MS_ABI_WIFF_format {
        if name_extension == ".wiff" {
            sf.name.clone()
        } else {
            String::new()
        }
    } else if t == MS_Bruker_FID_format || t == MS_SCIEX_TOF_TOF_T2D_format {
        joined_without_scheme(sf)?
    } else {
        String::new()
    };
    Ok(r)
}

impl SpectrumList for SpectrumListTitleMaker {
    fn size(&self) -> usize {
        self.base.inner.size()
    }

    fn spectrum_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<&SpectrumIdentity> {
        self.base.inner.spectrum_identity(index)
    }

    fn make_spectrum_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<SpectrumIdentity> {
        self.base.inner.make_spectrum_identity(index)
    }

    fn spectrum(
        &self,
        index: usize,
        get_binary_data: bool,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        let mut sp = self.base.inner.spectrum(index, get_binary_data)?;
        let s: &Spectrum = &sp;

        let mut title = self.format.clone();
        title = title.replace("<RunId>", &self.run_id);
        title = title.replace("<Index>", &s.index().to_string());
        title = title.replace("<Id>", s.id());

        if title.contains("<SourcePath>") {
            let mut native_source_path = String::new();
            if let Some(sf) = self.spectrum_source_file_ptr(s)? {
                let native_file_format = sf.cv_param_child(MS_mass_spectrometer_file_format).cvid;
                native_source_path = translate_source_file_type_to_run_id(&sf, native_file_format)?;
            }
            title = title.replace("<SourcePath>", &native_source_path);
        }

        let mut scan_number =
            id::translate_native_id_to_scan_number(self.native_id_format, s.id())?;
        if scan_number.is_empty() {
            // scanNumber is a 1-based index for some nativeID formats
            scan_number = (s.index() + 1).to_string();
        }
        title = title.replace("<ScanNumber>", &scan_number);

        if let Some(p) = s.precursors.first() {
            let activation_types: Vec<&str> = p
                .activation
                .cv_param_children(MS_dissociation_method)
                .iter()
                .map(|c| cv_term_info(c.cvid).short_name())
                .collect();
            title = title.replace("<ActivationType>", &activation_types.join("/"));
            title = title.replace(
                "<IsolationMz>",
                &p.isolation_window
                    .cv_param(MS_isolation_window_target_m_z)
                    .value,
            );
            if let Some(si) = p.selected_ions.first() {
                title = title.replace("<SelectedIonMz>", &si.cv_param(MS_selected_ion_m_z).value);
                title = title.replace("<ChargeState>", &si.cv_param(MS_charge_state).value);
            } else {
                title = title.replace("<SelectedIonMz>", "");
                title = title.replace("<ChargeState>", "");
            }
            if !p.spectrum_id.is_empty() {
                title = title.replace("<PrecursorSpectrumId>", &p.spectrum_id);
            } else if !p.external_spectrum_id.is_empty() {
                title = title.replace("<PrecursorSpectrumId>", &p.external_spectrum_id);
            }
        } else {
            title = title.replace("<ActivationType>", "");
            title = title.replace("<IsolationMz>", "");
            title = title.replace("<SelectedIonMz>", "");
            title = title.replace("<ChargeState>", "");
            title = title.replace("<PrecursorSpectrumId>", "");
        }

        if let Some(first_scan) = s.scan_list.scans.first() {
            let seconds = first_scan.cv_param(MS_scan_start_time).time_in_seconds()?;
            title = title.replace("<ScanStartTimeInSeconds>", &seconds.lexical_string());
            title = title.replace(
                "<ScanStartTimeInMinutes>",
                &(seconds / 60.0).lexical_string(),
            );
            let drift_time = first_scan.cv_param(MS_ion_mobility_drift_time);
            let ion_mobility = if drift_time.empty() {
                first_scan.cv_param(MS_inverse_reduced_ion_mobility).value
            } else {
                drift_time.value
            };
            title = title.replace("<IonMobility>", &ion_mobility);
        }

        title = title.replace("<SpectrumType>", s.cv_param_child(MS_spectrum_type).name());
        title = title.replace("<MsLevel>", &s.cv_param(MS_ms_level).value);
        title = title.replace("<BasePeakMz>", &s.cv_param(MS_base_peak_m_z).value);
        title = title.replace(
            "<BasePeakIntensity>",
            &s.cv_param(MS_base_peak_intensity).value,
        );
        title = title.replace("<TotalIonCurrent>", &s.cv_param(MS_TIC).value);

        // pwiz anonymous replaceCvParam: a valueless "spectrum title" gets the
        // value, otherwise set(cvid, value)
        let spectrum = Arc::make_mut(&mut sp);
        let pc = &mut spectrum.params;
        if let Some(p) = pc.cv_params.iter_mut().find(|p| **p == MS_spectrum_title) {
            p.value = title;
        } else {
            pc.set_value(MS_spectrum_title, title);
        }
        Ok(sp)
    }

    fn wrapper(&self) -> Option<&SpectrumListWrapper> {
        Some(&self.base)
    }
}

fn create(ctx: &FilterContext, inner: SpectrumListPtr, arg: &str) -> Result<SpectrumListPtr> {
    Ok(Arc::new(SpectrumListTitleMaker::new(
        ctx.msd,
        inner,
        args::trim(arg),
    )))
}

/// Name and pwiz help text (verbatim; checked against tests/fixtures/pwiz_usage.json).
pub const INFO: FilterInfo = FilterInfo {
    name: "titleMaker",
    usage: "<format_string>",
    details: "This filter adds or replaces spectrum titles according to specified <format_string>. You can use it, for example, to customize the TITLE line in MGF output in msconvert.  The following keywords are recognized: \n   \"<RunId>\" - prints the spectrum's Run id - for example, \"Data.d\" from \"C:/Agilent/Data.d/AcqData/mspeak.bin\"\n   \"<Index>\" - prints the spectrum's index\n   \"<Id>\" - prints the spectrum's nativeID\n   \"<SourcePath>\" - prints the path of the spectrum's source data\n   \"<ScanNumber>\" - if the nativeID can be represented as a single number, prints that number, else index+1\n   \"<IonMobility>\" - for the first scan of a spectrum, prints the \"ion mobility drift time\" or \"inverse reduced ion mobility\" value\n   \"<ActivationType>\" - for the first precursor, prints the spectrum's \"dissociation method\" value\n   \"<IsolationMz>\" - for the first precursor, prints the spectrum's \"isolation target m/z\" value\n   \"<PrecursorSpectrumId>\" - prints the nativeID of the spectrum of the first precursor\n   \"<SelectedIonMz>\" - prints the m/z value of the first selected ion of the first precursor\n   \"<ChargeState>\" - prints the charge state for the first selected ion of the first precursor\n   \"<SpectrumType>\" - prints the spectrum type\n   \"<ScanStartTimeInSeconds>\" - prints the spectrum's first scan's start time, in seconds\n   \"<ScanStartTimeInMinutes>\" - prints the spectrum's first scan's start time, in minutes\n   \"<BasePeakMz>\" - prints the spectrum's base peak m/z\n   \"<BasePeakIntensity>\" - prints the spectrum's base peak intensity\n   \"<TotalIonCurrent>\" - prints the spectrum's total ion current\n   \"<MsLevel>\" - prints the spectrum's MS level\nFor example, to create a TITLE line in msconvert MGF output with the \"name.first_scan.last_scan.charge\" style (eg. \"mydata.145.145.2\"), use\n--filter \"titleMaker <RunId>.<ScanNumber>.<ScanNumber>.<ChargeState>\"",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests {
    // Ported from pwiz/analysis/spectrum_processing/SpectrumListFactoryTest.cpp (testWrapTitleMaker),
    // plus checks of the remaining tokens.
    use super::*;
    use crate::factory::wrap;
    use crate::tests::{edit_tiny_spectrum, tiny};
    use rawbridge_msdata::model::*;

    fn titles(msd: &MSData) -> Vec<String> {
        let sl = msd.run.spectrum_list_ptr.as_ref().unwrap();
        (0..sl.size())
            .map(|i| {
                sl.spectrum(i, false)
                    .unwrap()
                    .cv_param(MS_spectrum_title)
                    .value
            })
            .collect()
    }

    #[test]
    fn wrap_title_maker() {
        let mut msd = tiny();
        wrap(&mut msd, "titleMaker <Id>").unwrap();
        assert_eq!(
            titles(&msd),
            [
                "scan=19",
                "scan=20",
                "scan=21",
                "scan=22",
                "sample=1 period=1 cycle=23 experiment=1"
            ]
        );
        // the outer titleMaker overrides the inner one
        wrap(&mut msd, "titleMaker <Index>; <SpectrumType>, <MsLevel>").unwrap();
        assert_eq!(
            titles(&msd),
            [
                "0; MS1 spectrum, 1",
                "1; MSn spectrum, 2",
                "2; MS1 spectrum, 1",
                "3; MSn spectrum, 2",
                "4; MS1 spectrum, 1"
            ]
        );
        wrap(
            &mut msd,
            "titleMaker <ScanNumber> <MsLevel> <ActivationType> <ChargeState> <PrecursorSpectrumId>",
        )
        .unwrap();
        assert_eq!(
            titles(&msd),
            [
                "19 1   ",
                "20 2 CID 2 scan=19",
                "21 1   ",
                "22 2 ETD/CID 2 scan=19",
                "5 1   "
            ]
        );
        // no processing method is added
        assert_eq!(
            msd.all_data_processing_ptrs()[1].processing_methods.len(),
            1
        );
    }

    #[test]
    fn remaining_tokens() {
        let mut msd = tiny();
        msd.run.id = "Run1".into();
        edit_tiny_spectrum(&mut msd, 1, |s| {
            s.precursors[0].spectrum_id.clear();
            s.precursors[0].external_spectrum_id = "ext=1".into();
            s.scan_list.scans[0].set(
                MS_inverse_reduced_ion_mobility,
                "0.9",
                MS_volt_second_per_square_centimeter,
            );
        });
        wrap(
            &mut msd,
            "titleMaker  <RunId>|<IsolationMz>|<SelectedIonMz>|<PrecursorSpectrumId>|<ScanStartTimeInSeconds>|<ScanStartTimeInMinutes>|<IonMobility>|<BasePeakMz>|<BasePeakIntensity>|<TotalIonCurrent>  ",
        )
        .unwrap();
        let sl = msd.run.spectrum_list_ptr.clone().unwrap();
        let inner = sl.wrapper().unwrap().inner.clone();
        let s = inner.spectrum(1, false).unwrap();
        let p = &s.precursors[0];
        let t = s.scan_list.scans[0]
            .cv_param(MS_scan_start_time)
            .time_in_seconds()
            .unwrap();
        let expected = format!(
            "Run1|{}|{}|ext=1|{}|{}|0.9|{}|{}|{}",
            p.isolation_window
                .cv_param(MS_isolation_window_target_m_z)
                .value,
            p.selected_ions[0].cv_param(MS_selected_ion_m_z).value,
            t.lexical_string(),
            (t / 60.0).lexical_string(),
            s.cv_param(MS_base_peak_m_z).value,
            s.cv_param(MS_base_peak_intensity).value,
            s.cv_param(MS_TIC).value,
        );
        assert_eq!(
            sl.spectrum(1, false)
                .unwrap()
                .cv_param(MS_spectrum_title)
                .value,
            expected
        );
        // MS1: precursor tokens become empty
        let t0 = sl
            .spectrum(0, false)
            .unwrap()
            .cv_param(MS_spectrum_title)
            .value;
        assert!(t0.starts_with("Run1||||"), "{t0}");
        // only the first cvParam is replaced, and only it carries the title
        let s1 = sl.spectrum(1, true).unwrap();
        assert_eq!(
            s1.cv_params
                .iter()
                .filter(|p| p.cvid == MS_spectrum_title)
                .count(),
            1
        );
    }

    #[test]
    fn source_path_and_helpers() {
        assert_eq!(decode_xml_id("a_x0020_b_x002F_c"), "a b/c");
        assert_eq!(decode_xml_id("_x00zz_"), "\0");
        assert_eq!(decode_xml_id("plain"), "plain");
        assert_eq!(path_extension("x.RAW"), ".RAW");
        assert_eq!(path_filename("file://C:/a/b.d"), "b.d");
        assert_eq!(path_filename("file://C:/a/b.d/"), ".");
        let sf = |loc: &str, name: &str| SourceFile {
            id: "sf".into(),
            name: name.into(),
            location: loc.into(),
            ..Default::default()
        };
        let tr = |s: &SourceFile, t| translate_source_file_type_to_run_id(s, t).unwrap();
        assert_eq!(
            tr(&sf("file://C:/x", "a.RAW"), MS_Thermo_RAW_format),
            "a.RAW"
        );
        assert_eq!(tr(&sf("file://C:/x", "a.mzML"), MS_Thermo_RAW_format), "");
        assert_eq!(
            tr(
                &sf("file://C:/x/src.raw", "_FUNC001.DAT"),
                MS_Waters_raw_format
            ),
            "src.raw"
        );
        assert_eq!(
            tr(
                &sf("file://C:/x/Data.d/AcqData", "msprofile.bin"),
                MS_Agilent_MassHunter_format
            ),
            "Data.d"
        );
        assert_eq!(tr(&sf("file://C:/x", "a.mz.xml"), MS_ISB_mzXML_format), "a");
        assert_eq!(
            tr(&sf("file://C:/x/1/1SRef", "fid"), MS_Bruker_FID_format),
            "C:/x/1/1SRef\\fid"
        );
        assert!(translate_source_file_type_to_run_id(&sf("", "f"), MS_Bruker_FID_format).is_err());

        // <SourcePath> through the run's default source file
        let mut msd = tiny();
        let mut f = sf("file://C:/data", "tiny.RAW");
        f.set_cv(MS_Thermo_RAW_format);
        let f = Arc::new(f);
        msd.run.default_source_file_ptr = Some(f.clone());
        msd.file_description.source_file_ptrs = vec![f];
        wrap(&mut msd, "titleMaker <SourcePath>").unwrap();
        assert_eq!(titles(&msd)[0], "tiny.RAW");

        // file= ids must name a source file
        let mut msd = tiny();
        edit_tiny_spectrum(&mut msd, 0, |s| s.identity.id = "file=missing".into());
        wrap(&mut msd, "titleMaker <SourcePath>").unwrap();
        let e = msd
            .run
            .spectrum_list_ptr
            .as_ref()
            .unwrap()
            .spectrum(0, false)
            .unwrap_err();
        assert_eq!(
            e.what(),
            "id \"file=missing\" does not match the id of a source file"
        );
    }
}
