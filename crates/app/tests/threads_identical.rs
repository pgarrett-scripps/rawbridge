//! `--threads` (an extra, not in pwiz) changes speed only: for every mini parity cell, plus
//! extra output formats, the output written with 2 and 8 worker threads is byte-identical to the
//! output written with 1. MS1/MS2 `CreationDate` headers (wall clock) are masked; mzMLb and mz5
//! (HDF5, which may stamp object times) are compared decoded with msc-diff strict.

use msc_diff::msdiff::{default_readers, read_file};
use msc_diff::{DiffConfig, diff_msdata};
use std::path::{Path, PathBuf};
use std::process::Command;

fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/mini-parity")
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An output file: text formats as bytes (CreationDate masked), HDF5 formats by path.
#[derive(PartialEq)]
enum Out {
    Bytes(Vec<u8>),
    Hdf5(PathBuf),
}

/// Runs msconvert on `input` with `args` and `--threads threads` in `dir` (the same directory
/// for every thread count, since the output records the input location), then moves the output
/// to `dir/out-<threads>`. Returns every output, sorted by name.
fn convert(dir: &Path, input: &Path, args: &[&str], threads: usize) -> Vec<(String, Out)> {
    std::fs::create_dir_all(dir.join("in")).unwrap();
    let _ = std::fs::remove_dir_all(dir.join("out"));
    std::fs::create_dir_all(dir.join("out")).unwrap();
    let name = input.file_name().unwrap();
    std::fs::copy(input, dir.join("in").join(name)).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_rawbridge"))
        .arg("convert")
        .arg(format!("in/{}", name.to_string_lossy()))
        .args(["-o", "out"])
        .args(args)
        .args(["--threads", &threads.to_string()])
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{} {args:?} --threads {threads}: {}",
        input.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    let kept = dir.join(format!("out-{threads}"));
    let _ = std::fs::remove_dir_all(&kept);
    std::fs::rename(dir.join("out"), &kept).unwrap();
    let mut files: Vec<(String, Out)> = std::fs::read_dir(&kept)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            let name = e.file_name().to_string_lossy().into_owned();
            let out = if name.ends_with(".mzMLb") || name.ends_with(".mz5") {
                Out::Hdf5(e.path())
            } else {
                Out::Bytes(mask_creation_date(std::fs::read(e.path()).unwrap()))
            };
            (name, out)
        })
        .collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files
}

/// `msconvert` of an HDF5 output back to mzML, from `<scratch>/h5/<name>` so that both
/// sides record the same source location; the source SHA-1 and file checksum are dropped.
fn roundtrip(p: &Path) -> Vec<u8> {
    let dir = p.parent().unwrap().parent().unwrap();
    let name = p.file_name().unwrap().to_string_lossy().into_owned();
    let _ = std::fs::remove_dir_all(dir.join("h5"));
    let _ = std::fs::remove_dir_all(dir.join("rt"));
    std::fs::create_dir_all(dir.join("h5")).unwrap();
    std::fs::copy(p, dir.join("h5").join(&name)).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_rawbridge"))
        .arg("convert")
        .arg(format!("h5/{name}"))
        .args(["-o", "rt", "--threads", "1"])
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "reading back {}: {}",
        p.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    let out = std::fs::read_dir(dir.join("rt"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    // HDF5 files carry write times, so their SHA-1 (and the mzML checksum) vary run to run
    let text = std::fs::read_to_string(out.path()).unwrap();
    let bytes = text
        .lines()
        .filter(|l| !l.contains("MS:1000569") && !l.contains("<fileChecksum>"))
        .collect::<Vec<_>>()
        .join("\n")
        .into_bytes();
    let _ = std::fs::remove_dir_all(dir.join("h5"));
    let _ = std::fs::remove_dir_all(dir.join("rt"));
    bytes
}

/// Whether two outputs match: bytes equal, or HDF5 files equal under msc-diff strict.
fn same(a: &Out, b: &Out) -> bool {
    match (a, b) {
        (Out::Bytes(x), Out::Bytes(y)) => x == y,
        (Out::Hdf5(x), Out::Hdf5(y)) => {
            let readers = default_readers();
            let read = |p: &Path| read_file(&p.to_string_lossy(), &readers);
            match (read(x), read(y)) {
                (Ok(a), Ok(b)) => !diff_msdata(&a, &b, &DiffConfig::strict())
                    .unwrap()
                    .is_different(),
                // msc-diff reads no HDF5 here; HDF5 bytes are not stable run to run, so
                // compare msconvert's own mzML conversion of each, made from one path
                _ => roundtrip(x) == roundtrip(y),
            }
        }
        _ => false,
    }
}

fn mask_creation_date(bytes: Vec<u8>) -> Vec<u8> {
    let text = match String::from_utf8(bytes) {
        Ok(t) => t,
        Err(e) => return mask_binary_ctime(e.into_bytes()),
    };
    text.split_inclusive('\n')
        .map(|l| {
            if l.starts_with("H\tCreationDate") {
                "H\tCreationDate <masked>\n"
            } else {
                l
            }
        })
        .collect::<String>()
        .into_bytes()
}

/// The binary MS1/MS2 formats (cms1, cms2, bms1, bms2) store the creation date as a
/// `ctime()` text, "Www Mmm dd hh:mm:ss yyyy", inside the binary header. Mask every such
/// 24-byte run, found by its "hh:mm:ss yyyy" tail.
fn mask_binary_ctime(mut bytes: Vec<u8>) -> Vec<u8> {
    let digit = |b: u8| b.is_ascii_digit();
    let mut i = 11;
    while i + 13 <= bytes.len() {
        let w = &bytes[i..i + 13];
        if digit(w[0])
            && digit(w[1])
            && w[2] == b':'
            && digit(w[3])
            && digit(w[4])
            && w[5] == b':'
            && digit(w[6])
            && digit(w[7])
            && w[8] == b' '
            && w[9..13].iter().all(|&b| digit(b))
        {
            bytes[i - 11..i + 13].fill(b'#');
            i += 13;
        } else {
            i += 1;
        }
    }
    bytes
}

#[test]
fn threads_do_not_change_output() {
    let data = data_dir();
    let cells: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(data.join("cells.json")).unwrap()).unwrap();
    let mut runs: Vec<(String, Vec<String>)> = cells["cells"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["exit_code"].as_i64() == Some(0))
        .map(|c| {
            let args = c["args"]
                .as_array()
                .unwrap()
                .iter()
                .map(|a| a.as_str().unwrap().to_string())
                .collect();
            (c["input"].as_str().unwrap().to_string(), args)
        })
        .collect();
    assert!(runs.len() >= 20, "only {} mini parity cells", runs.len());
    let first = runs[0].0.clone();
    let mut extras: Vec<&[&str]> = vec![
        &["-z"][..],
        &["--ms1"],
        &["--cms2"],
        &[
            "--mgf",
            "--filter",
            "msLevel 2",
            "--filter",
            "threshold count 10 most-intense",
        ],
        &["-z", "--filter", "sortByScanTime"],
        &["--singleThreaded"],
    ];
    // mzMLb output in every build; mz5 output needs the HDF5 C library (feature `hdf5-c-write`).
    extras.push(&["--mzMLb"]);
    if cfg!(feature = "hdf5-c-write") {
        extras.push(&["--mz5"]);
    }
    for extra in extras {
        runs.push((first.clone(), extra.iter().map(|s| s.to_string()).collect()));
    }

    let mut failures = Vec::new();
    for (n, (input, args)) in runs.iter().enumerate() {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let path = data.join("inputs").join(input);
        let scratch =
            Scratch(std::env::temp_dir().join(format!("msc-threads-{}-{n}", std::process::id())));
        let _ = std::fs::remove_dir_all(&scratch.0);
        let one = convert(&scratch.0, &path, &args, 1);
        assert!(!one.is_empty(), "{input} {args:?}: no output");
        for threads in [2, 8] {
            let many = convert(&scratch.0, &path, &args, threads);
            let names = |v: &[(String, Out)]| v.iter().map(|f| f.0.clone()).collect::<Vec<_>>();
            if names(&many) != names(&one) || one.iter().zip(&many).any(|(x, y)| !same(&x.1, &y.1))
            {
                failures.push(format!(
                    "{input} {args:?}: --threads {threads} differs from 1"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
