//! Tier A parity of the mzMLb and mz5 writers and readers against pwiz 3.0.26121.
//!
//! Oracle cells live in `~/.cache/msconvert-rs/oracle-hdf5/out/<fixture>/<cell>/` (made by
//! `wine msconvert in/<fixture>.mzML <flags>`; `<cell>/back/` is the oracle reading its own
//! output back to mzML). For each cell:
//!
//! 1. the same conversion is run through the msconvert driver (`rawbridge_cli::cli` + `rawbridge_cli::convert`)
//!    with this crate's writers. The output goes to a per-run folder
//!    (`.../oracle-hdf5/candidate-runs/<pid>/`, deleted afterwards), so concurrent gates on a
//!    shared machine cannot delete each other's files. Set `MSC_HDF5_KEEP_CANDIDATES=1` to write
//!    to `.../oracle-hdf5/candidate/` instead and keep it for `scripts/candidate_back.sh`;
//! 2. oracle and candidate files are read with this crate's reader and compared with the
//!    strict msc-diff (tier A);
//! 3. this crate's reading of the oracle file is compared with the oracle's own reading of
//!    it (`back/*.mzML`, read with rawbridge_formats::mzml);
//! 4. if `.../oracle-hdf5/candidate-back/<fixture>/<cell>/` exists (the oracle reading the
//!    candidate file, made by `scripts/candidate_back.sh` through ajs), it is compared with
//!    `back/`: pwiz must read our file exactly as it reads its own.
//!
//! Every HDF5 file involved (oracle and candidate) also goes through the round-trip guard:
//! hdf5-pure reads every dataset, attribute and variable-length member, and with feature
//! `hdf5-c-write` the HDF5 C library reads it too and the two readings must be value-equal.
//! Without `hdf5-c-write` the mz5 cells check only the reading of the oracle's files (there is
//! no mz5 writer).
//!
//! Normalised before comparing: source file locations, SHA-1 checksums and the
//! MS:1001885 command line (they encode paths), as `docs/clone/research/output-formats.md`
//! prescribes. The test passes vacuously when no oracle cache exists.

#[path = "../../../../tests/support/require_fixtures.rs"]
mod require_fixtures;
use msc_diff::{DiffConfig, diff_msdata};
use rawbridge_cli::cli::{Console, parse_args, run_with_console};
use rawbridge_cli::convert::Converter;
use rawbridge_msdata::io::{ReaderConfig, ReaderList, Writer};
use rawbridge_msdata::model::cv::{MS_SHA_1, MS_command_line_parameters};
use rawbridge_msdata::model::*;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn base() -> PathBuf {
    std::env::var_os("MSC_HDF5_ORACLE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
                .join(".cache/msconvert-rs/oracle-hdf5")
        })
}

/// The oracle cells and their msconvert flags (`scripts/oracle*.sh`).
const CELLS: &[(&str, &str)] = &[
    ("mzmlb", "--mzMLb"),
    (
        "mzmlb-c0-chunk4096",
        "--mzMLb --mzMLbCompressionLevel 0 --mzMLbChunkSize 4096",
    ),
    ("mzmlb-32-zlib", "--mzMLb --32 -z"),
    (
        "mzmlb-trunc-linear",
        "--mzMLb --mzTruncation 7 --intenTruncation 3 --mzLinear --intenDelta",
    ),
    (
        "mzmlb-nozlib-c0",
        "--mzMLb --zlib=off --mzMLbCompressionLevel 0",
    ),
    ("mzmlb-numpress", "--mzMLb --numpressAll"),
    ("mz5", "--mz5"),
    ("mz5-32-zlib", "--mz5 --32 -z"),
    ("mz5-nozlib", "--mz5 --zlib=off"),
];

fn readers() -> ReaderList {
    let mut l = ReaderList::new();
    l.push(Box::new(rawbridge_formats::mzml::read::ReaderMzML));
    l.push(Box::new(rawbridge_formats::hdf5fmt::ReaderMzMLb));
    l.push(Box::new(rawbridge_formats::hdf5fmt::ReaderMz5));
    l
}

fn writers() -> Vec<Box<dyn Writer>> {
    vec![
        Box::new(rawbridge_formats::mzml::write::MzMLWriter),
        Box::new(rawbridge_formats::hdf5fmt::MzMLbWriter),
        Box::new(rawbridge_formats::hdf5fmt::Mz5Writer),
    ]
}

fn read_any(path: &Path) -> MSData {
    let p = path.to_str().unwrap();
    let head = rawbridge_msdata::io::read_head(p, 512).unwrap();
    let list = readers();
    let r = list
        .identify(p, &head)
        .unwrap_or_else(|| panic!("no reader for {p}"));
    r.read(p, &head, 0, &ReaderConfig::default())
        .unwrap_or_else(|e| panic!("reading {p}: {e}"))
}

/// Clears what encodes paths: source file locations, SHA-1s, MS:1001885 values.
fn normalize(msd: &mut MSData) {
    for sf in &mut msd.file_description.source_file_ptrs {
        let sf = Arc::make_mut(sf);
        sf.location.clear();
        sf.params.cv_params.retain(|p| p.cvid != MS_SHA_1);
    }
    for dp in &mut msd.data_processing_ptrs {
        let dp = Arc::make_mut(dp);
        for pm in &mut dp.processing_methods {
            pm.params
                .cv_params
                .retain(|p| p.cvid != MS_command_line_parameters);
        }
    }
}

/// The `mzML` dataset of an mzMLb file with source file locations and the MS:1001885 value
/// masked.
fn embedded_xml(path: &Path) -> String {
    let c = rawbridge_formats::hdf5fmt::mzmlb::ConnectionMzMLb::open(path.to_str().unwrap(), false)
        .unwrap();
    let mut buf = vec![0u8; c.mzml_size() as usize];
    c.read_mzml(0, &mut buf).unwrap();
    String::from_utf8(buf)
        .unwrap()
        .lines()
        .map(|l| {
            if let Some(i) = l.find("location=\"") {
                let j = l[i + 10..].find('"').map_or(l.len(), |j| i + 10 + j);
                format!("{}location=\"{}", &l[..i], &l[j..])
            } else if l.contains("accession=\"MS:1001885\"") {
                l.split(" value=").next().unwrap_or(l).to_string()
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn find_output(dir: &Path, ext: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|x| x == ext))
}

fn convert(input: &Path, flags: &str, outdir: &Path) -> i32 {
    let _ = std::fs::remove_dir_all(outdir);
    let mut argv: Vec<OsString> = vec!["msconvert".into(), input.as_os_str().into()];
    argv.extend(flags.split_whitespace().map(OsString::from));
    argv.push("-o".into());
    argv.push(outdir.as_os_str().into());
    let config = parse_args(&argv).unwrap_or_else(|o| panic!("argv {argv:?}: {o:?}"));
    let engine = Converter::new(readers(), writers());
    let (mut console, _out, err) = Console::capture(false);
    let code = run_with_console(&config, &engine, &mut console);
    if code != 0 {
        eprintln!("{}", err.text());
    }
    code
}

/// The round-trip guard (see the module comment); returns a failure message.
fn guard(path: &Path) -> Option<String> {
    let p = path.to_str().unwrap();
    let pure = match rawbridge_formats::hdf5fmt::verify::read_pure(p) {
        Ok(d) => d,
        Err(e) => return Some(format!("hdf5-pure cannot read {p}: {e}")),
    };
    #[cfg(feature = "hdf5-c-write")]
    {
        let c = match rawbridge_formats::hdf5fmt::verify::read_libhdf5(p) {
            Ok(d) => d,
            Err(e) => return Some(format!("libhdf5 cannot read {p}: {e}")),
        };
        if let Some(d) = rawbridge_formats::hdf5fmt::verify::compare(&pure, &c) {
            return Some(format!("hdf5-pure and libhdf5 read {p} differently: {d}"));
        }
    }
    let _ = pure;
    None
}

fn diff_report(a: &MSData, b: &MSData) -> Option<String> {
    let d = match diff_msdata(a, b, &DiffConfig::strict()) {
        Ok(d) => d,
        Err(e) => return Some(format!("diff failed: {e}")),
    };
    d.is_different().then(|| d.to_string())
}

#[test]
fn oracle_cells_are_tier_a() {
    let base = base();
    let out = base.join("out");
    if !out.is_dir() {
        require_fixtures::skip(format!("no hdf5 oracle cache at {}", out.display()));
        return;
    }
    // Per-run candidate folder unless kept for the oracle cross-check (see the module docs).
    let keep =
        std::env::var_os("MSC_HDF5_KEEP_CANDIDATES").is_some_and(|v| !v.is_empty() && v != "0");
    let cand_root = if keep {
        base.join("candidate")
    } else {
        base.join("candidate-runs")
            .join(std::process::id().to_string())
    };
    let mut failures = Vec::new();
    let mut checked = 0;
    let (mut back_checked, mut cand_back_checked, mut guarded) = (0, 0, 0);
    let mut cand_back_unreadable: Vec<String> = Vec::new();
    for fixture in std::fs::read_dir(&out).unwrap().flatten() {
        if !fixture.path().is_dir() {
            continue;
        }
        let name = fixture.file_name().to_string_lossy().into_owned();
        let input = base.join("in").join(format!("{name}.mzML"));
        for (cell, flags) in CELLS {
            let cdir = fixture.path().join(cell);
            let ext = if cell.starts_with("mz5") {
                "mz5"
            } else {
                "mzMLb"
            };
            let Some(oracle_file) = find_output(&cdir, ext) else {
                continue;
            };
            let what = format!("{name}/{cell}");
            if let Some(g) = guard(&oracle_file) {
                failures.push(format!("{what}: oracle file: {g}"));
            }
            guarded += 1;
            if ext == "mz5" && !cfg!(feature = "hdf5-c-write") {
                // no mz5 writer: check our reading of the oracle's file only
                let mut a = read_any(&oracle_file);
                normalize(&mut a);
                if let Some(back) = find_output(&cdir.join("back"), "mzML") {
                    back_checked += 1;
                    let mut c = rawbridge_formats::mzml::read::read_mzml(&back).unwrap();
                    normalize(&mut c);
                    if let Some(d) = diff_report(&c, &a) {
                        failures.push(format!(
                            "{what}: oracle reading vs our reading of the oracle file:\n{d}"
                        ));
                    }
                }
                checked += 1;
                continue;
            }
            let cand_dir = cand_root.join(&name).join(cell);
            let code = convert(&input, flags, &cand_dir);
            if code != 0 {
                failures.push(format!("{what}: candidate conversion failed ({code})"));
                continue;
            }
            let cand_file = find_output(&cand_dir, ext).expect("candidate output");
            if let Some(g) = guard(&cand_file) {
                failures.push(format!("{what}: candidate file: {g}"));
            }
            guarded += 1;

            if ext == "mzMLb" && !cell.contains("numpress") {
                let (x, y) = (embedded_xml(&oracle_file), embedded_xml(&cand_file));
                if x != y {
                    let line = x
                        .lines()
                        .zip(y.lines())
                        .position(|(p, q)| p != q)
                        .unwrap_or(0);
                    failures.push(format!(
                        "{what}: embedded mzML differs from line {}:\n- {}\n+ {}",
                        line + 1,
                        x.lines().nth(line).unwrap_or(""),
                        y.lines().nth(line).unwrap_or("")
                    ));
                }
            }
            let mut a = read_any(&oracle_file);
            let mut b = read_any(&cand_file);
            normalize(&mut a);
            normalize(&mut b);
            if let Some(d) = diff_report(&a, &b) {
                failures.push(format!("{what}: oracle vs candidate (our reader):\n{d}"));
            }
            if let Some(back) = find_output(&cdir.join("back"), "mzML") {
                back_checked += 1;
                let mut c = rawbridge_formats::mzml::read::read_mzml(&back).unwrap();
                normalize(&mut c);
                if let Some(d) = diff_report(&c, &a) {
                    failures.push(format!(
                        "{what}: oracle reading vs our reading of the oracle file:\n{d}"
                    ));
                }
                let cb = base.join("candidate-back").join(&name).join(cell);
                if cb.is_dir() && find_output(&cb, "mzML").is_none() {
                    // pwiz 3.0.26121 links HDF5 1.8.7, which cannot open the HDF5 1.10 format
                    // hdf5-pure writes (default build; docs/differences/hdf5.md): reported,
                    // not failed. With hdf5-c-write libhdf5 writes, and pwiz reads all.
                    cand_back_unreadable.push(what.clone());
                }
                if let Some(cand_back) = find_output(&cb, "mzML") {
                    cand_back_checked += 1;
                    let mut e = rawbridge_formats::mzml::read::read_mzml(&cand_back).unwrap();
                    normalize(&mut e);
                    if let Some(d) = diff_report(&c, &e) {
                        failures.push(format!(
                            "{what}: oracle reading of oracle file vs of candidate file:\n{d}"
                        ));
                    }
                }
            }
            checked += 1;
        }
    }
    eprintln!(
        "checked {checked} cells ({back_checked} against the oracle's reading of its file, \
         {cand_back_checked} against the oracle's reading of ours), {guarded} files through \
         the round-trip guard ({}), {} failures",
        if cfg!(feature = "hdf5-c-write") {
            "hdf5-pure vs libhdf5"
        } else {
            "hdf5-pure"
        },
        failures.len()
    );
    if !cand_back_unreadable.is_empty() {
        eprintln!(
            "pwiz could not read {} candidate files (HDF5 1.10 format, see \
             docs/differences/hdf5.md): {}",
            cand_back_unreadable.len(),
            cand_back_unreadable.join(", ")
        );
    }
    if !keep {
        let _ = std::fs::remove_dir_all(&cand_root);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// The comparison is not vacuous: mz5 drops the ion mobility arrays of the PASEF fixture,
/// so its reading must differ from the mzMLb one.
#[test]
fn comparison_detects_mz5_array_loss() {
    let dir = base().join("out/Hela_QC_PASEF_Slot1-first-6-frames");
    let (Some(b), Some(f)) = (
        find_output(&dir.join("mzmlb"), "mzMLb"),
        find_output(&dir.join("mz5"), "mz5"),
    ) else {
        require_fixtures::skip(format!(
            "no PASEF mzMLb/mz5 oracle cells under {}",
            dir.display()
        ));
        return;
    };
    let mut a = read_any(&b);
    let mut c = read_any(&f);
    normalize(&mut a);
    normalize(&mut c);
    assert!(diff_report(&a, &c).is_some());
}
