//! Reads every cached msconvert oracle MS1/CMS1/MS2/CMS2 output with our reader and writes it
//! back with our writer.
//!
//! What a read/write round trip must preserve byte for byte (the rest is recomputed by pwiz's
//! reader and legitimately differs, see docs/differences/ms12.md):
//! - text: the S line, RTime, the charge column of Z lines, every peak line;
//! - binary: scan numbers, precursor m/z, RT (to float rounding), charges, peak count and
//!   the decompressed m/z and intensity arrays.
//!
//! Also cross-checks the text and binary outputs of the same input against each other.
//! Skips (passes) when the oracle cache is absent. Set `MSC_ORACLE_DIR` to override
//! `~/.cache/msconvert-rs/oracle`.

#[path = "../../../../tests/support/require_fixtures.rs"]
mod require_fixtures;
use rawbridge_formats::ms12::{MSnType, ReaderMS1, SerializerMSn};
use rawbridge_msdata::io::{NoProgress, Reader, ReaderConfig};
use rawbridge_msdata::model::*;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn oracle_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("MSC_ORACLE_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| Path::new(&h).join(".cache/msconvert-rs/oracle"))
        })?;
    dir.is_dir().then_some(dir)
}

/// (input sha, output path) for every successful MSn oracle output.
fn oracle_outputs() -> Vec<(String, PathBuf)> {
    let Some(dir) = oracle_dir() else {
        require_fixtures::skip(
            "oracle cache not found (MSC_ORACLE_DIR or ~/.cache/msconvert-rs/oracle)",
        );
        return Vec::new();
    };
    let mut out = Vec::new();
    for input in std::fs::read_dir(&dir).unwrap().flatten() {
        let Ok(cells) = std::fs::read_dir(input.path()) else {
            continue;
        };
        for cell in cells.flatten() {
            let Ok(meta) = std::fs::read_to_string(cell.path().join("meta.json")) else {
                continue;
            };
            let meta: serde_json::Value = serde_json::from_str(&meta).unwrap();
            if meta["exit_code"] != 0 {
                continue;
            }
            let Some(outputs) = meta["outputs"].as_object() else {
                continue;
            };
            for name in outputs.keys() {
                if MSnType::from_filename(name) != MSnType::Unknown {
                    let p = cell.path().join("out").join(name);
                    if p.is_file() {
                        out.push((input.file_name().to_string_lossy().into_owned(), p));
                    }
                }
            }
        }
    }
    if out.is_empty() {
        require_fixtures::skip(format!(
            "no MS1/MS2/CMS1/CMS2 oracle output under {}",
            dir.display()
        ));
    }
    out.sort();
    out
}

fn read(path: &Path) -> MSData {
    ReaderMS1
        .read(path.to_str().unwrap(), b"", 0, &ReaderConfig::default())
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn rewrite(t: MSnType, msd: &MSData) -> Vec<u8> {
    let mut out = Vec::new();
    SerializerMSn::new(t)
        .with_creation_date("Thu Jan 01 00:00:00 1970\n")
        .write(&mut out, msd, &mut NoProgress)
        .unwrap();
    out
}

/// Text blocks per spectrum (header lines dropped).
fn text_blocks(bytes: &[u8]) -> Vec<Vec<String>> {
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let mut blocks: Vec<Vec<String>> = Vec::new();
    for line in text.lines() {
        if line.starts_with('S') {
            blocks.push(vec![line.to_string()]);
        } else if let Some(b) = blocks.last_mut() {
            b.push(line.to_string());
        }
    }
    blocks
}

/// The lines a round trip preserves: S, RTime, Z charge, peaks.
fn preserved(block: &[String]) -> Vec<String> {
    block
        .iter()
        .filter_map(|l| {
            if l.starts_with('S')
                || l.starts_with("I\tRTime\t")
                || !l.starts_with(['I', 'Z', 'D', 'H'])
            {
                Some(l.clone())
            } else {
                l.strip_prefix("Z\t")
                    .map(|z| format!("Z\t{}", z.split('\t').next().unwrap()))
            }
        })
        .collect()
}

#[derive(Debug, PartialEq)]
struct BinSpectrum {
    scan: i32,
    mz: f64,
    rt: f32,
    charges: Vec<i32>,
    num_ez: i32,
    mzs: Vec<f64>,
    intensities: Vec<f32>,
}

/// Parses a version-3 CMS1/CMS2 file (test-side reference parser of the layout).
fn parse_cms(bytes: &[u8]) -> Vec<BinSpectrum> {
    assert_eq!(i32::from_le_bytes(bytes[4..8].try_into().unwrap()), 3);
    let mut o = 8 + 2048;
    let mut out = Vec::new();
    let i32_at = |o: usize| i32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
    let inflate = |b: &[u8]| {
        use std::io::Read;
        let mut v = Vec::new();
        flate2::read::ZlibDecoder::new(b)
            .read_to_end(&mut v)
            .unwrap();
        v
    };
    while o < bytes.len() {
        let scan = i32_at(o);
        let mz = f64::from_le_bytes(bytes[o + 8..o + 16].try_into().unwrap());
        let rt = f32::from_le_bytes(bytes[o + 16..o + 20].try_into().unwrap());
        let nz = i32_at(o + 60) as usize;
        let num_ez = i32_at(o + 64);
        let np = i32_at(o + 68) as usize;
        o += 72;
        let charges = (0..nz).map(|i| i32_at(o + 12 * i)).collect();
        o += 12 * nz + 20 * num_ez as usize;
        let (lm, li) = (i32_at(o) as usize, i32_at(o + 4) as usize);
        o += 8;
        let md = inflate(&bytes[o..o + lm]);
        let id = inflate(&bytes[o + lm..o + lm + li]);
        o += lm + li;
        assert_eq!(md.len(), np * 8);
        out.push(BinSpectrum {
            scan,
            mz,
            rt,
            charges,
            num_ez,
            mzs: md
                .as_chunks::<8>()
                .0
                .iter()
                .map(|&c| f64::from_le_bytes(c))
                .collect(),
            intensities: id
                .as_chunks::<4>()
                .0
                .iter()
                .map(|&c| f32::from_le_bytes(c))
                .collect(),
        });
    }
    out
}

#[test]
fn oracle_read_rewrite() {
    let outputs = oracle_outputs();
    let mut checked = 0;
    let mut spectra = 0;
    for (_, path) in &outputs {
        let t = MSnType::from_filename(path.to_str().unwrap());
        let original = std::fs::read(path).unwrap();
        let msd = read(path);
        let sl = msd.run.spectrum_list_ptr.clone().unwrap();
        let ours = rewrite(t, &msd);
        if t.is_text() {
            let a = text_blocks(&original);
            assert_eq!(a.len(), sl.size(), "{}", path.display());
            let b = text_blocks(&ours);
            assert_eq!(a.len(), b.len(), "{}", path.display());
            for (x, y) in a.iter().zip(&b) {
                assert_eq!(preserved(x), preserved(y), "{}", path.display());
            }
            spectra += a.len();
        } else {
            let a = parse_cms(&original);
            assert_eq!(a.len(), sl.size(), "{}", path.display());
            let b = parse_cms(&ours);
            assert_eq!(a.len(), b.len(), "{}", path.display());
            for (x, y) in a.iter().zip(&b) {
                assert_eq!(x.scan, y.scan);
                assert_eq!(
                    x.mz.to_bits(),
                    y.mz.to_bits(),
                    "{} scan {}",
                    path.display(),
                    x.scan
                );
                assert!(
                    (x.rt - y.rt).abs() <= x.rt.abs() * 1e-6,
                    "{} scan {}: rt {} vs {}",
                    path.display(),
                    x.scan,
                    x.rt,
                    y.rt
                );
                assert_eq!(x.charges, y.charges);
                assert_eq!(x.num_ez, y.num_ez);
                assert_eq!(x.mzs, y.mzs, "{} scan {}", path.display(), x.scan);
                assert_eq!(
                    x.intensities,
                    y.intensities,
                    "{} scan {}",
                    path.display(),
                    x.scan
                );
            }
            spectra += a.len();
        }
        checked += 1;
    }
    eprintln!("round-tripped {checked} oracle MSn files, {spectra} spectra");
}

#[test]
fn oracle_text_matches_binary() {
    let mut by_input: BTreeMap<(String, &'static str), BTreeMap<MSnType, PathBuf>> =
        BTreeMap::new();
    for (sha, path) in oracle_outputs() {
        let t = MSnType::from_filename(path.to_str().unwrap());
        let family = if t.is_ms1() { "ms1" } else { "ms2" };
        by_input.entry((sha, family)).or_default().insert(t, path);
    }
    let mut pairs = 0;
    for files in by_input.values() {
        let (Some(text), Some(bin)) = (
            files.get(&MSnType::Ms1).or(files.get(&MSnType::Ms2)),
            files.get(&MSnType::Cms1).or(files.get(&MSnType::Cms2)),
        ) else {
            continue;
        };
        let a = read(text).run.spectrum_list_ptr.unwrap();
        let b = read(bin).run.spectrum_list_ptr.unwrap();
        assert_eq!(a.size(), b.size(), "{}", text.display());
        for i in 0..a.size() {
            let x = a.spectrum(i, true).unwrap();
            let y = b.spectrum(i, true).unwrap();
            assert_eq!(x.id(), y.id());
            assert_eq!(
                x.default_array_length,
                y.default_array_length,
                "{} {}",
                text.display(),
                x.id()
            );
            let (xm, ym) = (x.get_mz_array().unwrap(), y.get_mz_array().unwrap());
            let (xi, yi) = (
                x.get_intensity_array().unwrap(),
                y.get_intensity_array().unwrap(),
            );
            for k in 0..x.default_array_length {
                let rel = |p: f64, q: f64| (p - q).abs() <= q.abs() * 5.1e-7;
                assert!(
                    rel(xm.data[k], ym.data[k]),
                    "{} {} m/z {k}",
                    text.display(),
                    x.id()
                );
                assert!(
                    rel(xi.data[k], yi.data[k]),
                    "{} {} intensity {k}",
                    text.display(),
                    x.id()
                );
            }
            let charges = |s: &Spectrum| -> Vec<String> {
                s.precursors
                    .iter()
                    .flat_map(|p| p.selected_ions.iter())
                    .flat_map(|si| si.cv_params.iter())
                    .filter(|p| p.cvid == MS_possible_charge_state || p.cvid == MS_charge_state)
                    .map(|p| p.value.clone())
                    .collect()
            };
            assert_eq!(charges(&x), charges(&y));
        }
        pairs += 1;
    }
    eprintln!("cross-checked {pairs} text/binary oracle pairs");
}
