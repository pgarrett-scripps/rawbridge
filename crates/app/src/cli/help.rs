// Text ported from ProteoWizard pwiz_tools/commandline/msconvert.cpp,
// pwiz/analysis/spectrum_processing/SpectrumListFactory.cpp and
// pwiz/analysis/chromatogram_processing/ChromatogramListFactory.cpp at ed8dc8a (Apache-2.0).
// See NOTICE.
//! Help and usage texts, byte-for-byte as the reference build prints them (with `\n` line ends;
//! the console applies the line ending).
//!
//! The option table and filter sections are laid out by boost's `options_description` printer
//! and pwiz's word wrap at the console width. The reference build ran without a console, so
//! the width is the 80-column default; the texts are the oracle's output captured by
//! `tests/oracle/capture.sh` and normalised by `tests/oracle/gen_help.py`.

#[path = "help/filter_usage.rs"]
mod filter_usage;

pub use filter_usage::SPECTRUM_FILTER_USAGE;

/// The usage header `parseCommandLine` starts every help text with (MSVC build: no vendor note).
pub const HEADER: &str = "Usage: msconvert [options] [filemasks]\nConvert mass spec data file formats.\n\nReturn value: # of failed files.\n\n";

/// `msconvert --help`: options plus detailed spectrum and chromatogram filter help, footer and
/// version lines.
pub const DETAILED: &str = include_str!("help/detailed.txt");

/// Help lines for msconvert-rs extras (not in pwiz). `--help` inserts them after the mzMLb
/// options; every other help text is pwiz's, unchanged.
pub const EXTRAS: &str = "  --mzPeak                           : write mzPeak format (EXPERIMENTAL, not in \n                                     pwiz; mzPeak spec 0.9 Draft 6)\n";

/// The option line after which [`EXTRAS`] go.
const EXTRAS_AFTER: &str =
    "  --mzMLbCompressionLevel arg (=4)   : mzMLb GZIP compression level (0-9)\n";

/// `msconvert --help`: [`DETAILED`] with the [`EXTRAS`] lines.
pub fn detailed() -> String {
    match DETAILED.find(EXTRAS_AFTER) {
        Some(p) => {
            let at = p + EXTRAS_AFTER.len();
            format!("{}{EXTRAS}{}", &DETAILED[..at], &DETAILED[at..])
        }
        None => DETAILED.to_string(),
    }
}

/// The usage printed to stderr when msconvert runs without arguments (one line per filter).
pub const BRIEF: &str = include_str!("help/brief.txt");

/// `msconvert --show-examples`
pub const EXAMPLES: &str = include_str!("help/examples.txt");

/// `msconvert --doc`: unwrapped options and filters, examples, no version lines.
pub const DOC: &str = include_str!("help/doc.txt");

/// The release line pair the reference build prints.
pub const VERSION_LINES: &str =
    "ProteoWizard release: 3.0.26121 (ed8dc8a)\nBuild date: May  1 2026 15:05:59\n";

/// What `main` prints after an unexpected exception (msconvert.cpp:1204-1208).
pub const REPORT_BLOCK: &str = "Please report this error to support@proteowizard.org.\nAttach the command output and this version information in your report:\n\nProteoWizard release: 3.0.26121 (ed8dc8a)\nBuild date: May  1 2026 15:05:59\n";

/// `SpectrumListFactory::usage(const string& detailedHelpForFilter)`
pub fn filter_usage(name: &str) -> String {
    if let Some((cmd, usage, details)) = SPECTRUM_FILTER_USAGE.iter().find(|(c, _, _)| *c == name) {
        return format!("{cmd} {usage}\n{details}\n");
    }
    let mut s = format!("Invalid filter name: {name}\n\nSupported filters are:\n");
    for (cmd, _, _) in SPECTRUM_FILTER_USAGE {
        s.push_str(cmd);
        s.push('\n');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_share_the_header_and_version() {
        assert!(DETAILED.starts_with(HEADER));
        assert!(BRIEF.starts_with(HEADER));
        assert!(EXAMPLES.starts_with(HEADER));
        assert!(DOC.starts_with(HEADER));
        assert!(DETAILED.ends_with(VERSION_LINES));
        assert!(BRIEF.ends_with(VERSION_LINES));
        assert!(!DOC.contains("ProteoWizard release"));
    }

    #[test]
    fn detailed_help_lists_the_extras_once() {
        let d = detailed();
        assert_eq!(d.matches("--mzPeak").count(), 1);
        assert_eq!(d.replacen(EXTRAS, "", 1), DETAILED);
    }
}
