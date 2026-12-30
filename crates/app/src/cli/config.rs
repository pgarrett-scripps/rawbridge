// Ported from ProteoWizard pwiz_tools/commandline/msconvert.cpp at ed8dc8a (Apache-2.0).
// See NOTICE.
//! The parsed msconvert configuration (`struct Config : public Reader::Config` with its
//! `MSDataFile::WriteConfig`) and the console dump `go()` prints (`operator<<(ostream&, Config)`).
//! `Format`, `WriteConfig` and `ReaderConfig` are rawbridge_msdata::io's; the binary encoder config is
//! `rawbridge_msdata::numcodec::Config` (override maps keyed by array accession).

use crate::cli::integer_set::IntegerSet;
use std::fmt::Write as _;

pub use rawbridge_msdata::io::{Format, ReaderConfig, WriteConfig};
pub use rawbridge_msdata::numcodec::Config as BinaryEncoderConfig;
pub use rawbridge_msdata::numcodec::{Compression, Numpress, Precision, Prediction, accession};

/// msconvert's `Config` (msconvert.cpp:54-79).
#[derive(Clone, Debug)]
pub struct Config {
    pub reader: ReaderConfig,
    /// Input files after filemask expansion, then the `--filelist` entries (not expanded).
    pub filenames: Vec<String>,
    /// Spectrum list filters (`--filter`), in order.
    pub filters: Vec<String>,
    /// Chromatogram list filters (`--chromatogramFilter`), in order.
    pub chromatogram_filters: Vec<String>,
    /// `-o`; `-` means write the converted data to stdout.
    pub output_path: String,
    /// `-e`, or the format's default extension (plus `.gz` with `--gzip`).
    pub extension: String,
    /// `--outfile`
    pub output_file: String,
    pub verbose: bool,
    pub write_config: WriteConfig,
    /// `-i`
    pub contact_filename: String,
    pub merge: bool,
    pub run_index_set: IntegerSet,
    pub strip_location_from_source_files: bool,
    pub strip_version_from_software: bool,
    /// `None` is `boost::indeterminate`: let the spectrum list decide.
    pub single_threaded: Option<bool>,
    /// `--threads N` (an extra, not in pwiz): worker threads for reading spectra ahead of the
    /// writer. `None`: `$AJS_CPU` if set, else the available cores.
    pub threads: Option<usize>,
    /// The value written as MS:1001885 "command-line parameters" (msconvert.cpp:1171-1178).
    pub command_line_parameters: String,
    /// Text msconvert printed to stdout while parsing (the configuration file notice), already
    /// emitted by `main` before `run`.
    pub parse_notices: String,
    /// Not in pwiz: the file `--report` writes, which no output may replace.
    pub report_path: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            reader: ReaderConfig::default(),
            filenames: Vec::new(),
            filters: Vec::new(),
            chromatogram_filters: Vec::new(),
            output_path: ".".to_string(),
            extension: String::new(),
            output_file: String::new(),
            verbose: false,
            write_config: WriteConfig::default(),
            contact_filename: String::new(),
            merge: false,
            run_index_set: IntegerSet::new(),
            strip_location_from_source_files: false,
            strip_version_from_software: false,
            single_threaded: None,
            threads: None,
            command_line_parameters: String::new(),
            parse_notices: String::new(),
            report_path: None,
        }
    }
}

impl Config {
    /// The configuration dump `go()` prints first (`operator<<(ostream&, const Config&)`),
    /// with `\n` line ends.
    pub fn dump(&self) -> String {
        let mut s = String::new();
        let _ = writeln!(s, "format: {}", self.write_config);
        let _ = writeln!(s, "outputPath: {}", self.output_path);
        let _ = writeln!(s, "extension: {}", self.extension);
        let _ = writeln!(s, "contactFilename: {}", self.contact_filename);
        let _ = writeln!(s, "runIndexSet: {}", self.run_index_set);
        s.push('\n');
        s.push_str("spectrum list filters:\n  ");
        for f in &self.filters {
            s.push_str(f);
            s.push_str("\n  ");
        }
        s.push('\n');
        s.push_str("chromatogram list filters:\n  ");
        for f in &self.chromatogram_filters {
            s.push_str(f);
            s.push_str("\n  ");
        }
        s.push('\n');
        s.push_str("filenames:\n  ");
        for f in &self.filenames {
            s.push_str(f);
            s.push_str("\n  ");
        }
        s.push('\n');
        s
    }
}
