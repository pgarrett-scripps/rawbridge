// Ported from ProteoWizard pwiz_tools/commandline/msconvert.cpp (go, processFile, main) at
// ed8dc8a (Apache-2.0). See NOTICE.
//! msconvert's driver loop (`go`) around a pluggable conversion [`Engine`], and the console
//! streams (`os_`, `cout`, `cerr`).

use crate::cli::config::Config;
use crate::cli::help;
use crate::cli::parse::{CliOutcome, OutcomeKind};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Line ending for everything printed on the console: platform-native, as a native pwiz build
/// writes it (`\r\n` from the Windows C runtime's text mode, `\n` elsewhere). The oracle is the
/// Windows build, so the contract tests normalise only the line ending when comparing.
/// Converted data written to stdout (`-o -`) goes through [`Console::data_stdout`] and is not
/// translated.
#[cfg(windows)]
pub const CONSOLE_EOL: &str = "\r\n";
/// See the Windows definition.
#[cfg(not(windows))]
pub const CONSOLE_EOL: &str = "\n";

/// The three console streams msconvert writes to. `status` is `os_`: stdout, or stderr when
/// converted data goes to stdout (`-o -`). Text passed in uses `\n`; it is written with
/// [`CONSOLE_EOL`]. `Console` is `Send`, so an engine may move it to a worker thread.
pub struct Console {
    out: Box<dyn Write + Send>,
    err: Box<dyn Write + Send>,
    status_to_stderr: bool,
    /// Copy of everything written to stderr (`--report` warnings; not in pwiz).
    err_tap: Option<SharedBuffer>,
}

impl Console {
    /// The process's stdout and stderr.
    pub fn stdio(status_to_stderr: bool) -> Self {
        Console {
            out: Box::new(io::stdout()),
            err: Box::new(io::stderr()),
            status_to_stderr,
            err_tap: None,
        }
    }

    pub fn new(
        out: Box<dyn Write + Send>,
        err: Box<dyn Write + Send>,
        status_to_stderr: bool,
    ) -> Self {
        Console {
            out,
            err,
            status_to_stderr,
            err_tap: None,
        }
    }

    /// An in-memory console for tests: returns the console and the captured (stdout, stderr).
    pub fn capture(status_to_stderr: bool) -> (Self, SharedBuffer, SharedBuffer) {
        let out = SharedBuffer::default();
        let err = SharedBuffer::default();
        (
            Console::new(
                Box::new(out.clone()),
                Box::new(err.clone()),
                status_to_stderr,
            ),
            out,
            err,
        )
    }

    fn write_text(w: &mut dyn Write, text: &str) {
        let translated = text.replace('\n', CONSOLE_EOL);
        // Console write failures (closed pipe) are ignored, as iostreams do.
        let _ = w.write_all(translated.as_bytes());
        let _ = w.flush();
    }

    /// Copies everything later written to stderr into `tap` as well (`None` stops copying).
    /// Used by the `--report` extra; the console output itself is unchanged.
    pub fn set_stderr_tap(&mut self, tap: Option<SharedBuffer>) {
        self.err_tap = tap;
    }

    fn tap(&mut self, text: &str) {
        if let Some(t) = &mut self.err_tap {
            let _ = t.write_all(text.as_bytes());
        }
    }

    /// `*os_ << text`
    pub fn status(&mut self, text: &str) {
        if self.status_to_stderr {
            self.tap(text);
            Self::write_text(&mut *self.err, text);
        } else {
            Self::write_text(&mut *self.out, text);
        }
    }

    /// `cout << text`
    pub fn stdout(&mut self, text: &str) {
        Self::write_text(&mut *self.out, text);
    }

    /// `cerr << text`
    pub fn stderr(&mut self, text: &str) {
        self.tap(text);
        Self::write_text(&mut *self.err, text);
    }

    /// The untranslated stdout stream for converted data (`-o -`).
    pub fn data_stdout(&mut self) -> &mut (dyn Write + Send) {
        &mut *self.out
    }

    /// Whether status lines go to stderr.
    pub fn status_to_stderr(&self) -> bool {
        self.status_to_stderr
    }
}

/// A cloneable in-memory `Write` target.
#[derive(Clone, Default, Debug)]
pub struct SharedBuffer(Arc<Mutex<Vec<u8>>>);

impl SharedBuffer {
    pub fn bytes(&self) -> Vec<u8> {
        self.0.lock().expect("buffer lock").clone()
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().expect("buffer lock")).into_owned()
    }
}

impl Write for SharedBuffer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().expect("buffer lock").extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// How a conversion failed, by the C++ exception type msconvert would have seen.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ConvertError {
    /// `pwiz::util::user_error` (bad filter name, no run matches `--runIndexSet`, output path
    /// equals input path, ...): msconvert prints the message to stderr and exits 1 at once,
    /// without converting the remaining files.
    User(String),
    /// Any other `std::exception` out of `processFile` (unreadable file, failed runs): the file
    /// counts as failed; msconvert prints the message and `Error processing file <name>` to the
    /// status stream and continues with the next file.
    Failed(String),
    /// A `std::exception` that escapes `go()` itself: message plus the "Please report" block
    /// on stderr, exit 1.
    Fatal(String),
}

/// The conversion engine (wired in S1). It sees the parsed [`Config`] and writes its own status
/// lines through the [`Console`], exactly as `processFile` and `mergeFiles` do.
pub trait Engine {
    /// `processFile(filename, config, readers, args)` after its first line: read the input,
    /// apply `--runIndexSet` to the file's runs (no match: `User("[msconvert] No runs
    /// correspond to the specified indices")`), then per run: contact info, spectrum and
    /// chromatogram filters, `calculating source file checksums`, MS:1001885 with
    /// [`Config::command_line_parameters`] on the first processing method of the first data
    /// processing, worker threads per [`use_worker_threads`], `\nwriting output file: <path>`
    /// (see [`crate::cli::output_filename`]; if [`crate::cli::output_is_input`] then
    /// `User("[msconvert] Output filepath is the same as input filepath")`), strip options,
    /// write. Per-run errors go to stderr as `Error writing run <n>:\n<what>`; afterwards it
    /// prints `\n` to the status stream and, if runs failed, returns
    /// `Failed("Conversion failed for <k> runs in <file name>.")`.
    ///
    /// `run` has already printed `processing file: <input>`. `written` has the files this command
    /// has written so far; the engine adds its own, and replaces neither those nor an input
    /// ([`crate::cli::output_replaces`]; not in pwiz).
    fn convert_file(
        &self,
        input: &str,
        config: &Config,
        written: &mut Vec<PathBuf>,
        console: &mut Console,
    ) -> Result<(), ConvertError>;

    /// `mergeFiles(filenames, config, readers)`:
    /// 1. For each input: status `processing file: <input>`, read all its runs; a read error
    ///    prints `Error reading file <input>:\n<what>` to stderr and counts one failed file.
    /// 2. `--runIndexSet` indexes the runs of all inputs concatenated in input order; no match
    ///    is `User("[msconvert] No runs correspond to the specified indices")`.
    /// 3. Merge, contact info, filters, `calculating source file checksums`, then
    ///    `\nwriting output file: <output_filename(config, "merged-spectra", run id)>`, strip
    ///    options, write. This happens even when every read failed (an empty merged file).
    ///    Unlike `processFile`, merge writes no MS:1001885. pwiz does not check output == input;
    ///    here no input is replaced ([`crate::cli::output_replaces`]).
    ///    Worker threads per [`use_worker_threads_for_merge`].
    /// 4. Return `Ok(failed reads)`.
    ///
    /// If step 3 throws, return `Failed(what)`: `run` prints `Error merging files: <what>` to
    /// stderr and exits with the number of inputs (no report block), as pwiz does.
    fn merge_files(
        &self,
        inputs: &[String],
        config: &Config,
        console: &mut Console,
    ) -> Result<usize, ConvertError>;
}

/// Whether `processFile` lets the writer use worker threads for a run: `--singleThreaded` if
/// given, else the outermost spectrum list wrapper decides (`Some(benefits)` from
/// `SpectrumListWrapper::benefitsFromWorkerThreads`; `None` if the list is not a wrapper, in
/// which case indeterminate counts as false, i.e. threads are used).
pub fn use_worker_threads(config: &Config, wrapper_benefits_from_threads: Option<bool>) -> bool {
    let single = match (config.single_threaded, wrapper_benefits_from_threads) {
        (Some(s), _) => s,
        (None, Some(benefits)) => !benefits,
        (None, None) => false,
    };
    !single
}

/// Whether `mergeFiles` uses worker threads. pwiz computes the wrapper's answer into a copy but
/// then reads the original `config.singleThreaded` (msconvert.cpp:982), so only an explicit
/// `--singleThreaded=1` disables threads. Mirrored pwiz bug; it changes speed, not output.
pub fn use_worker_threads_for_merge(config: &Config) -> bool {
    !config.single_threaded.unwrap_or(false)
}

/// Placeholder engine for S0: every file fails with `conversion engine not wired (S1)`.
pub struct UnwiredEngine;

const UNWIRED: &str = "conversion engine not wired (S1)";

impl Engine for UnwiredEngine {
    fn convert_file(
        &self,
        _: &str,
        _: &Config,
        _: &mut Vec<PathBuf>,
        _: &mut Console,
    ) -> Result<(), ConvertError> {
        Err(ConvertError::Failed(UNWIRED.to_string()))
    }

    fn merge_files(
        &self,
        inputs: &[String],
        _: &Config,
        console: &mut Console,
    ) -> Result<usize, ConvertError> {
        for input in inputs {
            console.status(&format!("processing file: {input}\n"));
            console.stderr(&format!("Error reading file {input}:\n{UNWIRED}\n"));
        }
        Ok(inputs.len())
    }
}

fn fatal(console: &mut Console, message: &str) -> i32 {
    console.stderr(&format!("{message}\n{}", help::REPORT_BLOCK));
    1
}

/// The exit code for a failed-file count: pwiz returns the count and the OS keeps only its low
/// 8 bits (256 failures would exit 0), so the clone clamps it to 255.
fn exit_code(failed: usize) -> i32 {
    failed.min(255) as i32
}

/// `go(config, args)`: prints the configuration, creates the output directory and converts
/// each file (or merges them). Returns the exit code: the number of failed files (at most 255),
/// or 1 after a user error or an unexpected error.
pub fn run(config: &Config, engine: &dyn Engine) -> i32 {
    let mut console = Console::stdio(config.output_path == "-");
    run_with_console(config, engine, &mut console)
}

/// [`run`] with explicit console streams.
pub fn run_with_console(config: &Config, engine: &dyn Engine, console: &mut Console) -> i32 {
    console.status(&config.dump());

    if config.output_path.is_empty() {
        // boost::filesystem rejects an empty path (oracle case outdir_empty).
        return fatal(
            console,
            "boost::filesystem::create_directories: Invalid argument [generic:22]",
        );
    }
    if config.output_path != "-"
        && !Path::new(&config.output_path).exists()
        && let Err(e) = std::fs::create_dir_all(&config.output_path)
    {
        return fatal(
            console,
            &format!(
                "boost::filesystem::create_directories: {e}: \"{}\"",
                config.output_path
            ),
        );
    }

    if !config.merge
        && config.output_path != "-"
        && !config.output_file.is_empty()
        && config.filenames.len() > 1
    {
        // not in pwiz, which writes every input to that file and keeps the last
        console.stderr(&format!(
            "[msconvert] --outfile {} is one name for {} inputs, and each would replace the one before; nothing was converted. Convert them one by one, or use --merge.\n",
            config.output_file,
            config.filenames.len()
        ));
        return 1;
    }

    if config.merge {
        return match engine.merge_files(&config.filenames, config, console) {
            Ok(failed) => exit_code(failed),
            Err(ConvertError::User(m)) => {
                console.stderr(&format!("{m}\n"));
                1
            }
            Err(ConvertError::Failed(m)) => {
                console.stderr(&format!("Error merging files: {m}\n"));
                exit_code(config.filenames.len())
            }
            Err(ConvertError::Fatal(m)) => fatal(console, &m),
        };
    }

    // pwiz prints a warning here when running on Wine with several files; this build never
    // runs on Wine.
    let mut failed = 0usize;
    let mut written = Vec::new();
    for filename in &config.filenames {
        console.status(&format!("processing file: {filename}\n"));
        match engine.convert_file(filename, config, &mut written, console) {
            Ok(()) => {}
            Err(ConvertError::User(m)) => {
                console.stderr(&format!("{m}\n"));
                return 1;
            }
            Err(ConvertError::Failed(m)) => {
                failed += 1;
                console.status(&format!("{m}\n"));
                console.status(&format!("Error processing file {filename}\n\n"));
            }
            Err(ConvertError::Fatal(m)) => return fatal(console, &m),
        }
    }
    exit_code(failed)
}

/// Writes an early-exit outcome the way msconvert's `main` does. For help output the empty
/// stderr line is written first: with both streams on one terminal or pipe, the reference
/// shows it before the (buffered) stdout text.
pub fn emit_outcome(outcome: &CliOutcome, console: &mut Console) {
    if outcome.kind == OutcomeKind::Help {
        console.stderr(&outcome.stderr);
        console.stdout(&outcome.stdout);
    } else {
        console.stdout(&outcome.stdout);
        console.stderr(&outcome.stderr);
    }
}
