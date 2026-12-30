// Ported from ProteoWizard pwiz_tools/commandline/msconvert.cpp (processFile, mergeFiles),
// pwiz/data/msdata/Reader.cpp (ReaderList::read), pwiz/utility/misc/Filesystem.cpp
// (read_file_header) and pwiz/analysis/spectrum_processing/SpectrumListFactory.cpp
// (wrap(msd, vector)) at ed8dc8a (Apache-2.0). See NOTICE.

//! msconvert conversion driver.
//!
//! [`Converter`] holds the reader registry (pwiz identification order), the writer registry and
//! the filter factory, and implements [`crate::cli::Engine`]: `processFile` per input
//! ([`Converter::process_file`]) and `mergeFiles` ([`Converter::merge`]).
//!
//! | pwiz | here |
//! | --- | --- |
//! | `processFile` (msconvert.cpp:1009-1105) | [`Converter::process_file`] |
//! | `mergeFiles` (msconvert.cpp:922-1005) | [`Converter::merge`] |
//! | `ReaderList::read(filename, vector<MSDataPtr>&)` | [`Converter::read_runs`] |
//! | `SpectrumListFactory::wrap(msd, vector)`, `ChromatogramListFactory::wrap(msd, vector)` | [`Converter::apply_filters`] over a [`FilterFactory`] |
//! | `MSDataFile::write` | [`output::write_file`], [`output::write_stream`] |
//! | `MSDataMerger` | [`merger::merge`] |
//! | `addContactInfo`, `strip*`, `calculateSHA1Checksums` | [`edits`] |
//! | `UserFeedbackIterationListener` | [`progress::Feedback`] |

pub mod edits;
pub mod merger;
pub mod output;
pub mod progress;

use crate::cli::{Config, Console, ConvertError, Engine};
use progress::{Feedback, Period};
use rawbridge_msdata::io::{Error, NoProgress, Progress, ReaderList, Writer};
use rawbridge_msdata::model::{MS_command_line_parameters, MSData};
use rawbridge_msdata::warning::warn;
use std::path::PathBuf;
use std::sync::Arc;

/// The spectrum and chromatogram filter factories (`SpectrumListFactory::wrap(msd, wrapper)`,
/// `ChromatogramListFactory::wrap(msd, wrapper)`), one filter string per call. rawbridge-filters
/// implements this; the driver adds pwiz's error aggregation over the filter list.
///
/// A filter replaces `msd.run.spectrum_list_ptr` (or the chromatogram list) with its wrapper.
/// Unknown spectrum filters are `Error::User`; `warn` receives what pwiz prints to `cerr`.
pub trait FilterFactory: Send + Sync {
    /// `SpectrumListFactory::wrap(msd, wrapper, ilr)`.
    fn wrap_spectrum_list(
        &self,
        msd: &mut MSData,
        filter: &str,
        warn: &mut dyn FnMut(&str),
    ) -> rawbridge_msdata::io::Result<()>;
    /// `ChromatogramListFactory::wrap(msd, wrapper, ilr)`.
    fn wrap_chromatogram_list(
        &self,
        msd: &mut MSData,
        filter: &str,
        warn: &mut dyn FnMut(&str),
    ) -> rawbridge_msdata::io::Result<()>;
}

/// Observes a conversion without changing it (the `--report` extra, not in pwiz). Every method
/// has a no-op default; with no observer installed ([`Converter::observer`] is `None`) the
/// driver takes exactly pwiz's path.
pub trait ConvertObserver: Send + Sync {
    /// The reader `type_name` identified `input`.
    fn identified(&self, input: &str, type_name: &'static str) {
        let _ = (input, type_name);
    }
    /// Merge mode only: reading `input` failed with `error` (the file counts as failed).
    fn read_failed(&self, input: &str, error: &Error) {
        let _ = (input, error);
    }
    /// Called right before a run is written, after filters, checksums and strip options. The
    /// observer may replace `msd.run.spectrum_list_ptr` with a transparent wrapper that
    /// collects statistics while the writer pulls spectra; it must not change what the writer
    /// sees. `input` is `None` for the merged run.
    fn before_write(&self, input: Option<&str>, msd: &mut MSData) {
        let _ = (input, msd);
    }
    /// A run was written to `output` (`-` for stdout).
    fn written(&self, input: Option<&str>, output: &str) {
        let _ = (input, output);
    }
}

/// Placeholder until rawbridge-filters is wired: every filter fails closed (the run fails).
pub struct UnwiredFilters;

impl FilterFactory for UnwiredFilters {
    fn wrap_spectrum_list(
        &self,
        msd: &mut MSData,
        filter: &str,
        _: &mut dyn FnMut(&str),
    ) -> rawbridge_msdata::io::Result<()> {
        if msd.run.spectrum_list_ptr.is_none() {
            return Ok(());
        }
        Err(Error::Unsupported(format!(
            "[SpectrumListFactory] spectrum filters are not available in this build: {filter}"
        )))
    }
    fn wrap_chromatogram_list(
        &self,
        msd: &mut MSData,
        filter: &str,
        _: &mut dyn FnMut(&str),
    ) -> rawbridge_msdata::io::Result<()> {
        if msd.run.chromatogram_list_ptr.is_none() {
            return Ok(());
        }
        Err(Error::Unsupported(format!(
            "[ChromatogramListFactory] chromatogram filters are not available in this build: {filter}"
        )))
    }
}

/// The msconvert conversion engine.
pub struct Converter {
    /// Readers in pwiz identification order.
    pub readers: ReaderList,
    /// One writer per output format.
    pub writers: Vec<Box<dyn Writer>>,
    /// Spectrum and chromatogram filters.
    pub filters: Box<dyn FilterFactory>,
    /// Report observer (`--report`); `None` in a plain pwiz-compatible run.
    pub observer: Option<Arc<dyn ConvertObserver>>,
}

/// `read_file_header(filepath, 512)` with pwiz's messages.
pub fn read_file_header(path: &str) -> rawbridge_msdata::io::Result<Vec<u8>> {
    let p = std::path::Path::new(path);
    if p.is_dir() || crate::cli::parse::is_http(path) {
        return Ok(Vec::new());
    }
    if !p.exists() {
        return Err(Error::Malformed(format!(
            "[read_file_header()] Unable to open file {path} (file does not exist)"
        )));
    }
    rawbridge_msdata::io::read_head(path, 512).map_err(|e| {
        Error::Malformed(format!(
            "[read_file_header()] Unable to open file {path} ({e})"
        ))
    })
}

/// `bfs::path(filename).filename()` (POSIX).
fn path_filename(s: &str) -> &str {
    // bfs::path::filename: on Windows `\` is a separator as well.
    let is_sep = |c: char| c == '/' || (cfg!(windows) && c == '\\');
    if s.ends_with(is_sep) && s.chars().any(|c| !is_sep(c)) {
        return ".";
    }
    match s.rfind(is_sep) {
        Some(p) if p + 1 < s.len() => &s[p + 1..],
        Some(_) => "/",
        None => s,
    }
}

fn to_convert_error(e: Error) -> ConvertError {
    match e {
        Error::User(m) => ConvertError::User(m),
        other => ConvertError::Failed(other.to_string()),
    }
}

/// Whether the outermost spectrum list is a wrapper, and if so whether it benefits from
/// worker threads (`dynamic_pointer_cast<SpectrumListWrapper>`).
fn wrapper_benefits(msd: &MSData) -> Option<bool> {
    let list = msd.run.spectrum_list_ptr.as_ref()?;
    list.wrapper().map(|_| list.benefits_from_worker_threads())
}

/// Spectrum filters whose `spectrum(i)` depends only on `i`, so worker threads may read the
/// chain ahead in any order without changing a byte of output. Any other filter (neighbour
/// spectra, caches, global state: precursorRecalculation, mzRefiner, lockmassRefiner,
/// precursorRefine, sortByScanTime, scanSumming, demultiplex, turbocharger, diaUmpire) keeps
/// the run on the sequential path.
pub const READ_AHEAD_FILTERS: &[&str] = &[
    "index",
    "id",
    "msLevel",
    "chargeState",
    "peakPicking",
    "scanNumber",
    "scanEvent",
    "scanTime",
    "stripIT",
    "metadataFixer",
    "titleMaker",
    "threshold",
    "mzWindow",
    "mzPrecursors",
    "isolationWindows",
    "isolationWidth",
    "defaultArrayLength",
    "zeroSamples",
    "mzPresent",
    "thermoScanFilter",
    "mzShift",
    "MS2Denoise",
    "MS2Deisotope",
    "ETDFilter",
    "chargeStatePredictor",
    "activation",
    "collisionEnergy",
    "analyzer",
    "analyzerType",
    "polarity",
];

/// Whether every spectrum filter is in [`READ_AHEAD_FILTERS`].
pub fn filters_allow_read_ahead(filters: &[String]) -> bool {
    filters.iter().all(|f| {
        let name = f.split_whitespace().next().unwrap_or("");
        READ_AHEAD_FILTERS.contains(&name)
    })
}

/// Worker threads the writer reads spectra ahead with (an extra, not in pwiz): 1 under an
/// explicit `--singleThreaded` or a filter outside [`READ_AHEAD_FILTERS`], else `--threads`,
/// else `$AJS_CPU`, else the available cores. pwiz's own per-wrapper heuristic
/// (`benefitsFromWorkerThreads`) and its Bruker/Shimadzu exclusions are about speed and
/// vendor-library thread safety, neither of which applies here; the output is the same either way.
pub fn worker_thread_count(config: &Config) -> usize {
    if config.single_threaded == Some(true) || !filters_allow_read_ahead(&config.filters) {
        return 1;
    }
    config
        .threads
        .unwrap_or_else(rawbridge_msdata::model::workers::default_thread_count)
}

/// pwiz `SpectrumWorkerThreads::Impl` constructor, which every spectrum writer except `--text`
/// (mzML, mzMLb, mzXML, MGF, MS1/MS2/CMS1/CMS2, mz5) builds before its spectrum loop, whether
/// or not worker threads are used: it reads `spectrum(0, false)` and, if that throws, prints
/// `[SpectrumWorkerThreads::ctor] <what>` to stderr and rethrows unless `continueOnError` is
/// set. msconvert then reports the rethrown error as `Error writing run <n>:`. Errors on later
/// spectra come from the writer's own loop and get no prefix.
fn worker_threads_ctor_probe(
    msd: &MSData,
    wc: &rawbridge_msdata::io::WriteConfig,
    console: &mut Console,
) -> rawbridge_msdata::io::Result<()> {
    if wc.format == rawbridge_msdata::io::Format::Text {
        return Ok(());
    }
    let Some(list) = msd.run.spectrum_list_ptr.as_ref() else {
        return Ok(());
    };
    if list.size() == 0 {
        return Ok(());
    }
    match list.spectrum(0, false) {
        Ok(_) => Ok(()),
        Err(e) => {
            let e = Error::from(e);
            console.stderr(&format!("[SpectrumWorkerThreads::ctor] {e}\n"));
            if wc.continue_on_error { Ok(()) } else { Err(e) }
        }
    }
}

impl Converter {
    /// A converter with no filters wired ([`UnwiredFilters`]).
    pub fn new(readers: ReaderList, writers: Vec<Box<dyn Writer>>) -> Self {
        Converter {
            readers,
            writers,
            filters: Box::new(UnwiredFilters),
            observer: None,
        }
    }

    /// Installs a [`ConvertObserver`].
    pub fn with_observer(mut self, observer: Arc<dyn ConvertObserver>) -> Self {
        self.observer = Some(observer);
        self
    }

    /// Replaces the filter factory.
    pub fn with_filters(mut self, filters: Box<dyn FilterFactory>) -> Self {
        self.filters = filters;
        self
    }

    /// `ReaderList::read(filename, results, config)`: identify (first reader in registry order
    /// whose `identify` accepts the input), then read every run of the input.
    ///
    /// As in pwiz `Reader_ABI::read(results)`, the only pwiz reader of files with several runs, a
    /// run that cannot be read is reported on stderr and the others are returned; `runIndexSet`
    /// counts the returned ones. If no run can be read, the first error is returned (pwiz writes
    /// nothing and reports success).
    pub fn read_runs(
        &self,
        input: &str,
        config: &Config,
    ) -> rawbridge_msdata::io::Result<Vec<MSData>> {
        let head = read_file_header(input)?;
        let reader = self
            .readers
            .identify(input, &head)
            .ok_or_else(|| Error::Malformed(format!(" don't know how to read {input}")))?;
        if let Some(o) = &self.observer {
            o.identified(input, reader.type_name());
        }
        let n = reader.run_count(input, &head)?;
        let mut runs = Vec::with_capacity(n);
        let mut first_error = None;
        for i in 0..n {
            match reader.read(input, &head, i, &config.reader) {
                Ok(msd) => runs.push(msd),
                Err(e) if n == 1 || matches!(e, Error::User(_)) => return Err(e),
                Err(e) => {
                    warn(&format!(
                        "[Reader_ABI::read] Error opening run {} in \"{}\":\n{e}",
                        i + 1,
                        path_filename(input)
                    ));
                    first_error.get_or_insert(e);
                }
            }
        }
        match first_error {
            Some(e) if runs.is_empty() => Err(e),
            _ => Ok(runs),
        }
    }

    /// `SpectrumListFactory::wrap(msd, config.filters)` then
    /// `ChromatogramListFactory::wrap(msd, config.chromatogramFilters)`. Spectrum filter
    /// errors are collected over the whole list: if any is not a user error, all messages
    /// (others first) become one runtime error; otherwise the user errors become one user
    /// error. Chromatogram filters stop at the first error.
    pub fn apply_filters(
        &self,
        msd: &mut MSData,
        config: &Config,
        warn: &mut dyn FnMut(&str),
    ) -> rawbridge_msdata::io::Result<()> {
        let mut user = String::new();
        let mut other = String::new();
        for f in &config.filters {
            match self.filters.wrap_spectrum_list(msd, f, warn) {
                Ok(()) => {}
                Err(Error::User(m)) => {
                    user.push_str(&m);
                    user.push('\n');
                }
                Err(e) => {
                    other.push_str(&e.to_string());
                    other.push('\n');
                }
            }
        }
        if !other.is_empty() {
            return Err(Error::Malformed(other + &user));
        }
        if !user.is_empty() {
            return Err(Error::User(user));
        }
        for f in &config.chromatogram_filters {
            self.filters.wrap_chromatogram_list(msd, f, warn)?;
        }
        Ok(())
    }

    /// Writes `msd` to `output_filename`, or to the console's data stream for `-o -`.
    #[allow(clippy::too_many_arguments)]
    fn write(
        &self,
        msd: &MSData,
        config: &Config,
        output_filename: &str,
        use_worker_threads: bool,
        progress_period: Option<Period>,
        stdout_progress: bool,
        console: &mut Console,
    ) -> rawbridge_msdata::io::Result<()> {
        let mut wc = config.write_config.clone();
        wc.use_worker_threads = use_worker_threads;
        wc.worker_threads = worker_thread_count(config);
        worker_threads_ctor_probe(msd, &wc, console)?;
        let verbose = config.verbose && progress_period.is_some();
        let period = progress_period.unwrap_or(Period::Iterations(1));
        if config.output_path == "-" {
            // progress goes to the status stream after the data, since both need the console
            let mut lines = String::new();
            let result = {
                let mut sink = |s: &str| lines.push_str(s);
                let mut fb = Feedback::new(&mut sink, period);
                let mut none = NoProgress;
                let progress: &mut dyn Progress = if verbose && stdout_progress {
                    &mut fb
                } else {
                    &mut none
                };
                output::write_stream(&self.writers, msd, console.data_stdout(), &wc, progress)
            };
            if !lines.is_empty() {
                console.status(&lines);
            }
            result
        } else {
            let mut sink = |s: &str| console.status(s);
            let mut fb = Feedback::new(&mut sink, period);
            let mut none = NoProgress;
            let progress: &mut dyn Progress = if verbose { &mut fb } else { &mut none };
            output::write_file(&self.writers, msd, output_filename, &wc, progress)
        }
    }

    /// The body of `processFile`'s per-run loop for one run.
    fn process_run(
        &self,
        input: &str,
        msd: &mut MSData,
        config: &Config,
        written: &[PathBuf],
        console: &mut Console,
    ) -> rawbridge_msdata::io::Result<Option<PathBuf>> {
        if !config.contact_filename.is_empty() {
            edits::add_contact_info(msd, &config.contact_filename, &mut |s| console.stderr(s))?;
        }
        self.apply_filters(msd, config, &mut |s| console.stderr(s))?;

        console.status("calculating source file checksums\n");
        edits::calculate_sha1_checksums(msd)?;
        if let Some(dp) = msd.data_processing_ptrs.first_mut()
            && !dp.processing_methods.is_empty()
        {
            Arc::make_mut(dp).processing_methods[0]
                .set_value(MS_command_line_parameters, &config.command_line_parameters);
        }

        let threads = crate::cli::use_worker_threads(config, wrapper_benefits(msd));
        let output_filename = crate::cli::output_filename(config, input, &msd.run.id);
        console.status(&format!("\nwriting output file: {output_filename}\n"));

        if config.strip_location_from_source_files {
            edits::strip_source_file_location(msd);
        }
        if config.strip_version_from_software {
            edits::strip_software_version(msd);
        }

        if config.output_path == "-" {
            if let Some(o) = &self.observer {
                o.before_write(Some(input), msd);
            }
            self.write(
                msd,
                config,
                &output_filename,
                threads,
                Some(Period::Seconds(0.5)),
                true,
                console,
            )?;
            if let Some(o) = &self.observer {
                o.written(Some(input), "-");
            }
            return Ok(None);
        }
        if crate::cli::output_is_input(input, &output_filename) {
            return Err(Error::User(
                "[msconvert] Output filepath is the same as input filepath".to_string(),
            ));
        }
        // looked at before the first run was written; a file system may still take two names for one
        if let Some(why) = crate::cli::output_replaces(config, &output_filename, written) {
            return Err(Error::Unsupported(why));
        }
        if let Some(o) = &self.observer {
            o.before_write(Some(input), msd);
        }
        self.write(
            msd,
            config,
            &output_filename,
            threads,
            Some(Period::Seconds(0.5)),
            true,
            console,
        )?;
        if let Some(o) = &self.observer {
            o.written(Some(input), &output_filename);
        }
        Ok(Some(PathBuf::from(output_filename)))
    }

    /// `processFile(filename, config, readers, args)` after its first status line, for a command
    /// that has written nothing yet. Returns the files written (none for `-o -`).
    pub fn process_file(
        &self,
        input: &str,
        config: &Config,
        console: &mut Console,
    ) -> Result<Vec<PathBuf>, ConvertError> {
        let mut written = Vec::new();
        self.convert_file(input, config, &mut written, console)?;
        Ok(written)
    }

    /// Why the runs of `input` cannot all be written: an output that is another input, an earlier
    /// output, or that of another run of the same file.
    fn refused(
        input: &str,
        runs: &[MSData],
        config: &Config,
        written: &[PathBuf],
    ) -> Option<String> {
        if config.output_path == "-" {
            return None;
        }
        let mut names = std::collections::HashSet::new();
        runs.iter().find_map(|msd| {
            let output = crate::cli::output_filename(config, input, &msd.run.id);
            if crate::cli::output_is_input(input, &output) {
                return None; // process_run has msconvert's message for it
            }
            let why = crate::cli::output_replaces(config, &output, written);
            if why.is_some() || names.insert(output.clone()) {
                return why;
            }
            Some(format!(
                "[msconvert] {} runs of this file would be written to {output}; none was. Use --runIndexSet to convert one at a time.",
                runs.len()
            ))
        })
    }

    fn convert_runs(
        &self,
        input: &str,
        config: &Config,
        written: &mut Vec<PathBuf>,
        console: &mut Console,
    ) -> Result<(), ConvertError> {
        let runs = self.read_runs(input, config).map_err(to_convert_error)?;
        let mut runs = select_runs(runs, config)?;

        if let Some(why) = Self::refused(input, &runs, config, written) {
            return Err(ConvertError::Failed(why));
        }

        let mut failed = 0usize;
        for (i, msd) in runs.iter_mut().enumerate() {
            match self.process_run(input, msd, config, written, console) {
                Ok(Some(p)) => written.push(p),
                Ok(None) => {}
                Err(Error::User(m)) => return Err(ConvertError::User(m)),
                Err(e) => {
                    console.stderr(&format!("Error writing run {}:\n{e}\n", i + 1));
                    failed += 1;
                }
            }
        }
        console.status("\n");
        if failed > 0 {
            return Err(ConvertError::Failed(format!(
                "Conversion failed for {failed} runs in {}.",
                path_filename(input)
            )));
        }
        Ok(())
    }

    /// `mergeFiles(filenames, config, readers)`: returns the number of inputs that could not
    /// be read; `Err(Failed)` if merging or writing failed (msconvert then counts every input
    /// as failed).
    pub fn merge(
        &self,
        inputs: &[String],
        config: &Config,
        console: &mut Console,
    ) -> Result<usize, ConvertError> {
        if config.write_config.format == rawbridge_msdata::io::Format::MzXML {
            // each merged spectrum has a source file of its own, and an mzXML file holds only the
            // spectra of the run's: msconvert writes the file without any
            return Err(ConvertError::User(
                "[msconvert] --merge cannot write mzXML: msconvert leaves out every spectrum of such a file. Choose another output format."
                    .to_string(),
            ));
        }
        let mut runs = Vec::new();
        let mut failed = 0usize;
        for input in inputs {
            console.status(&format!("processing file: {input}\n"));
            match self.read_runs(input, config) {
                Ok(r) => runs.extend(r),
                Err(e) => {
                    failed += 1;
                    if let Some(o) = &self.observer {
                        o.read_failed(input, &e);
                    }
                    console.stderr(&format!("Error reading file {input}:\n{e}\n"));
                }
            }
        }
        let runs = select_runs(runs, config)?;
        self.merge_and_write(runs, config, console)
            .map_err(|e| ConvertError::Failed(e.to_string()))?;
        Ok(failed)
    }

    fn merge_and_write(
        &self,
        runs: Vec<MSData>,
        config: &Config,
        console: &mut Console,
    ) -> rawbridge_msdata::io::Result<()> {
        let mut msd = merger::merge(runs)?;
        if config.output_path != "-" {
            let output = crate::cli::output_filename(config, "merged-spectra", &msd.run.id);
            if let Some(why) = crate::cli::output_replaces(config, &output, &[]) {
                return Err(Error::Unsupported(why));
            }
        }
        if !config.contact_filename.is_empty() {
            edits::add_contact_info(&mut msd, &config.contact_filename, &mut |s| {
                console.stderr(s)
            })?;
        }
        self.apply_filters(&mut msd, config, &mut |s| console.stderr(s))?;
        console.status("calculating source file checksums\n");
        edits::calculate_sha1_checksums(&mut msd)?;

        let threads = crate::cli::use_worker_threads_for_merge(config);
        let output_filename = crate::cli::output_filename(config, "merged-spectra", &msd.run.id);
        console.status(&format!("\nwriting output file: {output_filename}\n"));
        if config.strip_location_from_source_files {
            edits::strip_source_file_location(&mut msd);
        }
        if config.strip_version_from_software {
            edits::strip_software_version(&mut msd);
        }
        if let Some(o) = &self.observer {
            o.before_write(None, &mut msd);
        }
        // pwiz passes no progress listener when merging to stdout
        self.write(
            &msd,
            config,
            &output_filename,
            threads,
            Some(Period::Iterations(100)),
            false,
            console,
        )?;
        if let Some(o) = &self.observer {
            let out = if config.output_path == "-" {
                "-"
            } else {
                output_filename.as_str()
            };
            o.written(None, out);
        }
        Ok(())
    }
}

/// `--runIndexSet` selection (msconvert.cpp:948-957, 1031-1040).
fn select_runs(runs: Vec<MSData>, config: &Config) -> Result<Vec<MSData>, ConvertError> {
    if config.run_index_set.is_empty() {
        return Ok(runs);
    }
    let selected: Vec<MSData> = runs
        .into_iter()
        .enumerate()
        .filter(|(i, _)| i32::try_from(*i).is_ok_and(|i| config.run_index_set.contains(i)))
        .map(|(_, m)| m)
        .collect();
    if selected.is_empty() {
        return Err(ConvertError::User(
            "[msconvert] No runs correspond to the specified indices".to_string(),
        ));
    }
    Ok(selected)
}

impl Engine for Converter {
    fn convert_file(
        &self,
        input: &str,
        config: &Config,
        written: &mut Vec<PathBuf>,
        console: &mut Console,
    ) -> Result<(), ConvertError> {
        self.convert_runs(input, config, written, console)
    }

    fn merge_files(
        &self,
        inputs: &[String],
        config: &Config,
        console: &mut Console,
    ) -> Result<usize, ConvertError> {
        self.merge(inputs, config, console)
    }
}

#[cfg(test)]
mod tests;
