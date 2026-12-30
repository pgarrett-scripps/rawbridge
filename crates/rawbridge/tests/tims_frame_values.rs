//! timsTOF values that belong to a whole frame, frames that are no spectra, and the activation of
//! each scan mode. The runs are edited copies of the slices in this folder.

#![cfg(feature = "bruker")]
#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use rawbridge::{DdaPasefMs2, Dissociation, PrecursorMerging, Run, Settings};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const DDA: &str = "PXD036134_EV1106_frames_327-343";
const PRM: &str = "PXD036594_prm_frames_3204-3224";
const SYNCHRO: &str = "PXD037766_SyS_frames_601-611";

fn slice(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/bruker_fixtures/{name}.d"))
}

fn open(path: &Path, combine: bool) -> Run {
    let mut settings = Settings::default();
    settings.combine_ion_mobility_spectra = combine;
    rawbridge::open_with(path, &settings).unwrap()
}

struct Copy(PathBuf);

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn varint(bytes: &[u8], at: &mut usize) -> usize {
    let mut value = 0;
    loop {
        let byte = bytes[*at];
        *at += 1;
        value = value << 7 | usize::from(byte & 127);
        if byte < 128 {
            return value;
        }
    }
}

/// A copy of the run `from` whose table on page `page` of `file` (one leaf) is edited: `edit` gets the
/// page, and the place and length of the value of `column` in every row.
fn edited(
    tag: &str,
    from: &Path,
    file: &str,
    page: usize,
    column: usize,
    edit: impl Fn(&mut [u8], &[(usize, usize)]),
) -> Copy {
    let to = std::env::temp_dir().join(format!("tims-frame-{tag}-{}.d", std::process::id()));
    let _ = std::fs::remove_dir_all(&to);
    std::fs::create_dir_all(&to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            std::fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
        }
    }
    let mut bytes = std::fs::read(to.join(file)).unwrap();
    let page = &mut bytes[(page - 1) * 4096..page * 4096];
    assert_eq!(page[0], 13, "a table leaf");
    let rows = usize::from(u16::from_be_bytes([page[3], page[4]]));
    let places: Vec<_> = (0..rows)
        .map(|row| {
            let mut at = usize::from(u16::from_be_bytes([page[8 + 2 * row], page[9 + 2 * row]]));
            varint(page, &mut at); // payload
            varint(page, &mut at); // rowid
            let header = at;
            let mut value = header + varint(page, &mut at);
            let length = |kind| match kind {
                0 | 8 | 9 => 0,
                1..=4 => kind,
                5 => 6,
                6 | 7 => 8,
                kind => (kind - 12) / 2,
            };
            for _ in 0..column {
                value += length(varint(page, &mut at));
            }
            (value, length(varint(page, &mut at)))
        })
        .collect();
    edit(page, &places);
    std::fs::write(to.join(file), bytes).unwrap();
    Copy(to)
}

/// `Frames` of the slices: its page and columns.
const FRAMES: usize = 14;
const SCAN_MODE: usize = 3;
const MSMS_TYPE: usize = 4;

#[test]
fn totals_of_a_frame_are_not_those_of_a_part_of_it() {
    for name in [DDA, PRM, SYNCHRO] {
        let run = open(&slice(name), true);
        let mut parts = 0;
        for (i, header) in run.headers().enumerate() {
            let (header, s) = (header.unwrap(), run.get(i).unwrap());
            let totals = |s: &rawbridge::Spectrum| (s.tic, s.base_peak_mz, s.base_peak_intensity);
            assert_eq!(totals(&header), totals(&s), "{name} {i}");
            if s.ms_level == 1 {
                let sum: f64 = s.intensity.iter().map(|&i| f64::from(i)).sum();
                // stored counts, before they are scaled to the accumulation time
                assert!((0.4..1.1).contains(&(s.tic.unwrap() / sum)), "{name} {i}");
                assert!(s.base_peak_intensity.is_some(), "{name} {i}");
            } else {
                assert_eq!(totals(&s), (None, None, None), "{name} {i}");
                parts += 1;
            }
        }
        assert!(parts > 0, "{name}");
        // one spectrum per mobility scan: each is a part of its frame, those of MS1 too
        let run = open(&slice(name), false);
        for i in (0..run.len()).step_by(499) {
            let s = run.get_metadata(i).unwrap();
            assert_eq!((s.tic, s.base_peak_intensity), (None, None), "{name} {i}");
        }
    }
}

#[test]
fn in_source_and_broad_band_cid_are_named() {
    let in_source = Dissociation::Other("in-source collision-induced dissociation".into());
    for (mode, expected) in [
        (3, &in_source),
        (4, &in_source),
        (5, &in_source),
        (2, &Dissociation::Cid),
    ] {
        let run = edited(
            &format!("mode{mode}"),
            &slice(PRM),
            "analysis.tdf",
            FRAMES,
            SCAN_MODE,
            |page, places| {
                for &(at, length) in places {
                    assert_eq!((length, page[at]), (1, 10));
                    page[at] = mode;
                }
            },
        );
        let run = open(&run.0, true);
        let ms2 = run.ms_level(2).next().unwrap().unwrap();
        let activation: Vec<_> = ms2.precursors[0].activation.iter().collect();
        assert_eq!(activation, [expected], "{mode}");
    }
}

#[test]
fn plain_msms_frames_have_ms_level_2_in_the_native_reader() {
    let run = edited(
        "msms2",
        &slice(PRM),
        "analysis.tdf",
        FRAMES,
        MSMS_TYPE,
        |page, places| {
            for &(at, length) in places.iter().filter(|(_, length)| *length == 1) {
                assert_eq!((length, page[at]), (1, 10));
                page[at] = 2;
            }
        },
    );
    let run = open(&run.0, true);
    let tdf = run.tdf().unwrap();
    let native = |level| tdf.frames().filter(|f| f.ms_level() == Some(level)).count();
    assert_eq!((native(1), native(2)), (3, 18));
    assert_eq!(run.ms_level(2).count(), 18);
}

#[test]
fn frames_that_are_no_spectra_are_counted() {
    // the last row of DiaFrameMsMsInfo removed: frame 10 has peaks but no window
    let (page, column) = (20, 1);
    let copy = edited(
        "noinfo",
        &slice(SYNCHRO),
        "analysis.tdf",
        page,
        column,
        |page, _| {
            assert_eq!(page[4], 8);
            page[4] = 7;
        },
    );
    for combine in [true, false] {
        let whole = open(&slice(SYNCHRO), combine);
        assert!(whole.read_report().excluded.is_empty());
        let run = open(&copy.0, combine);
        let excluded = run.read_report().excluded;
        let why = "diaPASEF MS2 frames without an isolation window (msconvert leaves them out)";
        assert_eq!(excluded.get(why), Some(&1), "{excluded:?}");
    }

    // a TSF frame whose line spectrum has no peak, and which has a profile
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    let urine = PathBuf::from(home.unwrap()).join(".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/Bruker/Reader_Bruker_Test.data/timsTOF_autoMSMS_Urine_50s_neg.d");
    if !urine.exists() {
        require_fixtures::skip(urine.display());
        return;
    }
    let (page, column) = (14, 8);
    let copy = edited(
        "nopeaks",
        &urine,
        "analysis.tsf",
        page,
        column,
        |page, places| {
            for &(at, length) in &places[2..5] {
                page[at..at + length].fill(0);
            }
        },
    );
    let (whole, run) = (open(&urine, true), open(&copy.0, true));
    assert!(whole.read_report().excluded.is_empty());
    assert_eq!(run.len(), whole.len() - 3);
    let excluded = run.read_report().excluded;
    let why = "TSF frames whose line spectrum has no peaks; their profile is not read (msconvert leaves them out)";
    assert_eq!(excluded.get(why), Some(&3), "{excluded:?}");
}

/// The mobility of a merged peak is weighted by the intensities that are summed into it, also when the
/// frames were accumulated for different times.
#[test]
fn merged_mobility_is_weighted_by_the_returned_intensities() {
    const ACCUMULATION_TIME: usize = 15;
    let copy = edited(
        "times",
        &slice(DDA),
        "analysis.tdf",
        FRAMES,
        ACCUMULATION_TIME,
        |page, places| {
            for &(at, length) in places.iter().step_by(2) {
                assert_eq!(length, 8);
                page[at..at + 8].copy_from_slice(&50.0f64.to_be_bytes());
            }
        },
    );
    let mut merging = PrecursorMerging::default();
    merging.smoothing_window = 0;
    merging.centroiding_window = 0;
    let mut settings = Settings::default();
    settings.bruker.ddapasef_ms2 = DdaPasefMs2::PerPrecursor(merging);
    let run = rawbridge::open_with(&copy.0, &settings).unwrap();
    let tdf = run.tdf().unwrap();
    let rows = tdf.pasef_frame_msms_info().unwrap();
    let mut mixed = 0;
    for s in run.ms_level(2).map(Result::unwrap) {
        let id: u64 = s.native_id["precursor=".len()..].parse().unwrap();
        // by TOF index: intensity, intensity times 1/K0, the accumulation times
        let mut sums: BTreeMap<u32, (f64, f64, Vec<f64>)> = BTreeMap::new();
        for row in rows.iter().filter(|row| row.precursor == Some(id)) {
            let frame = tdf.read_frame(row.frame).unwrap();
            if frame.intensities.is_empty() {
                continue;
            }
            let time = tdf.frame(row.frame).unwrap().accumulation_time_ms.unwrap();
            let model = tdf.mobility_model(row.frame).unwrap();
            for scan in row.scan_num_begin..row.scan_num_end {
                let k0 = model.one_over_k0(f64::from(scan)).unwrap();
                let scan = scan as usize;
                for at in frame.scan_offsets[scan]..frame.scan_offsets[scan + 1] {
                    let intensity = (f64::from(frame.intensities[at]) * 100.0 / time).round();
                    let sum = sums.entry(frame.tof_indices[at]).or_default();
                    sum.0 += intensity;
                    sum.1 += intensity * k0;
                    sum.2.push(time);
                }
            }
        }
        let mobility = &s.ion_mobility.as_ref().unwrap().values;
        assert_eq!(mobility.len(), sums.len());
        for (at, (intensity, weighted, times)) in sums.values().enumerate() {
            assert_eq!(f64::from(s.intensity[at]), *intensity, "{id}");
            let expected = weighted / intensity;
            assert!((mobility[at] - expected).abs() < 1e-12, "{id} {at}");
            mixed += usize::from(times.iter().any(|t| *t != times[0]));
        }
    }
    assert!(mixed > 0, "no peak has points of both accumulation times");
}
