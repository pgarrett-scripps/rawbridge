// Oracle tests on public Bruker Q-TOF BAF acquisitions (maXis, impact II, compact), each compared
// with msconvert 3.0.26121 (ed8dc8a) output of the same directory. The data are not committed
// (hundreds of MB each); `bruker_baf_public/massive.sha256` has the files of four MassIVE runs and
// `crates/rawbridge/tests/bruker_baf_public/fixtures.json` names the
// deposit, file, licence and SHA-256 of each, and `scripts/fetch_baf_public.py` fetches them.
// A missing directory or oracle output skips its case (printed on stderr).

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use msc_diff::{DiffConfig, diff_chromatogram_list, diff_msdata, diff_spectrum_list};
use rawbridge::adapters::bruker_baf::ReaderBrukerBaf;
use rawbridge_msdata::io::{Reader, ReaderConfig};
use rawbridge_msdata::model::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
}

/// Where the public acquisitions are: `$RAWBRIDGE_PUBLIC_DATA`, else
/// `~/Data/public/rawbridge`, else `~/.cache/rawbridge-public` (each `<root>/baf/<accession>/`).
fn public(rel: &str) -> PathBuf {
    let roots = std::env::var("RAWBRIDGE_PUBLIC_DATA")
        .map(PathBuf::from)
        .into_iter()
        .chain([
            home().join("Data/public/rawbridge"),
            home().join(".cache/rawbridge-public"),
        ]);
    let mut first = None;
    for r in roots {
        let p = r.join("baf").join(rel);
        if p.exists() {
            return p;
        }
        first.get_or_insert(p);
    }
    first.unwrap_or_default()
}

/// msconvert 3.0.26121 output in the parity oracle cache (`<input tree sha256>/<cell hash>`).
fn oracle(key: &str, name: &str) -> PathBuf {
    home()
        .join(".cache/msconvert-rs/oracle")
        .join(key)
        .join("out")
        .join(name)
}

fn present(paths: &[&Path]) -> bool {
    let ok = paths.iter().all(|p| p.exists());
    if !ok {
        require_fixtures::skip(format!("missing {paths:?}"));
    }
    ok
}

fn diff_config() -> DiffConfig {
    DiffConfig {
        ignore_versions: true,
        ignore_data_processing: true,
        ..DiffConfig::strict()
    }
}

fn read(d: &Path) -> MSData {
    ReaderBrukerBaf
        .read(d.to_str().unwrap(), &[], 0, &ReaderConfig::default())
        .unwrap_or_else(|e| panic!("{}: {e}", d.display()))
}

/// Our source files carry the oracle's locations (the oracle ran in docker under `Z:\in`), so
/// that the whole document can be diffed.
fn with_oracle_locations(ours: &mut MSData, theirs: &MSData) {
    let theirs = &theirs.file_description.source_file_ptrs;
    assert_eq!(
        ours.file_description.source_file_ptrs.len(),
        theirs.len(),
        "source file count"
    );
    for (a, b) in ours
        .file_description
        .source_file_ptrs
        .iter_mut()
        .zip(theirs)
    {
        let mut sf = (**a).clone();
        sf.location = b.location.clone();
        *a = Arc::new(sf);
    }
    ours.run.default_source_file_ptr = ours.file_description.source_file_ptrs.first().cloned();
}

/// The whole document (file description, instrument configuration, software, run, every
/// spectrum and both chromatograms) equals the oracle's.
fn assert_document_matches(d: &Path, reference: &Path) {
    let mut ours = read(d);
    let theirs = rawbridge_formats::mzml::read::read_mzml(reference).expect("read oracle");
    with_oracle_locations(&mut ours, &theirs);
    let report = diff_msdata(&ours, &theirs, &diff_config()).unwrap();
    assert!(
        !report.is_different(),
        "{} differs from {}:\n{report}",
        d.display(),
        reference.display()
    );
}

/// maXis plus, otofControl (writer AIDA5.2.0.3), direct-infusion MS/MS of one peptide: 58
/// profile MS2 spectra in the packed coding, TOF calibration kind 10, a Calibrator.ami that
/// holds no calibration of the spectra's kind. PRIDE PXD078006 (CC0); the deposit's
/// `20240312_002b.d` stores analysis.baf as `S_Trp_CID.baf`, renamed back here.
#[test]
fn maxis_plus_msms_matches_oracle() {
    let d = public("PXD078006/20240312_002b.d");
    let reference = oracle(
        "59d5b0d3f1925761133b5275e2ad54046c5a9a0626f3996f62d43c2bf67b90fa/f8d32037b0e9316f",
        "20240312_002b.mzML",
    );
    if present(&[&d, &reference]) {
        assert_document_matches(&d, &reference);
    }
}

/// compact, otofControl, nano-LC DDA (Top-N CID with charge states), 26604 spectra: one packed
/// profile, the rest line (centroid) spectra, TOF calibration kind 3, nanoelectrospray, an
/// empty HyStar `.u2` beside analysis.baf (BAF+U2 format). PRIDE PXD073886 (CC0),
/// `OV-media-1_RA3_01_10237.d` without the depositor's BAF2SQL cache analysis.sqlite (its
/// oracle output is the same with and without it).
#[test]
fn compact_dda_matches_oracle() {
    let d = public("PXD073886/nosqlite/OV-media-1_RA3_01_10237.d");
    let reference = oracle(
        "fb337e651c71c695b2cc1951a8165431f17d42ee0c4a984cec7e2e3e2c3d7afc/5d67b92a71e5a348",
        "OV-media-1_RA3_01_10237.mzML",
    );
    if present(&[&d, &reference]) {
        assert_document_matches(&d, &reference);
    }
}

/// impact II, otofControl, LC DDA with profile MS1 and MS2, a Calibrator.ami recalibration
/// that applies, BAF+U2. PRIDE PXD071586 (CC0). The oracle cell is
/// `--32 --zlib --filter "index 0-499"` (a full profile conversion is several GB), so the
/// first 500 spectra are compared at the 32-bit precision pwiz wrote.
#[test]
fn impact_ii_dda_first_500_match_oracle() {
    let d = public("PXD071586/4928_QTOF1_32IS_sample_03_BB8_01_63101.d");
    let reference = oracle(
        "777a14ecc262bcda1b47c17d66fde39089ac449fda5b7e8b24f94ca2cf243a28/09d79eeecbc658e4",
        "4928_QTOF1_32IS_sample_03_BB8_01_63101.mzML",
    );
    if present(&[&d, &reference]) {
        assert_oracle_spectra_match(&d, &reference, 500);
    }
}

/// The oracle's `expected` spectra (a filtered cell such as `--32 --zlib --filter "index 0-499"`)
/// equal ours of the same ids, and so do the file-level metadata and the chromatograms (whole
/// run in both).
fn assert_oracle_spectra_match(d: &Path, reference: &Path, expected: usize) {
    assert_eq!(assert_some_spectra_match(d, reference), expected);
}

/// The same for whichever spectra the reference holds; returns their number.
fn assert_some_spectra_match(d: &Path, reference: &Path) -> usize {
    let d = d.to_path_buf();
    let ours = read(&d);
    let theirs = rawbridge_formats::mzml::read::read_mzml(reference).expect("read oracle");
    let b = theirs.run.spectrum_list_ptr.as_ref().unwrap();
    let a = ours.run.spectrum_list_ptr.as_ref().unwrap();
    assert!(b.size() > 0);
    // The oracle's filtered list is re-indexed from 0: find each spectrum of ours by id.
    let mut first = SpectrumListSimple::default();
    for i in 0..b.size() {
        let id = b.spectrum_identity(i).unwrap().id.clone();
        let j = a.find(&id);
        assert!(j < a.size(), "{id} not found");
        let mut s = (*a.spectrum(j, true).unwrap()).clone();
        s.identity.index = i;
        first.spectra.push(Arc::new(s));
    }
    let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
    diff_spectrum_list(&first, b.as_ref(), &mut ab, &mut ba, &diff_config()).unwrap();
    assert!(
        ab.spectra.is_empty() && ba.spectra.is_empty(),
        "{}: {} of {} spectra differ, first {:?}",
        reference.display(),
        ab.spectra.len(),
        b.size(),
        ab.spectra.first().map(|s| s.identity.id.clone())
    );
    // File-level metadata: everything but the spectrum list (filtered in the oracle) and the
    // chromatograms (whole run in both, compared below).
    let mut ours_meta = read(&d);
    with_oracle_locations(&mut ours_meta, &theirs);
    let config = DiffConfig {
        ignore_spectra: true,
        ..diff_config()
    };
    let report = diff_msdata(&ours_meta, &theirs, &config).unwrap();
    assert!(
        !report.is_different(),
        "{}: metadata differs:\n{report}",
        reference.display()
    );
    let (mut ab, mut ba) = (
        ChromatogramListSimple::default(),
        ChromatogramListSimple::default(),
    );
    diff_chromatogram_list(
        ours.run.chromatogram_list_ptr.as_ref().unwrap().as_ref(),
        theirs.run.chromatogram_list_ptr.as_ref().unwrap().as_ref(),
        &mut ab,
        &mut ba,
        &diff_config(),
    )
    .unwrap();
    assert!(
        ab.chromatograms.is_empty() && ba.chromatograms.is_empty(),
        "{}: chromatograms differ",
        reference.display()
    );
    b.size()
}

/// maXis, otofControl 4.0 (writer AIDA5.2.0.3), negative ion mode: LC with targeted MS/MS of
/// one precursor (CID, negative collision energies), 6047 line (centroid) spectra, TOF
/// calibration kind 3, BAF+U2. MetaboLights MTBLS7727, `1-C14_CoM_standard.d.zip`.
#[test]
fn maxis_negative_matches_oracle() {
    let d = public("MTBLS7727/1-C14 CoM standard.d");
    let reference = oracle(
        "7d874b0163afc12ac4df01dd523471c986df49506e9b188dca70a245ff3617f0/25d2ed733d1d7768",
        "1-C14 CoM standard.mzML",
    );
    if present(&[&d, &reference]) {
        assert_document_matches(&d, &reference);
    }
}

/// micrOTOF-Q II, micrOTOFcontrol 3.0 (writer BCC4_4_4_8), LC MS1 only: 3566 line (centroid)
/// spectra, TOF calibration kind 3, BAF+U2. MetaboLights MTBLS2,
/// `MSpos-Ex1-Col0-48h-Ag-4_1-A,1_01_9824.d.zip`.
#[test]
fn microtof_q_ii_matches_oracle() {
    let d = public("MTBLS2/MSpos-Ex1-Col0-48h-Ag-4_1-A,1_01_9824.d");
    let reference = oracle(
        "65aa45dff483b6cdf5f96b1f406954d5dd83dbf295f156b9b7060c071bc81e96/143cb05f602cff23",
        "MSpos-Ex1-Col0-48h-Ag-4_1-A,1_01_9824.mzML",
    );
    if present(&[&d, &reference]) {
        assert_document_matches(&d, &reference);
    }
}

/// solariX 2xR, ftmsControl 2.3 (writer AIDA4.7.436.6), direct infusion in negative ion mode:
/// one float32 profile spectrum with an FT-ICR calibration. MetaboLights MTBLS14041,
/// `RAW_FILES/FTICR/1CB.d.zip` (the zip holds `1CB_000001.d`).
#[test]
fn solarix_negative_matches_oracle() {
    let d = public("MTBLS14041/1CB_000001.d");
    let reference = oracle(
        "d378c9b0a9371ad3fdc0662f0e219826018a951b6d79835c5b353486513901a7/1a8120e128c6aea2",
        "1CB_000001.mzML",
    );
    if present(&[&d, &reference]) {
        assert_document_matches(&d, &reference);
    }
}

/// maXis 4G, otofControl 3.2 (writer AIDA4.7.374.0), nano-LC DDA (CID): 2030 spectra, 1895
/// of them with a packed profile and the rest line-only, TOF calibration kind 10,
/// nanoelectrospray, BAF+U2. PRIDE PXD013039, `X19643QF.d.zip`. The oracle cell is the first
/// 500 spectra (a full profile conversion is 4 GB).
#[test]
fn maxis_4g_otofcontrol_3_first_500_match_oracle() {
    let d = public("PXD013039/X19643QF.d");
    let reference = oracle(
        "5e03ffac51ef6a296e4364bc98467a31e99a67c8e9f6300d5db67bab1e9d6877/0071b55e14495145",
        "X19643QF.mzML",
    );
    if present(&[&d, &reference]) {
        assert_oracle_spectra_match(&d, &reference, 500);
    }
}

/// solariX XR, ftmsControl 2.3 (writer AIDA4.7.436.6), LC with data-dependent MS/MS (ECD
/// switched on in the method): 1335 float32 profile spectra, 1334 of them MS2 of m/z 946.0,
/// which pwiz reports as CID with no isolation width, collision energy or charge; the last
/// spectrum is MS1. PRIDE PXD048811 `FTocSGamL.d.zip` (analysis.baf, _idx, _xtr and calib.bin
/// only). Oracle cells: the first 20 spectra, and the last one.
#[test]
fn solarix_xr_msms_matches_oracle() {
    let d = public("PXD048811/FTocSGamL.d");
    let key = "b1f616fff97a12cf1c167af5bdbd56b1727d2a66e9be8bd3f7593882013c2f4f";
    let first = oracle(&format!("{key}/09f19be8fe8e9ce9"), "FTocSGamL.mzML");
    let last = oracle(&format!("{key}/512a8a5f227c52df"), "FTocSGamL.mzML");
    if present(&[&d, &first, &last]) {
        assert_oracle_spectra_match(&d, &first, 20);
        assert_oracle_spectra_match(&d, &last, 1);
    }
}

/// `name` of the maXis plus fixture copied to a temporary directory, its analysis.baf edited.
fn edited_maxis_plus(tag: &str, edit: impl FnOnce(&mut Vec<u8>)) -> Option<PathBuf> {
    let d = public("PXD078006/20240312_002b.d");
    if !present(&[&d]) {
        return None;
    }
    let out = std::env::temp_dir()
        .join(format!("baf-defaults-{tag}-{}", std::process::id()))
        .join("20240312_002b.d");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).unwrap();
    for e in std::fs::read_dir(&d).unwrap() {
        let e = e.unwrap();
        std::fs::copy(e.path(), out.join(e.file_name())).unwrap();
    }
    let p = out.join("analysis.baf");
    let mut b = std::fs::read(&p).unwrap();
    edit(&mut b);
    std::fs::write(&p, b).unwrap();
    Some(out)
}

fn u32_at(b: &[u8], at: usize) -> usize {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize
}

/// Where the trailer index holds the entry (id, offset) of the `nth` record tagged `tag`.
fn trailer_entry(b: &[u8], tag: usize, nth: usize) -> usize {
    let t = u32_at(b, 28);
    let (len, hdr) = (u32_at(b, t), u32_at(b, t + 12));
    (t + hdr..t + len - 11)
        .step_by(12)
        .filter(|&p| u32_at(b, u32_at(b, p + 4) + 4) == tag)
        .nth(nth)
        .unwrap()
}

fn refusal(d: &Path) -> String {
    let r = ReaderBrukerBaf.read(d.to_str().unwrap(), &[], 0, &ReaderConfig::default());
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
    match r {
        Ok(_) => "read".into(),
        Err(e) => e.to_string(),
    }
}

/// A trailer entry that leads nowhere was skipped: the spectrum's profile silently became its
/// centroids, or the last spectrum vanished.
#[test]
fn lost_index_entries_are_refused() {
    for (tag, record, nth) in [
        ("lost profile", 0xBFA0_1001, 3),
        ("lost last spectrum", 0xBFA0_2002, 57),
    ] {
        let Some(d) = edited_maxis_plus(&tag.replace(' ', "-"), |b| {
            let p = trailer_entry(b, record, nth);
            b[p + 4..p + 12].copy_from_slice(&u64::MAX.to_le_bytes());
        }) else {
            return;
        };
        let r = refusal(&d);
        assert!(r.contains("trailer index"), "{tag}: {r}");
    }
}

/// The same when the entry is gone or names another record: the block flags of the spectrum
/// record and the summary table's count say what must be there.
#[test]
fn index_that_disagrees_with_the_spectra_is_refused() {
    for (tag, record, nth, want) in [
        ("profile", 0xBFA0_1001, 3, "block flags"),
        ("last-spectrum", 0xBFA0_2002, 57, "summary table"),
    ] {
        let Some(d) = edited_maxis_plus(tag, |b| {
            let p = trailer_entry(b, record, nth);
            // Lead to the segment record instead.
            let s = trailer_entry(b, 0xBFA0_2001, 0);
            let off: [u8; 8] = b[s + 4..s + 12].try_into().unwrap();
            b[p + 4..p + 12].copy_from_slice(&off);
        }) else {
            return;
        };
        let r = refusal(&d);
        assert!(r.contains(want), "{tag}: {r}");
    }
}

/// Turns spectrum `id` into one without data, as the writers store it: no data block in the
/// trailer index, block flags 0 in its record and in the summary table, and -1 for the five
/// summary statistics. `kept` leaves the summary's "flags" or "statistics" as they were.
fn without_data(b: &mut [u8], id: usize, kept: &str) {
    let trailer = u32_at(b, 28);
    let segment = trailer_entry(b, 0xBFA0_2001, 0);
    let segment: [u8; 8] = b[segment + 4..segment + 12].try_into().unwrap();
    let entries = trailer + u32_at(b, trailer + 12)..trailer + u32_at(b, trailer) - 11;
    for p in entries.step_by(12) {
        if u32_at(b, p) != id {
            continue;
        }
        let at = u32_at(b, p + 4);
        match u32_at(b, at + 4) {
            0xBFA0_1001 | 0xBFA0_1002 => b[p + 4..p + 12].copy_from_slice(&segment),
            0xBFA0_2002 => b[at + 20..at + 24].fill(0),
            _ => {}
        }
    }
    let summary = u32_at(b, 20);
    let u16_at = |b: &[u8], at: usize| usize::from(u16::from_le_bytes([b[at], b[at + 1]]));
    let mut p = summary + u16_at(b, summary + 8);
    while u32_at(b, p + 20) != id {
        p += u16_at(b, p);
    }
    if kept != "flags" {
        b[p + 24..p + 28].fill(0);
    }
    if kept != "statistics" {
        for k in 0..5 {
            b[p + 28 + 4 * k..p + 32 + 4 * k].copy_from_slice(&(-1f32).to_le_bytes());
        }
    }
}

/// The file says which spectra hold no data (PXD010741: 1921 of 27974, of a writer whose other
/// runs have none). They are read as empty whatever wrote the file, and do not make a listed
/// writer's run one that must confirm its decoding.
#[test]
fn spectra_without_data_are_empty_whatever_wrote_them() {
    let Some(d) = edited_maxis_plus("no-data", |b| without_data(b, 4, "")) else {
        return;
    };
    let ((points, tic), warnings) = rawbridge_msdata::warning::collect(|| {
        let msd = read(&d);
        let list = msd.run.spectrum_list_ptr.as_deref().unwrap();
        let points: Vec<usize> = (0..list.size())
            .map(|i| list.spectrum(i, true).unwrap().default_array_length)
            .collect();
        let chromatograms = msd.run.chromatogram_list_ptr.as_deref().unwrap();
        let tic = chromatograms.chromatogram(0, true).unwrap();
        (points, tic.get_intensity_array().unwrap().data[3])
    });
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
    let empty: Vec<usize> = (0..points.len()).filter(|&i| points[i] == 0).collect();
    assert_eq!((empty, tic), (vec![3], 0.0));
    let checked = warnings.iter().any(|w| w.contains("compared with"));
    assert!(!checked, "{warnings:?}");
}

/// A spectrum whose data block is lost is not taken for one without data: the summary table still
/// holds its block flags or its statistics.
#[test]
fn lost_data_is_not_an_empty_spectrum() {
    for kept in ["flags", "statistics"] {
        let Some(d) = edited_maxis_plus(&format!("lost-{kept}"), |b| without_data(b, 4, kept))
        else {
            return;
        };
        let r = refusal(&d);
        assert!(
            r.contains("spectrum 4") && r.contains("summary table"),
            "{kept}: {r}"
        );
    }
}

/// Only full scans (mode 0, no precursor) and MS/MS (mode 2, one precursor) were verified on
/// Q-TOFs. Another mode (broad-band CID) came out with the MS level its precursor count gives.
#[test]
fn unverified_scan_mode_is_refused() {
    let Some(d) = edited_maxis_plus("mode", |b| {
        let p = trailer_entry(b, 0xBFA0_2002, 5);
        let s = u32_at(b, p + 4);
        b[s + 34] = 5;
    }) else {
        return;
    };
    let r = refusal(&d);
    assert!(r.contains("scan mode 5"), "{r}");
}

/// The calibration checks of the decoder hold when the file is opened, before anything is
/// written.
#[test]
fn unknown_compensation_switch_is_refused_on_open() {
    let Some(d) = edited_maxis_plus("switch", |b| {
        let name = b"TOF_SwitchTempCompensation";
        let at: Vec<usize> = (0..b.len() - name.len())
            .filter(|&i| b[i..].starts_with(name))
            .collect();
        assert!(!at.is_empty());
        for i in at {
            b[i] = b'X';
        }
    }) else {
        return;
    };
    let r = refusal(&d);
    assert!(r.contains("TOF_SwitchTempCompensation"), "{r}");
}

/// A spectrum's scan range comes from its segment's first list when no list has its scan type;
/// lists that disagree leave it unknown, and the spectra are written without a scan window.
#[test]
fn disagreeing_scan_ranges_leave_the_window_out() {
    let Some(d) = edited_maxis_plus("window", |b| {
        // Mode_ScanEnd (variable 1189, 1500) of the last list of the segment.
        let mut pat = 1189u16.to_le_bytes().to_vec();
        pat.extend(1500.0f64.to_le_bytes());
        let s = u32_at(b, trailer_entry(b, 0xBFA0_2001, 0) + 4);
        let e = s + u32_at(b, s);
        let at = (s..e - 10).rfind(|&i| b[i..i + 10] == pat).unwrap();
        b[at + 2..at + 10].copy_from_slice(&1600.0f64.to_le_bytes());
    }) else {
        return;
    };
    let (n, warnings) = spectra_and_warnings(&d);
    assert!(n > 0);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].starts_with("scan window left out where unknown: spectrum "),
        "{warnings:?}"
    );
}

/// Number of spectra, each read with its peaks, and the reader's warnings.
fn spectra_and_warnings(d: &Path) -> (usize, Vec<String>) {
    let (n, warnings) = rawbridge_msdata::warning::collect(|| {
        let msd = ReaderBrukerBaf
            .read(d.to_str().unwrap(), &[], 0, &ReaderConfig::default())
            .unwrap();
        let list = msd.run.spectrum_list_ptr.unwrap();
        (0..list.size())
            .filter(|&i| list.spectrum(i, true).is_ok())
            .count()
    });
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
    (n, warnings)
}

/// The date in the acquisition header gives only the run's start time.
#[test]
fn a_run_without_a_date_is_read() {
    let Some(d) = edited_maxis_plus("nodate", |b| {
        let mut at = u32_at(b, 0);
        while u32_at(b, at + 4) != 0xBFA0_3001 {
            at += u32_at(b, at);
        }
        b[at + 48..at + 56].fill(0);
    }) else {
        return;
    };
    let (n, warnings) = spectra_and_warnings(&d);
    assert!(n > 0);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].starts_with("acquisition date left out: "),
        "{warnings:?}"
    );
}

/// Name of the pwiz output beside a recalibrated acquisition. pwiz converted a writable copy: on a
/// read-only folder it ignores `calibration.sqlite`.
const PWIZ: &str = "pwiz-3.0.26121.mzML";

/// `d` copied to a temporary directory, with `calibration` as its calibration.sqlite.
fn with_calibration(d: &Path, tag: &str, calibration: &Path) -> PathBuf {
    let out = std::env::temp_dir()
        .join(format!("baf-state-{tag}-{}", std::process::id()))
        .join(d.file_name().unwrap());
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).unwrap();
    for e in std::fs::read_dir(d).unwrap() {
        let e = e.unwrap();
        if e.path().is_file() {
            std::fs::copy(e.path(), out.join(e.file_name())).unwrap();
        }
    }
    std::fs::copy(calibration, out.join("calibration.sqlite")).unwrap();
    out
}

/// The decoder's m/z and intensities of the reference's spectra equal pwiz's.
fn assert_decoder_matches(d: &Path, reference: &Path) {
    let theirs = rawbridge_formats::mzml::read::read_mzml(reference).expect("read oracle");
    let theirs = theirs.run.spectrum_list_ptr.as_ref().unwrap();
    assert!(theirs.size() >= 2);
    let mut ds = rawbridge_bruker::baf::BrukerBafReader.open(d).unwrap();
    let mut points = 0;
    for i in 0..theirs.size() {
        let b = theirs.spectrum(i, true).unwrap();
        // Ids are scan=1.., which the decoder counts from 0.
        let scan: u64 = b.identity.id["scan=".len()..].parse().unwrap();
        let a = ds.read_spectrum(0, scan - 1).unwrap();
        let mz = &b.get_mz_array().unwrap().data;
        let intensity = &b.get_intensity_array().unwrap().data;
        assert_eq!((a.mz.len(), a.intensity.len()), (mz.len(), intensity.len()));
        for (x, y) in a.mz.iter().zip(mz) {
            assert!(
                (x - y).abs() <= 1e-13 * y,
                "{}: spectrum {i}: m/z {x}, pwiz {y}",
                reference.display()
            );
        }
        assert!(
            a.intensity
                .iter()
                .zip(intensity)
                .all(|(x, y)| f64::from(*x) == *y),
            "spectrum {i}"
        );
        points += mz.len();
    }
    assert!(points > 0);
}

/// Runs recalibrated in DataAnalysis or MetaboScape (GNPS MassIVE): calibration.sqlite alone and
/// beside a Calibrator.ami, timsTOF Pro without mobility, impact II and maXis plus, both polarities.
#[test]
fn recalibrated_runs_match_pwiz() {
    for name in [
        "MSV000092140/20210504_TTP_C18_P_SILS6492_r_GD1_1_10795",
        "MSV000098901/Samp_B14_1687",
        "MSV000093506/070323_Blank_Hydroxilamine_100mM_P7-C-8_1_4935",
        "MSV000091278/20221215_Y2_DM_1-B,7_1_4010",
        "MSV000100750/tu-1_neg_10fold_1224_GB3_01_14243",
    ] {
        let d = public(&format!("{name}.d"));
        let reference = public(&format!("{name}.{PWIZ}"));
        if present(&[&d, &reference]) {
            assert_decoder_matches(&d, &reference);
        }
    }
}

/// The same through the adapter, whole spectra and metadata.
#[test]
fn recalibrated_impact_matches_oracle() {
    let name = "MSV000100750/tu-1_neg_10fold_1224_GB3_01_14243";
    let d = public(&format!("{name}.d"));
    let reference = public(&format!("{name}.{PWIZ}"));
    if present(&[&d, &reference]) {
        assert_oracle_spectra_match(&d, &reference, 10);
    }
}

/// `Calibrator.ami` alone (GNPS MassIVE): one calibration per spectrum (MSV000083777,
/// MSV000087224), a lock-mass calibration that found none (MSV000084322), another kind than the
/// spectra's (MSV000092553), and one temperature only (MSV000092141). The spectra chosen in
/// MSV000081080 store a K for other temperatures than their own.
#[test]
fn calibrator_ami_matches_pwiz() {
    for name in [
        "MSV000081080/Wash_BA1_01_26594",
        "MSV000083777/PD25_T24_GC9_01_20773",
        "MSV000084322/Blank_RA1_01_26915",
        "MSV000087224/20190421 1167 3.18 PURE MSMS 1500 V _2998",
        "MSV000092141/HOV15 500ng F16 Zip_BC1_01_48405",
        "MSV000092553/Quinic acid ESI neg",
        // the last 135 spectra follow the last lock mass
        "MSV000102129/WT1_A_BC1_01_5413",
        // another delay from segment 2 on (spectrum 31) than in Calibrator.ami and segment 1
        "MSV000095122/depsideos_liviasoman",
    ] {
        let d = public(&format!("{name}.d"));
        let reference = public(&format!("{name}.{PWIZ}"));
        if present(&[&d, &reference]) {
            assert_decoder_matches(&d, &reference);
        }
    }
}

/// Without a recalibration K is used as stored, also in the few spectra whose K belongs to other
/// temperatures than theirs (1.4e-8 from the K at their own).
#[test]
fn stored_calibration_matches_pwiz() {
    let name = "MSV000081681/Wash_GA1_01_19453";
    let d = public(&format!("{name}.d"));
    let reference = public(&format!("{name}.{PWIZ}"));
    if present(&[&d, &reference]) {
        assert_decoder_matches(&d, &reference);
    }
}

/// Retention times have msconvert's last bit (ms * 0.001; ms / 1000 differs in every eighth). It
/// shows in the text from 4096 s on.
#[test]
fn retention_times_are_exact() {
    let times = |msd: &MSData| -> Vec<u64> {
        let tic = msd.run.chromatogram_list_ptr.as_ref().unwrap();
        let mut pairs = Vec::new();
        let tic = tic.chromatogram(0, true).unwrap();
        tic.get_time_intensity_pairs(&mut pairs).unwrap();
        pairs.iter().map(|p| p.time.to_bits()).collect()
    };
    let name = "MSV000092553/Quinic acid ESI neg";
    let d = public(&format!("{name}.d"));
    let reference = public(&format!("{name}.{PWIZ}"));
    if present(&[&d, &reference]) {
        let theirs = rawbridge_formats::mzml::read::read_mzml(&reference).expect("read oracle");
        let (ours, theirs) = (times(&read(&d)), times(&theirs));
        assert_eq!(theirs.len(), 349);
        assert_eq!(ours, theirs);
    }
}

/// Packed profiles of a micrOTOF-Q (micrOTOFcontrol 2.3), where large steps are stored as values.
#[test]
fn golomb_profiles_match_pwiz() {
    let name = "MSV000080312/05162013_nMix_C1_GC1_01_13089";
    let d = public(&format!("{name}.d"));
    let reference = public(&format!("{name}.{PWIZ}"));
    if present(&[&d, &reference]) {
        assert_decoder_matches(&d, &reference);
    }
}

/// One public run (GNPS MassIVE) or more for each writer and instrument the adapter admits beside
/// the fixtures above: chosen spectra, all metadata and all chromatograms.
#[test]
fn more_writers_match_pwiz() {
    for name in [
        // otofControl 3.2, negative, one detector temperature
        "MSV000096835/Qercetin  neg",
        // The same, positive, centroids
        "MSV000092141/HOV15 500ng F16 Zip_BC1_01_48405",
        // otofControl 3.3, a lock-mass calibration
        "MSV000078567/Plate3_41_60_GG11_01_16500",
        // otofControl 3.4
        "MSV000081080/Wash_BA1_01_26594",
        // maXis
        "MSV000080036/Myo-in-TD1112_7-50uguL_P1-E-1_01_111",
        // Negative MS2
        "MSV000080382/2015-09-07-NEG--bminus-ms2-691.4859",
        // Negative, empty spectra
        "MSV000089596/Shutdown_BA1_01_67285",
        // otofControl 4.1, nano-ESI
        "MSV000087224/20190421 1167 3.18 PURE MSMS 1500 V _2998",
        // otofControl 5.2, broad-band CID, traces
        "MSV000093095/ZDG-39A_79_1_1609",
        // Negative
        "MSV000092681/MUT_oleicacid_HILIC_neg_1_P1-E-1_4779",
        // otofControl 6, negative
        "MSV000092408/070723DSM28897blankmedia_neg_P1-A-9_1_5082",
        // compact, negative, UV traces
        "MSV000101737/B2_RD1_1_3988",
        // micrOTOFcontrol 2.3
        "MSV000080312/05162013_nMix_C1_GC1_01_13089",
        // micrOTOFcontrol 3.4, MS2
        "MSV000086335/MeOH_13213",
        // Negative
        "MSV000092553/Quinic acid ESI neg",
        // ftmsControl 2.3, MS2
        "MSV000100692/H4_+42_saccum_30s_512k_iso_757p7_ECD_0p05_1p6_16_000001",
        // MS1, a Calibrator.ami without a calibration
        "MSV000092130/cTn-EM_YG53_Pooled-1X-P30_Native_200mM-AmAc_800-8000mz",
        // Negative, with a recalibration
        "MSV000088013/FTICR-MS Culture media M neg",
        // solariX
        "MSV000088109/Dunbar_83A_15Jan18_Alder_Infuse_1_01_26514",
        // solariX, negative
        "MSV000083374/Samples neg 300s_100034_G MeOH",
        // solariX XR
        "MSV000102979/AKT3_Native_MS1",
        // otofControl 3.2, negative
        "MSV000102267/Negative mode2",
        // otofControl 3.4, impact HD
        "MSV000095821/PAS-1 pos",
        // otofControl 3.4, impact HD, negative
        "MSV000095821/con neg",
        // otofControl 4.0
        "MSV000081477/P7_Wash_04_RA1_01_993",
        // otofControl 4.0, no lock mass found
        "MSV000082073/Wash_GA1_01_26285",
        // otofControl 4.0, stored K of other temperatures
        "MSV000085071/WASH_RA1_01_53302",
        // otofControl 4.0, negative
        "MSV000089980/Fall_3420_39_P1-B-1_01_17012",
        // otofControl 4.1, negative
        "MSV000089104/1958_29_BMIF_P1-B-5_01_7425",
        // otofControl 4.1, maXis II, UV and pump traces
        "MSV000102663/XTRN0751_B-06_A1p_P1-B-6_01_47128",
        // otofControl 5.2, Source_Type 10
        "MSV000100513/00000000instrumentblank_1_1_13067",
        // otofControl 6, timsTOF Pro
        "MSV000102015/20240913_TTP_SILS110_HILIC_P_SILS15218_BA6_1_45226",
        // The same, MS2, empty line blocks (PRIDE)
        "PXD044484/61-52_Slot1-7_1_3838",
        // compact, otofControl 4.1, negative, the lock mass lost before the end
        "MSV000102129/WT1_A_BC1_01_5413",
        // timsTOF, otofControl 5.0, line intensities on another scale than the profiles
        "MSV000092410/VAA_2_1_ProA_label_27_01_6836",
        // timsTOF, otofControl 6
        "MSV000096502/20230216_human_serum_QC5_76_1_2448",
        // micrOTOFcontrol 3.4, micrOTOF-Q, negative MS2, line blocks of 8-byte values (code 2)
        "MSV000091217/PF5_ESI_MS2_R1A_E22-E25_1-26_01_4415",
    ] {
        let d = public(&format!("{name}.d"));
        let reference = public(&format!("{name}.{PWIZ}"));
        if present(&[&d, &reference]) {
            assert_some_spectra_match(&d, &reference);
        }
    }
}

/// The traces of chromatography-data.sqlite follow TIC and BPC (GNPS MassIVE): timsTOF Pro,
/// impact II, maXis plus (a trace without a unit) and compact.
#[test]
fn chromatography_traces_match_pwiz() {
    for name in [
        "MSV000092140/20210504_TTP_C18_P_SILS6492_r_GD1_1_10795",
        "MSV000098901/Samp_B14_1687",
        "MSV000093506/070323_Blank_Hydroxilamine_100mM_P7-C-8_1_4935",
        "MSV000091278/20221215_Y2_DM_1-B,7_1_4010",
    ] {
        let d = public(&format!("{name}.d"));
        let reference = public(&format!("{name}.traces.{PWIZ}"));
        if present(&[&d, &reference]) {
            assert_some_spectra_match(&d, &reference);
        }
    }
}

/// Which state applies, on edited copies (`bruker_tools/edit_baf_states.py`): the highest Id
/// whatever its date, only if it covers every spectrum, with its own delay, before Calibrator.ami.
#[test]
fn calibration_state_rule_matches_pwiz() {
    let first = "MSV000092140/20210504_TTP_C18_P_SILS6492_r_GD1_1_10795.d";
    let ami = "MSV000100750/tu-1_neg_10fold_1224_GB3_01_14243.d";
    for (d, edit) in [
        (first, "state2"),
        (first, "state2-older"),
        (first, "state2-gap"),
        (first, "both-gap"),
        (first, "delay"),
        (ami, "not-ami"),
    ] {
        let d = public(d);
        let edited = d.parent().unwrap().join("edited").join(edit);
        let (calibration, reference) = (edited.join("calibration.sqlite"), edited.join(PWIZ));
        if present(&[&d, &calibration, &reference]) {
            let copy = with_calibration(&d, edit, &calibration);
            assert_decoder_matches(&copy, &reference);
            std::fs::remove_dir_all(copy.parent().unwrap()).unwrap();
        }
    }
}

/// A calibration.sqlite that cannot be used is an error, never the acquisition's calibration:
/// a damaged database, and a state for an FT-ICR run (unverified).
#[test]
fn unusable_calibration_state_is_refused() {
    let q = public("MSV000092140/20210504_TTP_C18_P_SILS6492_r_GD1_1_10795.d");
    let ft = public("MTBLS14041/1CB_000001.d");
    let ami = public("MSV000100750/tu-1_neg_10fold_1224_GB3_01_14243.d");
    if !present(&[&q, &ft, &ami]) {
        return;
    }
    let copy = with_calibration(&ft, "ft", &q.join("calibration.sqlite"));
    let r = refusal(&copy);
    assert!(r.contains("calibration.sqlite"), "{r}");
    let copy = with_calibration(&ami, "damaged", &ami.join("calib.bin"));
    let r = refusal(&copy);
    assert!(r.contains("calibration.sqlite"), "{r}");
}

/// A copy of a public run (its files below 5 MB and analysis.baf) with `edit` applied to
/// analysis.baf and the writer id turned into one that is not listed, unless `listed`.
struct Copy(PathBuf);

impl Copy {
    fn new(d: &Path, tag: &str, listed: bool, edit: impl Fn(&mut Vec<u8>)) -> Copy {
        let to = std::env::temp_dir().join(format!("baf-{tag}-{}", std::process::id()));
        let to = to.join(d.file_name().unwrap());
        std::fs::create_dir_all(&to).unwrap();
        for e in std::fs::read_dir(d).unwrap().map(|e| e.unwrap()) {
            let meta = e.metadata().unwrap();
            if e.file_name() == "analysis.baf" {
                let mut baf = std::fs::read(e.path()).unwrap();
                edit(&mut baf);
                if !listed {
                    // the writer record is the second of the file
                    assert_eq!(replace(&mut baf[..4096], b"AIDA", b"TEST"), 1);
                }
                std::fs::write(to.join("analysis.baf"), baf).unwrap();
            } else if meta.is_file() && meta.len() < 5_000_000 {
                std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
            }
        }
        Copy(to)
    }

    fn error(&self) -> String {
        match rawbridge::open(&self.0) {
            Ok(_) => panic!("{} is read", self.0.display()),
            Err(e) => e.to_string(),
        }
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
    }
}

/// Replaces every `from` by `to`, of the same length; returns their number.
fn replace(buf: &mut [u8], from: &[u8], to: &[u8]) -> usize {
    assert_eq!(from.len(), to.len());
    let mut n = 0;
    let mut at = 0;
    while let Some(k) = buf[at..].windows(from.len()).position(|w| w == from) {
        buf[at + k..at + k + from.len()].copy_from_slice(to);
        at += k + from.len();
        n += 1;
    }
    n
}

/// A run of a writer that is not listed is read as the listed one is, with one warning, when the
/// file confirms its own decoding: compact (profiles), micrOTOF-Q (lines of code 2, few
/// profiles) and timsTOF Pro (lines).
#[test]
fn unlisted_writers_are_read_with_a_warning() {
    for (name, unchecked) in [
        ("MSV000093095/ZDG-39A_79_1_1609", None),
        ("MSV000091217/PF5_ESI_MS2_R1A_E22-E25_1-26_01_4415", None),
        ("MSV000086335/MeOH_13213", Some("by one sample")),
        ("PXD044484/61-52_Slot1-7_1_3838", Some("too few lines")),
    ] {
        let d = public(&format!("{name}.d"));
        if !present(&[&d]) {
            continue;
        }
        let copy = Copy::new(&d, "unlisted", false, |_| {});
        let run = rawbridge::open(&copy.0).unwrap();
        let notes = run.read_report().notes;
        let notes: Vec<_> = notes
            .iter()
            .filter(|n| n.contains("no run of writer"))
            .collect();
        assert_eq!(notes.len(), 1, "{name}: {notes:?}");
        let note = notes[0];
        assert!(note.contains("TEST") && note.contains("few ppm"), "{note}");
        match unchecked {
            Some(what) => assert!(note.contains(what), "{note}"),
            None => assert!(!note.contains("Not checked"), "{note}"),
        }

        let (a, b) = (read(&copy.0), read(&d));
        let (a, b) = (a.run.spectrum_list_ptr, b.run.spectrum_list_ptr);
        let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
        diff_spectrum_list(
            a.as_deref().unwrap(),
            b.as_deref().unwrap(),
            &mut ab,
            &mut ba,
            &diff_config(),
        )
        .unwrap();
        assert!(ab.spectra.is_empty() && ba.spectra.is_empty(), "{name}");
    }
}

/// Clears the quadratic term of every spectrum's calibration.
fn no_q(baf: &mut [u8]) {
    use rawbridge_bruker::baf::baf::{calibration, records, spectrum};
    let mut n = 0;
    for r in records::walk(baf, 0, baf.len()).unwrap() {
        if r.tag != records::TAG_SPECTRUM {
            continue;
        }
        let rec = &mut baf[r.offset..r.offset + r.len];
        let payload = spectrum::parse_spectrum(rec).unwrap().calibration.unwrap();
        let Ok(calibration::Calibration::Tof(c)) = calibration::parse_payload(&payload) else {
            panic!("not a TOF calibration");
        };
        n += replace(rec, &c.q.to_le_bytes(), &0f64.to_le_bytes());
    }
    assert!(n >= 254, "{n}");
}

/// Copies a wrong decode or a missing check would hide in are refused, naming the reason.
#[test]
fn unlisted_writers_that_do_not_confirm_their_decoding_are_refused() {
    use rawbridge_bruker::baf::baf::{calibration, records, spectrum};
    let d = public("MSV000093095/ZDG-39A_79_1_1609.d");
    if !present(&[&d]) {
        return;
    }
    let copy = Copy::new(&d, "q", false, |baf| no_q(baf));
    let e = copy.error();
    assert!(
        e.contains("spectrum 1: its scan range is m/z 50 to 1300"),
        "{e}"
    );
    // the writer, and that the check can be wrong
    assert!(
        e.contains("TEST") && e.contains("wrong on a good file") && e.contains("report"),
        "{e}"
    );
    // no scan range: m/z cannot be checked
    let no_range = |baf: &mut Vec<u8>| {
        assert!(replace(baf, b"Mode_ScanBegin", b"Mode_ScanBegix") > 0);
    };
    let copy = Copy::new(&d, "range", false, no_range);
    let e = copy.error();
    assert!(e.contains("stores no scan range"), "{e}");
    // an unknown calibration kind stays an error
    let kind = |baf: &mut Vec<u8>| {
        for r in records::walk(baf, 0, baf.len()).unwrap() {
            if r.tag == records::TAG_SPECTRUM {
                let rec = &mut baf[r.offset..r.offset + r.len];
                let p = spectrum::parse_spectrum(rec).unwrap().calibration.unwrap();
                let mut q = p.clone();
                let known = calibration::parse_payload(&p).unwrap();
                let calibration::Calibration::Tof(c) = known else {
                    panic!("not a TOF calibration");
                };
                let at = q
                    .windows(2)
                    .position(|w| w == c.kind.to_le_bytes())
                    .unwrap();
                q[at] = 77;
                assert_eq!(replace(rec, &p, &q), 1);
            }
        }
    };
    let copy = Copy::new(&d, "kind", false, kind);
    let e = copy.error();
    assert!(e.contains("calibration"), "{e}");
}

/// A polarity or coding the entry of a listed writer does not name goes through the same checks:
/// positive spectra of a writer whose compact runs were negative, and a micrOTOF-Q run turned into
/// one of an older writer. The same altered copy as above is refused.
#[test]
fn what_a_listed_writer_was_not_compared_with_is_checked() {
    let compared = |d: &Path| -> Vec<String> {
        let run = rawbridge::open(d).unwrap();
        let notes = run.read_report().notes;
        let notes = notes.iter().map(ToString::to_string);
        notes.filter(|n| n.contains("compared with")).collect()
    };
    let compact = |baf: &mut Vec<u8>| {
        assert_eq!(
            replace(&mut baf[..4096], b"AIDA5.6.2.14", b"AIDA6.4.3.0\0"),
            1
        );
    };
    let d = public("MSV000093095/ZDG-39A_79_1_1609.d");
    if present(&[&d]) {
        assert_eq!(compared(&d), [""; 0]);
        let copy = Copy::new(&d, "polarity", true, compact);
        let notes = compared(&copy.0);
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(
            notes[0].contains("runs of writer \"AIDA6.4.3.0\" on instrument \"compact\"")
                && notes[0].contains("none with positive spectra.")
                && notes[0].contains("few ppm"),
            "{notes:?}"
        );
        let copy = Copy::new(&d, "polarity-q", true, |baf| {
            compact(baf);
            no_q(baf);
        });
        let e = copy.error();
        assert!(
            e.contains("none with positive spectra") && e.contains("its scan range is m/z 50"),
            "{e}"
        );
    }
    let d = public("MSV000091217/PF5_ESI_MS2_R1A_E22-E25_1-26_01_4415.d");
    if present(&[&d]) {
        assert_eq!(compared(&d), [""; 0]);
        let older = |baf: &mut Vec<u8>| {
            let n = replace(&mut baf[..4096], b"AIDA4.7.436.7", b"BCC4_4_4_8\0\0\0");
            assert_eq!(n, 1);
        };
        let notes = compared(&Copy::new(&d, "coding", true, older).0);
        assert_eq!(notes.len(), 1, "{notes:?}");
        for what in ["negative spectra", "line blocks of code 2"] {
            assert!(notes[0].contains(what), "{notes:?}");
        }
    }
}

/// FT-ICR writers are read only when listed: their scan range is stored too coarsely.
#[test]
fn unlisted_ft_icr_writers_are_refused() {
    let d = public("MSV000102979/AKT3_Native_MS1.d");
    if present(&[&d]) {
        let copy = Copy::new(&d, "ft", false, |_| {});
        let e = copy.error();
        assert!(e.contains("only these instruments and writers"), "{e}");
    }
}
