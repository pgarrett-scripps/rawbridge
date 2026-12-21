// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumList_MZRefinerTest.cpp
// at ed8dc8a (Apache-2.0). See NOTICE.
//
// Test data: testdata/JD_06232014_sample4_C.mzid and .spectra.tsv, cut from
// pwiz SpectrumList_MZRefinerTest.data (see the file headers). The spectra
// table holds every spectrum's metadata, the m/z values pwiz's test checks,
// and the oracle's values after `mzRefiner <mzid> msLevels=1`. Arrays of MSn
// spectra are not included, so the MS2 (fragment ion) shift of pwiz's test
// (msLevels 1-2) is covered by the parity cells instead (see
// docs/differences/filters-mzrefiner.md).

use super::adjust::median;
use super::ident::pepxml_score_name_to_cvid;
use super::peptide::{Fragmentation, residue_mono_mass};
use super::threshold::parse_double_set;
use super::*;
use crate::factory::FilterContext;
use rawbridge_msdata::model::{
    BinaryDataArray, Component, MS_MS_GF_, MS_MS_GF_SpecEValue, MS_MSn_spectrum,
    MS_Thermo_nativeID_format, MS_quadrupole, MS_radial_ejection_linear_ion_trap, SelectedIon,
    SourceFile, SpectrumListSimple, UO_minute,
};

const SPECTRA: &str = include_str!("testdata/JD_06232014_sample4_C.spectra.tsv");
const MZID: &str = include_str!("testdata/JD_06232014_sample4_C.mzid");

/// One checked spectrum: index and (before, after) values.
struct Checked {
    index: usize,
    before: Vec<String>,
    after: Vec<String>,
}

fn high_res_ic() -> Arc<InstrumentConfiguration> {
    let mut ic = InstrumentConfiguration::new("IC1");
    ic.component_list
        .push(Component::from_cvid(MS_quadrupole, 2).unwrap());
    ic.component_list
        .push(Component::from_cvid(MS_orbitrap, 3).unwrap());
    Arc::new(ic)
}

fn low_res_ic() -> Arc<InstrumentConfiguration> {
    let mut ic = InstrumentConfiguration::new("IC2");
    ic.component_list
        .push(Component::from_cvid(MS_radial_ejection_linear_ion_trap, 2).unwrap());
    Arc::new(ic)
}

/// pwiz `MSDataFile(JD_06232014_sample4_C.mzML)`, rebuilt from the fixture table.
fn test_msdata(ic: Arc<InstrumentConfiguration>) -> (MSData, Vec<Checked>) {
    let mut msd = MSData::new();
    let mut sf = SourceFile::new(
        "RAW1",
        "JD_06232014_sample4_C.raw",
        "file:///E:\\iprg_study",
    );
    sf.params
        .cv_params
        .push(CVParam::new(MS_Thermo_nativeID_format));
    msd.file_description.source_file_ptrs.push(Arc::new(sf));
    msd.instrument_configuration_ptrs.push(ic.clone());
    msd.run.id = "JD_06232014_sample4_C".into();

    let mut list = SpectrumListSimple::default();
    let mut checked = Vec::new();
    for line in SPECTRA.lines().filter(|l| !l.starts_with('#')) {
        let c: Vec<&str> = line.split('\t').collect();
        let index: usize = c[0].parse().unwrap();
        let mut s = Spectrum::default();
        s.identity.index = index;
        s.identity.id = c[1].replace('_', " ");
        let level: i32 = c[2].parse().unwrap();
        s.params.cv_params.push(CVParam::new(if level == 1 {
            MS_MS1_spectrum
        } else {
            MS_MSn_spectrum
        }));
        s.params.set_value(MS_ms_level, level);
        let mut scan = Scan {
            instrument_configuration_ptr: Some(ic.clone()),
            ..Scan::default()
        };
        scan.params.cv_params.push(CVParam {
            cvid: MS_scan_start_time,
            value: c[3].to_string(),
            units: UO_minute,
        });
        s.scan_list.scans.push(scan);
        if c[4] != "-" {
            let mut p = Precursor {
                spectrum_id: c[4].replace('_', " "),
                ..Precursor::default()
            };
            p.isolation_window.params.cv_params.push(CVParam {
                cvid: MS_isolation_window_target_m_z,
                value: c[5].to_string(),
                units: rawbridge_msdata::model::MS_m_z,
            });
            let mut si = SelectedIon::default();
            si.params.cv_params.push(CVParam {
                cvid: MS_selected_ion_m_z,
                value: c[6].to_string(),
                units: rawbridge_msdata::model::MS_m_z,
            });
            p.selected_ions.push(si);
            if c[7] != "-" {
                p.activation.params.cv_params.push(CVParam::new(
                    rawbridge_msdata::model::cv_term_info_by_id(c[7])
                        .unwrap()
                        .cvid,
                ));
            }
            s.precursors.push(p);
        }
        if c.len() > 8 {
            let before: Vec<String> = c[8..17].iter().map(|v| v.to_string()).collect();
            let after: Vec<String> = c[17..26].iter().map(|v| v.to_string()).collect();
            for (cvid, v) in [
                (MS_base_peak_m_z, &before[0]),
                (MS_lowest_observed_m_z, &before[1]),
                (MS_highest_observed_m_z, &before[2]),
            ] {
                s.params.cv_params.push(CVParam {
                    cvid,
                    value: v.clone(),
                    units: rawbridge_msdata::model::MS_m_z,
                });
            }
            let (i1, i2): (usize, usize) = (before[3].parse().unwrap(), before[5].parse().unwrap());
            let mut mz = vec![0.0; i2 + 1];
            mz[i1] = before[4].parse().unwrap();
            mz[i2] = before[6].parse().unwrap();
            let mut bda = BinaryDataArray::default();
            bda.params.cv_params.push(CVParam::new(MS_m_z_array));
            bda.data = mz;
            s.binary_data_array_ptrs.push(Arc::new(bda));
            checked.push(Checked {
                index,
                before,
                after,
            });
        }
        list.spectra.push(Arc::new(s));
    }
    let list: SpectrumListPtr = Arc::new(list);
    msd.run.spectrum_list_ptr = Some(list);
    (msd, checked)
}

/// A scratch directory holding a copy of the fixture mzid (the filter writes
/// its stats file next to the identification file).
fn scratch_with_mzid(tag: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("msc-mzrefiner-test-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("JD_06232014_sample4_C.mzid"), MZID).unwrap();
    dir
}

fn unit_assert_equal(a: f64, b: f64, epsilon: f64) {
    assert!((a - b).abs() <= epsilon, "{a} != {b} (epsilon {epsilon})");
}

fn value(s: &Spectrum, cvid: rawbridge_msdata::model::CVID) -> f64 {
    s.params.cv_param(cvid).value_as::<f64>().unwrap()
}

fn precursor_values(s: &Spectrum) -> (f64, f64) {
    let p = &s.precursors[0];
    (
        p.selected_ions[0]
            .params
            .cv_param(MS_selected_ion_m_z)
            .value_as::<f64>()
            .unwrap(),
        p.isolation_window
            .params
            .cv_param(MS_isolation_window_target_m_z)
            .value_as::<f64>()
            .unwrap(),
    )
}

/// pwiz `testShift`, MS1 shift part: MS1 m/z metadata and arrays, and MS2
/// precursor m/z values, after refinement with the pwiz test's
/// identifications. Values match the oracle exactly; pwiz's own expected
/// values (epsilon 1e-2) are checked too.
#[test]
fn test_shift() {
    let (msd, checked) = test_msdata(high_res_ic());
    let inner = msd.run.spectrum_list_ptr.clone().unwrap();
    assert_eq!(inner.size(), 610);

    let dir = scratch_with_mzid("shift");
    let ctx = FilterContext::new(&msd);
    let arg = format!(
        " {}/JD_06232014_sample4_C.mzid thresholdScore=specEValue thresholdValue=-1e-10 msLevels=1",
        dir.display()
    );
    let refined = create(&ctx, inner.clone(), &arg).unwrap();
    assert_eq!(refined.size(), 610);

    // pwiz SpectrumList_MZRefinerTest expected values (epsilon 1e-2)
    let pwiz_ms1: &[(usize, [f64; 5])] = &[
        (0, [371.10060, 300.14388, 1568.55631, 303.64715, 416.24951]),
        (
            224,
            [558.30841, 301.05990, 1522.72962, 407.26538, 724.33007],
        ),
    ];
    let pwiz_precursor: &[(usize, f64, f64)] = &[
        (10, 530.26830, 530.27145),
        (173, 629.30333, 629.30172),
        (346, 840.45738, 840.45257),
        (470, 838.96963, 838.97257),
        (551, 739.70141, 740.03206),
    ];

    for c in &checked {
        let s = refined.spectrum(c.index, true).unwrap();
        let mz = s.get_mz_array().unwrap();
        let i1: usize = c.after[3].parse().unwrap();
        let i2: usize = c.after[5].parse().unwrap();
        // the oracle's text values (17 significant digits) for cvParams
        assert_eq!(
            s.params.cv_param(MS_base_peak_m_z).value,
            c.after[0],
            "index {}",
            c.index
        );
        assert_eq!(s.params.cv_param(MS_lowest_observed_m_z).value, c.after[1]);
        assert_eq!(s.params.cv_param(MS_highest_observed_m_z).value, c.after[2]);
        assert_eq!(
            mz.data[i1],
            c.after[4].parse::<f64>().unwrap(),
            "index {}",
            c.index
        );
        assert_eq!(mz.data[i2], c.after[6].parse::<f64>().unwrap());
        if c.after[7] != "-" {
            let p = &s.precursors[0];
            assert_eq!(
                p.isolation_window
                    .params
                    .cv_param(MS_isolation_window_target_m_z)
                    .value,
                c.after[7]
            );
            assert_eq!(
                p.selected_ions[0]
                    .params
                    .cv_param(MS_selected_ion_m_z)
                    .value,
                c.after[8]
            );
        }
        // MS2 m/z values stay unchanged with msLevels=1
        if c.after[7] != "-" {
            assert_eq!(c.before[0], c.after[0]);
        }
        if let Some((_, v)) = pwiz_ms1.iter().find(|(i, _)| *i == c.index) {
            unit_assert_equal(value(&s, MS_base_peak_m_z), v[0], 1e-2);
            unit_assert_equal(value(&s, MS_lowest_observed_m_z), v[1], 1e-2);
            unit_assert_equal(value(&s, MS_highest_observed_m_z), v[2], 1e-2);
            unit_assert_equal(mz.data[i1], v[3], 1e-2);
            unit_assert_equal(mz.data[i2], v[4], 1e-2);
        }
        if let Some(&(_, precursor_mz, target)) =
            pwiz_precursor.iter().find(|(i, _, _)| *i == c.index)
        {
            let (si, iw) = precursor_values(&s);
            unit_assert_equal(si, precursor_mz, 1e-2);
            unit_assert_equal(iw, target, 1e-2);
        }
    }

    // the inner list is not modified
    let original = inner.spectrum(0, true).unwrap();
    assert_eq!(
        original.params.cv_param(MS_base_peak_m_z).value,
        "371.0995845"
    );

    // processing method, as in the oracle (oracle/ms1only)
    let dp = refined.data_processing_ptr().unwrap();
    let m = dp.processing_methods.last().unwrap();
    assert!(m.params.has_cv_param(MS_m_z_calibration));
    let ups: Vec<(&str, &str)> = m
        .params
        .user_params
        .iter()
        .map(|u| (u.name.as_str(), u.value.as_str()))
        .collect();
    assert_eq!(ups[1], ("Filter score name", "MS-GF:SpecEValue"));
    assert_eq!(
        ups[2],
        (
            "Filter score threshold",
            "-1.7976931348623157e+308 <= MME <= 1e-10"
        )
    );
    assert_eq!(
        ups[3],
        ("Shift dependency", "Using mass to charge dependency")
    );
    assert_eq!(
        ups[4],
        ("Shift range", "-3.2151734203759088 to -2.3712039047240867")
    );
    assert_eq!(
        ups[5],
        (
            "Global Median Mass Measurement Error (PPM)",
            "-2.7980709891336395"
        )
    );
    assert!(
        ups[0].1.ends_with("\\JD_06232014_sample4_C.mzid"),
        "{}",
        ups[0].1
    );

    // stats row, as in the oracle's tsv (CRLF line ends)
    let tsv = std::fs::read_to_string(dir.join("JD_06232014_sample4_C.mzRefinement.tsv")).unwrap();
    let rows: Vec<&str> = tsv.split("\r\n").collect();
    assert!(rows[0].starts_with("ThresholdScore\tThresholdValue\t"));
    assert_eq!(
        rows[1],
        "MS-GF:SpecEValue\t-1.7976931348623157e+308 <= MME <= 1e-10\t0\t0\t607\tm/z\t2.83601\t8.50804\t1.08082\t4.80726\t\t\t\t\t\t"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Too strict a threshold: pwiz's runtime error (with its "(0)" count).
#[test]
fn test_too_few_identifications() {
    let (msd, _) = test_msdata(high_res_ic());
    let inner = msd.run.spectrum_list_ptr.clone().unwrap();
    let dir = scratch_with_mzid("toofew");
    let ctx = FilterContext::new(&msd);
    let arg = format!(
        " {}/JD_06232014_sample4_C.mzid thresholdValue=-1e-40",
        dir.display()
    );
    let err = create(&ctx, inner, &arg).err().unwrap();
    assert_eq!(
        err,
        FilterError::runtime(
            "[mzRefiner::ctor] Less than 100 (0) values in identfile that pass the threshold."
        )
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// msLevels without 1: no MS1 shift, so construction fails.
#[test]
fn test_ms2_only_fails() {
    let (msd, _) = test_msdata(high_res_ic());
    let inner = msd.run.spectrum_list_ptr.clone().unwrap();
    let dir = scratch_with_mzid("ms2only");
    let ctx = FilterContext::new(&msd);
    let arg = format!(" {}/JD_06232014_sample4_C.mzid msLevels=3", dir.display());
    let err = create(&ctx, inner, &arg).err().unwrap();
    assert_eq!(
        err,
        FilterError::runtime("[mzRefiner::ctor] Shift calculation failed.")
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Low-resolution data only: pwiz's user error.
#[test]
fn test_no_high_res() {
    let (msd, _) = test_msdata(low_res_ic());
    let inner = msd.run.spectrum_list_ptr.clone().unwrap();
    let ctx = FilterContext::new(&msd);
    let err = create(&ctx, inner, " nothere.mzid").err().unwrap();
    assert_eq!(
        err,
        FilterError::user("[mzRefiner::ctor] No high-resolution data in input file.")
    );
    assert!(err.is_user_error());
}

/// No matching identification file: pwiz opens "" and fails.
#[test]
fn test_missing_file() {
    let (msd, _) = test_msdata(high_res_ic());
    let inner = msd.run.spectrum_list_ptr.clone().unwrap();
    let ctx = FilterContext::new(&msd);
    let err = create(&ctx, inner, " /nonexistent-dir/x.mzid")
        .err()
        .unwrap();
    assert_eq!(
        err,
        FilterError::runtime("[read_file_header()] Unable to open file  (file does not exist)")
    );
    let _ = std::fs::remove_file(".mzRefinement.tsv");
}

/// Bad thresholdValue text: user error before any shift; bad numbers: runtime.
#[test]
fn test_bad_arguments() {
    let (msd, _) = test_msdata(high_res_ic());
    let inner = msd.run.spectrum_list_ptr.clone().unwrap();
    let dir = scratch_with_mzid("badargs");
    let ctx = FilterContext::new(&msd);
    let arg = format!(
        " {}/JD_06232014_sample4_C.mzid thresholdValue=-1e-10x",
        dir.display()
    );
    let err = create(&ctx, inner.clone(), &arg).err().unwrap();
    assert_eq!(
        err,
        FilterError::user("[mzRefiner::parseRange] invalid characters")
    );
    let arg = format!(" {}/JD_06232014_sample4_C.mzid maxSteps=abc", dir.display());
    let err = create(&ctx, inner.clone(), &arg).err().unwrap();
    assert!(!err.is_user_error());
    let arg = format!(" {}/JD_06232014_sample4_C.mzid msLevels=x", dir.display());
    assert!(!create(&ctx, inner, &arg).err().unwrap().is_user_error());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn test_parse_double_set() {
    let max = f64::MAX;
    assert_eq!(parse_double_set("-1e-10").unwrap(), (-max, 1e-10));
    assert_eq!(parse_double_set("--1e-10").unwrap(), (-max, -1e-10));
    assert_eq!(parse_double_set("35-").unwrap(), (35.0, max));
    assert_eq!(parse_double_set("-35-").unwrap(), (-35.0, max));
    assert_eq!(parse_double_set("10-50").unwrap(), (10.0, 50.0));
    // "1-5": pwiz appends a '-' at index 1 to the number ("1-5", read as 1) and
    // then reads a second number past the end of its list; fail closed here
    assert!(!parse_double_set("1-5").unwrap_err().is_user_error());
    assert_eq!(parse_double_set("-5-5").unwrap(), (-5.0, 5.0));
    assert_eq!(parse_double_set("1e-5-2e-3").unwrap(), (1e-5, 2e-3));
    assert_eq!(parse_double_set("[200,]").unwrap(), (200.0, max));
    assert_eq!(parse_double_set("[,-200]").unwrap(), (-max, -200.0));
    assert_eq!(parse_double_set("[5,-5]").unwrap(), (5.0, -5.0));
    // "1-2-": the end '-' makes "1-2" a lower bound, read by prefix as 1
    assert_eq!(parse_double_set("1-2-").unwrap(), (1.0, max));
    assert!(parse_double_set("1x").unwrap_err().is_user_error());
    assert!(parse_double_set("1-2-3-").unwrap_err().is_user_error());
    assert!(!parse_double_set("").unwrap_err().is_user_error());
    assert!(!parse_double_set("5").unwrap_err().is_user_error());
}

#[test]
fn test_score_translation() {
    assert_eq!(
        pepxml_score_name_to_cvid(MS_MS_GF_, "specEValue"),
        MS_MS_GF_SpecEValue
    );
    assert_eq!(
        pepxml_score_name_to_cvid(MS_MS_GF_, "SpecEValue "),
        rawbridge_msdata::model::CVID_Unknown
    );
    assert_eq!(
        pepxml_score_name_to_cvid(rawbridge_msdata::model::CVID_Unknown, "SpecEValue"),
        rawbridge_msdata::model::CVID_Unknown
    );
    assert_eq!(
        ident::pepxml_score_name_to_cvid(rawbridge_msdata::model::MS_Percolator, "pep"),
        rawbridge_msdata::model::MS_percolator_PEP
    );
}

#[test]
fn test_strip_charge() {
    use super::ident::pepxml_strip_charge as s;
    assert_eq!(s("basename.123.123.2"), "basename.123.123");
    assert_eq!(s("basename.123.123"), "basename.123.123");
    assert_eq!(s("basename.ext.123.123.2"), "basename.ext.123.123");
    assert_eq!(s("basename.2.2.2"), "basename.2.2");
    assert_eq!(s("Locus:1.2.3.4.2"), "Locus:1.2.3.4");
    assert_eq!(s("noDots"), "noDots");
}

#[test]
fn test_median() {
    assert_eq!(median(&mut []), 0.0);
    assert_eq!(median(&mut [3.0, 1.0, 2.0]), 2.0);
    assert_eq!(median(&mut [4.0, 1.0, 3.0, 2.0]), 2.5);
}

#[test]
fn test_fragmentation() {
    // PEPTIDE: b2 = P + E + proton, y1 = E + H2O + proton
    let f = Fragmentation::new("PEPTIDE").unwrap();
    unit_assert_equal(f.b(2, 1), 227.10263, 1e-5);
    unit_assert_equal(f.y(1, 1), 148.06043, 1e-5);
    unit_assert_equal(f.y(7, 2), (799.35997 + 2.0 * 1.00727646688) / 2.0, 1e-5);
    unit_assert_equal(f.c(2, 1), 227.10263 + 17.02655, 1e-5);
    unit_assert_equal(f.z(1, 1), 148.06043 - 17.02655, 1e-5);
    unit_assert_equal(f.b(0, 1), 1.00727646688, 1e-12);
    // modification by mass on residue 4 (M) and the N-terminus
    let m = Fragmentation::new("(42.010565)PEPM(15.994915)IDE").unwrap();
    let u = Fragmentation::new("PEPMIDE").unwrap();
    unit_assert_equal(m.b(3, 1) - u.b(3, 1), 42.010565, 1e-9);
    unit_assert_equal(m.b(4, 1) - u.b(4, 1), 42.010565 + 15.994915, 1e-9);
    unit_assert_equal(m.y(3, 1) - u.y(3, 1), 0.0, 1e-9);
    unit_assert_equal(m.y(4, 1) - u.y(4, 1), 15.994915, 1e-9);
    // "(a,b)" is one modification with monoisotopic a, average b
    let two = Fragmentation::new("P(1,2)EP").unwrap();
    unit_assert_equal(
        two.b(1, 1) - Fragmentation::new("PEP").unwrap().b(1, 1),
        1.0,
        1e-9,
    );
    // an unparsable modification leaves '(' in the sequence
    assert_eq!(
        Fragmentation::new("PE(1,2,3)P").err().unwrap(),
        FilterError::runtime("[AminoAcid::Info] Invalid amino acid symbol: (")
    );
    assert!(residue_mono_mass(b'O').is_err());
    unit_assert_equal(residue_mono_mass(b'G').unwrap(), 57.02146, 1e-5);
}

#[test]
fn test_xml_root_element() {
    use super::ident::xml::xml_root_element;
    assert_eq!(
        xml_root_element(b"<?xml version=\"1.0\"?>\n<MzIdentML id=\"x\">").as_deref(),
        Some("MzIdentML")
    );
    assert_eq!(
        xml_root_element(b"<?xml version=\"1.0\"?><!-- c --><msms_pipeline_analysis>").as_deref(),
        Some("msms_pipeline_analysis")
    );
    assert_eq!(xml_root_element(b"no xml"), None);
}

#[test]
fn test_expand_pathmask() {
    let dir = scratch_with_mzid("glob");
    let d = dir.display().to_string();
    let found = expand_pathmask(&format!("{d}/*.MZID"));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].display, format!("{d}\\JD_06232014_sample4_C.mzid"));
    assert_eq!(found[0].path, dir.join("JD_06232014_sample4_C.mzid"));
    assert!(expand_pathmask(&format!("{d}/nothing*.mzid")).is_empty());
    assert_eq!(
        expand_pathmask(&format!("{d}/JD_06232014_sample4_C.mzid")).len(),
        1
    );
    assert_eq!(unescape_quoted_path("'a b'"), "a b");
    assert_eq!(unescape_quoted_path("\"a\""), "a");
    assert_eq!(unescape_quoted_path("'a"), "'a");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// With a low-resolution configuration in the run (so not all data is high
/// resolution), a precursor whose scan is not in the file keeps its m/z
/// (pwiz `getPrecursorHighResAndStartTime`: "Assume precursor is low-res").
/// The pwiz test file is cut, so spectrum 10's precursor scan is absent.
#[test]
fn test_missing_precursor_scan_not_all_high_res() {
    let (mut msd, _) = test_msdata(high_res_ic());
    msd.instrument_configuration_ptrs.push(low_res_ic());
    let inner = msd.run.spectrum_list_ptr.clone().unwrap();
    let dir = scratch_with_mzid("lowres");
    let ctx = FilterContext::new(&msd);
    let arg = format!(" {}/JD_06232014_sample4_C.mzid msLevels=1", dir.display());
    let refined = create(&ctx, inner.clone(), &arg).unwrap();
    let s = refined.spectrum(10, false).unwrap();
    assert_eq!(inner.find(&s.precursors[0].spectrum_id), inner.size());
    assert_eq!(
        precursor_values(&s),
        precursor_values(&inner.spectrum(10, false).unwrap())
    );
    // MS1 spectra (high-resolution configuration) are still refined
    let s0 = refined.spectrum(0, false).unwrap();
    assert_ne!(
        s0.params.cv_param(MS_base_peak_m_z).value,
        inner
            .spectrum(0, false)
            .unwrap()
            .params
            .cv_param(MS_base_peak_m_z)
            .value
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// pepXML subset: results merged by spectrum without charge, scores
/// translated for the search engine, modifications by residue mass.
#[test]
fn test_read_pepxml() {
    let text = r#"<?xml version="1.0" encoding="ISO-8859-1"?>
<msms_pipeline_analysis date="2014-11-10T12:35:03">
  <analysis_summary analysis="MS-GF+" version="1"/>
  <msms_run_summary base_name="x">
    <search_summary base_name="x" search_engine="MS-GF+" precursor_mass_type="monoisotopic" fragment_mass_type="monoisotopic">
      <parameter name="Instrument" value="LowRes"/>
    </search_summary>
    <spectrum_query spectrum="x.5.5.2" spectrumNativeID="controllerType=0 controllerNumber=1 scan=5" start_scan="5" end_scan="5" precursor_neutral_mass="1000.5" assumed_charge="2" index="1" retention_time_sec="12.5">
      <search_result>
        <search_hit hit_rank="1" peptide="PEPMIDE" calc_neutral_pep_mass="1000.4" protein="P1">
          <modification_info mod_nterm_mass="43.01839"><mod_aminoacid_mass position="4" mass="147.0354"/></modification_info>
          <search_score name="SpecEValue" value="1e-12"/>
          <search_score name="IsotopeError" value="0"/>
        </search_hit>
      </search_result>
    </spectrum_query>
    <spectrum_query spectrum="x.5.5.3" start_scan="5" end_scan="5" precursor_neutral_mass="1000.5" assumed_charge="3" index="2">
      <search_result>
        <search_hit hit_rank="1" peptide="PEPMIDE" calc_neutral_pep_mass="1000.4" protein="P1">
          <modification_info mod_nterm_mass="43.01839"><mod_aminoacid_mass position="4" mass="147.0354"/></modification_info>
          <search_score name="SpecEValue" value="1e-11"/>
        </search_hit>
      </search_result>
    </spectrum_query>
  </msms_run_summary>
</msms_pipeline_analysis>"#;
    let dir = scratch_with_mzid("pepxml");
    let path = dir.join("x.pepXML");
    std::fs::write(&path, text).unwrap();
    let data = ident::read_ident_data_file(&path, "x.pepXML").unwrap();
    assert_eq!(data.analysis_software_names[0][0].cvid, MS_MS_GF_);
    let sil = &data.spectrum_identification_lists[0];
    assert_eq!(sil.len(), 1);
    let sir = &sil[0];
    assert_eq!(
        sir.spectrum_id,
        "controllerType=0 controllerNumber=1 scan=5"
    );
    assert_eq!(
        sir.cv_param(MS_scan_start_time).value_as::<f64>().unwrap(),
        12.5
    );
    assert_eq!(sir.items.len(), 2);
    let (a, b) = (&sir.items[0], &sir.items[1]);
    unit_assert_equal(
        a.experimental_mass_to_charge,
        (1000.5 + 2.0 * 1.00727646688) / 2.0,
        1e-12,
    );
    unit_assert_equal(
        b.calculated_mass_to_charge,
        (1000.4 + 3.0 * 1.00727646688) / 3.0,
        1e-12,
    );
    assert_eq!(a.cv_params[0].cvid, MS_MS_GF_SpecEValue);
    assert_eq!(a.user_params[0].name, "IsotopeError");
    // the same peptide variant is shared
    let pa = a.peptide.as_ref().unwrap();
    assert!(Arc::ptr_eq(pa, b.peptide.as_ref().unwrap()));
    assert_eq!(pa.modification.len(), 2);
    assert_eq!(pa.modification[0].location, 0);
    unit_assert_equal(pa.modification[0].monoisotopic_mass_delta, 42.010565, 1e-6);
    assert_eq!(pa.modification[1].location, 4);
    unit_assert_equal(pa.modification[1].monoisotopic_mass_delta, 15.9949, 1e-3);
    std::fs::remove_dir_all(&dir).unwrap();
}
