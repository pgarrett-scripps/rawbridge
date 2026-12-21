// Ported from ProteoWizard pwiz/data/msdata/MSData.cpp (namespace id) at ed8dc8a (Apache-2.0). See NOTICE.

//! nativeID helpers.
//!
//! pwiz counterpart: `pwiz::msdata::id` (`parse`, `value`, `valueAs`,
//! `getDefaultNativeIDFormat`, `translateScanNumberToNativeID`,
//! `translateNativeIDToScanNumber`, `abbreviate`).

use crate::model::error::{Error, Result};
use crate::model::lexical::LexicalCast;
use crate::model::msdata::MSData;
use rawbridge_cv::{
    CVID, CVID_Unknown, MS_Agilent_MassHunter_nativeID_format,
    MS_Bruker_Agilent_YEP_nativeID_format, MS_Bruker_BAF_nativeID_format,
    MS_Bruker_TSF_nativeID_format, MS_Thermo_nativeID_format,
    MS_multiple_peak_list_nativeID_format, MS_nativeID_format, MS_scan_number_only_nativeID_format,
    MS_spectrum_identifier_nativeID_format,
};
use std::collections::BTreeMap;

fn string_to_pair(name_value_pair: &str) -> Result<(String, String)> {
    match name_value_pair.find('=') {
        Some(i) if i + 1 < name_value_pair.len() => Ok((
            name_value_pair[..i].to_string(),
            name_value_pair[i + 1..].to_string(),
        )),
        _ => Err(Error::Runtime(format!(
            "[MSData::stringToPair] Bad format: {name_value_pair}"
        ))),
    }
}

/// Parses `"name1=value1 name2=value2"` into a map.
///
/// pwiz: `id::parse`. Splits on each of space, tab, CR and LF (so doubled
/// separators are an error, as in pwiz); a repeated name keeps its first value.
pub fn parse(id: &str) -> Result<BTreeMap<String, String>> {
    if id.is_empty() {
        return Err(Error::runtime("[MSData::parse] Empty id"));
    }
    let mut result = BTreeMap::new();
    for pair in id.split([' ', '\t', '\n', '\r']) {
        let (k, v) = string_to_pair(pair)?;
        result.entry(k).or_insert(v);
    }
    Ok(result)
}

/// Value for `name` in `id`, or `""` if absent. pwiz: `id::value`.
pub fn value(id: &str, name: &str) -> Result<String> {
    Ok(parse(id)?.remove(name).unwrap_or_default())
}

/// Typed value for `name` (`lexical_cast<T>(0)` if absent). pwiz: `id::valueAs<T>`.
///
/// Note: unlike `CVParam::valueAs<bool>`, this uses `lexical_cast<bool>`,
/// for which anything but `"0"`/`"false"` is true.
pub fn value_as<T: LexicalCast>(id: &str, name: &str) -> Result<T> {
    let v = value(id, name)?;
    if v.is_empty() {
        Ok(T::lexical_zero())
    } else {
        T::lexical_cast(&v)
    }
}

/// The nativeID format of the run's default source file, else of the first
/// source file, else `CVID_Unknown` (or the scan-number-only format for
/// mzML 1.0 documents). pwiz: `id::getDefaultNativeIDFormat`.
pub fn get_default_native_id_format(msd: &MSData) -> CVID {
    let mut result = CVID_Unknown;
    if let Some(sf) = &msd.run.default_source_file_ptr {
        result = sf.cv_param_child(MS_nativeID_format).cvid;
    } else if let Some(sf) = msd.file_description.source_file_ptrs.first() {
        result = sf.cv_param_child(MS_nativeID_format).cvid;
    }
    if result == CVID_Unknown && msd.version().starts_with("1.0") {
        result = MS_scan_number_only_nativeID_format;
    }
    result
}

/// Builds a nativeID from a scan number; `""` for formats pwiz cannot build.
/// pwiz: `id::translateScanNumberToNativeID`.
pub fn translate_scan_number_to_native_id(native_id_format: CVID, scan_number: &str) -> String {
    match native_id_format {
        f if f == MS_Thermo_nativeID_format => {
            format!("controllerType=0 controllerNumber=1 scan={scan_number}")
        }
        f if f == MS_spectrum_identifier_nativeID_format => format!("spectrum={scan_number}"),
        f if f == MS_multiple_peak_list_nativeID_format => format!("index={scan_number}"),
        f if f == MS_Agilent_MassHunter_nativeID_format => format!("scanId={scan_number}"),
        f if f == MS_Bruker_Agilent_YEP_nativeID_format
            || f == MS_Bruker_BAF_nativeID_format
            || f == MS_scan_number_only_nativeID_format =>
        {
            format!("scan={scan_number}")
        }
        f if f == MS_Bruker_TSF_nativeID_format => format!("frame={scan_number}"),
        _ => String::new(),
    }
}

/// Extracts a scan number from a nativeID; `""` where pwiz cannot.
///
/// pwiz: `id::translateNativeIDToScanNumber`. Thermo ids must start with
/// `controllerType=0 controllerNumber=1`; for other formats an id starting
/// with `scan=` or `index=` still yields that value.
pub fn translate_native_id_to_scan_number(native_id_format: CVID, id: &str) -> Result<String> {
    let f = native_id_format;
    if f == MS_spectrum_identifier_nativeID_format {
        value(id, "spectrum")
    } else if f == MS_multiple_peak_list_nativeID_format {
        value(id, "index")
    } else if f == MS_Agilent_MassHunter_nativeID_format {
        value(id, "scanId")
    } else if f == MS_Thermo_nativeID_format {
        if !id.starts_with("controllerType=0 controllerNumber=1") {
            return Ok(String::new());
        }
        value(id, "scan")
    } else if f == MS_Bruker_Agilent_YEP_nativeID_format
        || f == MS_Bruker_BAF_nativeID_format
        || f == MS_scan_number_only_nativeID_format
    {
        value(id, "scan")
    } else if f == MS_Bruker_TSF_nativeID_format {
        value(id, "frame")
    } else if id.starts_with("scan=") {
        value(id, "scan")
    } else if id.starts_with("index=") {
        value(id, "index")
    } else {
        Ok(String::new())
    }
}

/// `"name1=value1 name2=value2"` becomes `"value1.value2"` (with `delimiter`).
/// pwiz: `id::abbreviate` (errors on a term without `=`).
pub fn abbreviate(id: &str, delimiter: char) -> Result<String> {
    let mut result = String::new();
    let mut index_space = 0usize;
    loop {
        if !result.is_empty() {
            result.push(delimiter);
        }
        let Some(eq) = id[index_space..].find('=').map(|i| i + index_space) else {
            return Err(Error::Runtime(format!(
                "[MSData::id::abbreviate] Bad format: {id}"
            )));
        };
        match id[eq + 1..].find(' ').map(|i| i + eq + 1) {
            Some(space) => {
                result.push_str(&id[eq + 1..space]);
                index_space = space;
            }
            None => {
                result.push_str(&id[eq + 1..]);
                return Ok(result);
            }
        }
    }
}
