// Tests ported in part from ProteoWizard pwiz/data/msdata/MSDataMergerTest.cpp at ed8dc8a
// (Apache-2.0). See NOTICE.

use super::*;
use crate::cli::{IntegerSet, run_with_console};
use rawbridge_msdata::io::{Format, Reader, ReaderConfig, WriteConfig};
use rawbridge_msdata::model::examples::initialize_tiny;
use rawbridge_msdata::model::{
    MS_SHA_1, MS_contact_name, SourceFile, SpectrumListPtr, SpectrumListSimple,
};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

// ---------- fixtures ----------

/// A scratch directory removed on drop.
struct Scratch(PathBuf);
impl Scratch {
    fn new(tag: &str) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let p = std::env::temp_dir().join(format!(
            "msc-convert-test-{}-{tag}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&p).unwrap();
        Scratch(p)
    }
    fn path(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }
    fn file(&self, name: &str, content: &str) -> String {
        let p = self.path(name);
        std::fs::write(&p, content).unwrap();
        p
    }
    fn names(&self) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(&self.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Reads `*.fake` files: one line of comma-separated run ids; run i is the tiny example with
/// that run id, plus a source file pointing at the input itself.
struct FakeReader;
impl Reader for FakeReader {
    fn type_name(&self) -> &'static str {
        "fake"
    }
    fn identify(&self, path: &str, head: &[u8]) -> Option<&'static str> {
        (path.ends_with(".fake") && !head.starts_with(b"unreadable")).then_some("fake")
    }
    fn run_count(&self, path: &str, _: &[u8]) -> rawbridge_msdata::io::Result<usize> {
        Ok(std::fs::read_to_string(path)?.trim().split(',').count())
    }
    fn read(
        &self,
        path: &str,
        _: &[u8],
        run_index: usize,
        _: &ReaderConfig,
    ) -> rawbridge_msdata::io::Result<MSData> {
        let text = std::fs::read_to_string(path)?;
        let ids: Vec<&str> = text.trim().split(',').collect();
        if ids[run_index] == "broken" {
            return Err(Error::Malformed("[FakeReader] broken run".into()));
        }
        let mut msd = MSData::new();
        initialize_tiny(&mut msd);
        msd.run.id = ids[run_index].to_string();
        let p = Path::new(path);
        let sf = SourceFile::new(
            "input",
            p.file_name().unwrap().to_string_lossy(),
            format!("file:///{}", p.parent().unwrap().display()),
        );
        msd.file_description.source_file_ptrs.push(Arc::new(sf));
        Ok(msd)
    }
}

/// Another reader that accepts everything; registered second, so it must never win for .fake.
struct GreedyReader;
impl Reader for GreedyReader {
    fn type_name(&self) -> &'static str {
        "greedy"
    }
    fn identify(&self, path: &str, _: &[u8]) -> Option<&'static str> {
        path.ends_with(".greedy").then_some("greedy")
    }
    fn read(
        &self,
        _: &str,
        _: &[u8],
        _: usize,
        _: &ReaderConfig,
    ) -> rawbridge_msdata::io::Result<MSData> {
        Err(Error::Malformed("greedy reader".into()))
    }
}

/// Writes a line-based summary of everything the driver controls.
struct SummaryWriter {
    format: Format,
    /// Fail after writing this many spectra.
    fail_after: Option<usize>,
}
impl Writer for SummaryWriter {
    fn format(&self) -> Format {
        self.format
    }
    fn write(
        &self,
        msd: &MSData,
        out: &mut dyn std::io::Write,
        config: &WriteConfig,
        progress: &mut dyn Progress,
    ) -> rawbridge_msdata::io::Result<()> {
        writeln!(
            out,
            "format={} threads={}",
            config.format, config.use_worker_threads
        )?;
        writeln!(out, "id={} run={}", msd.id, msd.run.id)?;
        for sf in &msd.file_description.source_file_ptrs {
            let sha = sf
                .cv_param_ref(MS_SHA_1)
                .map(|p| p.value.clone())
                .unwrap_or("-".into());
            writeln!(out, "sf {} {} {} {}", sf.id, sf.name, sf.location, sha)?;
        }
        for sw in &msd.software_ptrs {
            writeln!(out, "sw {} [{}]", sw.id, sw.version)?;
        }
        // what the mzML writer serializes: the list entries first, then the lists' own by id
        for dp in &msd.all_data_processing_ptrs() {
            let cmd = dp
                .processing_methods
                .first()
                .and_then(|m| m.cv_param_ref(MS_command_line_parameters))
                .map(|p| p.value.clone())
                .unwrap_or("-".into());
            writeln!(out, "dp {} cmd={}", dp.id, cmd)?;
        }
        writeln!(out, "contacts={}", msd.file_description.contacts.len())?;
        if let Some(sl) = &msd.run.spectrum_list_ptr {
            for i in 0..sl.size() {
                if self.fail_after == Some(i) {
                    return Err(Error::Malformed("[SummaryWriter] disk on fire".into()));
                }
                let s = sl.spectrum(i, true)?;
                let sf = s
                    .source_file_ptr
                    .as_ref()
                    .map(|x| x.id.as_str())
                    .unwrap_or("-");
                writeln!(
                    out,
                    "spectrum {} {} {}",
                    s.identity.index, s.identity.id, sf
                )?;
                progress.update(i, sl.size(), "");
            }
        }
        Ok(())
    }
}

/// Filters: `keep N` keeps the first N spectra, `fail` is a runtime error, anything else is a
/// user error. Every call is logged.
#[derive(Default)]
struct FakeFilters(Arc<Mutex<Vec<String>>>);
impl FilterFactory for FakeFilters {
    fn wrap_spectrum_list(
        &self,
        msd: &mut MSData,
        filter: &str,
        _: &mut dyn FnMut(&str),
    ) -> rawbridge_msdata::io::Result<()> {
        self.0.lock().unwrap().push(format!("s:{filter}"));
        let Some(inner) = msd.run.spectrum_list_ptr.clone() else {
            return Ok(());
        };
        if let Some(n) = filter.strip_prefix("keep ") {
            let n: usize = n.parse().unwrap();
            let spectra = (0..n.min(inner.size()))
                .map(|i| inner.spectrum(i, true).unwrap())
                .collect();
            let list: SpectrumListPtr = Arc::new(SpectrumListSimple {
                spectra,
                dp: inner.data_processing_ptr(),
            });
            msd.run.spectrum_list_ptr = Some(list);
            msd.filter_applied();
            Ok(())
        } else if filter == "dpcopy" {
            // a wrapper copies the inner list's dataProcessing (same id) and extends it
            let mut dp = (*msd.data_processing_ptrs[0]).clone();
            dp.processing_methods
                .push(rawbridge_msdata::model::ProcessingMethod::default());
            let spectra = (0..inner.size())
                .map(|i| inner.spectrum(i, true).unwrap())
                .collect();
            msd.run.spectrum_list_ptr = Some(Arc::new(SpectrumListSimple {
                spectra,
                dp: Some(Arc::new(dp)),
            }));
            Ok(())
        } else if filter == "fail" {
            Err(Error::Malformed("filter fail broke".into()))
        } else {
            Err(Error::User(format!(
                "[SpectrumListFactory] Unknown wrapper: {filter}"
            )))
        }
    }
    fn wrap_chromatogram_list(
        &self,
        _: &mut MSData,
        filter: &str,
        warn: &mut dyn FnMut(&str),
    ) -> rawbridge_msdata::io::Result<()> {
        self.0.lock().unwrap().push(format!("c:{filter}"));
        warn(&format!(
            "[ChromatogramListFactory] Ignoring wrapper: {filter}\n"
        ));
        Ok(())
    }
}

fn converter_with(writer: SummaryWriter) -> (Converter, Arc<Mutex<Vec<String>>>) {
    let mut readers = ReaderList::new();
    readers.push(Box::new(FakeReader));
    readers.push(Box::new(GreedyReader));
    let log = Arc::new(Mutex::new(Vec::new()));
    let c = Converter::new(readers, vec![Box::new(writer)])
        .with_filters(Box::new(FakeFilters(log.clone())));
    (c, log)
}

fn converter() -> (Converter, Arc<Mutex<Vec<String>>>) {
    converter_with(SummaryWriter {
        format: Format::Text,
        fail_after: None,
    })
}

fn config(out: &Scratch, inputs: Vec<String>) -> Config {
    let mut c = Config {
        output_path: out.0.to_string_lossy().into_owned(),
        extension: ".txt".into(),
        filenames: inputs,
        command_line_parameters: "--text -o out".into(),
        ..Config::default()
    };
    c.write_config.format = Format::Text;
    c
}

/// Console text with the platform line ending (`CONSOLE_EOL`) folded to `\n`.
fn lf(s: String) -> String {
    s.replace("\r\n", "\n")
}

fn read(p: &str) -> String {
    std::fs::read_to_string(p).unwrap()
}

// ---------- processFile ----------

#[test]
fn converts_each_run_named_by_run_id() {
    let s = Scratch::new("runs");
    let input = s.file("a.fake", "r0,r1,r2");
    let (c, _) = converter();
    let cfg = config(&s, vec![input.clone()]);
    let (mut con, out, _err) = Console::capture(false);
    let written = c.process_file(&input, &cfg, &mut con).unwrap();
    assert_eq!(written.len(), 3);
    assert_eq!(s.names(), vec!["a.fake", "r0.txt", "r1.txt", "r2.txt"]);
    let r1 = read(&s.path("r1.txt"));
    assert!(r1.contains("run=r1"), "{r1}");
    assert!(r1.contains("spectrum 0 scan=19"));
    // status lines in pwiz order, ending with the blank line
    let text = lf(out.text());
    // the output path is joined with `/`, as pwiz prints it
    let expected_run = format!(
        "calculating source file checksums\n\nwriting output file: {}/r0.txt\n",
        s.0.display()
    );
    assert!(text.starts_with(&expected_run), "{text}");
    assert!(text.ends_with(".txt\n\n"), "{text:?}");
}

/// pwiz `Reader_ABI::read(results)`: one sample that cannot be read does not stop the others.
#[test]
fn a_broken_run_does_not_stop_the_others() {
    let s = Scratch::new("brokenrun");
    let input = s.file("a.fake", "r0,broken,r2");
    let (c, _) = converter();
    let cfg = config(&s, vec![input.clone()]);
    let (mut con, _, _) = Console::capture(false);
    let (exit, warnings) =
        rawbridge_msdata::warning::collect(|| run_with_console(&cfg, &c, &mut con));
    assert_eq!(exit, 0);
    assert_eq!(s.names(), vec!["a.fake", "r0.txt", "r2.txt"]);
    assert_eq!(
        warnings,
        ["[Reader_ABI::read] Error opening run 2 in \"a.fake\":\n[FakeReader] broken run"]
    );

    // no run can be read: the input fails
    let input = s.file("b.fake", "broken,broken");
    let cfg = config(&s, vec![input]);
    assert_eq!(run_with_console(&cfg, &c, &mut con), 1);
    assert_eq!(s.names(), vec!["a.fake", "b.fake", "r0.txt", "r2.txt"]);
}

#[test]
fn run_index_set_selects_runs() {
    let s = Scratch::new("runidx");
    let input = s.file("a.fake", "r0,r1,r2");
    let (c, _) = converter();
    let mut cfg = config(&s, vec![input.clone()]);
    cfg.run_index_set = IntegerSet::new();
    cfg.run_index_set.parse("1-").unwrap();
    let (mut con, _, _) = Console::capture(false);
    c.process_file(&input, &cfg, &mut con).unwrap();
    assert_eq!(s.names(), vec!["a.fake", "r1.txt", "r2.txt"]);

    let mut cfg = config(&s, vec![input.clone()]);
    cfg.run_index_set.parse("7").unwrap();
    let e = c.process_file(&input, &cfg, &mut con).unwrap_err();
    assert_eq!(
        e,
        ConvertError::User("[msconvert] No runs correspond to the specified indices".into())
    );
}

#[test]
fn command_line_parameters_on_first_processing_method() {
    let s = Scratch::new("cmd");
    let input = s.file("a.fake", "r0");
    let (c, _) = converter();
    let cfg = config(&s, vec![input.clone()]);
    let (mut con, _, _) = Console::capture(false);
    c.process_file(&input, &cfg, &mut con).unwrap();
    let out = read(&s.path("r0.txt"));
    // only the first dataProcessing gets MS:1001885
    assert!(
        out.contains("dp CompassXtract processing cmd=--text -o out"),
        "{out}"
    );
}

#[test]
fn source_file_sha1_and_strip_flags() {
    let s = Scratch::new("sha");
    let input = s.file("a.fake", "r0");
    let (c, _) = converter();
    let mut cfg = config(&s, vec![input.clone()]);
    let (mut con, _, _) = Console::capture(false);
    c.process_file(&input, &cfg, &mut con).unwrap();
    let out = read(&s.path("r0.txt"));
    // sha1("r0") of the input file itself; tiny's preset checksums are kept
    let sha = edits::sha1_file(Path::new(&input)).unwrap();
    assert_eq!(sha.len(), 40);
    assert!(
        out.contains(&format!("sf input a.fake file:///{} {sha}", s.0.display())),
        "{out}"
    );
    assert!(out.contains(
        "sf tiny1.yep tiny1.yep file://F:/data/Exp01 1234567890123456789012345678901234567890"
    ));
    assert!(out.contains("sw pwiz [1.0]"), "{out}");

    cfg.strip_location_from_source_files = true;
    cfg.strip_version_from_software = true;
    c.process_file(&input, &cfg, &mut con).unwrap();
    let out = read(&s.path("r0.txt"));
    assert!(
        out.contains(&format!("sf input a.fake file:/// {sha}")),
        "{out}"
    );
    for line in out.lines().filter(|l| l.starts_with("sw ")) {
        assert!(line.ends_with("[]"), "{line}");
    }
}

#[test]
fn sha1_matches_known_digest() {
    let s = Scratch::new("sha1");
    let p = s.file("abc", "abc");
    assert_eq!(
        edits::sha1_file(Path::new(&p)).unwrap(),
        "a9993e364706816aba3e25717850c26c9cd0d89d"
    );
    assert_eq!(
        edits::source_file_path("FILE:///C:/x/", "y.raw").unwrap(),
        PathBuf::from("C:/x/y.raw")
    );
    assert!(edits::source_file_path("http://x", "y").is_none());
}

#[test]
fn filters_apply_in_order_and_aggregate_errors() {
    let s = Scratch::new("filters");
    let input = s.file("a.fake", "r0");
    let (c, log) = converter();
    let mut cfg = config(&s, vec![input.clone()]);
    cfg.filters = vec!["keep 3".into(), "keep 2".into()];
    cfg.chromatogram_filters = vec!["x".into()];
    let (mut con, _, err) = Console::capture(false);
    c.process_file(&input, &cfg, &mut con).unwrap();
    assert_eq!(*log.lock().unwrap(), vec!["s:keep 3", "s:keep 2", "c:x"]);
    let out = read(&s.path("r0.txt"));
    assert_eq!(out.lines().filter(|l| l.starts_with("spectrum")).count(), 2);
    assert!(lf(err.text()).contains("Ignoring wrapper: x"));

    // user errors only: the whole msconvert run stops (user_error)
    cfg.filters = vec!["bad1".into(), "keep 1".into(), "bad2".into()];
    let e = c.process_file(&input, &cfg, &mut con).unwrap_err();
    assert_eq!(
        e,
        ConvertError::User(
            "[SpectrumListFactory] Unknown wrapper: bad1\n[SpectrumListFactory] Unknown wrapper: bad2\n"
                .into()
        )
    );

    // any runtime error: the run fails, messages others-first
    cfg.filters = vec!["bad1".into(), "fail".into()];
    let (mut con, _, err) = Console::capture(false);
    let e = c.process_file(&input, &cfg, &mut con).unwrap_err();
    assert_eq!(
        e,
        ConvertError::Failed("Conversion failed for 1 runs in a.fake.".into())
    );
    assert_eq!(
        lf(err.text()),
        "Error writing run 1:\nfilter fail broke\n[SpectrumListFactory] Unknown wrapper: bad1\n\n"
    );
}

#[test]
fn unwired_filters_fail_closed() {
    let s = Scratch::new("unwired");
    let input = s.file("a.fake", "r0");
    let mut readers = ReaderList::new();
    readers.push(Box::new(FakeReader));
    let c = Converter::new(
        readers,
        vec![Box::new(SummaryWriter {
            format: Format::Text,
            fail_after: None,
        })],
    );
    let mut cfg = config(&s, vec![input.clone()]);
    cfg.filters = vec!["peakPicking".into()];
    let (mut con, _, err) = Console::capture(false);
    assert!(c.process_file(&input, &cfg, &mut con).is_err());
    assert!(lf(err.text()).contains("not available in this build: peakPicking"));
    assert_eq!(s.names(), vec!["a.fake"]);
}

#[test]
fn identification_uses_registry_order_and_reports_unknown() {
    let s = Scratch::new("ident");
    let (c, _) = converter();
    let unknown = s.file("a.xyz", "r0");
    let cfg = config(&s, vec![]);
    let (mut con, _, _) = Console::capture(false);
    assert_eq!(
        c.process_file(&unknown, &cfg, &mut con).unwrap_err(),
        ConvertError::Failed(format!(" don't know how to read {unknown}"))
    );
    let missing = s.path("missing.fake");
    assert_eq!(
        c.process_file(&missing, &cfg, &mut con).unwrap_err(),
        ConvertError::Failed(format!(
            "[read_file_header()] Unable to open file {missing} (file does not exist)"
        ))
    );
    let greedy = s.file("g.greedy", "x");
    assert_eq!(
        c.process_file(&greedy, &cfg, &mut con).unwrap_err(),
        ConvertError::Failed("greedy reader".into())
    );
}

#[test]
fn runs_of_one_file_do_not_replace_each_other() {
    let s = Scratch::new("collide");
    let input = s.file("a.fake", "dup,dup");
    let (c, _) = converter();
    let cfg = config(&s, vec![input.clone()]);
    let (mut con, _, _) = Console::capture(false);
    let refused = c.process_file(&input, &cfg, &mut con).unwrap_err();
    assert!(matches!(&refused, ConvertError::Failed(m) if m.contains("2 runs of this file")));
    assert_eq!(s.names(), vec!["a.fake"]);
    // one at a time they are written
    let mut cfg = cfg;
    cfg.run_index_set.parse("1").unwrap();
    assert_eq!(c.process_file(&input, &cfg, &mut con).unwrap().len(), 1);
}

#[test]
fn output_equal_to_input_is_user_error() {
    let s = Scratch::new("same");
    let input = s.file("r0.txt", "r0");
    let mut readers = ReaderList::new();
    struct Any;
    impl Reader for Any {
        fn type_name(&self) -> &'static str {
            "any"
        }
        fn identify(&self, _: &str, _: &[u8]) -> Option<&'static str> {
            Some("any")
        }
        fn read(
            &self,
            p: &str,
            h: &[u8],
            i: usize,
            c: &ReaderConfig,
        ) -> rawbridge_msdata::io::Result<MSData> {
            let _ = (p, h, i, c);
            let mut m = MSData::new();
            initialize_tiny(&mut m);
            m.run.id = "r0".into();
            Ok(m)
        }
    }
    readers.push(Box::new(Any));
    let c = Converter::new(
        readers,
        vec![Box::new(SummaryWriter {
            format: Format::Text,
            fail_after: None,
        })],
    );
    let cfg = config(&s, vec![input.clone()]);
    let (mut con, _, _) = Console::capture(false);
    assert_eq!(
        c.process_file(&input, &cfg, &mut con).unwrap_err(),
        ConvertError::User("[msconvert] Output filepath is the same as input filepath".into())
    );
    assert_eq!(read(&input), "r0");
}

#[test]
fn stdout_output_and_status_on_stderr() {
    let s = Scratch::new("stdout");
    let input = s.file("a.fake", "r0");
    let (c, _) = converter();
    let mut cfg = config(&s, vec![input.clone()]);
    cfg.output_path = "-".into();
    cfg.write_config.gzipped = true; // ignored for streams
    cfg.verbose = true;
    let (mut con, out, err) = Console::capture(true);
    let written = c.process_file(&input, &cfg, &mut con).unwrap();
    assert!(written.is_empty());
    let data = lf(out.text());
    assert!(data.starts_with("format=Text"), "{data}");
    let status = lf(err.text());
    assert!(status.contains("writing output file: -/r0.txt"), "{status}");
    assert!(status.contains("5/5"), "{status:?}");
    assert_eq!(s.names(), vec!["a.fake"]);
}

#[test]
fn gzip_output_round_trips() {
    use std::io::Read as _;
    let s = Scratch::new("gzip");
    let input = s.file("a.fake", "r0");
    let (c, _) = converter();
    let mut cfg = config(&s, vec![input.clone()]);
    cfg.extension = ".txt.gz".into();
    cfg.write_config.gzipped = true;
    let (mut con, _, _) = Console::capture(false);
    c.process_file(&input, &cfg, &mut con).unwrap();
    let bytes = std::fs::read(s.path("r0.txt.gz")).unwrap();
    assert_eq!(&bytes[..3], &[0x1f, 0x8b, 8]);
    let mut text = String::new();
    flate2::read::GzDecoder::new(&bytes[..])
        .read_to_string(&mut text)
        .unwrap();
    assert!(text.contains("run=r0"));
}

#[test]
fn failed_write_leaves_no_output_and_counts() {
    let s = Scratch::new("fail");
    let input = s.file("a.fake", "r0,r1");
    std::fs::write(s.path("r0.txt"), "previous").unwrap();
    let (c, _) = converter_with(SummaryWriter {
        format: Format::Text,
        fail_after: Some(2),
    });
    let cfg = config(&s, vec![input.clone()]);
    let (mut con, out, err) = Console::capture(false);
    assert_eq!(run_with_console(&cfg, &c, &mut con), 1);
    // nothing partial left; the earlier file is untouched
    assert_eq!(s.names(), vec!["a.fake", "r0.txt"]);
    assert_eq!(read(&s.path("r0.txt")), "previous");
    let e = lf(err.text());
    assert!(
        e.contains("Error writing run 1:\n[SummaryWriter] disk on fire\n"),
        "{e}"
    );
    assert!(e.contains("Error writing run 2:\n"), "{e}");
    let o = lf(out.text());
    assert!(
        o.contains("Conversion failed for 2 runs in a.fake.\nError processing file "),
        "{o}"
    );
}

#[test]
fn missing_writer_and_mz5_stream_fail_closed() {
    let s = Scratch::new("nowriter");
    let input = s.file("a.fake", "r0");
    let (c, _) = converter();
    let mut cfg = config(&s, vec![input.clone()]);
    cfg.write_config.format = Format::Mgf;
    let (mut con, _, err) = Console::capture(false);
    assert!(c.process_file(&input, &cfg, &mut con).is_err());
    assert!(
        lf(err.text()).contains("no MGF writer is available"),
        "{}",
        lf(err.text())
    );
    cfg.write_config.format = Format::Mz5;
    cfg.output_path = "-".into();
    let (mut con, _, err) = Console::capture(true);
    assert!(c.process_file(&input, &cfg, &mut con).is_err());
    assert!(lf(err.text()).contains("mz5 does not support writing with an output stream."));
    assert_eq!(s.names(), vec!["a.fake"]);
}

#[test]
fn contact_file_is_added() {
    let s = Scratch::new("contact");
    let input = s.file("a.fake", "r0");
    let contact = s.file(
        "contact.xml",
        r#"<contact><cvParam cvRef="MS" accession="MS:1000586" name="contact name" value="Ty &amp; Co"/><userParam name="lab" value="x"/></contact>"#,
    );
    let (c, _) = converter();
    let mut cfg = config(&s, vec![input.clone()]);
    cfg.contact_filename = contact;
    let (mut con, _, _) = Console::capture(false);
    c.process_file(&input, &cfg, &mut con).unwrap();
    assert!(read(&s.path("r0.txt")).contains("contacts=2"));

    let parsed = edits::read_contact(&read(&cfg.contact_filename)).unwrap();
    assert_eq!(parsed.params.cv_param(MS_contact_name).value, "Ty & Co");
    assert_eq!(parsed.params.user_params[0].name, "lab");
    let e = edits::read_contact("<contact><foo/></contact>").unwrap_err();
    assert_eq!(
        e.to_string(),
        "[IO::HandlerParamContainer] Unknown element foo"
    );

    cfg.contact_filename = s.path("nope.xml");
    let (mut con, _, err) = Console::capture(false);
    c.process_file(&input, &cfg, &mut con).unwrap();
    assert!(lf(err.text()).contains("unable to read contact info: "));
}

#[test]
fn worker_threads_follow_single_threaded() {
    let s = Scratch::new("threads");
    let input = s.file("a.fake", "r0");
    let (c, _) = converter();
    let mut cfg = config(&s, vec![input.clone()]);
    let (mut con, _, _) = Console::capture(false);
    c.process_file(&input, &cfg, &mut con).unwrap();
    assert!(read(&s.path("r0.txt")).contains("threads=true"));
    cfg.single_threaded = Some(true);
    c.process_file(&input, &cfg, &mut con).unwrap();
    assert!(read(&s.path("r0.txt")).contains("threads=false"));
}

// ---------- merge ----------

/// MSDataMergerTest.cpp `test()`.
#[test]
fn merger_matches_pwiz_test() {
    let mut reference = MSData::new();
    initialize_tiny(&mut reference);
    let ref_list = reference.run.spectrum_list_ptr.clone().unwrap();
    let copies = 3;
    let inputs: Vec<MSData> = (0..copies)
        .map(|i| {
            let mut m = MSData::new();
            initialize_tiny(&mut m);
            m.id = format!("tiny{i}");
            m.run.id = format!("tiny{i}");
            m
        })
        .collect();
    let merged = merger::merge(inputs).unwrap();
    assert_eq!(merged.id, "tiny");
    assert_eq!(merged.run.id, "tiny");
    let fc = &merged.file_description.file_content.params;
    assert!(fc.has_cv_param(rawbridge_msdata::model::MS_MSn_spectrum));
    assert!(fc.has_cv_param(rawbridge_msdata::model::MS_centroid_spectrum));
    let nsf = reference.file_description.source_file_ptrs.len();
    assert_eq!(merged.file_description.source_file_ptrs.len(), nsf * copies);
    for i in 0..copies {
        for j in 0..nsf {
            assert_eq!(
                merged.file_description.source_file_ptrs[j + i * nsf].id,
                format!(
                    "tiny{i}_{}",
                    reference.file_description.source_file_ptrs[j].id
                )
            );
        }
    }
    let sl = merged.run.spectrum_list_ptr.clone().unwrap();
    assert_eq!(sl.size(), copies * ref_list.size());
    for index in 0..sl.size() {
        let r = index % ref_list.size();
        let identity = sl.spectrum_identity(index).unwrap();
        assert_eq!(identity.index, index);
        assert_eq!(identity.id, ref_list.spectrum_identity(r).unwrap().id);
        let s = sl.spectrum(index, true).unwrap();
        assert_eq!(s.identity.index, index);
        let sf = s.source_file_ptr.as_ref().unwrap();
        assert!(
            merged
                .file_description
                .source_file_ptrs
                .iter()
                .any(|x| Arc::ptr_eq(x, sf))
        );
    }
    // identical metadata is not duplicated
    assert_eq!(merged.software_ptrs.len(), reference.software_ptrs.len());
    assert_eq!(
        merged.instrument_configuration_ptrs.len(),
        reference.instrument_configuration_ptrs.len()
    );
    assert_eq!(merged.file_description.contacts.len(), 1);
    assert_eq!(merged.run.start_time_stamp, "2007-06-27T15:23:45Z");
    assert!(merged.run.chromatogram_list_ptr.is_none());
}

#[test]
fn longest_common_prefix_quirks() {
    use merger::longest_common_prefix as lcp;
    assert_eq!(lcp(&["tiny0", "tiny1"]), "tiny");
    // pwiz does not shorten the result to a shorter later string
    assert_eq!(lcp(&["tiny0", "tiny"]), "tiny0");
    assert_eq!(lcp(&["a", "b"]), "");
    assert_eq!(lcp(&[]), "");
}

#[test]
fn merge_files_end_to_end() {
    let s = Scratch::new("merge");
    let a = s.file("a.fake", "sample_A");
    let b = s.file("b.fake", "sample_B,broken");
    let c_ = s.file("c.fake", "sample_C");
    let missing = s.path("missing.fake");
    let (c, _) = converter();
    let mut cfg = config(&s, vec![a, b, c_, missing.clone()]);
    cfg.merge = true;
    let (mut con, out, err) = Console::capture(false);
    // one run of b is broken, the other is merged; missing fails: exit 1
    assert_eq!(run_with_console(&cfg, &c, &mut con), 1);
    let text = read(&s.path("sample.txt"));
    assert!(text.contains("run=sample"), "{text}");
    assert_eq!(
        text.lines().filter(|l| l.starts_with("spectrum")).count(),
        15
    );
    assert!(
        text.contains("spectrum 10 scan=19 sample_C_tiny1.yep"),
        "{text}"
    );
    // merge writes no MS:1001885
    assert!(!text.contains("cmd=--text"), "{text}");
    let e = lf(err.text());
    assert!(
        e.contains("Error reading file ") && e.contains(&missing),
        "{e}"
    );
    assert!(lf(out.text()).contains("writing output file: "));
}

#[test]
fn merge_all_reads_failed_writes_empty_merged_file() {
    let s = Scratch::new("mergeempty");
    let missing = s.path("missing.fake");
    let (c, _) = converter();
    let mut cfg = config(&s, vec![missing]);
    cfg.merge = true;
    let (mut con, _, _) = Console::capture(false);
    assert_eq!(c.merge(&cfg.filenames, &cfg, &mut con).unwrap(), 1);
    let text = read(&s.path("merged-spectra.txt"));
    assert!(text.contains("run=merged-spectra"));
}

#[test]
fn merge_failure_is_failed_and_run_index_set_applies() {
    let s = Scratch::new("mergefail");
    let a = s.file("a.fake", "x0,x1,x2");
    let (c, _) = converter_with(SummaryWriter {
        format: Format::Text,
        fail_after: Some(0),
    });
    let mut cfg = config(&s, vec![a]);
    cfg.merge = true;
    let (mut con, _, err) = Console::capture(false);
    assert_eq!(run_with_console(&cfg, &c, &mut con), 1);
    assert!(lf(err.text()).contains("Error merging files: [SummaryWriter] disk on fire"));
    assert_eq!(s.names(), vec!["a.fake"]);

    let (c, _) = converter();
    cfg.run_index_set.parse("[1,2]").unwrap();
    let (mut con, _, _) = Console::capture(false);
    assert_eq!(c.merge(&cfg.filenames, &cfg, &mut con).unwrap(), 0);
    let text = read(&s.path("x.txt"));
    assert!(text.contains("sf x1_tiny1.yep"), "{text}");
    assert!(!text.contains("sf x0_"), "{text}");

    cfg.run_index_set = IntegerSet::new();
    cfg.run_index_set.parse("9").unwrap();
    assert_eq!(
        c.merge(&cfg.filenames, &cfg, &mut con).unwrap_err(),
        ConvertError::User("[msconvert] No runs correspond to the specified indices".into())
    );
}

#[test]
fn filter_dp_with_same_id_writes_list_entry_with_command_line() {
    let s = Scratch::new("dpcopy");
    let input = s.file("a.fake", "r0");
    let (c, _) = converter();
    let mut cfg = config(&s, vec![input.clone()]);
    cfg.filters = vec!["dpcopy".into()];
    let (mut con, _, _) = Console::capture(false);
    c.process_file(&input, &cfg, &mut con).unwrap();
    let out = read(&s.path("r0.txt"));
    // the filter's copy has the same id; only the list entry (with MS:1001885) is written
    let dps: Vec<&str> = out
        .lines()
        .filter(|l| l.starts_with("dp CompassXtract"))
        .collect();
    assert_eq!(
        dps,
        vec!["dp CompassXtract processing cmd=--text -o out"],
        "{out}"
    );
}

#[test]
fn non_ascii_paths() {
    // POSIX keeps the root; Windows trims it as pwiz does.
    let expected = if cfg!(windows) {
        PathBuf::from("home/\u{fc}nal/x.raw")
    } else {
        PathBuf::from("/home/\u{fc}nal/x.raw")
    };
    assert_eq!(
        edits::source_file_path("file:////home/\u{fc}nal", "x.raw").unwrap(),
        expected
    );
    // multibyte character inside the first 7 bytes must not panic
    assert!(edits::source_file_path("/home/\u{fc}nal/x.raw", "").is_none());
    assert!(edits::source_file_path("\u{fc}\u{fc}\u{fc}\u{fc}", "").is_none());
    // byte-wise prefix cut back to a character boundary ("\u{fc}" vs "\u{f6}" share a lead byte)
    assert_eq!(
        merger::longest_common_prefix(&["r\u{fc}1", "r\u{f6}2"]),
        "r"
    );
}

// POSIX only: symlinks and read-only files behave differently on Windows.
#[cfg(unix)]
#[test]
fn output_through_symlink_readonly_and_long_names() {
    let s = Scratch::new("outfs");
    let input = s.file("a.fake", "r0");
    let (c, _) = converter();
    let cfg = config(&s, vec![input.clone()]);
    let (mut con, _, _) = Console::capture(false);

    // symlink: the target is replaced, the link stays
    std::fs::create_dir(s.path("real")).unwrap();
    std::fs::write(s.path("real/t.txt"), "old").unwrap();
    std::os::unix::fs::symlink(s.path("real/t.txt"), s.path("r0.txt")).unwrap();
    c.process_file(&input, &cfg, &mut con).unwrap();
    assert!(
        std::fs::symlink_metadata(s.path("r0.txt"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(read(&s.path("real/t.txt")).contains("run=r0"));
    assert_eq!(s.names(), vec!["a.fake", "r0.txt", "real"]);
    std::fs::remove_file(s.path("r0.txt")).unwrap();

    // read-only existing output: pwiz's open failure, file untouched
    std::fs::write(s.path("r0.txt"), "keep").unwrap();
    let mut perm = std::fs::metadata(s.path("r0.txt")).unwrap().permissions();
    perm.set_readonly(true);
    std::fs::set_permissions(s.path("r0.txt"), perm).unwrap();
    let (mut con, _, err) = Console::capture(false);
    let r = c.process_file(&input, &cfg, &mut con);
    let writable_anyway = std::fs::OpenOptions::new()
        .write(true)
        .open(s.path("r0.txt"))
        .is_ok();
    if !writable_anyway {
        // (skipped when running as root)
        assert!(r.is_err());
        let e = lf(err.text());
        assert!(
            e.contains(&format!(
                "[MSDataFile::openFile()] Unable to open file {}",
                s.path("r0.txt")
            )),
            "{e}"
        );
        assert_eq!(read(&s.path("r0.txt")), "keep");
    }

    // a name whose temporary sibling would exceed NAME_MAX is written in place
    let long = "L".repeat(240);
    let input2 = s.file("b.fake", &long);
    c.process_file(&input2, &cfg, &mut con).unwrap();
    assert!(read(&s.path(&format!("{long}.txt"))).contains("run=LLL"));
    assert!(!s.names().iter().any(|n| n.contains("msc-partial")));
}
