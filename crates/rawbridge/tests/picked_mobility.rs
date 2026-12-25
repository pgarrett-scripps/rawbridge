//! Peak picking of combined ion mobility spectra: the library returns the ion mobility of each
//! picked peak, with the m/z and intensities of `rawbridge convert`, which has none (as msconvert).
//!
//! Data: pwiz's vendor reader test data under `~/.cache/msconvert-rs`, and `ccs.mbi` (see
//! `mobilion_public_data.rs`); a missing file skips its case.

#![cfg(all(feature = "agilent", feature = "waters", feature = "mobilion"))]
#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use rawbridge::PeakPickingAlgorithm::{Cwt, Gaussian, LocalMaximum};
use rawbridge::{PeakPickingAlgorithm, Settings, Spectrum};
use rawbridge_msdata::io::{Reader, read_head};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

type OpenReader = Box<dyn Reader>;

fn data(relative: &[&str]) -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?);
    let found = relative.iter().map(|r| home.join(r)).find(|p| p.exists());
    if found.is_none() {
        require_fixtures::skip(relative.join(" or "));
    }
    found
}

fn agilent(name: &str) -> Option<PathBuf> {
    data(&[
        &format!(
            ".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/Agilent/Reader_Agilent_Test.data/{name}"
        ),
        &format!(".cache/msconvert-rs/fixtures/Reader_Agilent_Test.data/{name}"),
    ])
}

fn waters(name: &str) -> Option<PathBuf> {
    data(&[
        &format!(
            ".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/Waters/Reader_Waters_Test.data/{name}"
        ),
        &format!(".cache/msconvert-rs/fixtures/Reader_Waters_Test.data/{name}"),
    ])
}

fn mobilion(name: &str) -> Option<PathBuf> {
    if let Some(root) = std::env::var_os("RAWBRIDGE_MOBILION_PUBLIC") {
        let path = PathBuf::from(root).join(name);
        return path.exists().then_some(path);
    }
    data(&[&format!("Data/public/rawbridge/mobilion/{name}")])
}

/// Every file with its reader, its nonzero local maxima and its Gaussian peaks. The first number
/// is msconvert 3.0.26121's own count for the same file.
fn files() -> Vec<(PathBuf, OpenReader, usize, usize)> {
    use rawbridge::adapters::{
        agilent::ReaderAgilent, mobilion::ReaderMobilion, waters::ReaderWaters,
    };
    let all: [(Option<PathBuf>, OpenReader, usize, usize); 4] = [
        (
            agilent("ImsSynthCCS.d"),
            Box::new(ReaderAgilent),
            42121,
            5790,
        ),
        (
            agilent("ImsSynthAllIons.d"),
            Box::new(ReaderAgilent),
            86473,
            8599,
        ),
        (
            waters("HDMSe_Short_noLM.raw"),
            Box::new(ReaderWaters),
            115_975,
            108_735,
        ),
        (mobilion("ccs.mbi"), Box::new(ReaderMobilion), 27198, 27394),
    ];
    all.into_iter()
        .filter_map(|(path, reader, local_maxima, gaussian)| {
            Some((path?, reader, local_maxima, gaussian))
        })
        .collect()
}

fn settings(combine: bool, algorithm: Option<PeakPickingAlgorithm>) -> Settings {
    let mut s = Settings::default();
    s.agilent.combine_ion_mobility_spectra = combine;
    s.waters.combine_ion_mobility_spectra = combine;
    s.mobilion.combine_ion_mobility_spectra = combine;
    s.peak_picking.enabled = algorithm.is_some();
    s.peak_picking.algorithm = algorithm.unwrap_or_default();
    s
}

fn read(path: &Path, settings: &Settings) -> Vec<Spectrum> {
    let run = rawbridge::open_with(path, settings).unwrap();
    run.spectra().map(Result::unwrap).collect()
}

/// The spectra `rawbridge convert` writes with the same `--filter`, in m/z order.
fn converted(path: &Path, reader: &dyn Reader, settings: &Settings) -> Vec<Spectrum> {
    let text = path.to_str().unwrap();
    let head = read_head(text, 512).unwrap();
    let config = settings.reader_config(rawbridge::detect(path).unwrap());
    let mut msd = reader.read(text, &head, 0, &config).unwrap();
    let filter = settings.peak_picking.msconvert_filter().unwrap();
    rawbridge_filters::wrap(&mut msd, &filter).unwrap();
    let list = msd.run.spectrum_list_ptr.unwrap();
    (0..list.size())
        .map(|i| {
            let mut s = rawbridge::spectrum_from_msconvert(&list.spectrum(i, true).unwrap());
            assert!(s.is_empty() || s.ion_mobility.is_none());
            let mut peaks: Vec<_> = s.mz.iter().copied().zip(s.intensity).collect();
            peaks.sort_by(|a, b| a.0.total_cmp(&b.0));
            (s.mz, s.intensity) = peaks.into_iter().unzip();
            s
        })
        .collect()
}

fn mobility(s: &Spectrum) -> &[f64] {
    let values = &s.ion_mobility.as_ref().expect("ion mobility").values;
    assert_eq!(values.len(), s.len());
    values
}

fn points(s: &Spectrum) -> impl Iterator<Item = (u64, u32, u64)> + '_ {
    let mz = s.mz.iter().zip(&s.intensity).zip(mobility(s));
    mz.map(|((mz, i), t)| (mz.to_bits(), i.to_bits(), t.to_bits()))
}

/// The number of nonzero peaks by m/z, intensity and drift time (to 1e-6 ms: a scan's own is
/// stored as text).
fn count_peaks<'a>(
    spectra: impl Iterator<Item = (&'a Spectrum, Vec<f64>)>,
) -> BTreeMap<(u64, u32, i64), usize> {
    let mut counts = BTreeMap::new();
    for (s, times) in spectra {
        for ((mz, i), t) in s.mz.iter().zip(&s.intensity).zip(times) {
            if *i != 0.0 {
                let key = (mz.to_bits(), i.to_bits(), (t * 1e6).round() as i64);
                *counts.entry(key).or_default() += 1;
            }
        }
    }
    counts
}

#[test]
fn picked_peaks_keep_their_ion_mobility() {
    let (mut found, mut wanted) = (Vec::new(), Vec::new());
    for (path, reader, local_maxima, gaussian) in files() {
        let unpicked = read(&path, &settings(true, None));
        for (algorithm, expected) in [(LocalMaximum, local_maxima), (Gaussian, gaussian)] {
            let what = format!("{} {algorithm:?}", path.display());
            let with = settings(true, Some(algorithm));
            let picked = read(&path, &with);
            let before = converted(&path, reader.as_ref(), &with);
            assert_eq!(picked.len(), before.len(), "{what}");
            let mut nonzero = 0;
            for ((s, before), whole) in picked.iter().zip(&before).zip(&unpicked) {
                assert!(s.centroided && !whole.centroided, "{what}");
                let bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
                assert_eq!(bits(&s.mz), bits(&before.mz), "{what} {}", s.native_id);
                assert!(
                    s.intensity
                        .iter()
                        .map(|i| i.to_bits())
                        .eq(before.intensity.iter().map(|i| i.to_bits())),
                    "{what} {}",
                    s.native_id
                );
                let samples: HashSet<_> = points(whole).collect();
                let times: HashSet<u64> = mobility(whole).iter().map(|t| t.to_bits()).collect();
                for (k, point) in points(s).enumerate() {
                    assert!(times.contains(&point.2), "{what}");
                    if s.intensity[k] != 0.0 {
                        nonzero += 1;
                        assert!(
                            algorithm != LocalMaximum || samples.contains(&point),
                            "{what} {}: peak {k} is not a point of the unpicked spectrum",
                            s.native_id
                        );
                    }
                }
                let mut dropped = s.clone();
                dropped.drop_zero_intensity();
                assert!(points(&dropped).eq(points(s).filter(|p| f32::from_bits(p.1) != 0.0)));
            }
            found.push((what.clone(), nonzero));
            wanted.push((what, expected));
        }
    }
    assert_eq!(found, wanted);
}

/// On Agilent and Waters data picking a combined frame gives the peaks, and the drift times, of
/// picking each drift scan by itself. (Not on Mobilion's, whose combined arrays have no zeros between
/// the scans: msconvert loses a few peaks there, and so does the library.)
#[test]
fn picked_frames_equal_their_picked_scans() {
    for (path, ..) in files() {
        if path.extension().is_some_and(|e| e == "mbi") {
            continue;
        }
        for algorithm in [LocalMaximum, Gaussian] {
            let frames = read(&path, &settings(true, Some(algorithm)));
            let scans = read(&path, &settings(false, Some(algorithm)));
            let of_frames = count_peaks(frames.iter().map(|s| (s, mobility(s).to_vec())));
            let of_scans = count_peaks(scans.iter().map(|s| {
                let time = s.scan_ion_mobility.map_or(f64::NAN, |m| m.value);
                (s, vec![time; s.len()])
            }));
            let only = |a: &BTreeMap<_, usize>, b: &BTreeMap<_, usize>| {
                a.iter().filter(|&(k, n)| b.get(k) != Some(n)).count()
            };
            assert_eq!(
                (only(&of_frames, &of_scans), only(&of_scans, &of_frames)),
                (0, 0),
                "{} {algorithm:?}",
                path.display()
            );
        }
    }
}

#[test]
fn what_picking_leaves_out_is_reported_once() {
    let notes = |path: &Path, algorithm| {
        let run = rawbridge::open_with(path, &settings(true, algorithm)).unwrap();
        let empty = |s: Spectrum| s.is_empty() || s.ion_mobility.is_none();
        let none = run.spectra().map(Result::unwrap).all(empty);
        let notes = run.read_report().notes.into_iter();
        let ours = |n: &String| n.contains("have no ion mobility") || n.contains("left out of");
        (none, notes.filter(ours).collect::<Vec<_>>())
    };
    for (path, ..) in files() {
        let (none, found) = notes(&path, Some(Cwt));
        assert!(none);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("the picked peaks have no ion mobility"));
        for algorithm in [None, Some(LocalMaximum), Some(Gaussian)] {
            assert_eq!(notes(&path, algorithm), (false, vec![]));
        }
    }
    if let Some(path) = waters("SONAR_Short.raw") {
        for algorithm in [LocalMaximum, Gaussian, Cwt] {
            let (none, found) = notes(&path, Some(algorithm));
            assert!(none);
            assert_eq!(found.len(), 1, "{found:?}");
            assert!(found[0].contains("scanning quadrupole positions"));
        }
    }
}
