// Ported from ProteoWizard pwiz/data/msdata/Serializer_MGF.cpp (Serializer_MGF::Impl::write)
// at ed8dc8a (Apache-2.0). See NOTICE.

//! MGF writer. pwiz: `Serializer_MGF::write`.

use crate::mgf::format::{nosci10, ostream_g10};
use rawbridge_msdata::io::{Error, Format, Progress, Result, WriteConfig, Writer};
use rawbridge_msdata::model::cv::*;
use rawbridge_msdata::model::{CVParam, MSData, Scan, SpectrumList, id};
use std::io::Write;

/// The MGF writer. pwiz: `Serializer_MGF` as used by `MSDataFile::write` for `--mgf`.
#[derive(Clone, Copy, Debug, Default)]
pub struct MgfWriter;

impl Writer for MgfWriter {
    fn format(&self) -> Format {
        Format::Mgf
    }

    fn write(
        &self,
        msd: &MSData,
        out: &mut dyn Write,
        config: &WriteConfig,
        progress: &mut dyn Progress,
    ) -> Result<()> {
        if config.format != Format::Mgf {
            return Err(Error::Unsupported(format!(
                "[MgfWriter] cannot write format {}",
                config.format
            )));
        }
        let mut buffered = std::io::BufWriter::with_capacity(1 << 20, out);
        write_mgf_threaded(
            msd,
            &mut buffered,
            config.continue_on_error,
            config.worker_threads,
            progress,
            &mut |m| eprintln!("{m}"),
        )?;
        buffered.flush()?;
        Ok(())
    }
}

/// [`write_mgf_with_log`] with skip messages on stderr, where pwiz prints them.
pub fn write_mgf(
    msd: &MSData,
    out: &mut dyn Write,
    continue_on_error: bool,
    progress: &mut dyn Progress,
) -> Result<()> {
    write_mgf_with_log(msd, out, continue_on_error, progress, &mut |m| {
        eprintln!("{m}")
    })
}

/// `bfs::basename(path)` (boost filesystem v3): the file name without its last extension.
pub(crate) fn bfs_basename(path: &str) -> &str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    if name == "." || name == ".." {
        return name;
    }
    match name.rfind('.') {
        Some(dot) => &name[..dot],
        None => name,
    }
}

/// `Serializer_MGF::Impl::write`. `log` receives the `--continueOnError` skip messages.
pub fn write_mgf_with_log(
    msd: &MSData,
    os: &mut dyn Write,
    continue_on_error: bool,
    progress: &mut dyn Progress,
    log: &mut dyn FnMut(&str),
) -> Result<()> {
    write_mgf_threaded(msd, os, continue_on_error, 1, progress, log)
}

/// [`write_mgf_with_log`] reading spectra ahead on `threads` worker threads
/// ([`rawbridge_msdata::model::workers`]); the output does not depend on `threads`.
pub fn write_mgf_threaded(
    msd: &MSData,
    os: &mut dyn Write,
    continue_on_error: bool,
    threads: usize,
    progress: &mut dyn Progress,
    log: &mut dyn FnMut(&str),
) -> Result<()> {
    let first_source_file = msd.file_description.source_file_ptrs.first();
    let title_is_thermo_dta =
        first_source_file.is_some_and(|sf| sf.has_cv_param(MS_Thermo_nativeID_format));
    let thermo_basename = match first_source_file {
        Some(sf) if title_is_thermo_dta => bfs_basename(&sf.name).to_string(),
        _ => String::new(),
    };

    let Some(sl) = msd.run.spectrum_list_ptr.as_ref() else {
        // pwiz dereferences the list unconditionally; an absent list is an empty one here.
        eprintln!(
            "Warning: MGF output is empty because the spectrum list is empty (possibly due to filtering)"
        );
        return Ok(());
    };
    let sl: &dyn SpectrumList = sl.as_ref();

    let mut scans_written = 0usize;
    let end = sl.size();
    let mut buf = String::new();
    rawbridge_msdata::model::workers::with_spectra(
        sl,
        threads,
        |s| s,
        |get| -> Result<()> {
            for i in 0..end {
                let s = match get(i) {
                    Ok(s) => s,
                    Err(e) => {
                        if continue_on_error {
                            let id = sl
                                .make_spectrum_identity(i)
                                .map(|si| si.id)
                                .unwrap_or_default();
                            log(&format!("Skipping spectrum {i} \"{id}\": {}", e.what()));
                            continue;
                        }
                        return Err(e.into());
                    }
                };

                let empty_scan = Scan::default();
                let scan = s.scan_list.scans.first().unwrap_or(&empty_scan);

                if s.cv_param(MS_ms_level).value_as::<i32>()? > 1
                    && !s.precursors.is_empty()
                    && !s.precursors[0].selected_ions.is_empty()
                {
                    buf.clear();
                    buf.push_str("BEGIN IONS\n");

                    let si = &s.precursors[0].selected_ions[0];
                    let scan_time_param = scan.cv_param(MS_scan_start_time);
                    let charge_param = si.cv_param(MS_charge_state);

                    let spectrum_title = s.cv_param(MS_spectrum_title);
                    if !spectrum_title.empty() {
                        buf.push_str("TITLE=");
                        buf.push_str(&spectrum_title.value);
                    } else if title_is_thermo_dta {
                        let scan_string = id::value(s.id(), "scan")?;
                        buf.push_str(&format!(
                            "TITLE={thermo_basename}.{scan_string}.{scan_string}.{}",
                            charge_param.value
                        ));
                    } else {
                        buf.push_str("TITLE=");
                        buf.push_str(s.id());
                    }

                    let mut ccs = scan.cv_param(MS_collisional_cross_sectional_area);
                    if ccs.empty() {
                        ccs = si.cv_param(MS_collisional_cross_sectional_area);
                    }
                    if !ccs.empty() {
                        buf.push_str(", ccs=");
                        buf.push_str(&ccs.value_fixed_notation()?);
                    }
                    buf.push('\n');

                    if !scan_time_param.empty() {
                        buf.push_str("RTINSECONDS=");
                        buf.push_str(&ostream_g10(scan_time_param.time_in_seconds()?));
                        buf.push('\n');
                    }

                    // many MGF parsers can't handle scientific notation (!) so explicitly use fixed
                    let selected_mz = si.cv_param(MS_selected_ion_m_z).value_fixed_notation()?;
                    buf.push_str("PEPMASS=");
                    buf.push_str(&selected_mz);

                    let negative_polarity = s.has_cv_param(MS_negative_scan);

                    let intensity_param = si.cv_param(MS_peak_intensity);
                    if !intensity_param.empty() {
                        buf.push(' ');
                        buf.push_str(&intensity_param.value_fixed_notation()?);
                    }
                    buf.push('\n');

                    let im = scan.cv_param(MS_inverse_reduced_ion_mobility);
                    if !im.empty() {
                        buf.push_str("ION_MOBILITY=");
                        buf.push_str(&selected_mz);
                        buf.push(' ');
                        buf.push_str(&im.value_fixed_notation()?);
                    }
                    // 3.0.26121 quirk: this newline is unconditional, so spectra without 1/K0 get an
                    // empty line after PEPMASS.
                    buf.push('\n');

                    let sign = if negative_polarity { '-' } else { '+' };
                    if charge_param.empty() {
                        let charges: Vec<String> = si
                            .cv_params
                            .iter()
                            .filter(|p: &&CVParam| p.cvid == MS_possible_charge_state)
                            .map(|p| format!("{}{sign}", p.value))
                            .collect();
                        if !charges.is_empty() {
                            buf.push_str("CHARGE=");
                            buf.push_str(&charges.join(" and "));
                            buf.push('\n');
                        }
                    } else {
                        buf.push_str(&format!("CHARGE={}{sign}\n", charge_param.value));
                    }

                    if s.default_array_length > 0 {
                        // pwiz dereferences both arrays and indexes them up to defaultArrayLength
                        // without checks; fail closed instead of reading out of bounds.
                        let (Some(mz), Some(intensity)) =
                            (s.get_mz_array(), s.get_intensity_array())
                        else {
                            return Err(Error::Malformed(format!(
                                "[Serializer_MGF::write] spectrum \"{}\" has defaultArrayLength {} but no m/z or intensity array",
                                s.id(),
                                s.default_array_length
                            )));
                        };
                        if mz.data.len() < s.default_array_length
                            || intensity.data.len() < s.default_array_length
                        {
                            return Err(Error::Malformed(format!(
                                "[Serializer_MGF::write] spectrum \"{}\" has defaultArrayLength {} but arrays of length {} and {}",
                                s.id(),
                                s.default_array_length,
                                mz.data.len(),
                                intensity.data.len()
                            )));
                        }
                        for p in 0..s.default_array_length {
                            buf.push_str(&ostream_g10(mz.data[p]));
                            buf.push(' ');
                            buf.push_str(&nosci10(intensity.data[p]));
                            buf.push('\n');
                        }
                    }

                    buf.push_str("END IONS\n");
                    os.write_all(buf.as_bytes())?;
                    scans_written += 1;
                    sl.written(i);
                }

                if !progress.update(i, end, "") {
                    break;
                }
            }
            Ok(())
        },
    )?;

    if end == 0 {
        sl.warn_once(
            "Warning: MGF output is empty because the spectrum list is empty (possibly due to filtering)",
        );
    } else if scans_written == 0 {
        sl.warn_once(
            "Warning: MGF output is empty because the spectrum list has no MS2+ spectra (either due to filtering or the acquisition method)",
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::bfs_basename;

    #[test]
    fn basename_is_boost_v3_stem() {
        assert_eq!(bfs_basename("BSA-FT-HCD.raw"), "BSA-FT-HCD");
        assert_eq!(bfs_basename("C:\\data\\a.b.RAW"), "a.b");
        assert_eq!(bfs_basename("/x/y/noext"), "noext");
        assert_eq!(bfs_basename(".hidden"), "");
        assert_eq!(bfs_basename(""), "");
    }
}
