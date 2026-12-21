// Ported from ProteoWizard pwiz_tools/commandline/msconvert.cpp at ed8dc8a (Apache-2.0). See NOTICE.
//! `parseCommandLine` (msconvert.cpp:215-825) and the argv handling of `main`
//! (msconvert.cpp:1153-1211).

use crate::cli::config::{Compression, Config, Format, Numpress, Precision, Prediction, accession};
use crate::cli::help;
use crate::cli::integer_set::IntegerSet;
use crate::cli::options::{NUMPRESS_LINEAR_DEFAULT_TOLERANCE, NUMPRESS_SLOF_DEFAULT_TOLERANCE};
use crate::cli::pathmask::expand_pathmask;
use crate::cli::po::{self, Source, Value, VariablesMap};
use std::ffi::OsString;
use std::path::Path;

/// Why `parse_args` did not produce a runnable [`Config`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutcomeKind {
    /// `--help`, `--help-filter`, `--show-examples`, `--doc`: text on stdout, an empty line on
    /// stderr (`usage_exception("")`), exit 0.
    Help,
    /// No arguments: the short usage on stderr, exit 0.
    Usage,
    /// A `boost::program_options::error`: `Invalid command-line: <what>` on stderr, exit 1.
    InvalidCommandLine,
    /// A `pwiz::util::user_error`: the message on stderr, exit 1.
    UserError,
    /// Any other `std::exception` escaping `main`'s try block: the message and the
    /// "Please report this error" block on stderr, exit 1.
    InternalError,
}

/// A fully rendered early exit. Text uses `\n` line ends; [`crate::cli::Console`] applies the
/// console line ending when writing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CliOutcome {
    pub kind: OutcomeKind,
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
}

impl CliOutcome {
    fn invalid(e: po::PoError, stdout: String) -> Self {
        CliOutcome {
            kind: OutcomeKind::InvalidCommandLine,
            stdout,
            stderr: format!("Invalid command-line: {}\n", e.message),
            exit_code: 1,
        }
    }

    /// A `user_error` caught in `main`.
    pub fn user_error(message: &str, stdout: String) -> Self {
        CliOutcome {
            kind: OutcomeKind::UserError,
            stdout,
            stderr: format!("{message}\n"),
            exit_code: 1,
        }
    }

    /// A non-user `std::exception` caught in `main`.
    pub fn internal_error(message: &str, stdout: String) -> Self {
        CliOutcome {
            kind: OutcomeKind::InternalError,
            stdout,
            stderr: format!("{message}\n{}", help::REPORT_BLOCK),
            exit_code: 1,
        }
    }
}

/// Values of the option variables after `po::notify` (msconvert.cpp:232-275 locals plus the
/// `Config` fields bound directly).
struct Bound<'a> {
    vm: &'a VariablesMap,
}

impl Bound<'_> {
    fn flag(&self, name: &str) -> bool {
        matches!(self.vm.get(name), Some(Value::Bool(true)))
    }
    fn bool_or(&self, name: &str, init: bool) -> bool {
        match self.vm.get(name) {
            Some(Value::Bool(b)) => *b,
            _ => init,
        }
    }
    fn string(&self, name: &str) -> Option<String> {
        match self.vm.get(name) {
            Some(Value::Str(s)) => Some(s.clone()),
            _ => None,
        }
    }
    fn int(&self, name: &str, init: i32) -> i32 {
        match self.vm.get(name) {
            Some(Value::Int(i)) => *i,
            _ => init,
        }
    }
    fn double(&self, name: &str, init: f64) -> f64 {
        match self.vm.get(name) {
            Some(Value::Double(d)) => *d,
            _ => init,
        }
    }
    fn strings(&self, name: &str) -> Vec<String> {
        match self.vm.get(name) {
            Some(Value::StrVec(v)) => v.clone(),
            _ => Vec::new(),
        }
    }
    fn tribool(&self, name: &str) -> Option<bool> {
        match self.vm.get(name) {
            Some(Value::Tribool(t)) => *t,
            _ => None,
        }
    }
}

/// `po::notify`: copies every stored value into the variables `parseCommandLine` bound.
fn notify(vm: &VariablesMap, config: &mut Config) {
    let b = Bound { vm };
    if let Some(s) = b.string("outdir") {
        config.output_path = s;
    }
    if let Some(s) = b.string("outfile") {
        config.output_file = s;
    }
    if let Some(s) = b.string("ext") {
        config.extension = s;
    }
    if let Some(s) = b.string("contactInfo") {
        config.contact_filename = s;
    }
    config.verbose = b.bool_or("verbose", config.verbose);
    config.write_config.mzmlb_compression_level = b.int(
        "mzMLbCompressionLevel",
        config.write_config.mzmlb_compression_level,
    );
    if vm.contains("filter") {
        config.filters = b.strings("filter");
    }
    if vm.contains("chromatogramFilter") {
        config.chromatogram_filters = b.strings("chromatogramFilter");
    }
    config.merge = b.bool_or("merge", config.merge);
    let r = &mut config.reader;
    r.sim_as_spectra = b.bool_or("simAsSpectra", r.sim_as_spectra);
    r.srm_as_spectra = b.bool_or("srmAsSpectra", r.srm_as_spectra);
    r.combine_ion_mobility_spectra =
        b.bool_or("combineIonMobilitySpectra", r.combine_ion_mobility_spectra);
    r.dda_processing = b.bool_or("ddaProcessing", r.dda_processing);
    r.ignore_calibration_scans = b.bool_or("ignoreCalibrationScans", r.ignore_calibration_scans);
    r.accept_zero_length_spectra =
        b.bool_or("acceptZeroLengthSpectra", r.accept_zero_length_spectra);
    r.ignore_zero_intensity_points =
        b.bool_or("ignoreMissingZeroSamples", r.ignore_zero_intensity_points);
    // Bound to unknownInstrumentIsError with inverse meaning; parseCommandLine negates it once,
    // after the first notify only (msconvert.cpp:508).
    r.unknown_instrument_is_error = b.bool_or(
        "ignoreUnknownInstrumentError",
        r.unknown_instrument_is_error,
    );
    config.strip_location_from_source_files = b.bool_or(
        "stripLocationFromSourceFiles",
        config.strip_location_from_source_files,
    );
    config.strip_version_from_software = b.bool_or(
        "stripVersionFromSoftware",
        config.strip_version_from_software,
    );
    if vm.contains("singleThreaded") {
        config.single_threaded = b.tribool("singleThreaded");
    }
    config.write_config.continue_on_error =
        b.bool_or("continueOnError", config.write_config.continue_on_error);
}

/// Rebuilds the MS:1001885 "command-line parameters" value (msconvert.cpp:1171-1178).
pub fn command_line_parameters(args: &[String]) -> String {
    args.iter()
        .map(|a| {
            if a.contains([' ', '\t', ',', ';', '=', '&']) {
                format!("\"{a}\"")
            } else {
                a.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Reads a `--filelist` file the way msconvert's `getlinePortable` loop does: every line
/// (including empty ones) with one trailing run of `\r` removed; a final line without a
/// newline counts; a missing file adds nothing. A line that is not UTF-8 is an error (fail
/// closed instead of guessing a file name).
fn read_filelist(path: &str, base: &Path) -> Result<Vec<String>, String> {
    let Ok(bytes) = std::fs::read(base.join(path)) else {
        return Ok(Vec::new());
    };
    let mut lines: Vec<&[u8]> = bytes.split(|b| *b == b'\n').collect();
    if lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines
        .into_iter()
        .enumerate()
        .map(|(i, l)| {
            std::str::from_utf8(l)
                .map(|t| t.trim_end_matches('\r').to_string())
                .map_err(|_| {
                    format!(
                        "[msconvert] line {} of filelist \"{path}\" is not valid UTF-8: {}",
                        i + 1,
                        String::from_utf8_lossy(l)
                    )
                })
        })
        .collect()
}

/// Converts argv to strings; a non-UTF-8 argument is a user error naming it.
/// Removes the `--threads N` / `--threads=N` extra (not a pwiz option) from `argv` before
/// pwiz's own parsing, so it never reaches option matching, the configuration file or the
/// "command-line parameters" written to the output. The last one given wins.
fn take_threads(argv: &[OsString]) -> Result<(Vec<OsString>, Option<usize>), CliOutcome> {
    let bad = |v: &str| {
        CliOutcome::user_error(
            &format!("[msconvert] --threads expects a positive integer, not \"{v}\""),
            String::new(),
        )
    };
    let parse = |v: &str| match v.trim().parse::<usize>() {
        Ok(n) if n > 0 => Ok(n),
        _ => Err(bad(v)),
    };
    let mut kept = Vec::with_capacity(argv.len());
    let mut threads = None;
    let mut it = argv.iter().enumerate();
    while let Some((i, a)) = it.next() {
        let s = a.to_str();
        if i > 0 && s == Some("--threads") {
            let v = it.next().map(|(_, v)| v.to_string_lossy().into_owned());
            threads = Some(parse(v.as_deref().unwrap_or(""))?);
        } else if let Some(v) = s
            .filter(|_| i > 0)
            .and_then(|s| s.strip_prefix("--threads="))
        {
            threads = Some(parse(v)?);
        } else {
            kept.push(a.clone());
        }
    }
    Ok((kept, threads))
}

fn utf8_args(argv: &[OsString]) -> Result<Vec<String>, CliOutcome> {
    argv.iter()
        .enumerate()
        .skip(1)
        .map(|(i, a)| {
            a.to_str().map(str::to_string).ok_or_else(|| {
                CliOutcome::user_error(
                    &format!(
                        "[msconvert] command-line argument {i} is not valid UTF-8: {}",
                        a.to_string_lossy()
                    ),
                    String::new(),
                )
            })
        })
        .collect()
}

/// `parseCommandLine` plus the parts of `main` before `go()`. `argv[0]` is the program name.
///
/// On success the returned [`Config`] is ready for [`crate::cli::run()`]; text msconvert printed to
/// stdout while parsing (the configuration file notice) is in `Config::parse_notices`.
/// Relative filemasks, `--filelist` and `-c` paths are resolved against the current directory.
///
/// Fails closed on text that is not UTF-8 (arguments, configuration file, filelist lines,
/// directory entries a filemask would match): a user error naming the item.
pub fn parse_args(argv: &[OsString]) -> Result<Config, CliOutcome> {
    parse_args_in(argv, Path::new(""))
}

/// [`parse_args`] with relative input paths resolved against `base` instead of the current
/// directory. File names in the returned [`Config`] are as given (not prefixed with `base`).
pub fn parse_args_in(argv: &[OsString], base: &Path) -> Result<Config, CliOutcome> {
    let (argv, threads) = take_threads(argv)?;
    let argv = &argv[..];
    let args = utf8_args(argv)?;
    let argc = argv.len();
    let mut config = Config {
        threads,
        ..Config::default()
    };

    let parsed =
        po::parse_command_line(&args).map_err(|e| CliOutcome::invalid(e, String::new()))?;
    let mut vm = VariablesMap::default();
    vm.store(&parsed, Source::CommandLine)
        .map_err(|e| CliOutcome::invalid(e, String::new()))?;
    notify(&vm, &mut config);
    let b = Bound { vm: &vm };

    config.reader.unknown_instrument_is_error = !config.reader.unknown_instrument_is_error;

    let write_doc = b.flag("doc");
    let mut detailed_help = b.flag("help");
    let mut show_examples = b.flag("show-examples");
    let help_for_filter = b.string("help-filter").unwrap_or_default();
    if write_doc {
        detailed_help = true;
        show_examples = true;
    }

    let run_index_set = b.string("runIndexSet").unwrap_or_default();
    if !run_index_set.is_empty() {
        let mut set = IntegerSet::new();
        set.parse(&run_index_set)
            .map_err(|e| CliOutcome::internal_error(&e, String::new()))?;
        config.run_index_set = set;
    }

    let usage = if !help_for_filter.is_empty() {
        format!("{}{}\n", help::HEADER, help::filter_usage(&help_for_filter))
    } else if show_examples && !write_doc {
        help::EXAMPLES.to_string()
    } else if write_doc {
        help::DOC.to_string()
    } else if detailed_help {
        help::detailed()
    } else {
        help::BRIEF.to_string()
    };

    if argc <= 1 {
        return Err(CliOutcome {
            kind: OutcomeKind::Usage,
            stdout: String::new(),
            stderr: format!("{usage}\n"),
            exit_code: 0,
        });
    }
    if detailed_help || !help_for_filter.is_empty() || show_examples {
        return Err(CliOutcome {
            kind: OutcomeKind::Help,
            stdout: usage,
            stderr: "\n".to_string(),
            exit_code: 0,
        });
    }

    // Configuration file: command-line values win; read after the help checks.
    let mut notices = String::new();
    if let Some(config_filename) = b.string("config").filter(|s| !s.is_empty()) {
        match std::fs::read(base.join(&config_filename)) {
            Ok(bytes) => {
                notices.push_str(&format!("Reading configuration file {config_filename}\n\n"));
                let Ok(text) = String::from_utf8(bytes) else {
                    return Err(CliOutcome::user_error(
                        &format!(
                            "[msconvert] configuration file {config_filename} is not valid UTF-8"
                        ),
                        notices,
                    ));
                };
                let file_opts = po::parse_config_file(&text)
                    .map_err(|e| CliOutcome::invalid(e, notices.clone()))?;
                vm.store(&file_opts, Source::ConfigFile)
                    .map_err(|e| CliOutcome::invalid(e, notices.clone()))?;
                // The second notify rewrites every bound variable, including the inverse-meaning
                // ignoreUnknownInstrumentError, which is not negated again (pwiz behaviour).
                notify(&vm, &mut config);
            }
            Err(_) => {
                notices.push_str(&format!(
                    "Unable to read configuration file {config_filename}\n\n"
                ));
            }
        }
    }
    let b = Bound { vm: &vm };

    // Filemasks from the command line.
    if vm.contains("args") {
        let mut filenames = Vec::new();
        for filename in b.strings("args") {
            if is_http(&filename) {
                filenames.push(filename);
            } else {
                let matches = expand_pathmask(&filename, base)
                    .map_err(|e| CliOutcome::user_error(&e, notices.clone()))?;
                if matches.is_empty() {
                    return Err(CliOutcome::user_error(
                        &format!("[msconvert] no files found matching \"{filename}\""),
                        notices,
                    ));
                }
                filenames.extend(matches);
            }
        }
        config.filenames = filenames;
    }

    if let Some(filelist) = b.string("filelist").filter(|s| !s.is_empty()) {
        let listed = read_filelist(&filelist, base)
            .map_err(|e| CliOutcome::user_error(&e, notices.clone()))?;
        config.filenames.extend(listed);
    }

    if config.filenames.is_empty() {
        return Err(CliOutcome::user_error(
            "[msconvert] No files specified.",
            notices,
        ));
    }

    let format_text = b.flag("text");
    let format_mzml = b.flag("mzML");
    let format_mzxml = b.flag("mzXML");
    let format_mgf = b.flag("mgf");
    let format_ms1 = b.flag("ms1");
    let format_cms1 = b.flag("cms1");
    let format_ms2 = b.flag("ms2");
    let format_cms2 = b.flag("cms2");
    let format_mz5 = b.flag("mz5");
    let format_mzmlb = b.flag("mzMLb");
    // msconvert-rs extra (experimental, not in pwiz)
    let format_mzpeak = b.flag("mzPeak");
    // MS1 and CMS1 are not counted (msconvert.cpp:623).
    let count = [
        format_text,
        format_mzml,
        format_mzxml,
        format_mgf,
        format_ms2,
        format_cms2,
        format_mz5,
        format_mzmlb,
        format_mzpeak,
    ]
    .iter()
    .filter(|f| **f)
    .count();
    if count > 1 {
        return Err(CliOutcome::user_error(
            "[msconvert] Multiple format flags specified.",
            notices,
        ));
    }
    let wc = &mut config.write_config;
    for (set, format) in [
        (format_text, Format::Text),
        (format_mzml, Format::MzML),
        (format_mzxml, Format::MzXML),
        (format_mgf, Format::Mgf),
        (format_ms1, Format::Ms1),
        (format_cms1, Format::Cms1),
        (format_ms2, Format::Ms2),
        (format_cms2, Format::Cms2),
        (format_mz5, Format::Mz5),
        (format_mzmlb, Format::MzMLb),
        (format_mzpeak, Format::MzPeak),
    ] {
        if set {
            wc.format = format;
        }
    }

    let gzip = b.flag("gzip");
    wc.gzipped = gzip;

    if config.extension.is_empty() {
        config.extension = match wc.format {
            Format::Text => ".txt",
            Format::MzML => ".mzML",
            Format::MzXML => ".mzXML",
            Format::Mgf => ".mgf",
            Format::Ms1 => ".ms1",
            Format::Cms1 => ".cms1",
            Format::Ms2 => ".ms2",
            Format::Cms2 => ".cms2",
            Format::MzMLb => ".mzMLb",
            Format::Mz5 => ".mz5",
            Format::MzPeak => ".mzpeak",
        }
        .to_string();
        // mzPeak (an extra) is never gzipped, so it does not get pwiz's ".gz"
        if wc.gzipped && wc.format != Format::MzPeak {
            config.extension.push_str(".gz");
        }
    }

    let bde = &mut wc.binary_encoder;

    // prediction flags
    if b.flag("intenDelta") {
        bde.prediction_overrides
            .insert(accession::INTENSITY_ARRAY.into(), Prediction::Delta);
    }
    if b.flag("mzDelta") {
        bde.prediction_overrides
            .insert(accession::M_Z_ARRAY.into(), Prediction::Delta);
        bde.prediction_overrides
            .insert(accession::TIME_ARRAY.into(), Prediction::Delta);
    }
    if b.flag("intenLinear") {
        bde.prediction_overrides
            .insert(accession::INTENSITY_ARRAY.into(), Prediction::Linear);
    }
    if b.flag("mzLinear") {
        bde.prediction_overrides
            .insert(accession::M_Z_ARRAY.into(), Prediction::Linear);
        bde.prediction_overrides
            .insert(accession::TIME_ARRAY.into(), Prediction::Linear);
    }

    // precision defaults
    let defaults = rawbridge_msdata::numcodec::Config::msconvert_defaults();
    bde.precision = defaults.precision;
    bde.precision_overrides.extend(defaults.precision_overrides);

    let precision_32 = b.flag("32");
    let precision_64 = b.flag("64");
    let mz_precision_32 = b.flag("mz32");
    let mz_precision_64 = b.flag("mz64");
    let intensity_precision_32 = b.flag("inten32");
    let intensity_precision_64 = b.flag("inten64");
    if (precision_32 && precision_64)
        || (mz_precision_32 && mz_precision_64)
        || (intensity_precision_32 && intensity_precision_64)
    {
        return Err(CliOutcome::user_error(
            "[msconvert] Incompatible precision flags.",
            notices,
        ));
    }
    let all = if precision_32 {
        Some(Precision::Bits32)
    } else if precision_64 {
        Some(Precision::Bits64)
    } else {
        None
    };
    if let Some(p) = all {
        bde.precision = p;
        bde.precision_overrides
            .insert(accession::M_Z_ARRAY.into(), p);
        bde.precision_overrides
            .insert(accession::INTENSITY_ARRAY.into(), p);
    }
    if mz_precision_32 {
        bde.precision_overrides
            .insert(accession::M_Z_ARRAY.into(), Precision::Bits32);
    }
    if mz_precision_64 {
        bde.precision_overrides
            .insert(accession::M_Z_ARRAY.into(), Precision::Bits64);
    }
    if intensity_precision_32 {
        bde.precision_overrides
            .insert(accession::INTENSITY_ARRAY.into(), Precision::Bits32);
    }
    if intensity_precision_64 {
        bde.precision_overrides
            .insert(accession::INTENSITY_ARRAY.into(), Precision::Bits64);
    }

    let mz_truncation = b.int("mzTruncation", 0);
    let intensity_truncation = b.int("intenTruncation", 0);
    if mz_truncation != 0 {
        bde.truncation_overrides
            .insert(accession::M_Z_ARRAY.into(), mz_truncation);
    }
    if intensity_truncation != 0 {
        bde.truncation_overrides
            .insert(accession::INTENSITY_ARRAY.into(), intensity_truncation);
    }

    // other flags
    if b.flag("noindex") {
        wc.indexed = false;
    }
    // `bool zlib = true;` with no po default: compression is on unless --zlib=off.
    if b.bool_or("zlib", true) {
        bde.compression = Compression::Zlib;
    }
    if b.flag("zstd") {
        bde.compression = Compression::Zstd;
    }
    if b.flag("mzShuffleZstd") {
        bde.compression_overrides
            .insert(accession::M_Z_ARRAY.into(), Compression::ByteShuffleZstd);
        bde.compression_overrides
            .insert(accession::TIME_ARRAY.into(), Compression::ByteShuffleZstd);
    }
    if b.flag("dictZstd") {
        bde.compression_overrides
            .insert(accession::M_Z_ARRAY.into(), Compression::DictZstd);
        bde.compression_overrides
            .insert(accession::TIME_ARRAY.into(), Compression::ByteShuffleZstd);
        for t in [
            accession::ION_MOBILITY_ARRAY,
            accession::RAW_ION_MOBILITY_DRIFT_TIME_ARRAY,
            accession::MEAN_INVERSE_REDUCED_ION_MOBILITY_ARRAY,
            accession::MEAN_ION_MOBILITY_DRIFT_TIME_ARRAY,
            accession::DECONVOLUTED_ION_MOBILITY_DRIFT_TIME_ARRAY,
        ] {
            bde.compression_overrides
                .insert(t.to_string(), Compression::DictZstd);
        }
    }

    wc.mzmlb_chunk_size = b.int("mzMLbChunkSize", 0);

    let ms_numpress_all = b.flag("numpressAll");
    let ms_numpress_pic = b.flag("numpressPic");
    let ms_numpress_slof = b.double("numpressSlof", -1.0);
    let ms_numpress_linear = b.double("numpressLinear", -1.0);
    let ms_numpress_linear_abs_tolerance = b.double("numpressLinearAbsTol", -1.0);
    let bde = &mut config.write_config.binary_encoder;

    if ms_numpress_slof >= 0.0 && ms_numpress_pic {
        return Err(CliOutcome::user_error(
            "[msconvert] Incompatible compression flags 'numpressPic' and 'numpressSlof'.",
            notices,
        ));
    }
    if ms_numpress_all && ms_numpress_pic {
        return Err(CliOutcome::user_error(
            "[msconvert] Incompatible compression flags 'numpressPic' and 'numpressAll'.",
            notices,
        ));
    }
    if ms_numpress_all {
        bde.numpress_overrides
            .insert(accession::M_Z_ARRAY.into(), Numpress::Linear);
        bde.numpress_overrides
            .insert(accession::TIME_ARRAY.into(), Numpress::Linear);
        bde.numpress_overrides
            .insert(accession::INTENSITY_ARRAY.into(), Numpress::Slof);
        bde.numpress_linear_error_tolerance = NUMPRESS_LINEAR_DEFAULT_TOLERANCE;
        bde.numpress_slof_error_tolerance = NUMPRESS_SLOF_DEFAULT_TOLERANCE;
    }
    if ms_numpress_pic {
        bde.numpress_overrides
            .insert(accession::INTENSITY_ARRAY.into(), Numpress::Pic);
    }
    if ms_numpress_slof >= 0.0 {
        bde.numpress_overrides
            .insert(accession::INTENSITY_ARRAY.into(), Numpress::Slof);
        bde.numpress_slof_error_tolerance = ms_numpress_slof;
    }
    if ms_numpress_linear >= 0.0 {
        bde.numpress_overrides
            .insert(accession::M_Z_ARRAY.into(), Numpress::Linear);
        bde.numpress_overrides
            .insert(accession::TIME_ARRAY.into(), Numpress::Linear);
        bde.numpress_linear_error_tolerance = ms_numpress_linear;
    }
    if ms_numpress_linear_abs_tolerance >= 0.0 {
        bde.numpress_overrides
            .insert(accession::M_Z_ARRAY.into(), Numpress::Linear);
        bde.numpress_overrides
            .insert(accession::TIME_ARRAY.into(), Numpress::Linear);
        bde.numpress_linear_abs_mass_acc = ms_numpress_linear_abs_tolerance;
        bde.numpress_linear_error_tolerance = 0.0;
    }

    config.command_line_parameters = command_line_parameters(&args);
    config.parse_notices = notices;
    Ok(config)
}

/// `pwiz::util::isHTTP`
pub fn is_http(s: &str) -> bool {
    let lower = s.get(..6).unwrap_or(s).to_ascii_lowercase();
    lower.starts_with("http:") || lower.starts_with("https:")
}
