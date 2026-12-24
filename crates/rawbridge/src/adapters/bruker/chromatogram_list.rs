// Ported from ProteoWizard pwiz/data/vendor_readers/Bruker/ChromatogramList_Bruker.cpp and the
// trace mapping of Reader_Bruker_Detail.cpp (traceTypeToCVID, traceUnitToCVID) at ed8dc8a
// (Apache-2.0). See NOTICE. The TIC/BPC point lists follow the TimsDataImpl constructor of
// pwiz_aux/msrc/utility/vendor_api/Bruker/TimsData.cpp at ed8dc8a (Apache-2.0); the
// chromatography-data.sqlite reader is reconstructed from the files and oracle output.

//! `ChromatogramList_Bruker` for TDF and TSF.

use crate::adapters::bruker::tims::{Backend, CompassData, nullable_f64, nullable_i64, tdf_err};
use rawbridge_bruker::tdf::{MetadataDatabase, SqlValue};
use rawbridge_msdata::io::ReaderConfig;
use rawbridge_msdata::model::*;
use rawbridge_msdata::warning;
use std::path::Path;
use std::sync::Arc;

/// One trace of chromatography-data.sqlite.
#[derive(Clone, Debug)]
pub(crate) struct LcTrace {
    pub description: String,
    pub instrument: String,
    pub trace_type: i64,
    /// TraceUnit after [`resolve_trace_unit`].
    pub unit: i64,
    pub times: Vec<f64>,
    pub intensities: Vec<f64>,
}

impl LcTrace {
    /// The chromatogram type, refused when pwiz's mapping gives none or a scaled unit.
    pub(crate) fn chromatogram_type(&self) -> rawbridge_msdata::io::Result<CVID> {
        let cvid = trace_type_to_cvid(self.trace_type, self.unit, &self.description);
        let (_, scaled) = trace_unit_to_cvid(self.unit);
        if cvid == CVID_Unknown {
            return Err(rawbridge_msdata::io::Error::Unsupported(format!(
                "[ChromatogramList_Bruker] chromatography-data.sqlite trace \"{}\" has trace type {}, which has no chromatogram type",
                self.description, self.trace_type
            )));
        }
        if scaled && cvid != MS_TIC_chromatogram && cvid != MS_basepeak_chromatogram {
            return Err(rawbridge_msdata::io::Error::Unsupported(format!(
                "[ChromatogramList_Bruker] chromatography-data.sqlite trace \"{}\" uses trace unit {}, whose value scaling in the vendor reader is unverified",
                self.description, self.unit
            )));
        }
        Ok(cvid)
    }

    /// The arrays, title and instrument of a trace other than a TIC or BPC.
    pub(crate) fn fill(&self, result: &mut Chromatogram) -> rawbridge_msdata::io::Result<()> {
        let (unit, _) = trace_unit_to_cvid(self.unit);
        result
            .set_time_intensity_arrays(&self.times, &self.intensities, UO_second, unit)
            .map_err(|e| rawbridge_msdata::io::Error::Malformed(e.to_string()))?;
        if !self.description.is_empty() {
            result.params.cv_params.push(CVParam::with_value(
                MS_chromatogram_title,
                self.description.as_str(),
            ));
        }
        if !self.instrument.is_empty() {
            result.params.user_params.push(UserParam::new(
                "Instrument",
                self.instrument.clone(),
                "",
                CVID_Unknown,
            ));
        }
        Ok(())
    }
}

/// hystar TraceType -> CVID (pwiz `traceTypeToCVID`).
fn trace_type_to_cvid(trace_type: i64, unit: i64, description: &str) -> CVID {
    match trace_type {
        0 => CVID_Unknown,
        1 => {
            if description.starts_with("BPC") {
                MS_basepeak_chromatogram
            } else {
                MS_TIC_chromatogram
            }
        }
        3 => MS_absorption_chromatogram,
        4 => MS_pressure_chromatogram,
        5 => MS_chromatogram,
        6 => MS_flow_rate_chromatogram,
        7 => MS_temperature_chromatogram,
        9999 => {
            if unit == 5 || unit == 30 {
                MS_temperature_chromatogram
            } else {
                MS_chromatogram
            }
        }
        _ => CVID_Unknown,
    }
}

/// hystar TraceUnit -> (CVID, scale applied by pwiz's `traceUnitToCVID`). pwiz passes a dummy
/// value, so its scale is never applied to the data.
fn trace_unit_to_cvid(unit: i64) -> (CVID, bool) {
    match unit {
        0 => (CVID_Unknown, false),
        1 => (UO_nanometer, false),
        2 => (UO_microliters_per_minute, false),
        3 => (UO_bar, false),
        4 => (UO_percent, false),
        5 => (UO_degree_Celsius, false),
        6 => (MS_number_of_detector_counts, false),
        7 => (CVID_Unknown, false),
        8 => (UO_absorbance_unit, false),
        9 => (UO_absorbance_unit, true),
        10 => (MS_number_of_detector_counts, false),
        11 => (UO_ampere, false),
        12 => (UO_milliampere, false),
        13 => (UO_microampere, false),
        14 => (UO_microliters_per_minute, true),
        15 => (UO_microliters_per_minute, true),
        16 => (UO_centimeter, false),
        17 => (UO_millimeter, false),
        18 => (UO_micrometer, false),
        20 => (CVID_Unknown, false),
        21 => (UO_millimolar, false),
        22 => (UO_watt, false),
        23 => (UO_watt, true),
        24 => (UO_bar, true),
        25 => (UO_pascal, true),
        26 => (UO_pascal, true),
        27 => (UO_pounds_per_square_inch, false),
        28 => (CVID_Unknown, false),
        30 => (UO_degree_Fahrenheit, false),
        31 => (UO_hour, false),
        32 => (UO_minute, false),
        33 => (UO_second, false),
        34 => (UO_millisecond, false),
        35 => (UO_microsecond, false),
        36 => (UO_poise, true),
        37 => (UO_kilovolt, false),
        38 => (UO_volt, false),
        39 => (UO_millivolt, false),
        40 => (UO_liter, false),
        41 => (UO_milliliter, false),
        42 => (UO_microliter, false),
        43 => (UO_joule, false),
        44 => (UO_joule, true),
        45 => (UO_joule, true),
        46 => (UO_angstrom, false),
        _ => (CVID_Unknown, false),
    }
}

/// The TraceUnit (pwiz enum order, see [`trace_unit_to_cvid`]) of a chromatography-data.sqlite
/// trace, for the cases verified against oracle output; a trace with another one is left out.
///
/// - Unit 2 (uL/min), 3 (bar), 4 (%), 5 (degC), 6 (counts) and 7 (unknown: no unit written) match
///   the oracle as the TraceUnit of the same number (timsTOF urine TSF, Ultra 2, SCP files).
/// - Unit 0 (none): the vendor reader takes the unit from the description's `[unit]` suffix
///   (urine `Pressure - [psi]` gets UO pounds per square inch). Without a suffix, and for volts
///   (`Analog In (user-defined unit) - [V]`, maXis II MSV000102663), it writes detector counts
///   (`System Pressure`, maXis plus MSV000091278). Other suffixes are unverified.
pub(crate) fn resolve_trace_unit(
    code: i64,
    description: &str,
) -> rawbridge_msdata::io::Result<i64> {
    const VERIFIED: [i64; 6] = [2, 3, 4, 5, 6, 7];
    if VERIFIED.contains(&code) {
        return Ok(code);
    }
    let unverified = |why: String| {
        Err(rawbridge_msdata::io::Error::Unsupported(format!(
            "[ChromatogramList_Bruker] chromatography-data.sqlite trace \"{description}\": {why}"
        )))
    };
    if code != 0 {
        return unverified(format!(
            "trace unit {code} has no verified mapping (verified: 0 with a [psi] or [V] suffix or none, 2, 3, 4, 5, 6, 7)"
        ));
    }
    let suffix = description
        .trim_end()
        .strip_suffix(']')
        .and_then(|d| d.rsplit_once('['))
        .map(|(_, u)| u.trim());
    match suffix {
        Some("psi") => Ok(27),
        Some("V") | None => Ok(6),
        Some(u) => unverified(format!(
            "trace unit 0 with description unit [{u}] has no verified mapping (verified: psi, V)"
        )),
    }
}

/// `readChromatographyDataSqlite`: TraceSources in Id order, each with its TraceChunks in row
/// order (times: little-endian f64 seconds plus TimeOffset; intensities: little-endian f32).
///
/// No spectrum needs them: a trace that cannot be read, or whose type or unit has no known
/// chromatogram, is left out with a warning, and so are all of them if the database is unreadable.
pub(crate) fn read_chromatography_data_sqlite(root: &Path) -> Vec<LcTrace> {
    warning::optional(
        "LC traces (chromatography-data.sqlite)",
        trace_sources(root),
    )
    .unwrap_or_default()
    .into_iter()
    .filter_map(|(description, trace)| {
        warning::optional(&format!("LC trace \"{description}\""), trace)
    })
    .collect()
}

/// Every trace of the database: its description, and its data or why it cannot be written.
type TraceSource = (String, rawbridge_msdata::io::Result<LcTrace>);

fn trace_sources(root: &Path) -> rawbridge_msdata::io::Result<Vec<TraceSource>> {
    let path = root.join("chromatography-data.sqlite");
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let db = MetadataDatabase::open(&path).map_err(tdf_err)?;
    if !db.has_table("TraceSources").map_err(tdf_err)? {
        return Ok(Vec::new());
    }
    let mut sources = db.table("TraceSources").map_err(tdf_err)?;
    sources.sort_by_key(|r| r.get("Id").and_then(SqlValue::as_i64).unwrap_or(i64::MAX));
    let chunks = if db.has_table("TraceChunks").map_err(tdf_err)? {
        db.table("TraceChunks").map_err(tdf_err)?
    } else {
        Vec::new()
    };
    let read = |s: &rawbridge_bruker::tdf::MetadataRow, description: &str| {
        let id = nullable_i64(s, "TraceSources", "Id")?;
        let text = |k: &str| {
            s.get(k)
                .and_then(SqlValue::as_str)
                .unwrap_or("")
                .to_string()
        };
        // NULL is 0, as pwiz reads it.
        let offset = nullable_f64(s, "TraceSources", "TimeOffset")?;
        let mut times = Vec::new();
        let mut intensities = Vec::new();
        for c in chunks
            .iter()
            .filter(|c| c.get("Trace").and_then(SqlValue::as_i64) == Some(id))
        {
            let blob = |name: &str| match c.get(name) {
                Some(SqlValue::Null) => Ok(&[][..]),
                Some(SqlValue::Blob(b)) => Ok(b.as_slice()),
                _ => Err(rawbridge_msdata::io::Error::Malformed(format!(
                    "[ChromatogramList_Bruker] chromatography-data.sqlite trace {id} has a chunk whose {name} is not a blob"
                ))),
            };
            let (t, i) = (blob("Times")?, blob("Intensities")?);
            if t.len() % 8 != 0 || i.len() % 4 != 0 || t.len() / 8 != i.len() / 4 {
                return Err(rawbridge_msdata::io::Error::Malformed(format!(
                    "[ChromatogramList_Bruker] chromatography-data.sqlite trace {id} has a chunk with {} time bytes and {} intensity bytes",
                    t.len(),
                    i.len()
                )));
            }
            times.extend(
                t.as_chunks::<8>()
                    .0
                    .iter()
                    .map(|&b| f64::from_le_bytes(b) + offset),
            );
            intensities.extend(
                i.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|&b| f64::from(f32::from_le_bytes(b))),
            );
        }
        let trace_type = nullable_i64(s, "TraceSources", "Type")?;
        let unit = match nullable_i64(s, "TraceSources", "Unit")? {
            // a stored TIC or BPC: the run's own is written, without this unit
            _ if trace_type == 1 => 0,
            unit => resolve_trace_unit(unit, description)?,
        };
        let trace = LcTrace {
            description: description.to_string(),
            instrument: text("Instrument"),
            trace_type,
            unit,
            times,
            intensities,
        };
        trace.chromatogram_type()?;
        Ok(trace)
    };
    Ok(sources
        .iter()
        .map(|s| {
            let description = s
                .get("Description")
                .and_then(SqlValue::as_str)
                .unwrap_or("");
            (description.to_string(), read(s, description))
        })
        .collect())
}

struct IndexEntry {
    identity: ChromatogramIdentity,
    chromatogram_type: CVID,
    trace: Option<usize>,
}

/// pwiz `ChromatogramList_Bruker`.
pub struct ChromatogramListBruker {
    data: Arc<CompassData>,
    config: ReaderConfig,
    index: Vec<IndexEntry>,
    lc_traces: Vec<LcTrace>,
    dp: Option<DataProcessingPtr>,
}

impl ChromatogramListBruker {
    pub(crate) fn new(
        data: Arc<CompassData>,
        config: ReaderConfig,
        root: &Path,
    ) -> rawbridge_msdata::io::Result<Self> {
        let mut index = Vec::new();
        let mut push = |id: String, t: CVID, trace: Option<usize>| {
            let n = index.len();
            index.push(IndexEntry {
                identity: ChromatogramIdentity {
                    index: n,
                    id,
                    source_file_position: -1,
                },
                chromatogram_type: t,
                trace,
            });
        };
        push("TIC".into(), MS_TIC_chromatogram, None);
        push("BPC".into(), MS_basepeak_chromatogram, None);
        let lc_traces = read_chromatography_data_sqlite(root);
        for (i, t) in lc_traces.iter().enumerate() {
            let cvid = t.chromatogram_type()?;
            push(t.description.clone(), cvid, Some(i));
        }
        Ok(ChromatogramListBruker {
            data,
            config,
            index,
            lc_traces,
            dp: None,
        })
    }

    pub(crate) fn set_data_processing_ptr(&mut self, dp: DataProcessingPtr) {
        self.dp = Some(dp);
    }

    /// `getTIC(ms1Only)` / `getBPC(ms1Only)`: (times, intensities).
    fn global(&self, bpc: bool) -> rawbridge_msdata::io::Result<(Vec<f64>, Vec<f64>)> {
        let ms1_only = self.config.global_chromatograms_are_ms1_only;
        let mut times = Vec::new();
        let mut values = Vec::new();
        match &self.data.backend {
            Backend::Tdf(t) => {
                if ms1_only {
                    for c in &t.combined {
                        let f = &t.frames[c.frame as usize];
                        if f.ms_level != 1 {
                            continue;
                        }
                        times.push(f64::from(f.info.retention_time_seconds as f32));
                        values.push(if bpc {
                            f.info.max_intensity.unwrap_or(0) as f64
                        } else {
                            f.info.summed_intensities.unwrap_or(0) as f64
                        });
                    }
                    return Ok((times, values));
                }
                // TimsDataImpl constructor. Without PASEF rows (or with preferOnlyMsLevel 1):
                // one point per listed frame. With them: one MS/MS value per PASEF row of a
                // listed frame (ddaPASEF: the precursor intensity; diaPASEF and prm-PASEF:
                // the frame's summed intensity), spread over the time to the next frame with
                // rows (`last + delta / n * (i + 1)`), with the MS1 frames before each such
                // frame flushed ahead of it. MS/MS frames without rows have no point.
                use crate::adapters::bruker::tims::PasefKind;
                let prefer = self.config.prefer_only_ms_level;
                let listed = |f: &crate::adapters::bruker::tims::TdfFrame| {
                    f.info.peak_count > 0 && (prefer <= 0 || f.ms_level == prefer)
                };
                if t.kind == PasefKind::None || prefer == 1 {
                    for f in t.frames.iter().filter(|f| listed(f)) {
                        times.push(f.info.retention_time_seconds);
                        values.push(if bpc {
                            f.info.max_intensity.unwrap_or(0) as f64
                        } else {
                            f.info.summed_intensities.unwrap_or(0) as f64
                        });
                    }
                    return Ok((times, values));
                }
                let ms1: Vec<(f64, f64)> = t
                    .frames
                    .iter()
                    .filter(|f| listed(f) && f.info.msms_type == 0)
                    .map(|f| {
                        let v = if bpc {
                            f.info.max_intensity.unwrap_or(0)
                        } else {
                            f.info.summed_intensities.unwrap_or(0)
                        };
                        (f.info.retention_time_seconds, v as f64)
                    })
                    .collect();
                let mut ms1_index = 0;
                let mut last = 0.0f64;
                let mut ms2_time = 0.0f64;
                let mut ms2: Vec<f64> = Vec::new();
                for f in t.frames.iter().filter(|f| listed(f)) {
                    let rows = match t.kind {
                        PasefKind::Dia if f.window_group == 0 => 0,
                        _ => f.windows.len(),
                    };
                    let rt = f.info.retention_time_seconds;
                    for w in &f.windows[..rows] {
                        if prefer != 2 {
                            while ms1_index < ms1.len() && ms1[ms1_index].0 < rt {
                                times.push(ms1[ms1_index].0);
                                values.push(ms1[ms1_index].1);
                                ms1_index += 1;
                            }
                        }
                        if last == 0.0 {
                            last = rt;
                        }
                        if !ms2.is_empty() && ms2_time != rt {
                            let delta = rt - last;
                            for (i, v) in ms2.iter().enumerate() {
                                times.push(last + delta / ms2.len() as f64 * (i + 1) as f64);
                                values.push(*v);
                            }
                            last = rt;
                            ms2.clear();
                        }
                        ms2.push(if t.kind == PasefKind::Dda {
                            w.isolation.intensity
                        } else {
                            f.info.summed_intensities.unwrap_or(0) as f64
                        });
                        ms2_time = rt;
                    }
                }
                if !ms2.is_empty() {
                    let mut delta = ms2_time - last;
                    if ms2_time == last && times.len() > 1 {
                        delta = ms2_time - times[times.len() - 2];
                    }
                    for (i, v) in ms2.iter().enumerate() {
                        times.push(last + (delta / ms2.len() as f64) * (i + 1) as f64);
                        values.push(*v);
                    }
                }
                if prefer != 2 {
                    for &(time, v) in &ms1[ms1_index..] {
                        times.push(time);
                        values.push(v);
                    }
                }
            }
            Backend::Tsf(t) => {
                for &pos in &t.spectra {
                    let f = &t.frames[pos as usize];
                    if ms1_only && f.ms_level() != 1 {
                        continue;
                    }
                    times.push(if ms1_only {
                        f64::from(f.retention_time_seconds as f32)
                    } else {
                        f.retention_time_seconds
                    });
                    values.push(if bpc {
                        f.max_intensity.unwrap_or(0.0)
                    } else {
                        f.summed_intensities.unwrap_or(0.0)
                    });
                }
            }
        }
        Ok((times, values))
    }

    fn build(
        &self,
        index: usize,
        detail_level: DetailLevel,
    ) -> rawbridge_msdata::io::Result<Chromatogram> {
        let ci = self.index.get(index).ok_or_else(|| {
            rawbridge_msdata::io::Error::Malformed(format!(
                "[ChromatogramList_Bruker::chromatogram()] Bad index: {index}"
            ))
        })?;
        let mut result = Chromatogram {
            identity: ci.identity.clone(),
            ..Default::default()
        };
        result.set_cv(ci.chromatogram_type);
        if detail_level < DetailLevel::FullMetadata {
            return Ok(result);
        }
        let (times, intensities) = match ci.chromatogram_type {
            t if t == MS_TIC_chromatogram => self.global(false)?,
            t if t == MS_basepeak_chromatogram => self.global(true)?,
            _ => {
                let trace = &self.lc_traces[ci.trace.expect("LC trace entry")];
                trace.fill(&mut result)?;
                return Ok(result);
            }
        };
        result
            .set_time_intensity_arrays(
                &times,
                &intensities,
                UO_second,
                MS_number_of_detector_counts,
            )
            .map_err(|e| rawbridge_msdata::io::Error::Malformed(e.to_string()))?;

        let count = self.data.spectrum_count();
        let tdf = matches!(self.data.backend, Backend::Tdf(_));
        if (!tdf || self.data.combine)
            && !self.config.global_chromatograms_are_ms1_only
            && times.len() != count
        {
            return Err(rawbridge_msdata::io::Error::Malformed(format!(
                "[ChromatogramList_Bruker] number of chromatogram times ({}) does not match spectrum count ({count})",
                times.len()
            )));
        }
        // pwiz fills the ms level array from spectra 1..N of the spectrum list, not from the
        // chromatogram points (so per-scan TDF lists report the levels of the first scans).
        let mut levels = IntegerDataArray::default();
        levels.set(
            MS_non_standard_data_array,
            "ms level",
            UO_dimensionless_unit,
        );
        levels.data = (0..times.len())
            .map(|i| self.data.ms_level(i).map(i64::from))
            .collect::<rawbridge_msdata::io::Result<Vec<i64>>>()?;
        result.integer_data_array_ptrs.push(Arc::new(levels));
        Ok(result)
    }
}

impl ChromatogramList for ChromatogramListBruker {
    fn size(&self) -> usize {
        self.index.len()
    }

    fn chromatogram_identity(&self, index: usize) -> Result<&ChromatogramIdentity> {
        self.index.get(index).map(|e| &e.identity).ok_or_else(|| {
            Error::Runtime(format!(
                "[ChromatogramList_Bruker::chromatogramIdentity()] Bad index: {index}"
            ))
        })
    }

    fn find(&self, id: &str) -> usize {
        // pwiz idToIndexMap_: a later duplicate id overwrites an earlier one.
        self.index
            .iter()
            .rev()
            .find(|e| e.identity.id == id)
            .map(|e| e.identity.index)
            .unwrap_or(self.index.len())
    }

    fn chromatogram(&self, index: usize, get_binary_data: bool) -> Result<ChromatogramPtr> {
        let level = if get_binary_data {
            DetailLevel::FullData
        } else {
            DetailLevel::FullMetadata
        };
        self.build(index, level)
            .map(Arc::new)
            .map_err(|e| Error::Runtime(e.to_string()))
    }

    fn chromatogram_with_detail(
        &self,
        index: usize,
        detail_level: DetailLevel,
    ) -> Result<ChromatogramPtr> {
        self.build(index, detail_level)
            .map(Arc::new)
            .map_err(|e| Error::Runtime(e.to_string()))
    }

    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.dp.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trace_units() {
        // urine TSF oracle: Pressure - [psi] (Unit 0) is written in psi.
        let psi = resolve_trace_unit(0, "Pressure - [psi]").unwrap();
        assert_eq!(trace_unit_to_cvid(psi).0, UO_pounds_per_square_inch);
        let none = resolve_trace_unit(0, "System Pressure").unwrap();
        assert_eq!(trace_unit_to_cvid(none).0, MS_number_of_detector_counts);
        assert_eq!(resolve_trace_unit(0, "Analog In - [V]").unwrap(), none);
        for (code, cvid) in [
            (2, UO_microliters_per_minute),
            (3, UO_bar),
            (4, UO_percent),
            (5, UO_degree_Celsius),
            (6, MS_number_of_detector_counts),
            (7, CVID_Unknown),
        ] {
            let u = resolve_trace_unit(code, "x").unwrap();
            assert_eq!(trace_unit_to_cvid(u).0, cvid, "{code}");
        }
        for (code, d) in [
            (0, "Pressure - [bar]"),
            (1, "Wavelength"),
            (9, "UV - [mAU]"),
            (27, "Pressure"),
            (99, "x"),
        ] {
            assert!(
                matches!(
                    resolve_trace_unit(code, d),
                    Err(rawbridge_msdata::io::Error::Unsupported(_))
                ),
                "{code} {d}"
            );
        }
    }
}
