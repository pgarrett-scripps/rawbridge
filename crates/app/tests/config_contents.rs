//! The parsed `Config` for each flag, not only the printed dump: encoder overrides and
//! tolerances, writer and reader settings, and the lenient number parsing the oracle accepts.

use rawbridge_cli::cli::config::{Compression, Numpress, Precision, Prediction, accession as acc};
use rawbridge_cli::cli::{Config, parse_args_in};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str) -> Self {
        let d = std::env::temp_dir().join(format!("msc-cli-cfg-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("in.raw"), "x").unwrap();
        std::fs::write(d.join("cfg.txt"), "mzXML=true\n").unwrap();
        Dir(d)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn parse(base: &Path, args: &[&str]) -> Config {
    let mut argv = vec![OsString::from("msconvert"), OsString::from("in.raw")];
    argv.extend(args.iter().map(OsString::from));
    parse_args_in(&argv, base).unwrap_or_else(|e| panic!("{args:?}: {e:?}"))
}

#[test]
fn defaults() {
    let d = Dir::new("defaults");
    let c = parse(&d.0, &[]);
    let w = &c.write_config;
    let e = &w.binary_encoder;
    assert_eq!(w.format, rawbridge_cli::cli::Format::MzML);
    assert_eq!(c.extension, ".mzML");
    assert!(w.indexed && !w.gzipped && !w.continue_on_error);
    assert_eq!(
        (w.mzmlb_compression_level, w.mzmlb_chunk_size),
        (4, 1_048_576)
    );
    assert_eq!(e.compression, Compression::Zlib);
    assert_eq!(e.precision, Precision::Bits64);
    assert_eq!(e.precision_overrides[acc::M_Z_ARRAY], Precision::Bits64);
    assert_eq!(
        e.precision_overrides[acc::INTENSITY_ARRAY],
        Precision::Bits32
    );
    assert!(e.numpress_overrides.is_empty() && e.truncation_overrides.is_empty());
    assert!(e.prediction_overrides.is_empty() && e.compression_overrides.is_empty());
    assert_eq!(e.numpress_linear_error_tolerance, 2e-9);
    assert_eq!(e.numpress_slof_error_tolerance, 0.0002);
    assert_eq!(e.numpress_linear_abs_mass_acc, -1.0);
    assert!(c.reader.unknown_instrument_is_error);
    assert_eq!(
        c.reader,
        rawbridge_cli::cli::config::ReaderConfig {
            unknown_instrument_is_error: true,
            ..Default::default()
        }
    );
    assert_eq!(c.single_threaded, None);
    assert!(!c.merge && !c.verbose);
    assert!(!c.strip_location_from_source_files && !c.strip_version_from_software);
    assert_eq!(c.output_path, ".");
    assert_eq!(c.command_line_parameters, "in.raw");
}

#[test]
fn numpress() {
    let d = Dir::new("numpress");
    let p = |a: &[&str]| parse(&d.0, a).write_config.binary_encoder;

    let e = p(&["--numpressLinear"]);
    assert_eq!(e.numpress_overrides[acc::M_Z_ARRAY], Numpress::Linear);
    assert_eq!(e.numpress_overrides[acc::TIME_ARRAY], Numpress::Linear);
    assert!(!e.numpress_overrides.contains_key(acc::INTENSITY_ARRAY));
    assert_eq!(e.numpress_linear_error_tolerance, 2e-9);
    assert_eq!(
        p(&["--numpressLinear=1e-6"]).numpress_linear_error_tolerance,
        1e-6
    );

    let e = p(&["--numpressLinearAbsTol=1e-4"]);
    assert_eq!(e.numpress_overrides[acc::M_Z_ARRAY], Numpress::Linear);
    assert_eq!(e.numpress_linear_abs_mass_acc, 1e-4);
    assert_eq!(e.numpress_linear_error_tolerance, 0.0);

    let e = p(&["--numpressSlof"]);
    assert_eq!(e.numpress_overrides[acc::INTENSITY_ARRAY], Numpress::Slof);
    assert_eq!(e.numpress_slof_error_tolerance, 0.0002);
    assert_eq!(
        p(&["--numpressSlof=0.001"]).numpress_slof_error_tolerance,
        0.001
    );
    assert_eq!(
        p(&["--numpressSlof=0x10"]).numpress_slof_error_tolerance,
        16.0
    );
    assert_eq!(
        p(&["--numpressLinear=1e"]).numpress_linear_error_tolerance,
        1.0
    );

    let e = p(&["-n"]);
    assert_eq!(e.numpress_overrides[acc::M_Z_ARRAY], Numpress::Linear);
    assert_eq!(e.numpress_overrides[acc::TIME_ARRAY], Numpress::Linear);
    assert_eq!(e.numpress_overrides[acc::INTENSITY_ARRAY], Numpress::Slof);

    let e = p(&["--numpressPic"]);
    assert_eq!(e.numpress_overrides[acc::INTENSITY_ARRAY], Numpress::Pic);
}

/// Lenient int parsing (oracle cases trunc_value_*, truncation_*).
#[test]
fn truncation_values() {
    let d = Dir::new("trunc");
    for (arg, want) in [
        ("--mzTruncation=1", Some(1)),
        ("--mzTruncation=1.5", Some(1)),
        ("--mzTruncation=1.9", Some(1)),
        ("--mzTruncation=1abc", Some(1)),
        ("--mzTruncation=1e1", Some(1)),
        ("--mzTruncation= 1", Some(1)),
        ("--mzTruncation=10", Some(10)),
        ("--mzTruncation=-1", Some(-1)),
        ("--mzTruncation=+3", Some(3)),
        ("--mzTruncation=0", None),
    ] {
        let e = parse(&d.0, &[arg]).write_config.binary_encoder;
        assert_eq!(
            e.truncation_overrides.get(acc::M_Z_ARRAY).copied(),
            want,
            "{arg}"
        );
    }
    let e = parse(&d.0, &["--intenTruncation", "3"])
        .write_config
        .binary_encoder;
    assert_eq!(e.truncation_overrides[acc::INTENSITY_ARRAY], 3);
    assert!(!e.truncation_overrides.contains_key(acc::M_Z_ARRAY));
}

#[test]
fn prediction_precision_compression() {
    let d = Dir::new("encoder");
    let p = |a: &[&str]| parse(&d.0, a).write_config.binary_encoder;

    let e = p(&["--mzDelta", "--intenLinear"]);
    assert_eq!(e.prediction_overrides[acc::M_Z_ARRAY], Prediction::Delta);
    assert_eq!(e.prediction_overrides[acc::TIME_ARRAY], Prediction::Delta);
    assert_eq!(
        e.prediction_overrides[acc::INTENSITY_ARRAY],
        Prediction::Linear
    );
    let e = p(&["--mzDelta", "--mzLinear", "--intenDelta"]);
    assert_eq!(e.prediction_overrides[acc::M_Z_ARRAY], Prediction::Linear);
    assert_eq!(
        e.prediction_overrides[acc::INTENSITY_ARRAY],
        Prediction::Delta
    );

    let e = p(&["--32"]);
    assert_eq!(e.precision, Precision::Bits32);
    assert_eq!(e.precision_overrides[acc::M_Z_ARRAY], Precision::Bits32);
    assert_eq!(
        e.precision_overrides[acc::INTENSITY_ARRAY],
        Precision::Bits32
    );
    let e = p(&["--32", "--mz64", "--inten64"]);
    assert_eq!(e.precision, Precision::Bits32);
    assert_eq!(e.precision_overrides[acc::M_Z_ARRAY], Precision::Bits64);
    assert_eq!(
        e.precision_overrides[acc::INTENSITY_ARRAY],
        Precision::Bits64
    );

    assert_eq!(p(&["--zlib=off"]).compression, Compression::None);
    assert_eq!(p(&["--zlib=off", "--zstd"]).compression, Compression::Zstd);
    let e = p(&["--mzShuffleZstd"]);
    assert_eq!(
        e.compression_overrides[acc::M_Z_ARRAY],
        Compression::ByteShuffleZstd
    );
    assert_eq!(
        e.compression_overrides[acc::TIME_ARRAY],
        Compression::ByteShuffleZstd
    );
    assert_eq!(e.compression_overrides.len(), 2);
    let e = p(&["--mzShuffleZstd", "--dictZstd"]);
    assert_eq!(
        e.compression_overrides[acc::M_Z_ARRAY],
        Compression::DictZstd
    );
    assert_eq!(
        e.compression_overrides[acc::TIME_ARRAY],
        Compression::ByteShuffleZstd
    );
    for im in [
        acc::ION_MOBILITY_ARRAY,
        acc::RAW_ION_MOBILITY_DRIFT_TIME_ARRAY,
        acc::MEAN_INVERSE_REDUCED_ION_MOBILITY_ARRAY,
        acc::MEAN_ION_MOBILITY_DRIFT_TIME_ARRAY,
        acc::DECONVOLUTED_ION_MOBILITY_DRIFT_TIME_ARRAY,
    ] {
        assert_eq!(e.compression_overrides[im], Compression::DictZstd, "{im}");
    }
    assert_eq!(e.compression_overrides.len(), 7);
}

#[test]
fn writer_settings() {
    let d = Dir::new("writer");
    let c = parse(&d.0, &["-g", "--noindex", "--continueOnError"]);
    assert!(c.write_config.gzipped && !c.write_config.indexed);
    assert!(c.write_config.continue_on_error);
    assert_eq!(c.extension, ".mzML.gz");
    let c = parse(&d.0, &["--mgf", "-g", "-e", ".x"]);
    assert_eq!(c.write_config.format, rawbridge_cli::cli::Format::Mgf);
    assert!(c.write_config.gzipped);
    assert_eq!(c.extension, ".x");
    let c = parse(
        &d.0,
        &[
            "--mzMLb",
            "--mzMLbCompressionLevel",
            "7",
            "--mzMLbChunkSize=100",
        ],
    );
    assert_eq!(c.write_config.format, rawbridge_cli::cli::Format::MzMLb);
    assert_eq!(c.write_config.mzmlb_compression_level, 7);
    assert_eq!(c.write_config.mzmlb_chunk_size, 100);
    assert_eq!(
        parse(&d.0, &["--ms1", "--ms2"]).write_config.format,
        rawbridge_cli::cli::Format::Ms2
    );
    assert_eq!(
        parse(&d.0, &["--ms1", "--mzXML"]).write_config.format,
        rawbridge_cli::cli::Format::Ms1
    );
}

#[test]
fn reader_flags() {
    let d = Dir::new("reader");
    type Get = fn(&rawbridge_cli::cli::config::ReaderConfig) -> bool;
    let table: &[(&str, Get)] = &[
        ("--simAsSpectra", |r| r.sim_as_spectra),
        ("--srmAsSpectra", |r| r.srm_as_spectra),
        ("--combineIonMobilitySpectra", |r| {
            r.combine_ion_mobility_spectra
        }),
        ("--ddaProcessing", |r| r.dda_processing),
        ("--ignoreCalibrationScans", |r| r.ignore_calibration_scans),
        ("--acceptZeroLengthSpectra", |r| {
            r.accept_zero_length_spectra
        }),
        ("--ignoreMissingZeroSamples", |r| {
            r.ignore_zero_intensity_points
        }),
    ];
    for (flag, get) in table {
        let c = parse(&d.0, &[flag]);
        assert!(get(&c.reader), "{flag}");
        let others = parse(&d.0, &[]);
        assert!(!get(&others.reader), "{flag} default");
    }
}

/// `--ignoreUnknownInstrumentError` is negated after the first notify only; a readable config
/// file triggers a second notify that stores the raw value again (mirrored pwiz bug).
#[test]
fn unknown_instrument_double_notify() {
    let d = Dir::new("unknown");
    let get = |a: &[&str]| parse(&d.0, a).reader.unknown_instrument_is_error;
    assert!(get(&[]));
    assert!(!get(&["--ignoreUnknownInstrumentError"]));
    assert!(!get(&["-c", "cfg.txt"]));
    assert!(get(&["-c", "cfg.txt", "--ignoreUnknownInstrumentError"]));
    // unreadable config: no second notify
    assert!(get(&["-c", "missing.txt"]));
    assert!(!get(&[
        "-c",
        "missing.txt",
        "--ignoreUnknownInstrumentError"
    ]));
}

#[test]
fn driver_settings() {
    let d = Dir::new("driver");
    let c = parse(
        &d.0,
        &[
            "--merge",
            "-v",
            "--stripLocationFromSourceFiles",
            "--stripVersionFromSoftware",
            "-o",
            "out dir",
            "--outfile",
            "x",
            "-i",
            "contact.txt",
            "--runIndexSet",
            "0-2 5",
            "--filter",
            "msLevel 1",
            "--filter",
            "index 0",
            "--chromatogramFilter",
            "index 1",
        ],
    );
    assert!(c.merge && c.verbose);
    assert!(c.strip_location_from_source_files && c.strip_version_from_software);
    assert_eq!(c.output_path, "out dir");
    assert_eq!(c.output_file, "x");
    assert_eq!(c.contact_filename, "contact.txt");
    assert_eq!(c.run_index_set.to_string(), "[0,2] [5,5]");
    assert!(c.run_index_set.contains(5) && !c.run_index_set.contains(3));
    assert_eq!(c.filters, ["msLevel 1", "index 0"]);
    assert_eq!(c.chromatogram_filters, ["index 1"]);
    assert_eq!(
        c.command_line_parameters,
        "in.raw --merge -v --stripLocationFromSourceFiles --stripVersionFromSoftware -o \"out dir\" --outfile x -i contact.txt --runIndexSet \"0-2 5\" --filter \"msLevel 1\" --filter \"index 0\" --chromatogramFilter \"index 1\""
    );
}

#[test]
fn single_threaded() {
    let d = Dir::new("threads");
    let get = |a: &[&str]| parse(&d.0, a).single_threaded;
    assert_eq!(get(&[]), None);
    assert_eq!(get(&["--singleThreaded"]), Some(true));
    assert_eq!(get(&["--singleThreaded=1"]), Some(true));
    assert_eq!(get(&["--singleThreaded=true"]), Some(true));
    assert_eq!(get(&["--singleThreaded=0"]), Some(false));
    assert_eq!(get(&["--singleThreaded=2"]), None);
    assert_eq!(get(&["--singleThreaded=foo"]), None);
}

#[cfg(unix)]
#[test]
fn non_utf8_fails_closed() {
    use rawbridge_cli::cli::OutcomeKind;
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let d = Dir::new("utf8");
    let err = |argv: Vec<OsString>| {
        let e = parse_args_in(&argv, &d.0).unwrap_err();
        assert_eq!(e.kind, OutcomeKind::UserError, "{e:?}");
        assert_eq!(e.exit_code, 1);
        e.stderr
    };

    let bad = OsString::from_vec(b"in\xff.raw".to_vec());
    let msg = err(vec!["msconvert".into(), bad]);
    assert!(
        msg.contains("command-line argument 1 is not valid UTF-8"),
        "{msg}"
    );

    let bad_o = OsString::from_vec(b"out\xfe".to_vec());
    let msg = err(vec![
        "msconvert".into(),
        "in.raw".into(),
        "-o".into(),
        bad_o,
    ]);
    assert!(
        msg.contains("command-line argument 3 is not valid UTF-8"),
        "{msg}"
    );

    std::fs::write(d.0.join("list.txt"), b"in.raw\nbad\xff.raw\n").unwrap();
    let msg = err(vec!["msconvert".into(), "-f".into(), "list.txt".into()]);
    assert!(
        msg.contains("line 2 of filelist \"list.txt\" is not valid UTF-8"),
        "{msg}"
    );

    std::fs::write(d.0.join("bad.cfg"), b"outdir=\xff\n").unwrap();
    let msg = err(vec![
        "msconvert".into(),
        "in.raw".into(),
        "-c".into(),
        "bad.cfg".into(),
    ]);
    assert!(
        msg.contains("configuration file bad.cfg is not valid UTF-8"),
        "{msg}"
    );

    // macOS (APFS) rejects non-UTF-8 file names with EILSEQ, so such an entry cannot exist there.
    if cfg!(not(target_vendor = "apple")) {
        std::fs::write(d.0.join(std::ffi::OsStr::from_bytes(b"z\xff.raw")), "x").unwrap();
        let msg = err(vec!["msconvert".into(), "*.raw".into()]);
        assert!(msg.contains("is not valid UTF-8"), "{msg}");
    }
}

fn parse_err(base: &Path, args: &[&str]) -> String {
    let mut argv = vec![OsString::from("msconvert"), OsString::from("in.raw")];
    argv.extend(args.iter().map(OsString::from));
    match parse_args_in(&argv, base) {
        Ok(_) => panic!("{args:?} parsed"),
        Err(e) => format!("{}{}", e.stdout, e.stderr),
    }
}

/// `--mzPeak` (an msconvert-rs extra): selects the format and `.mzpeak`, counts as a format
/// flag, and matches only its exact name, so pwiz's abbreviation handling is unchanged.
#[test]
fn mzpeak_extra() {
    let d = Dir::new("mzpeak");
    let c = parse(&d.0, &["--mzPeak"]);
    assert_eq!(c.write_config.format, rawbridge_cli::cli::Format::MzPeak);
    assert_eq!(c.extension, ".mzpeak");
    // the archive is never gzipped, so no ".gz"
    assert_eq!(parse(&d.0, &["--mzPeak", "-g"]).extension, ".mzpeak");
    assert!(parse_err(&d.0, &["--mzPeak", "--mzXML"]).contains("Multiple format flags specified."));
    // not an abbreviation target: pwiz's messages are unchanged
    assert!(parse_err(&d.0, &["--mzP"]).contains("unrecognised option '--mzP'"));
    let amb = parse_err(&d.0, &["--mz"]);
    assert!(amb.contains("is ambiguous"), "{amb}");
    assert!(!amb.contains("mzPeak"), "{amb}");
    // .mzpeak is stripped from --outfile only when writing mzPeak
    let c = parse(&d.0, &["--mzPeak", "--outfile", "run.mzpeak"]);
    assert!(rawbridge_cli::cli::output_filename(&c, "in.raw", "x").ends_with("/run.mzpeak"));
    let c = parse(&d.0, &["--outfile", "run.mzpeak"]);
    assert!(rawbridge_cli::cli::output_filename(&c, "in.raw", "x").ends_with("/run.mzpeak.mzML"));
}
