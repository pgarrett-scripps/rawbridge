// Ported from ProteoWizard pwiz/data/msdata/Serializer_mzXML.cpp (translate_SourceFileTypeToRunID,
// translate_parentFilenameToSourceFileType, translateSourceFileTypeToNativeIdFormat) and
// pwiz/data/msdata/LegacyAdapter.cpp (read-only accessors) at ed8dc8a (Apache-2.0). See NOTICE.

//! Helpers shared by the mzXML reader and writer.
//!
//! The path helpers follow boost::filesystem (v3) as the oracle runs it, on Windows: both
//! `/` and `\` separate path components. This also gives the expected result for the
//! forward-slash paths the clone's own readers produce.

use rawbridge_cv::*;
use rawbridge_msdata::model::{
    CVParam, InstrumentConfiguration, MSData, ParamContainer, Software, SoftwarePtr, SourceFile,
};
use std::sync::{Arc, OnceLock};

/// The shared pwiz `CVTranslator` (building it walks the whole CV, so it is made once).
pub(crate) fn cv_translator() -> &'static CVTranslator {
    static T: OnceLock<CVTranslator> = OnceLock::new();
    T.get_or_init(CVTranslator::new)
}

fn is_sep(c: char) -> bool {
    c == '/' || c == '\\'
}

/// `bfs::path(p).filename()`: the last component; `.` when `p` ends with a separator.
pub(crate) fn filename(p: &str) -> &str {
    if p.is_empty() {
        return "";
    }
    if p.ends_with(is_sep) {
        // boost v3: a trailing separator names the "." directory entry (root excepted)
        return if p.chars().all(is_sep) { &p[..1] } else { "." };
    }
    match p.rfind(is_sep) {
        Some(i) => &p[i + 1..],
        None => p,
    }
}

/// `bfs::extension(p)`: `.ext` of the file name (from its last dot), or "".
pub(crate) fn extension(p: &str) -> &str {
    let f = filename(p);
    if f == "." || f == ".." {
        return "";
    }
    match f.rfind('.') {
        Some(i) => &f[i..],
        None => "",
    }
}

/// `bfs::basename(p)` (= stem): the file name without its extension.
pub(crate) fn basename(p: &str) -> &str {
    let f = filename(p);
    if f == "." || f == ".." {
        return f;
    }
    match f.rfind('.') {
        Some(i) => &f[..i],
        None => f,
    }
}

/// `bfs::path(p).parent_path()`: `p` without its last component and the separators before it.
pub(crate) fn parent_path(p: &str) -> &str {
    if p.ends_with(is_sep) && !p.chars().all(is_sep) {
        // "a/b/" has filename "." whose parent is "a/b"
        return p.trim_end_matches(is_sep);
    }
    match p.rfind(is_sep) {
        None => "",
        Some(i) => {
            let head = &p[..i];
            let trimmed = head.trim_end_matches(is_sep);
            if trimmed.is_empty() { &p[..1] } else { trimmed }
        }
    }
}

/// `bfs::path(location) / name`: a separator is added unless `location` is empty or already
/// ends with one (or with a drive colon).
///
/// pwiz joins with the platform separator: `\` in the oracle (Windows), `/` in a POSIX
/// build. The separator is chosen from the location: `\` for a Windows location (one that
/// contains a backslash or a drive letter such as `file:///C:/...`), which reproduces the
/// oracle, and `/` for a POSIX location, as pwiz built for Linux writes it.
pub(crate) fn join(location: &str, name: &str) -> String {
    if location.is_empty() {
        return name.to_string();
    }
    if name.is_empty() || location.ends_with(is_sep) || location.ends_with(':') {
        return format!("{location}{name}");
    }
    let sep = if is_windows_location(location) {
        '\\'
    } else {
        '/'
    };
    format!("{location}{sep}{name}")
}

/// True for `C:\...`, `C:/...`, `file:///C:/...` or any location with a backslash.
fn is_windows_location(location: &str) -> bool {
    if location.contains('\\') {
        return true;
    }
    let path = location
        .strip_prefix("file://")
        .map(|p| p.trim_start_matches('/'))
        .unwrap_or(location);
    let b = path.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

fn iends_with(s: &str, suffix: &str) -> bool {
    s.len() >= suffix.len()
        && s.is_char_boundary(s.len() - suffix.len())
        && s[s.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

/// pwiz `translate_SourceFileTypeToRunID`: the run id implied by a source file, or "".
pub(crate) fn translate_source_file_type_to_run_id(
    sf: &SourceFile,
    source_file_type: CVID,
) -> String {
    let name_extension = extension(&sf.name).to_lowercase();
    let location_extension = extension(&sf.location).to_lowercase();
    let t = source_file_type;
    if t == MS_Thermo_RAW_format {
        // location="file://path/to" name="source.RAW"
        if name_extension == ".raw" {
            return basename(&sf.name).to_string();
        }
        String::new()
    } else if t == MS_Waters_raw_format {
        // sane: location="file://path/to/source.raw" name="_FUNC001.DAT"
        // insane: location="file://path/to" name="source.raw"
        if name_extension == ".dat" && location_extension == ".raw" {
            basename(filename(&sf.location)).to_string()
        } else if name_extension == ".raw" {
            basename(&sf.name).to_string()
        } else {
            String::new()
        }
    } else if t == MS_Bruker_Agilent_YEP_format {
        dot_d(&name_extension, ".yep", &location_extension, sf)
    } else if t == MS_Bruker_BAF_format {
        dot_d(&name_extension, ".baf", &location_extension, sf)
    } else if t == MS_Bruker_TDF_format {
        dot_d(&name_extension, ".tdf", &location_extension, sf)
    } else if t == MS_Bruker_TSF_format {
        dot_d(&name_extension, ".tsf", &location_extension, sf)
    } else if t == MS_Agilent_MassHunter_format {
        // location="file://path/to/source.d/AcqData" name="msprofile.bin"
        if filename(&sf.location) == "AcqData"
            && (iends_with(&sf.name, "msprofile.bin")
                || iends_with(&sf.name, "mspeak.bin")
                || iends_with(&sf.name, "msscan.bin"))
        {
            return basename(filename(parent_path(&sf.location))).to_string();
        }
        String::new()
    } else if t == MS_ISB_mzXML_format {
        // name="source.mzXML", "source.mz.xml" or "source.d" (ambiguous)
        if name_extension == ".mzxml" || name_extension == ".d" {
            basename(&sf.name).to_string()
        } else if iends_with(&sf.name, ".mz.xml") {
            sf.name[..sf.name.len() - 7].to_string()
        } else {
            String::new()
        }
    } else if t == MS_PSI_mzData_format {
        simple(&name_extension, ".mzdata", sf)
    } else if t == MS_Mascot_MGF_format {
        simple(&name_extension, ".mgf", sf)
    } else if t == MS_ABI_WIFF_format {
        simple(&name_extension, ".wiff", sf)
    } else if t == MS_Bruker_FID_format {
        // need the full list of FIDs to create a run ID (from the common prefix)
        parent_path(parent_path(&sf.location)).to_string()
    } else if t == MS_SCIEX_TOF_TOF_T2D_format {
        // need the full list of T2Ds to create a run ID (from the common prefix)
        sf.location.clone()
    } else {
        String::new()
    }
}

fn dot_d(name_ext: &str, want: &str, location_ext: &str, sf: &SourceFile) -> String {
    // location="file://path/to/source.d" name="Analysis.<ext>"
    if name_ext == want && location_ext == ".d" {
        basename(filename(&sf.location)).to_string()
    } else {
        String::new()
    }
}

fn simple(name_ext: &str, want: &str, sf: &SourceFile) -> String {
    if name_ext == want {
        basename(&sf.name).to_string()
    } else {
        String::new()
    }
}

/// pwiz `translate_parentFilenameToSourceFileType`.
pub(crate) fn translate_parent_filename_to_source_file_type(name: &str) -> CVID {
    let ext = extension(name).to_lowercase();
    match ext.as_str() {
        // (Mass)Wolf-MRM or other non-compliant Waters converters might conflict with this
        // case; fillInMetadata fixes those globally
        ".raw" => MS_Thermo_RAW_format,
        ".dat" => MS_Waters_raw_format,
        ".wiff" | ".wiff2" => MS_ABI_WIFF_format,
        ".yep" => MS_Bruker_Agilent_YEP_format,
        ".baf" => MS_Bruker_BAF_format,
        ".tdf" => MS_Bruker_TDF_format,
        ".tsf" => MS_Bruker_TSF_format,
        _ if name == "fid" => MS_Bruker_FID_format,
        _ if name.eq_ignore_ascii_case("msprofile.bin")
            || name.eq_ignore_ascii_case("mspeak.bin")
            || name.eq_ignore_ascii_case("msscan.bin") =>
        {
            MS_Agilent_MassHunter_format
        }
        ".t2d" => MS_SCIEX_TOF_TOF_T2D_format,
        ".mzdata" => MS_PSI_mzData_format,
        ".mgf" => MS_Mascot_MGF_format,
        ".dta" => MS_DTA_format,
        ".pkl" => MS_Micromass_PKL_format,
        ".mzxml" => MS_ISB_mzXML_format,
        _ if iends_with(name, ".mz.xml") => MS_ISB_mzXML_format,
        ".mzml" => MS_mzML_format,
        // a .d "file" is almost certainly a directory used by several vendors, all with
        // "scan=N" nativeIDs, so treat it like an mzXML source
        ".d" => MS_ISB_mzXML_format,
        _ => CVID_Unknown,
    }
}

/// pwiz `translateSourceFileTypeToNativeIdFormat`.
pub(crate) fn translate_source_file_type_to_native_id_format(
    t: CVID,
) -> rawbridge_msdata::io::Result<CVID> {
    Ok(if t == MS_Thermo_RAW_format {
        MS_Thermo_nativeID_format
    } else if t == MS_Bruker_Agilent_YEP_format {
        MS_Bruker_Agilent_YEP_nativeID_format
    } else if t == MS_Bruker_BAF_format {
        MS_Bruker_BAF_nativeID_format
    } else if t == MS_Bruker_TDF_format {
        MS_Bruker_TDF_nativeID_format
    } else if t == MS_Bruker_TSF_format {
        MS_Bruker_TSF_nativeID_format
    } else if t == MS_ISB_mzXML_format || t == MS_DTA_format {
        MS_scan_number_only_nativeID_format
    } else if t == MS_PSI_mzData_format {
        MS_spectrum_identifier_nativeID_format
    } else if t == MS_Mascot_MGF_format {
        MS_multiple_peak_list_nativeID_format
    } else if t == MS_Agilent_MassHunter_format {
        MS_Agilent_MassHunter_nativeID_format
    } else if t == MS_ABI_WIFF_format
        || t == MS_Bruker_FID_format
        || t == MS_SCIEX_TOF_TOF_T2D_format
        || t == MS_Waters_raw_format
        || t == MS_Micromass_PKL_format
        || t == MS_mzML_format
    {
        // the scan number must have come from the index
        MS_scan_number_only_nativeID_format
    } else if t == CVID_Unknown {
        // assume the source file doesn't contain instrument data
        MS_no_nativeID_format
    } else {
        return Err(rawbridge_msdata::io::Error::Malformed(
            "[Serializer_mzXML::translateSourceFileTypeToNativeIdFormat] unknown file type".into(),
        ));
    })
}

/// pwiz `longestCommonPrefix` over a sorted set of strings (byte-wise).
pub(crate) fn longest_common_prefix(set: &std::collections::BTreeSet<String>) -> String {
    let (Some(first), Some(last)) = (set.first(), set.last()) else {
        return String::new();
    };
    let n = first
        .bytes()
        .zip(last.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    let mut n = n;
    while !first.is_char_boundary(n) {
        n -= 1;
    }
    first[..n].to_string()
}

// ---------------------------------------------------------------------------
// LegacyAdapter_Instrument / LegacyAdapter_Software accessors (writer side)
// ---------------------------------------------------------------------------

fn legacy_get(pc: &ParamContainer, cvid: CVID, user_param_name: &str) -> String {
    let p = pc.cv_param_child(cvid);
    if p.cvid != CVID_Unknown {
        return p.name().to_string();
    }
    let v = pc.user_param(user_param_name).value;
    if v.is_empty() { "Unknown".into() } else { v }
}

/// pwiz `LegacyAdapter_Instrument::manufacturer()`.
pub(crate) fn instrument_manufacturer(
    ic: &InstrumentConfiguration,
) -> rawbridge_msdata::io::Result<String> {
    let model = ic.cv_param_child(MS_instrument_model);
    if model.cvid != CVID_Unknown && model.cvid != MS_instrument_model {
        let info = cv_term_info(model.cvid);
        let Some(&parent) = info.parents_is_a.first() else {
            return Err(rawbridge_msdata::io::Error::Malformed(
                "[LegacyAdapter_Instrument::manufacturer()] Model has no parents.".into(),
            ));
        };
        let mut result = cv_term_info(parent).name.to_string();
        if let Some(i) = result.find(" instrument model") {
            result.truncate(i);
        }
        return Ok(result);
    }
    let v = ic.user_param("msManufacturer").value;
    Ok(if v.is_empty() { "Unknown".into() } else { v })
}

/// pwiz `LegacyAdapter_Instrument::model()`.
pub(crate) fn instrument_model(ic: &InstrumentConfiguration) -> String {
    legacy_get(ic, MS_instrument_model, "msModel")
}

/// pwiz `LegacyAdapter_Instrument::ionisation()` ("Unknown" without a source component).
pub(crate) fn instrument_ionisation(ic: &InstrumentConfiguration) -> String {
    match ic.component_list.source(0) {
        Ok(c) => legacy_get(c, MS_ionization_type, "msIonisation"),
        Err(_) => "Unknown".into(),
    }
}

/// pwiz `LegacyAdapter_Instrument::analyzer()`.
pub(crate) fn instrument_analyzer(ic: &InstrumentConfiguration) -> String {
    match ic.component_list.analyzer(0) {
        Ok(c) => legacy_get(c, MS_mass_analyzer_type, "msMassAnalyzer"),
        Err(_) => "Unknown".into(),
    }
}

/// pwiz `LegacyAdapter_Instrument::detector()`.
pub(crate) fn instrument_detector(ic: &InstrumentConfiguration) -> String {
    match ic.component_list.detector(0) {
        Ok(c) => legacy_get(c, MS_detector_type, "msDetector"),
        Err(_) => "Unknown".into(),
    }
}

/// pwiz `getProcessingMethodUserParamValue`: first non-empty userParam `name` of a
/// processing method (in `msd.dataProcessingPtrs`) that uses `software`. pwiz compares
/// pointers, so `software` must be the held pointer, not a list entry looked up by id.
fn processing_method_user_param_value(name: &str, software: &SoftwarePtr, msd: &MSData) -> String {
    msd.data_processing_ptrs
        .iter()
        .flat_map(|dp| dp.processing_methods.iter())
        .filter(|pm| {
            pm.software_ptr
                .as_ref()
                .is_some_and(|s| Arc::ptr_eq(s, software))
        })
        .map(|pm| pm.user_param(name))
        .find(|u| !u.empty())
        .map(|u| u.value)
        .unwrap_or_default()
}

/// pwiz `LegacyAdapter_Software::name()`. `held` is the pointer pwiz passes (identity for
/// the processing method lookup); `software` is its content (the canonical list entry).
pub(crate) fn software_name(held: &SoftwarePtr, software: &Software, msd: &MSData) -> String {
    let p: CVParam = software.cv_param_child(MS_software);
    if p.cvid != CVID_Unknown {
        return p.name().to_string();
    }
    let v = processing_method_user_param_value("name", held, msd);
    if v.is_empty() {
        "unknown software name".into()
    } else {
        v
    }
}

/// pwiz `LegacyAdapter_Software::type()`. `held` as in [`software_name`].
pub(crate) fn software_type(held: &SoftwarePtr, msd: &MSData) -> String {
    let v = processing_method_user_param_value("type", held, msd);
    if v.is_empty() {
        "unknown software type".into()
    } else {
        v
    }
}

/// The software a held pointer refers to: the same object in the `MSData` list, else the
/// list entry with its id (lists are canonical), else the held object itself.
pub(crate) fn canonical_software(msd: &MSData, held: &SoftwarePtr) -> SoftwarePtr {
    msd.software_ptrs
        .iter()
        .find(|s| Arc::ptr_eq(s, held))
        .or_else(|| msd.software_ptrs.iter().find(|s| s.id == held.id))
        .cloned()
        .unwrap_or_else(|| Arc::clone(held))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boost_path_semantics() {
        assert_eq!(filename("file:///C:\\dev\\x.raw"), "x.raw");
        assert_eq!(filename("a/b/"), ".");
        assert_eq!(extension("x.RAW"), ".RAW");
        assert_eq!(extension("dir.d/x"), "");
        assert_eq!(basename("a/b/x.mzXML"), "x");
        assert_eq!(basename("x.tar.gz"), "x.tar");
        assert_eq!(
            parent_path("file:///path/to/source.d/AcqData"),
            "file:///path/to/source.d"
        );
        assert_eq!(parent_path("x"), "");
        assert_eq!(
            join("file:///C:\\dev\\data", "x.raw"),
            "file:///C:\\dev\\data\\x.raw"
        );
        assert_eq!(join("file:///home/x", "a.raw"), "file:///home/x/a.raw");
        assert_eq!(join("file:///", "a.raw"), "file:///a.raw");
        assert_eq!(
            join("file:///C:/data/x.d/AcqData", "MSPeak.bin"),
            "file:///C:/data/x.d/AcqData\\MSPeak.bin"
        );
        assert_eq!(join("file:////home/x", "a.raw"), "file:////home/x/a.raw");
        assert_eq!(join("", "a.raw"), "a.raw");
    }

    #[test]
    fn source_file_types() {
        assert_eq!(
            translate_parent_filename_to_source_file_type("a.RAW"),
            MS_Thermo_RAW_format
        );
        assert_eq!(
            translate_parent_filename_to_source_file_type("a.mz.xml"),
            MS_ISB_mzXML_format
        );
        assert_eq!(
            translate_parent_filename_to_source_file_type("fid"),
            MS_Bruker_FID_format
        );
        assert_eq!(
            translate_parent_filename_to_source_file_type("MSPeak.bin"),
            MS_Agilent_MassHunter_format
        );
        assert_eq!(
            translate_parent_filename_to_source_file_type("a.txt"),
            CVID_Unknown
        );
        let sf = SourceFile::new("x", "x.mz.xml", "file:///a");
        assert_eq!(
            translate_source_file_type_to_run_id(&sf, MS_ISB_mzXML_format),
            "x"
        );
        let sf = SourceFile::new("x", "_FUNC001.DAT", "file:///a/src.raw");
        assert_eq!(
            translate_source_file_type_to_run_id(&sf, MS_Waters_raw_format),
            "src"
        );
        let sf = SourceFile::new("x", "MSProfile.bin", "file:///a/src.d/AcqData");
        assert_eq!(
            translate_source_file_type_to_run_id(&sf, MS_Agilent_MassHunter_format),
            "src"
        );
        let mut set = std::collections::BTreeSet::new();
        set.insert("path/to/source/1A/1".to_string());
        set.insert("path/to/source/1B/1".to_string());
        assert_eq!(longest_common_prefix(&set), "path/to/source/1");
    }
}
