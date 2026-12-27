// Ported from ProteoWizard pwiz/data/vendor_readers/Waters/ChromatogramList_Waters.cpp and
// ChromatogramList_Waters.hpp at ed8dc8a (Apache-2.0). See NOTICE.
//
// The MassLynx calls of the original are answered by `crate::adapters::waters::raw`. SIR (SIM) functions
// give one chromatogram per channel (public MTBLS209 QC10)
// (docs/differences/reader-waters.md).

//! Chromatogram list over a Waters `.raw` directory.

use crate::adapters::waters::detail::{translate_function_type, translate_polarity};
use crate::adapters::waters::raw::{AnalogChannel, RawData, unsupported};
use rawbridge_msdata::io::ReaderConfig;
use rawbridge_msdata::model::lexical::format_g_msvc;
use rawbridge_msdata::model::*;
use rawbridge_msdata::warning::warn;
use std::collections::HashMap;
use std::sync::Arc;

/// pwiz `ChromatogramList_Waters::IndexEntry`.
#[derive(Clone, Debug)]
struct IndexEntry {
    identity: ChromatogramIdentity,
    /// 0-based function, or -1.
    function: i32,
    /// Transition (MRM) or analog channel number.
    offset: usize,
    q1: f32,
    q3: f32,
    chromatogram_type: CVID,
}

/// pwiz `ChromatogramList_Waters`.
pub struct ChromatogramListWaters {
    base: ChromatogramListBase,
    raw: Arc<RawData>,
    config: ReaderConfig,
    index: Vec<IndexEntry>,
    id_map: HashMap<String, usize>,
    analog: Vec<AnalogChannel>,
}

fn runtime(msg: impl Into<String>) -> Error {
    Error::runtime(msg.into())
}

fn io_err(e: rawbridge_msdata::io::Error) -> Error {
    runtime(e.to_string())
}

/// `ostream << float` (6 significant digits).
fn stream_float(v: f32) -> String {
    format_g_msvc(f64::from(v), 6)
}

impl ChromatogramListWaters {
    /// `spectra`: how many spectra the run gives. Without any, and with every MRM and SIR function
    /// unreadable, nothing of the measurement is left, and the run is refused.
    pub(crate) fn new(
        raw: Arc<RawData>,
        config: &ReaderConfig,
        spectra: usize,
    ) -> rawbridge_msdata::io::Result<Self> {
        let analog = raw.analog_channels();
        let mut list = ChromatogramListWaters {
            base: ChromatogramListBase::default(),
            raw,
            config: config.clone(),
            index: Vec::new(),
            id_map: HashMap::new(),
            analog,
        };
        list.create_index(spectra)?;
        Ok(list)
    }

    pub(crate) fn set_data_processing_ptr(&mut self, dp: DataProcessingPtr) {
        self.base.dp = Some(dp);
    }

    fn push(&mut self, id: String, function: i32, offset: usize, q1: f32, q3: f32, t: CVID) {
        let index = self.index.len();
        self.id_map.insert(id.clone(), index);
        self.index.push(IndexEntry {
            identity: ChromatogramIdentity {
                index,
                id,
                ..Default::default()
            },
            function,
            offset,
            q1,
            q3,
            chromatogram_type: t,
        });
    }

    /// pwiz `createIndex`.
    fn create_index(&mut self, spectra: usize) -> rawbridge_msdata::io::Result<()> {
        self.push("TIC".into(), -1, 0, 0.0, 0.0, MS_TIC_chromatogram);

        let raw = self.raw.clone();
        // MRM and SIR functions that cannot be read: number, scans and cause
        let mut unreadable = Vec::new();
        for f in &raw.functions {
            let Some((_, spectrum_type)) = translate_function_type(f.function_type()) else {
                continue;
            };
            if spectrum_type != MS_SRM_spectrum && spectrum_type != MS_SIM_spectrum {
                continue;
            }
            if spectrum_type == MS_SRM_spectrum && self.config.srm_as_spectra {
                continue;
            }
            let function = f.number as i32 - 1;
            // pwiz: "Unable to read scan 1 of function n", and the function is left out
            let channels = match raw.mrm_transitions(function) {
                Ok(c) => c,
                Err(e) => {
                    unreadable.push((f.number, raw.scans_in_function(function)?, e));
                    continue;
                }
            };
            if spectrum_type == MS_SIM_spectrum {
                // SIR: one chromatogram per mass
                for (i, q1) in raw.sir_masses(function)?.into_iter().enumerate() {
                    let id = format!(
                        "SIM SIC Q1={} function={} offset={i}",
                        stream_float(q1),
                        function + 1
                    );
                    self.push(id, function, i, q1, 0.0, MS_SIM_chromatogram);
                }
                continue;
            }
            // MRM: (Q1, Q3) per transition
            for (i, (q1, q3)) in channels.into_iter().enumerate() {
                let polarity = if f.is_negative() { "- " } else { "" };
                let id = format!(
                    "{polarity}SRM SIC Q1={} Q3={} function={} offset={i}",
                    stream_float(q1),
                    stream_float(q3),
                    function + 1
                );
                self.push(id, function, i, q1, q3, MS_SRM_chromatogram);
            }
        }
        // only the TIC so far: no function gave a chromatogram
        if spectra == 0
            && self.index.len() == 1
            && let Some((number, scans, e)) = unreadable.iter().find(|(_, scans, _)| *scans > 0)
        {
            return Err(unsupported(format!(
                "[ChromatogramList_Waters] the run has no spectra, and none of its MRM and SIR functions ({}) can be read; function {number} ({scans} scans): {e}",
                unreadable.len()
            )));
        }
        for (number, scans, e) in unreadable {
            warn(&format!(
                "[ChromatogramList_Waters] the chromatograms of function {number} ({scans} scans) are left out: {e}"
            ));
        }

        let channels: Vec<(String, String)> = self
            .analog
            .iter()
            .map(|c| (c.name.clone(), c.units.clone()))
            .collect();
        for (ch, (name, units)) in channels.into_iter().enumerate() {
            let name = name.replace('%', "").trim().to_string();
            let units = units.replace('\u{b0}', "").trim().to_string();
            let t = if name.to_lowercase().contains("temp") && units.eq_ignore_ascii_case("C") {
                MS_temperature_chromatogram
            } else if units.eq_ignore_ascii_case("LSU") {
                MS_electromagnetic_radiation_chromatogram
            } else if name.to_lowercase().contains("pressure") {
                MS_pressure_chromatogram
            } else {
                MS_electromagnetic_radiation_chromatogram
            };
            self.push(name, -1, ch, 0.0, 0.0, t);
        }
        Ok(())
    }

    /// The file-level TIC: (time, intensity, function number) of every scan, by time.
    fn tic(&self) -> rawbridge_msdata::io::Result<Vec<(f32, f32, i64)>> {
        let raw = &*self.raw;
        let mut full_file_tic: Vec<(f32, f32, i64)> = Vec::new();
        for f in &raw.functions {
            let function = f.number as i32 - 1;
            if self.config.global_chromatograms_are_ms1_only {
                let spectrum_type = translate_function_type(f.function_type()).map(|t| t.1);
                if spectrum_type != Some(MS_MS1_spectrum) {
                    continue;
                }
                // heuristic to detect high-energy MSe function
                if function == 1 {
                    let collision_energy = raw.sts_stat(1, 0, "Collision Energy")?.unwrap_or(0.0);
                    // pwiz never parses the function-0 value, so it stays 0
                    let collision_energy_function1 = 0.0;
                    if collision_energy > collision_energy_function1 {
                        // MSe high energy is pseudo-MS2, exclude from MS1-only TIC
                        continue;
                    }
                }
            }
            let (times, intensities) = raw.times_and_tics(function)?;
            full_file_tic.extend(
                times
                    .iter()
                    .zip(&intensities)
                    .map(|(&t, &i)| (t, i, i64::from(f.number))),
            );
        }
        // multimap<double, ...> keyed by time: stable by insertion for equal times
        full_file_tic.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(full_file_tic)
    }
}

impl ChromatogramList for ChromatogramListWaters {
    fn size(&self) -> usize {
        self.index.len()
    }

    fn chromatogram_identity(&self, index: usize) -> Result<&ChromatogramIdentity> {
        self.index.get(index).map(|e| &e.identity).ok_or_else(|| {
            runtime(format!(
                "[ChromatogramList_Waters::chromatogramIdentity()] Bad index: {index}"
            ))
        })
    }

    fn find(&self, id: &str) -> usize {
        self.id_map.get(id).copied().unwrap_or(self.index.len())
    }

    fn chromatogram(&self, index: usize, get_binary_data: bool) -> Result<ChromatogramPtr> {
        self.chromatogram_with_detail(
            index,
            if get_binary_data {
                DetailLevel::FullData
            } else {
                DetailLevel::FullMetadata
            },
        )
    }

    fn chromatogram_with_detail(
        &self,
        index: usize,
        detail_level: DetailLevel,
    ) -> Result<ChromatogramPtr> {
        let ie = self.index.get(index).ok_or_else(|| {
            runtime(format!(
                "[ChromatogramList_Waters::chromatogram()] Bad index: {index}"
            ))
        })?;
        let mut result = Chromatogram::default();
        result.identity.index = index;
        result.identity.id = ie.identity.id.clone();
        result.set_cv(ie.chromatogram_type);
        if ie.function >= 0 {
            let f = self.raw.function(ie.function).map_err(io_err)?;
            result.set_cv(translate_polarity(f.is_negative()));
        }
        let get_binary_data = detail_level == DetailLevel::FullData;

        match ie.chromatogram_type {
            t if t == MS_TIC_chromatogram => {
                if detail_level < DetailLevel::FullMetadata {
                    return Ok(Arc::new(result));
                }
                let tic = self.tic().map_err(io_err)?;
                result.set_time_intensity_arrays(
                    &[],
                    &[],
                    UO_minute,
                    MS_number_of_detector_counts,
                )?;
                if get_binary_data {
                    let t: Vec<f64> = tic.iter().map(|p| f64::from(p.0)).collect();
                    let v: Vec<f64> = tic.iter().map(|p| f64::from(p.1)).collect();
                    result.set_time_intensity_arrays(
                        &t,
                        &v,
                        UO_minute,
                        MS_number_of_detector_counts,
                    )?;
                    let mut function_array = IntegerDataArray::default();
                    function_array.set(
                        MS_non_standard_data_array,
                        "function",
                        UO_dimensionless_unit,
                    );
                    function_array.data = tic.iter().map(|p| p.2).collect();
                    result
                        .integer_data_array_ptrs
                        .push(Arc::new(function_array));
                }
                result.default_array_length = tic.len();
            }
            t if t == MS_SIM_chromatogram => {
                result.precursor.isolation_window.set(
                    MS_isolation_window_target_m_z,
                    ie.q1,
                    MS_m_z,
                );
                result.precursor.activation.set_cv(MS_CID);
                if detail_level < DetailLevel::FullMetadata {
                    return Ok(Arc::new(result));
                }
                result.set_time_intensity_arrays(
                    &[],
                    &[],
                    UO_minute,
                    MS_number_of_detector_counts,
                )?;
                let (times, intensities) = self
                    .raw
                    .sir_chromatogram(ie.function, ie.q1)
                    .map_err(io_err)?;
                if get_binary_data {
                    let t: Vec<f64> = times.iter().map(|&x| f64::from(x)).collect();
                    let v: Vec<f64> = intensities.iter().map(|&x| f64::from(x)).collect();
                    result.set_time_intensity_arrays(
                        &t,
                        &v,
                        UO_minute,
                        MS_number_of_detector_counts,
                    )?;
                }
                result.default_array_length = times.len();
            }
            t if t == MS_SRM_chromatogram => {
                result.precursor.isolation_window.set(
                    MS_isolation_window_target_m_z,
                    ie.q1,
                    MS_m_z,
                );
                result.precursor.activation.set_cv(MS_CID);
                result
                    .product
                    .isolation_window
                    .set(MS_isolation_window_target_m_z, ie.q3, MS_m_z);
                if detail_level < DetailLevel::FullMetadata {
                    return Ok(Arc::new(result));
                }
                result.set_time_intensity_arrays(
                    &[],
                    &[],
                    UO_minute,
                    MS_number_of_detector_counts,
                )?;
                let (times, intensities) = self
                    .raw
                    .mrm_chromatogram(ie.function, ie.offset)
                    .map_err(io_err)?;
                if get_binary_data {
                    let t: Vec<f64> = times.iter().map(|&x| f64::from(x)).collect();
                    let v: Vec<f64> = intensities.iter().map(|&x| f64::from(x)).collect();
                    result.set_time_intensity_arrays(
                        &t,
                        &v,
                        UO_minute,
                        MS_number_of_detector_counts,
                    )?;
                }
                result.default_array_length = times.len();
            }
            t => {
                if detail_level < DetailLevel::FullMetadata {
                    return Ok(Arc::new(result));
                }
                let channel = &self.analog[ie.offset];
                let units_name = &channel.units;
                let mut units = MS_number_of_detector_counts;
                if t == MS_pressure_chromatogram && units_name.eq_ignore_ascii_case("psi") {
                    units = UO_pounds_per_square_inch;
                } else if t == MS_temperature_chromatogram
                    && units_name.to_ascii_uppercase().ends_with('C')
                {
                    units = UO_degree_Celsius;
                } else if units_name == "%" {
                    units = UO_percent;
                } else {
                    result.user_params.push(UserParam::new(
                        "units",
                        units_name.clone(),
                        "xsd:string",
                        CVID_Unknown,
                    ));
                }
                result.set_time_intensity_arrays(&[], &[], UO_minute, units)?;
                if get_binary_data {
                    let tt: Vec<f64> = channel.times.iter().map(|&x| f64::from(x)).collect();
                    let v: Vec<f64> = channel.values.iter().map(|&x| f64::from(x)).collect();
                    result.set_time_intensity_arrays(&tt, &v, UO_minute, units)?;
                }
                result.default_array_length = channel.times.len();
            }
        }
        Ok(Arc::new(result))
    }

    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.base.data_processing_ptr()
    }
}
