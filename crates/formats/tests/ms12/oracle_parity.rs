//! Parity of the MS1/CMS1/MS2/CMS2 writers against the cached msconvert 3.0.26121 oracle:
//! each oracle cell's mzML input is read with the mzML reader and written with our writer.
//!
//! - MS1/MS2: identical bytes after the `H\tCreationDate` line (which holds `ctime()`).
//! - CMS1/CMS2: identical file type, version, header lines 1-3 and spectrum records, with
//!   the zlib streams compared decompressed (their compressed bytes are reported, not
//!   required: zlib-rs and pwiz's C zlib may choose different deflate blocks).
//!
//! Needs the S1 mzML reader: `cargo test -p rawbridge-formats --features oracle-parity --test ms12_oracle_parity`.
//! Skips when the oracle cache is absent; `MSC_ORACLE_DIR` overrides its location.
#![cfg(feature = "oracle-parity")]

#[path = "../../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use rawbridge_formats::ms12::{MSnHeader, MSnType, MSnWriter};
use rawbridge_msdata::io::{Format, NoProgress, Reader, ReaderConfig, WriteConfig, Writer};
use std::path::{Path, PathBuf};

struct Cell {
    input: PathBuf,
    output: PathBuf,
    format: Format,
}

fn cells() -> Vec<Cell> {
    let dir = std::env::var_os("MSC_ORACLE_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| Path::new(&h).join(".cache/msconvert-rs/oracle"))
        });
    let Some(dir) = dir.filter(|d| d.is_dir()) else {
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
            let args: Vec<&str> = meta["args"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|a| a.as_str())
                .collect();
            let format = match args.as_slice() {
                ["--ms1"] => Format::Ms1,
                ["--cms1"] => Format::Cms1,
                ["--ms2"] => Format::Ms2,
                ["--cms2"] => Format::Cms2,
                _ => continue,
            };
            let docker: Vec<&str> = meta["docker_argv"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|a| a.as_str())
                .collect();
            let Some(mount) = docker.iter().find_map(|a| a.strip_suffix(":/in:ro")) else {
                continue;
            };
            let input = Path::new(mount).join(meta["input_name"].as_str().unwrap());
            let Some((name, _)) = meta["outputs"].as_object().unwrap().iter().next() else {
                continue;
            };
            let output = cell.path().join("out").join(name);
            if input.is_file() && output.is_file() {
                out.push(Cell {
                    input,
                    output,
                    format,
                });
            }
        }
    }
    if out.is_empty() {
        require_fixtures::skip(format!(
            "no --ms1/--cms1/--ms2/--cms2 oracle cell under {}",
            dir.display()
        ));
    }
    out.sort_by(|a, b| a.output.cmp(&b.output));
    out
}

fn first_difference(a: &[u8], b: &[u8]) -> String {
    let (ta, tb) = (String::from_utf8_lossy(a), String::from_utf8_lossy(b));
    for (i, (x, y)) in ta.lines().zip(tb.lines()).enumerate() {
        if x != y {
            return format!("line {}: oracle {x:?} ours {y:?}", i + 1);
        }
    }
    format!(
        "line counts {} vs {}",
        ta.lines().count(),
        tb.lines().count()
    )
}

/// Spectrum records of a CMS file: (bytes before the zlib streams, m/z stream, intensity stream).
fn cms_records(bytes: &[u8]) -> Vec<(Vec<u8>, Vec<u8>, Vec<u8>)> {
    let i32_at = |o: usize| i32::from_le_bytes(bytes[o..o + 4].try_into().unwrap()) as usize;
    let mut o = 8 + MSnHeader::SIZE;
    let mut out = Vec::new();
    while o < bytes.len() {
        let start = o;
        let (nz, nez) = (i32_at(o + 60), i32_at(o + 64));
        o += 72 + 12 * nz + 20 * nez;
        let (lm, li) = (i32_at(o), i32_at(o + 4));
        let fixed = bytes[start..o].to_vec(); // lengths excluded: they depend on the deflate encoder
        o += 8;
        out.push((
            fixed,
            bytes[o..o + lm].to_vec(),
            bytes[o + lm..o + lm + li].to_vec(),
        ));
        o += lm + li;
    }
    out
}

fn inflate(b: &[u8]) -> Vec<u8> {
    use std::io::Read;
    let mut v = Vec::new();
    flate2::read::ZlibDecoder::new(b)
        .read_to_end(&mut v)
        .unwrap();
    v
}

#[test]
fn writers_match_oracle() {
    let reader = rawbridge_formats::mzml::read::ReaderMzML;
    let mut failures = Vec::new();
    let (mut ok, mut zlib_identical, mut zlib_streams) = (0, 0, 0);
    let cells = cells();
    for cell in &cells {
        let msd = reader
            .read(
                cell.input.to_str().unwrap(),
                b"",
                0,
                &ReaderConfig::default(),
            )
            .unwrap_or_else(|e| panic!("{}: {e}", cell.input.display()));
        let writer = MSnWriter::new(cell.format).unwrap();
        let config = WriteConfig {
            format: cell.format,
            ..Default::default()
        };
        let mut ours = Vec::new();
        if let Err(e) = writer.write(&msd, &mut ours, &config, &mut NoProgress) {
            failures.push(format!("{}: write failed: {e}", cell.output.display()));
            continue;
        }
        let oracle = std::fs::read(&cell.output).unwrap();
        let t = MSnType::from_format(cell.format).unwrap();
        if t.is_text() {
            let skip = |b: &[u8]| {
                b.iter()
                    .position(|&c| c == b'\n')
                    .map_or(b.len(), |p| p + 1)
            };
            assert!(
                oracle.starts_with(b"H\tCreationDate ") && ours.starts_with(b"H\tCreationDate ")
            );
            let (a, b) = (&oracle[skip(&oracle)..], &ours[skip(&ours)..]);
            if a == b {
                ok += 1;
            } else {
                failures.push(format!(
                    "{}: {}",
                    cell.output.display(),
                    first_difference(a, b)
                ));
            }
        } else {
            let header = |b: &[u8]| {
                let mut h = MSnHeader::default();
                h.bytes.copy_from_slice(&b[8..8 + MSnHeader::SIZE]);
                (
                    b[..8].to_vec(),
                    h.line(1),
                    h.line(2),
                    h.line(3),
                    h.line(0).starts_with("CreationDate "),
                )
            };
            if header(&oracle) != header(&ours) {
                failures.push(format!(
                    "{}: header {:?} vs {:?}",
                    cell.output.display(),
                    header(&oracle),
                    header(&ours)
                ));
                continue;
            }
            let (ra, rb) = (cms_records(&oracle), cms_records(&ours));
            let mut bad = None;
            if ra.len() != rb.len() {
                bad = Some(format!("{} vs {} spectra", ra.len(), rb.len()));
            }
            for (i, (x, y)) in ra.iter().zip(&rb).enumerate() {
                if bad.is_some() {
                    break;
                }
                if x.0 != y.0 {
                    bad = Some(format!("spectrum record {i} fixed fields differ"));
                } else if inflate(&x.1) != inflate(&y.1) || inflate(&x.2) != inflate(&y.2) {
                    bad = Some(format!("spectrum record {i} peaks differ"));
                }
                zlib_streams += 2;
                zlib_identical += (x.1 == y.1) as usize + (x.2 == y.2) as usize;
            }
            match bad {
                None => ok += 1,
                Some(b) => failures.push(format!("{}: {b}", cell.output.display())),
            }
        }
    }
    eprintln!(
        "{ok}/{} oracle MSn cells match; zlib streams byte-identical: {zlib_identical}/{zlib_streams}",
        cells.len()
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
