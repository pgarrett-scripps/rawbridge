//! A malformed vendor file must return an error: never panic, hang or allocate unbounded memory.
//!
//! Each test takes a small real fixture, copies it to a temporary directory and, one file of it
//! at a time, truncates it at many offsets and overwrites bytes at many positions (densely over
//! the first bytes, where headers, offsets, lengths and counts live, then at seeded random
//! positions). Every mutated copy is opened with `rawbridge::open`, every spectrum is read, and
//! the msconvert adapter's chromatograms and, where files store centroids, its spectra through
//! `peakPicking vendor` are read. Each case runs on its own thread with a
//! timeout (a hang fails the test), panics are caught (a panic fails the test), and a counting
//! global allocator flags any single allocation over [`FLAG_BYTES`] and refuses any over
//! [`DENY_BYTES`] (the process then aborts with "memory allocation of N bytes failed").
//!
//! The fixtures are the pwiz vendor-reader test data under `~/.cache/msconvert-rs` (and, for
//! mzMLb and mz5, pwiz's and msconvert-rs's outputs in `~/.cache/msconvert-rs/oracle-hdf5`); a
//! test whose fixture is absent prints "skipped" and passes. `ROBUSTNESS_CASES=N` changes the cases per
//! fixture (default per test, sized to run in about 20 s in a debug build);
//! `ROBUSTNESS_TRACE=1` prints each case before it runs; `ROBUSTNESS_SEED=S` changes the random positions.
//! `ROBUSTNESS_PANIC_ABORTS=1` models a `panic = "abort"` build: a panic fails its case even when
//! a reader catches it internally (the panic hook fires in either case), so a reader that relies
//! on `catch_unwind` shows up. Under it the hook counts instead of aborting, so every case runs.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use std::alloc::{GlobalAlloc, Layout, System};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

/// One allocation above this many bytes fails the case: no fixture here needs that much.
const FLAG_BYTES: usize = 256 << 20;
/// One allocation above this many bytes is refused outright, before overcommit hides it.
const DENY_BYTES: usize = 4 << 30;

struct Counting;

static LARGEST: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// Set while a huge allocation's backtrace is captured (which allocates itself).
    static IN_TRACE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Flag a huge allocation, print where it came from (straight to stderr: the test harness's
/// capture is lost if the refusal aborts), and say whether to allow it.
fn note(size: usize) -> bool {
    if size > FLAG_BYTES {
        LARGEST.fetch_max(size, Ordering::Relaxed);
        if !IN_TRACE.with(|t| t.replace(true)) {
            let trace = std::backtrace::Backtrace::force_capture();
            let _ = std::io::Write::write_all(
                &mut std::io::stderr(),
                format!("allocation of {size} bytes at:\n{trace}\n").as_bytes(),
            );
            IN_TRACE.with(|t| t.set(false));
        }
    }
    size <= DENY_BYTES
}

// SAFETY: every call forwards to `System` with the caller's layout; refusing returns null, which
// `GlobalAlloc` allows.
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if !note(layout.size()) {
            return std::ptr::null_mut();
        }
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if !note(layout.size()) {
            return std::ptr::null_mut();
        }
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if !note(new_size) {
            return std::ptr::null_mut();
        }
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// The cases are serialised: the allocation flag is process-wide.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Generous for a loaded machine: the largest Agilent fixture takes about 15 s per case in a debug build
/// and the All Ions one 11 s in release on a quiet machine, 50 s with 2.5 times more load than cores.
const CASE_TIMEOUT: Duration = Duration::from_secs(120);
/// Spectra and chromatograms read per case (a mutated count can claim millions).
const MAX_ITEMS: usize = 400;
/// Spectra read per case through `peakPicking vendor`.
const MAX_PICKED: usize = 100;

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// A pwiz vendor-reader fixture, from the pwiz checkout or the extracted fixture cache.
fn fixture(vendor: &str, name: &str) -> Option<PathBuf> {
    let Some(home) = home() else {
        require_fixtures::skip(format!("fixture {vendor}/{name}: no HOME or USERPROFILE"));
        return None;
    };
    let candidates = [
        home.join(format!(
            ".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/{vendor}/Reader_{vendor}_Test.data/{name}"
        )),
        home.join(format!(
            ".cache/msconvert-rs/fixtures/Reader_{vendor}_Test.data/{name}"
        )),
    ];
    let found = candidates.into_iter().find(|p| p.exists());
    if found.is_none() {
        require_fixtures::skip(format!(
            "fixture {vendor}/{name} is not under ~/.cache/msconvert-rs"
        ));
    }
    found
}

/// An HDF5 file (mzMLb or mz5) from the HDF5 oracle cache: `out/` holds pwiz's files,
/// `candidate/` msconvert-rs's (written by hdf5-pure).
fn hdf5_fixture(kind: &str, name: &str, cell: &str, ext: &str) -> Option<PathBuf> {
    let dir = home()?
        .join(".cache/msconvert-rs/oracle-hdf5")
        .join(kind)
        .join(name)
        .join(cell);
    let found = std::fs::read_dir(&dir).ok().and_then(|d| {
        d.flatten()
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|x| x == ext))
    });
    if found.is_none() {
        require_fixtures::skip(format!("no {ext} under {}", dir.display()));
    }
    found
}

/// SplitMix64: deterministic positions and bytes without a dependency.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
}

#[derive(Clone, Debug)]
enum Mutation {
    Truncate(usize),
    Overwrite(usize, Vec<u8>),
}

impl Mutation {
    fn apply(&self, original: &[u8]) -> Vec<u8> {
        match self {
            Mutation::Truncate(n) => original[..(*n).min(original.len())].to_vec(),
            Mutation::Overwrite(at, bytes) => {
                let mut out = original.to_vec();
                for (i, b) in bytes.iter().enumerate() {
                    if let Some(slot) = out.get_mut(at + i) {
                        *slot = *b;
                    }
                }
                out
            }
        }
    }
}

/// Values that turn a little-endian offset, length or count field into something hostile.
const PATTERNS: [&[u8]; 6] = [
    &[0xFF, 0xFF, 0xFF, 0xFF],
    &[0xFF, 0xFF, 0xFF, 0x7F],
    &[0x00, 0x00, 0x00, 0x00],
    &[0x00, 0x00, 0x00, 0x80],
    &[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF],
    &[0x00, 0x00, 0x00, 0x40],
];

/// The mutations of one file of `len` bytes, `cases` of them, deterministic for `seed`.
fn mutations(len: usize, cases: usize, rng: &mut Rng) -> Vec<Mutation> {
    let mut out = Vec::new();
    // Truncations: the first bytes one by one in powers of two, then spread over the file.
    let truncations = (cases / 6).max(4);
    let mut n = 0;
    while n < len && out.len() < truncations / 2 {
        out.push(Mutation::Truncate(n));
        n = if n == 0 { 1 } else { n * 2 };
    }
    while out.len() < truncations {
        out.push(Mutation::Truncate(rng.below(len)));
    }
    // Overwrites: every 4 bytes over the first 512 (headers), then random positions.
    let dense = (cases / 2).min(len.div_ceil(4).min(128));
    for i in 0..dense {
        let pattern = PATTERNS[i % PATTERNS.len()];
        out.push(Mutation::Overwrite(i * 4, pattern.to_vec()));
    }
    while out.len() < cases {
        let at = rng.below(len);
        let bytes = if rng.next().is_multiple_of(2) {
            PATTERNS[rng.below(PATTERNS.len())].to_vec()
        } else {
            (0..1 + rng.below(8)).map(|_| rng.next() as u8).collect()
        };
        out.push(Mutation::Overwrite(at, bytes));
    }
    out
}

/// The msconvert adapter for the detected format, to read chromatograms too.
fn msc_reader(format: rawbridge::Format) -> Option<Box<dyn rawbridge_msdata::io::Reader>> {
    use rawbridge::Format as F;
    Some(match format {
        F::Thermo => Box::new(rawbridge::adapters::thermo::ReaderThermo),
        F::BrukerTdf | F::BrukerTsf => Box::new(rawbridge::adapters::bruker::ReaderBruker),
        F::BrukerBaf => Box::new(rawbridge::adapters::bruker_baf::ReaderBrukerBaf),
        F::Waters => Box::new(rawbridge::adapters::waters::ReaderWaters),
        F::SciexWiff => Box::new(rawbridge::adapters::sciex::ReaderABI),
        F::Agilent => Box::new(rawbridge::adapters::agilent::ReaderAgilent),
        F::Shimadzu => Box::new(rawbridge::adapters::shimadzu::ReaderShimadzu),
        F::Uimf => Box::new(rawbridge::adapters::uimf::ReaderUimf),
        F::Mobilion => Box::new(rawbridge::adapters::mobilion::ReaderMobilion),
        F::MzMLb => Box::new(rawbridge_formats::hdf5fmt::ReaderMzMLb),
        F::Mz5 => Box::new(rawbridge_formats::hdf5fmt::ReaderMz5),
        _ => return None,
    })
}

/// Open `path` and read everything; errors are fine, the caller watches for panics and hangs.
fn read_all(path: &Path, cfg: &rawbridge_msdata::io::ReaderConfig) -> (usize, usize) {
    let mut ok = 0;
    let mut err = 0;
    match rawbridge::open(path) {
        Ok(run) => {
            for i in 0..run.len().min(MAX_ITEMS) {
                match run.get(i) {
                    Ok(_) => ok += 1,
                    Err(_) => err += 1,
                }
            }
        }
        Err(_) => err += 1,
    }
    let Ok(format) = rawbridge::detect(path) else {
        return (ok, err + 1);
    };
    let Some(reader) = msc_reader(format) else {
        return (ok, err);
    };
    let Some(text) = path.to_str() else {
        return (ok, err);
    };
    let Ok(head) = rawbridge_msdata::io::read_head(text, 512) else {
        return (ok, err + 1);
    };
    match reader.read(text, &head, 0, cfg) {
        Ok(msd) => {
            // A non-default config (a Waters mode such as --srmAsSpectra) also reads the
            // adapter's spectra, which `rawbridge::open` does not reach with that config.
            if *cfg != rawbridge_msdata::io::ReaderConfig::default()
                && let Some(list) = msd.run.spectrum_list_ptr.as_ref()
            {
                for i in 0..list.size().min(MAX_ITEMS) {
                    match list.spectrum(i, true) {
                        Ok(_) => ok += 1,
                        Err(_) => err += 1,
                    }
                }
            }
            // `peakPicking vendor`: the stored centroid lists, a second set of file offsets.
            use rawbridge::Format as F;
            if matches!(
                format,
                F::Thermo | F::BrukerTdf | F::BrukerTsf | F::Agilent | F::Shimadzu
            ) && let Some(list) = msd.run.spectrum_list_ptr.clone()
            {
                use rawbridge_filters::spectrum::peak_picking as pp;
                rawbridge::adapters::register_stored_centroids();
                let (picked, coverage) = pp::SpectrumListPeakPicker::with_stored_centroids(
                    list,
                    std::sync::Arc::new(pp::LocalMaximumPeakDetector::new(3)),
                    rawbridge_filters::IntegerSet::parsed("1-").expect("valid set"),
                );
                let picked: rawbridge_msdata::model::SpectrumListPtr = std::sync::Arc::new(picked);
                // Without stored centroids the open picker runs on spectra already read above.
                let n = match coverage {
                    pp::StoredCentroidCoverage::None => 0,
                    _ => picked.size().min(MAX_PICKED),
                };
                for i in 0..n {
                    match picked.spectrum(i, true) {
                        Ok(_) => ok += 1,
                        Err(_) => err += 1,
                    }
                }
            }
            if let Some(list) = msd.run.chromatogram_list_ptr.as_ref() {
                for i in 0..list.size().min(MAX_ITEMS) {
                    match list.chromatogram(i, true) {
                        Ok(_) => ok += 1,
                        Err(_) => err += 1,
                    }
                }
            }
        }
        Err(_) => err += 1,
    }
    (ok, err)
}

enum Outcome {
    Done,
    Panic(String),
    Hang,
    HugeAlloc(usize),
}

/// Panic hook invocations, counted when `ROBUSTNESS_PANIC_ABORTS` is set.
static HOOK_PANICS: AtomicUsize = AtomicUsize::new(0);
static HOOK_MESSAGE: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

fn install_abort_model() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    if std::env::var_os("ROBUSTNESS_PANIC_ABORTS").is_none() {
        return;
    }
    ONCE.call_once(|| {
        std::panic::set_hook(Box::new(|info| {
            HOOK_PANICS.fetch_add(1, Ordering::SeqCst);
            *HOOK_MESSAGE.lock().unwrap_or_else(|e| e.into_inner()) = info.to_string();
        }));
    });
}

fn run_case(path: &Path, cfg: &rawbridge_msdata::io::ReaderConfig) -> Outcome {
    install_abort_model();
    let hook_panics = HOOK_PANICS.load(Ordering::SeqCst);
    LARGEST.store(0, Ordering::Relaxed);
    let (tx, rx) = mpsc::channel();
    let owned = path.to_path_buf();
    let cfg = cfg.clone();
    std::thread::spawn(move || {
        let result = std::panic::catch_unwind(|| read_all(&owned, &cfg));
        let _ = tx.send(result.map_err(|p| {
            p.downcast_ref::<String>()
                .cloned()
                .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_else(|| "non-string panic".into())
        }));
    });
    let result = rx.recv_timeout(CASE_TIMEOUT);
    if HOOK_PANICS.load(Ordering::SeqCst) != hook_panics {
        let message = HOOK_MESSAGE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        return Outcome::Panic(format!("would abort under panic = \"abort\": {message}"));
    }
    match result {
        Ok(Ok(_)) => match LARGEST.load(Ordering::Relaxed) {
            0 => Outcome::Done,
            n => Outcome::HugeAlloc(n),
        },
        Ok(Err(message)) => Outcome::Panic(message),
        Err(_) => Outcome::Hang,
    }
}

fn copy_tree(from: &Path, to: &Path) {
    if from.is_dir() {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            copy_tree(&entry.path(), &to.join(entry.file_name()));
        }
    } else {
        std::fs::copy(from, to).unwrap();
    }
}

/// Copy the file `source` into `dir` with its siblings that extend its name (a `.wiff`'s
/// `.wiff.scan`).
fn copy_with_siblings(source: &Path, dir: &Path) {
    let stem = source.file_name().unwrap().to_string_lossy().to_string();
    for entry in std::fs::read_dir(source.parent().unwrap()).unwrap() {
        let p = entry.unwrap().path();
        let n = p.file_name().unwrap().to_string_lossy().to_string();
        if n.starts_with(&stem) && p.is_file() {
            std::fs::copy(&p, dir.join(&n)).unwrap();
        }
    }
}

fn files_under(root: &Path, out: &mut Vec<PathBuf>) {
    if root.is_dir() {
        let mut entries: Vec<_> = std::fs::read_dir(root)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        entries.sort();
        for e in entries {
            files_under(&e, out);
        }
    } else {
        out.push(root.to_path_buf());
    }
}

fn env_usize(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// Mutate `fixture` (a file, or a directory with the files `targets` names relative to it, or
/// every file when `targets` is empty) and read every mutated copy.
fn mutate(vendor: &str, name: &str, targets: &[&str], default_cases: usize) {
    let Some(source) = fixture(vendor, name) else {
        return;
    };
    mutate_source(vendor, name, &source, targets, default_cases);
}

/// [`mutate`] reading through the msconvert adapter with `cfg` as well.
fn mutate_with(
    vendor: &str,
    name: &str,
    source: &Path,
    targets: &[&str],
    default_cases: usize,
    cfg: &rawbridge_msdata::io::ReaderConfig,
) {
    mutate_source_with(vendor, name, source, targets, default_cases, cfg);
}

/// [`mutate`] of the fixture at `source`.
fn mutate_source(vendor: &str, name: &str, source: &Path, targets: &[&str], default_cases: usize) {
    mutate_source_with(
        vendor,
        name,
        source,
        targets,
        default_cases,
        &rawbridge_msdata::io::ReaderConfig::default(),
    );
}

/// [`mutate_source`] with the msconvert adapter's config.
fn mutate_source_with(
    vendor: &str,
    name: &str,
    source: &Path,
    targets: &[&str],
    default_cases: usize,
    cfg: &rawbridge_msdata::io::ReaderConfig,
) {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let cases = env_usize("ROBUSTNESS_CASES", default_cases);
    let seed = env_usize("ROBUSTNESS_SEED", 0x5EED) as u64;
    let scratch = tempfile::tempdir().unwrap();
    // Siblings (a .wiff's .wiff.scan) come along when the fixture is a file.
    let open_path = scratch.path().join(source.file_name().unwrap());
    copy_tree(source, &open_path);
    if source.is_file() {
        copy_with_siblings(source, scratch.path());
    }
    let files: Vec<PathBuf> = if targets.is_empty() {
        let mut all = Vec::new();
        files_under(&open_path, &mut all);
        all
    } else {
        targets
            .iter()
            .map(|t| {
                if t.is_empty() {
                    open_path.clone()
                } else if source.is_file() {
                    scratch.path().join(t)
                } else {
                    open_path.join(t)
                }
            })
            .filter(|p| p.exists())
            .collect()
    };
    let started = std::time::Instant::now();
    let baseline = read_all(&open_path, cfg);
    let mut failures = Vec::new();
    let mut run = 0;
    let per_file = (cases / files.len().max(1)).max(8);
    let mut rng = Rng(seed);
    for file in &files {
        let original = std::fs::read(file).unwrap();
        if original.is_empty() {
            continue;
        }
        for m in mutations(original.len(), per_file, &mut rng) {
            std::fs::write(file, m.apply(&original)).unwrap();
            run += 1;
            let label = format!(
                "{} {:?}",
                file.strip_prefix(scratch.path()).unwrap().display(),
                m
            );
            if std::env::var_os("ROBUSTNESS_TRACE").is_some() {
                let _ = std::io::Write::write_all(
                    &mut std::io::stderr(),
                    format!("case {label}\n").as_bytes(),
                );
            }
            match run_case(&open_path, cfg) {
                Outcome::Done => {}
                Outcome::Panic(message) => failures.push(format!("PANIC {label}: {message}")),
                Outcome::HugeAlloc(n) => failures.push(format!("ALLOC {n} bytes {label}")),
                Outcome::Hang => {
                    failures.push(format!("HANG (>{CASE_TIMEOUT:?}) {label}"));
                    // The hung thread keeps the file; stop this fixture.
                    std::fs::write(file, &original).unwrap();
                    break;
                }
            }
        }
        std::fs::write(file, &original).unwrap();
    }
    eprintln!(
        "{vendor}/{name}: {run} mutated cases over {} files (baseline ok/err {baseline:?}), {} failures, {:.1?}",
        files.len(),
        failures.len(),
        started.elapsed()
    );
    assert!(
        failures.is_empty(),
        "{vendor}/{name}: {} of {run} mutated cases failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn thermo_raw() {
    mutate("Thermo", "FT-HCD-MSX.raw", &[""], 160);
}

#[test]
fn thermo_raw_isolation_offsets() {
    mutate(
        "Thermo",
        "IsolationMzOffset-ReportedMassOffset.raw",
        &[""],
        160,
    );
}

/// A public Thermo RAW file under ~/Data/public/rawbridge/thermo (fetched for Thermo round 2,
/// SHA-256 in rawbridge's thermo_public_data.rs).
fn public_thermo(dataset: &str, name: &str) -> Option<PathBuf> {
    let path = home()?.join(format!("Data/public/rawbridge/thermo/{dataset}/{name}"));
    if path.exists() {
        Some(path)
    } else {
        require_fixtures::skip(format!(
            "public Thermo file {dataset}/{name} is not on disk"
        ));
        None
    }
}

/// TSQ Altis SRM (format 66): the scan event template table after the error log, SRM filters
/// and chromatograms.
#[test]
fn thermo_raw_srm_tsq_altis() {
    let name = "110724_Plasma_treated_sample_CalCurve_CalH_R02.raw";
    if let Some(source) = public_thermo("PXD072595", name) {
        mutate_source("Thermo", name, &source, &[""], 120);
    }
}

/// TSQ Quantum SRM (format 63): flat peak records and the format-63 run header.
#[test]
fn thermo_raw_srm_tsq_quantum() {
    let name = "joh_wt2_3-1.RAW";
    if let Some(source) = public_thermo("PXD020246", name) {
        mutate_source("Thermo", name, &source, &[""], 120);
    }
}

/// PDA and CAD controllers: the instrument block, the 72-byte controller scan index and the
/// PDA spectrum packets.
#[test]
fn thermo_raw_pda_and_cad() {
    let name = "20220301_OK_75_OK2_50_29_1_neg.raw";
    if let Some(source) = public_thermo("MSV000096510", name) {
        mutate_source("Thermo", name, &source, &[""], 120);
    }
}

/// Source CID scans (read since Thermo round 2): the scan events' source fragmentation values.
#[test]
fn thermo_raw_source_cid() {
    mutate("Thermo", "source_cid_test_3scans.raw", &[""], 160);
}

#[test]
fn bruker_tdf() {
    mutate(
        "Bruker",
        "Hela_QC_PASEF_Slot1-first-6-frames.d",
        &["analysis.tdf_bin", "analysis.tdf"],
        160,
    );
}

/// `calibration.sqlite`: the calibration states of a recalibrated run.
#[test]
fn bruker_tdf_calibration_states() {
    let name = "MSV000098263_recalibrated_frames_163-172.d";
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../rawbridge/tests/bruker_fixtures")
        .join(name);
    mutate_source("Bruker", name, &source, &["calibration.sqlite"], 160);
}

/// The round-2 modes: whole diaPASEF frames (Synchro-PASEF) and prm-PASEF, from the
/// committed public slices.
#[test]
fn bruker_tdf_whole_frame_and_prm() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../rawbridge/tests/bruker_fixtures");
    for name in [
        "PXD037766_SyS_frames_601-611.d",
        "PXD036594_prm_frames_3204-3224.d",
    ] {
        mutate_source(
            "Bruker",
            name,
            &fixtures.join(name),
            &["analysis.tdf_bin", "analysis.tdf"],
            160,
        );
    }
}

#[test]
fn bruker_tsf() {
    mutate(
        "Bruker",
        "20percLaser_100fold_1_0_H6_MS.d",
        &["analysis.tsf_bin", "analysis.tsf"],
        160,
    );
}

#[test]
fn bruker_baf() {
    mutate("Bruker", "CsI_Pos_0_G1_000003.d", &["analysis.baf"], 160);
}

/// The public BAF acquisitions of `crates/rawbridge/tests/bruker_baf_public/fixtures.json`
/// small enough to copy per case (micrOTOF-Q II with the 0xBCA2 profile and a UV-trace `.u2`;
/// solariX), under `$RAWBRIDGE_PUBLIC_DATA` or `~/Data/public/rawbridge`; skipped when absent
/// (a failure under `RAWBRIDGE_REQUIRE_FIXTURES=1`).
#[test]
fn bruker_baf_public() {
    let root = std::env::var_os("RAWBRIDGE_PUBLIC_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
                .join("Data/public/rawbridge")
        })
        .join("baf");
    for (dir, targets) in [
        (
            "MTBLS2/MSpos-Ex1-Col0-48h-Ag-4_1-A,1_01_9824.d",
            &["analysis.baf", "MSpos-Ex1-Col0-48h-Ag-4_1-A,1_01_9824.u2"][..],
        ),
        ("MTBLS14041/1CB_000001.d", &["analysis.baf"][..]),
    ] {
        let source = root.join(dir);
        if !source.exists() {
            require_fixtures::skip(format!("{} is missing", source.display()));
            continue;
        }
        let name = source.file_name().unwrap().to_string_lossy().into_owned();
        mutate_source("Bruker", &name, &source, targets, 24);
    }
}

/// The first `k` spectra of a BAF as a smaller valid BAF in `dir`: the records up to spectrum
/// `k + 1`, then the summary table cut to ids <= `k`, then the trailer index cut to offsets in
/// the copied prefix, with the pointer record moved to them. For mutating an acquisition too
/// large to rewrite per case. `None` when the layout is not the expected one.
fn baf_prefix(src: &Path, dir: &Path, k: u32) -> Option<()> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(src).ok()?;
    let len = f.metadata().ok()?.len();
    let head = |f: &mut std::fs::File, at: u64, n: usize| -> Option<Vec<u8>> {
        let mut b = vec![0u8; n];
        f.seek(SeekFrom::Start(at)).ok()?;
        f.read_exact(&mut b).ok()?;
        Some(b)
    };
    let u32_at = |b: &[u8], i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
    let u64_at = |b: &[u8], i: usize| Some(u64::from_le_bytes(b.get(i..i + 8)?.try_into().ok()?));
    let ptr = head(&mut f, 0, 36)?;
    let (summary_at, trailer_at) = (u64_at(&ptr, 20)?, u64_at(&ptr, 28)?);
    // The prefix ends where spectrum record k + 1 starts.
    let (mut at, mut seen, mut end) = (0u64, 0u32, None);
    while at + 8 <= len {
        let h = head(&mut f, at, 8)?;
        let (rlen, tag) = (u64::from(u32_at(&h, 0)?), u32_at(&h, 4)?);
        if rlen < 8 || tag >> 16 != 0xBFA0 {
            return None;
        }
        if tag == 0xBFA0_2002 {
            seen += 1;
            if seen == k + 1 {
                end = Some(at);
                break;
            }
        }
        at += rlen;
    }
    let end = end?;
    if end > 64 << 20 {
        return None;
    }
    let mut out = head(&mut f, 0, usize::try_from(end).ok()?)?;
    // Summary table: header, then sized entries; keep ids <= k.
    let slen = u32_at(&head(&mut f, summary_at, 4)?, 0)? as usize;
    let sum = head(&mut f, summary_at, slen)?;
    let hdr = usize::from(u16::from_le_bytes(sum.get(8..10)?.try_into().ok()?));
    let n = u32_at(&sum, 16)? as usize;
    let mut kept = sum.get(..hdr)?.to_vec();
    let (mut p, mut count) = (hdr, 0u32);
    for _ in 0..n {
        let size = usize::from(u16::from_le_bytes(sum.get(p..p + 2)?.try_into().ok()?));
        if u32_at(&sum, p + 20)? <= k {
            kept.extend_from_slice(sum.get(p..p + size)?);
            count += 1;
        }
        p += size;
    }
    let kept_len = u32::try_from(kept.len()).ok()?;
    kept[0..4].copy_from_slice(&kept_len.to_le_bytes());
    kept[16..20].copy_from_slice(&count.to_le_bytes());
    // Trailer index: header, then (id, offset) entries of 12 bytes; keep those in the prefix.
    let tlen = u32_at(&head(&mut f, trailer_at, 4)?, 0)? as usize;
    let tr = head(&mut f, trailer_at, tlen)?;
    let thdr = u32_at(&tr, 12)? as usize;
    let mut trail = tr.get(..thdr)?.to_vec();
    for e in tr.get(thdr..)?.as_chunks::<12>().0 {
        if u64_at(e, 4)? < end {
            trail.extend_from_slice(e);
        }
    }
    let trail_len = u32::try_from(trail.len()).ok()?;
    trail[0..4].copy_from_slice(&trail_len.to_le_bytes());
    out[20..28].copy_from_slice(&end.to_le_bytes());
    out[28..36].copy_from_slice(&(end + kept.len() as u64).to_le_bytes());
    out.extend_from_slice(&kept);
    out.extend_from_slice(&trail);
    std::fs::create_dir_all(dir).ok()?;
    std::fs::write(dir.join("analysis.baf"), out).ok()
}

/// solariX XR MS/MS (PRIDE PXD048811, 2.7 GB): its first three MS2 spectra cut into a smaller
/// BAF, then mutated. Skipped (or failed under `RAWBRIDGE_REQUIRE_FIXTURES`) when absent.
#[test]
fn bruker_baf_solarix_msms() {
    let root = std::env::var_os("RAWBRIDGE_PUBLIC_DATA")
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join("Data/public/rawbridge")));
    let Some(src) = root
        .map(|r| r.join("baf/PXD048811/FTocSGamL.d/analysis.baf"))
        .filter(|p| p.exists())
    else {
        require_fixtures::skip("public BAF PXD048811/FTocSGamL.d (fixtures.json)");
        return;
    };
    let scratch = tempfile::tempdir().unwrap();
    let dir = scratch.path().join("FTocSGamL.d");
    baf_prefix(&src, &dir, 3).expect("cut the first three spectra");
    let opened = rawbridge_msdata::io::Reader::read(
        &rawbridge::adapters::bruker_baf::ReaderBrukerBaf,
        dir.to_str().unwrap(),
        &[],
        0,
        &rawbridge_msdata::io::ReaderConfig::default(),
    );
    assert!(opened.is_ok(), "the cut BAF must read: {:?}", opened.err());
    mutate_source("Bruker", "FTocSGamL.d", &dir, &["analysis.baf"], 48);
}

#[test]
fn waters_raw() {
    mutate("Waters", "Minimal_DDA.raw", &[], 160);
}

#[test]
fn waters_raw_srm_as_spectra() {
    let Some(source) = fixture("Waters", "160109_Mix1_calcurve_070.raw") else {
        return;
    };
    let cfg = rawbridge_msdata::io::ReaderConfig {
        srm_as_spectra: true,
        ..Default::default()
    };
    let targets = [
        "_FUNCTNS.INF",
        "_FUNC001.IDX",
        "_FUNC001.DAT",
        "_FUNC013.IDX",
    ];
    mutate_with(
        "Waters",
        "160109 --srmAsSpectra",
        &source,
        &targets,
        160,
        &cfg,
    );
}

#[test]
fn waters_raw_dda_ion_mobility() {
    let Some(source) = fixture("Waters", "HDDDA_Short_noLM.raw") else {
        return;
    };
    let cfg = rawbridge_msdata::io::ReaderConfig {
        dda_processing: true,
        ..Default::default()
    };
    let targets = [
        "_FUNCTNS.INF",
        "_FUNC001.IDX",
        "_FUNC002.IDX",
        "_FUNC002.STS",
    ];
    mutate_with(
        "Waters",
        "HDDDA --ddaProcessing",
        &source,
        &targets,
        160,
        &cfg,
    );
}

/// Public MetaboLights MTBLS209 QC10.raw (Xevo TQ: SIR, MRM, MS2, PDA), under
/// `~/Data/public/rawbridge/waters/MTBLS209/raw/`: the small SIR, MRM and MS2 files only.
#[test]
fn waters_raw_sir_mrm_ms2() {
    let Some(source) = home()
        .map(|h| h.join("Data/public/rawbridge/waters/MTBLS209/raw/QC10.raw"))
        .filter(|p| p.exists())
    else {
        require_fixtures::skip("fixture Waters/MTBLS209 QC10.raw");
        return;
    };
    let targets = [
        "_FUNCTNS.INF",
        "_FUNC001.IDX",
        "_FUNC001.DAT",
        "_FUNC005.IDX",
        "_FUNC005.DAT",
        "_FUNC010.IDX",
        "_FUNC010.STS",
    ];
    let cfg = rawbridge_msdata::io::ReaderConfig {
        srm_as_spectra: true,
        ..Default::default()
    };
    mutate_source("Waters", "MTBLS209 QC10", &source, &targets, 160);
    mutate_with(
        "Waters",
        "MTBLS209 QC10 --srmAsSpectra",
        &source,
        &targets,
        160,
        &cfg,
    );
}

#[test]
fn waters_raw_ion_mobility() {
    mutate("Waters", "HDMRM_Short_noLM.raw", &[], 160);
}

#[test]
fn sciex_wiff() {
    mutate(
        "ABI",
        "PressureTrace1.wiff",
        &["", "PressureTrace1.wiff.scan"],
        160,
    );
}

#[test]
fn agilent_d() {
    mutate(
        "Agilent",
        "TOFsulfasMS4GHzDualMode+DADSpectra+UVSignal272-NoProfile.d",
        &[
            "AcqData/MSScan.bin",
            "AcqData/MSPeak.bin",
            "AcqData/MSTS.xml",
            "AcqData/Contents.xml",
            "AcqData/MSMassCal.bin",
            "AcqData/DAD1.sd",
            "AcqData/TCC1.cg",
        ],
        160,
    );
}

/// Agilent 6560 ion mobility: frames, frame methods, drift-bin records and their profiles.
#[test]
fn agilent_ims_d() {
    mutate(
        "Agilent",
        "ImsSynthAllIons.d",
        &[
            "AcqData/IMSFrame.bin",
            "AcqData/IMSFrameMeth.xml",
            "AcqData/MSScan.bin",
            "AcqData/MSProfile.bin",
            "AcqData/DefaultMassCal.xml",
        ],
        160,
    );
}

/// A public Agilent run under $RAWBRIDGE_PUBLIC_DATA (default ~/Data/public/rawbridge/agilent),
/// e.g. `MTBLS1334/STD_neg_MSMS_1min0069.d`; skipped when absent.
fn public_agilent(rel: &str) -> Option<PathBuf> {
    let root = std::env::var_os("RAWBRIDGE_PUBLIC_DATA")
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join("Data/public/rawbridge/agilent")))?;
    let p = root.join(rel);
    if !p.exists() {
        require_fixtures::skip(format!("public Agilent run {} is missing", p.display()));
        return None;
    }
    Some(p)
}

fn mutate_public_agilent(rel: &str, targets: &[&str], default_cases: usize) {
    if let Some(p) = public_agilent(rel) {
        mutate_source("Agilent", rel, &p, targets, default_cases);
    }
}

/// Agilent Targeted MS/MS (G6545B, negative; product-ion scans naming themselves).
#[test]
fn agilent_targeted_msms_d() {
    mutate_public_agilent(
        "MTBLS1334/STD_neg_MSMS_1min0069.d",
        &[
            "AcqData/MSScan.bin",
            "AcqData/MSPeak.bin",
            "AcqData/Contents.xml",
            "AcqData/Devices.xml",
            "AcqData/MSTS.xml",
        ],
        64,
    );
}

/// Agilent G6520A chip DDA: centroids only, scans without points, CapPump and NanoPump signals.
#[test]
fn agilent_6520_nano_pumps_d() {
    mutate_public_agilent(
        "PXD001507/HemocyteCellIngelS4_6.d",
        &[
            "AcqData/MSScan.bin",
            "AcqData/Devices.xml",
            "AcqData/CapPump1.cd",
            "AcqData/CapPump1.cg",
        ],
        64,
    );
}

/// Agilent calibrations saved after the acquisition (MSUserCal.bin and its index), in a copy of
/// PXD007772 made by scripts/agilent_user_calibration.py.
#[test]
fn agilent_user_calibration_d() {
    mutate_public_agilent(
        "user-calibration/160915KatESPsample11.d",
        &["AcqData/MSUserCalIndex.bin", "AcqData/MSUserCal.bin"],
        48,
    );
}

/// A 6560 run recalibrated by IM-MS Reprocessor (MSV000090864).
#[test]
fn agilent_ims_recalibrated_d() {
    mutate_public_agilent(
        "MSV000090864/60- Compound 14_1.d",
        &["AcqData/IMSFrame.bin", "AcqData/MSMassCal.bin"],
        32,
    );
}

/// Agilent triple quadrupole MRM with 12 bytes per point and one of 16, collision energies in the
/// acquisition method, transitions in retention time windows and of both polarities.
#[test]
fn agilent_mrm_d() {
    mutate_public_agilent(
        "PXD059148/6383DG_0717_019_F1.d",
        &["AcqData/MSScan.bin", "AcqData/MSPeak.bin"],
        64,
    );
    mutate_public_agilent(
        "MTBLS13463/20240205_AV005-AV148 NUCS_176.d",
        &[
            "AcqData/MSScan.bin",
            "AcqData/MRM NUCS new optim_long wash.m/192_1.xml",
        ],
        48,
    );
    mutate_public_agilent(
        "MSV000102622/MP0015_20260616_Sample3_6.d",
        &["AcqData/MSScan.bin", "AcqData/MSPeak.bin"],
        24,
    );
}

/// Agilent GC single quadrupole, full scans.
#[test]
fn agilent_single_quadrupole_d() {
    mutate_public_agilent(
        "MSV000090294/ABF_Pp_KM436_FAMEs_r3_12.D",
        &["AcqData/MSScan.bin", "AcqData/MSPeak.bin"],
        64,
    );
}

/// Agilent SIM: triple quadrupole, and single quadrupole with full scans in between.
#[test]
fn agilent_sim_d() {
    for run in ["sim/reserpine-two-ions.d", "sim/N3-one-segment.D"] {
        mutate_public_agilent(
            run,
            &[
                "AcqData/MSScan.bin",
                "AcqData/MSPeak.bin",
                "AcqData/Devices.xml",
            ],
            48,
        );
    }
}

/// A demultiplexed 6560 run, which stores its empty drift scans (MSV000103159).
#[test]
fn agilent_ims_demultiplexed_d() {
    mutate_public_agilent(
        "MSV000103159/S815172745.d.DeMP.d",
        &[
            "AcqData/IMSFrame.bin",
            "AcqData/IMSFrameMeth.xml",
            "AcqData/MSScan.bin",
        ],
        24,
    );
}

/// 6560 grids that start below m/z 5, and all-ions frames at a fixed energy (edited copies).
#[test]
fn agilent_ims_edited_d() {
    for run in ["edited/low-mz.d", "edited/fixed-energy.d"] {
        mutate_public_agilent(
            run,
            &[
                "AcqData/IMSFrame.bin",
                "AcqData/IMSFrameMeth.xml",
                "AcqData/DefaultMassCal.xml",
                "AcqData/MSProfile.bin",
            ],
            64,
        );
    }
}

/// Agilent Q-TOF profiles only, recalibrated (G6520B, MSV000090781). 589 MB: in release only.
#[test]
#[cfg_attr(debug_assertions, ignore = "589 MB run; run with --release")]
fn agilent_profile_only_d() {
    mutate_public_agilent(
        "MSV000090781/210923_BlankMeOH_1_10uL_75-100.d",
        &[
            "AcqData/MSScan.bin",
            "AcqData/MSUserCalIndex.bin",
            "AcqData/MSUserCal.bin",
        ],
        24,
    );
}

/// Agilent Q-TOF All Ions with DAD and pumps (G6546A, MTBLS8088). The run is 293 MB: one case
/// reads it in about 11 s in release and past 30 s in a debug build, so it runs in release.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "293 MB run: each case passes 30 s in a debug build; run with --release"
)]
fn agilent_all_ions_dad_pumps_d() {
    mutate_public_agilent(
        "MTBLS8088/P_UV2_2_allions.d",
        &[
            "AcqData/MSScan.bin",
            "AcqData/Contents.xml",
            "AcqData/Devices.xml",
            "AcqData/DAD1.cd",
            "AcqData/DAD1.cg",
            "AcqData/BinPump1.cd",
            "AcqData/IsoPump1.cd",
            "AcqData/MSMassCal.bin",
        ],
        48,
    );
}

/// Agilent 6560 ion mobility from an instrument (G6560A, MTBLS427).
#[test]
fn agilent_ims_g6560a_d() {
    mutate_public_agilent(
        "MTBLS427/20150813_1_pos_GC.d",
        &[
            "AcqData/IMSFrame.bin",
            "AcqData/IMSFrameMeth.xml",
            "AcqData/MSScan.bin",
            "AcqData/Contents.xml",
            "AcqData/Devices.xml",
        ],
        64,
    );
}

/// mzMLb written by pwiz (libhdf5: version 2 superblock, B-tree chunk indexes).
#[test]
fn hdf5_mzmlb_pwiz() {
    if let Some(p) = hdf5_fixture("out", "DDA_IsolationWindow", "mzmlb", "mzMLb") {
        mutate_source("HDF5", "DDA_IsolationWindow.mzMLb (pwiz)", &p, &[""], 160);
    }
}

/// mz5 written by pwiz: compound datasets with variable-length members in the global heap.
#[test]
fn hdf5_mz5_pwiz() {
    if let Some(p) = hdf5_fixture("out", "BSA-FT-ETD", "mz5", "mz5") {
        mutate_source("HDF5", "BSA-FT-ETD.mz5 (pwiz)", &p, &[""], 160);
    }
}

/// mzMLb written by msconvert-rs (hdf5-pure: version 3 superblock, extensible arrays).
#[test]
fn hdf5_mzmlb_hdf5_pure() {
    if let Some(p) = hdf5_fixture("candidate", "DDA_IsolationWindow", "mzmlb", "mzMLb") {
        mutate_source(
            "HDF5",
            "DDA_IsolationWindow.mzMLb (hdf5-pure)",
            &p,
            &[""],
            160,
        );
    }
}

#[test]
fn shimadzu_lcd() {
    mutate("Shimadzu", "10nmol_Negative_MS_ID_ON_055.lcd", &[""], 16);
}

/// Overwrite header-sized fields at the start of each OLE stream of `fixture` whose path starts
/// with one of `prefixes` (record headers sit mid-file in a compound file, out of reach of the
/// file-level dense overwrites), `cases` cases spread over the streams.
fn mutate_streams(vendor: &str, name: &str, prefixes: &[&str], default_cases: usize) {
    let Some(source) = fixture(vendor, name) else {
        return;
    };
    mutate_streams_source(vendor, name, &source, prefixes, default_cases);
}

/// [`mutate_streams`] of the compound file at `source`.
fn mutate_streams_source(
    vendor: &str,
    name: &str,
    source: &Path,
    prefixes: &[&str],
    default_cases: usize,
) {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let cases = env_usize("ROBUSTNESS_CASES", default_cases);
    let scratch = tempfile::tempdir().unwrap();
    let path = scratch.path().join(source.file_name().unwrap());
    copy_with_siblings(source, scratch.path());
    let streams: Vec<String> = {
        let file = cfb::open(&path).unwrap();
        file.walk()
            .filter(|e| e.is_stream() && e.len() >= 8)
            .map(|e| e.path().to_string_lossy().replace('\\', "/"))
            .filter(|p| prefixes.iter().any(|x| p.starts_with(x)))
            .collect()
    };
    let started = std::time::Instant::now();
    let per_stream = (cases / streams.len().max(1)).max(2);
    let mut failures = Vec::new();
    let mut run = 0;
    for stream in &streams {
        let original = {
            let mut file = cfb::open(&path).unwrap();
            let mut s = file.open_stream(stream).unwrap();
            let mut b = Vec::new();
            std::io::Read::read_to_end(&mut s, &mut b).unwrap();
            b
        };
        for i in 0..per_stream.min(original.len() / 4) {
            let at = (i * 4) % 128;
            let pattern = PATTERNS[i % 2];
            let mut bytes = original.clone();
            for (k, b) in pattern.iter().enumerate() {
                if let Some(slot) = bytes.get_mut(at + k) {
                    *slot = *b;
                }
            }
            write_stream(&path, stream, &bytes);
            run += 1;
            let label = format!("{stream} @{at} {pattern:?}");
            match run_case(&path, &rawbridge_msdata::io::ReaderConfig::default()) {
                Outcome::Done => {}
                Outcome::Panic(message) => failures.push(format!("PANIC {label}: {message}")),
                Outcome::HugeAlloc(n) => failures.push(format!("ALLOC {n} bytes {label}")),
                Outcome::Hang => {
                    failures.push(format!("HANG (>{CASE_TIMEOUT:?}) {label}"));
                    break;
                }
            }
        }
        write_stream(&path, stream, &original);
    }
    eprintln!(
        "{vendor}/{name}: {run} stream-header cases over {} streams, {} failures, {:.1?}",
        streams.len(),
        failures.len(),
        started.elapsed()
    );
    assert!(
        failures.is_empty(),
        "{vendor}/{name}: {} of {run} stream-header cases failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

fn write_stream(path: &Path, stream: &str, bytes: &[u8]) {
    let mut file = cfb::open_rw(path).unwrap();
    let mut s = file.open_stream(stream).unwrap();
    std::io::Write::write_all(&mut s, bytes).unwrap();
    std::io::Write::flush(&mut s).unwrap();
    drop(s);
    file.flush().unwrap();
}

#[test]
fn shimadzu_lcd_stream_headers() {
    mutate_streams(
        "Shimadzu",
        "10nmol_Negative_MS_ID_ON_055.lcd",
        &["/QTFL RawData/Centroid Data", "/QTFL RawData/Profile Data"],
        16,
    );
}

/// The pwiz triple-quadrupole SRM fixture (`TLM Raw Data`, zlib blocks).
const SHIMADZU_SRM: &str = "20140312_六mix_column_1 (scheduled) 一个试.lcd";

#[test]
fn shimadzu_srm_lcd() {
    mutate("Shimadzu", SHIMADZU_SRM, &[""], 16);
}

#[test]
fn shimadzu_srm_stream_headers() {
    mutate_streams("Shimadzu", SHIMADZU_SRM, &["/TLM Raw Data"], 48);
}

/// An SRM file of an older LabSolutions, with uncompressed blocks and its parameters in the method,
/// a Q-TOF file with centroids only and longer scan headers, and triple-quadrupole SIM and product
/// ion scans: public MSV000079642, MSV000100201 and MSV000095616 under `~/Data/public/rawbridge/shimadzu`, skipped when absent.
#[test]
fn shimadzu_public_layouts_lcd() {
    for (name, file) in [
        ("MSV000079642", "control_laboratory_MG_S6_strain_2.lcd"),
        ("MSV000100201", "20240904_ED875.lcd"),
        (
            "MSV000095616",
            "SM_Endo_Batch_TrialEtOAcExtracts_15_injection10_MeOHBlank_1_001.lcd",
        ),
    ] {
        let Some(p) = home().map(|h| {
            h.join("Data/public/rawbridge/shimadzu")
                .join(name)
                .join(file)
        }) else {
            require_fixtures::skip(format!("Shimadzu {name}: no HOME or USERPROFILE"));
            return;
        };
        if !p.exists() {
            require_fixtures::skip(format!("{} is missing", p.display()));
            continue;
        }
        mutate_source("Shimadzu", &format!("{file} ({name})"), &p, &[""], 8);
    }
}

/// A single-quadrupole LCMS-2020 file (`Mass Raw Data`): public MetaboLights MTBLS1960
/// `st.lcd` under `~/Data/public/rawbridge/shimadzu`, skipped when absent.
#[test]
fn shimadzu_single_quad_lcd() {
    let Some(p) = home().map(|h| h.join("Data/public/rawbridge/shimadzu/MTBLS1960/st.lcd")) else {
        require_fixtures::skip("Shimadzu MTBLS1960/st.lcd: no HOME or USERPROFILE");
        return;
    };
    if !p.exists() {
        require_fixtures::skip(format!("{} is missing", p.display()));
        return;
    }
    mutate_source("Shimadzu", "st.lcd (MTBLS1960)", &p, &[""], 16);
}

/// Public UIMF files under `~/Data/public/rawbridge/uimf`, skipped when absent: MS1 and MS2
/// frames in the legacy tables, and the `Frame_Params` tables.
fn mutate_uimf(name: &str, default_cases: usize) {
    let Some(p) = home().map(|h| h.join("Data/public/rawbridge/uimf").join(name)) else {
        require_fixtures::skip(format!("UIMF {name}: no HOME or USERPROFILE"));
        return;
    };
    if !p.exists() {
        require_fixtures::skip(format!("{} is missing", p.display()));
        return;
    }
    mutate_source("UIMF", name, &p, &[""], default_cases);
}

#[test]
fn uimf_legacy_tables() {
    mutate_uimf("BSA_10ugml_CID.UIMF", 96);
}

#[test]
fn uimf_frame_params_tables() {
    mutate_uimf("QC_Shew_16_01_Run-3_25Jul16_Oak_16-03-14_Excerpt.uimf", 24);
}

/// pwiz's Mobilion test file, with and without `combineIonMobilitySpectra`.
#[test]
fn mobilion_mbi() {
    let dir = "Mobilion/Reader_Mobilion_Test.data/2024-02-16-16.02.20-CCS Calibration_02.mbi";
    let Some(p) = home().map(|h| {
        h.join(".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers")
            .join(dir)
    }) else {
        require_fixtures::skip("Mobilion: no HOME or USERPROFILE");
        return;
    };
    if !p.exists() {
        require_fixtures::skip(format!("{} is missing", p.display()));
        return;
    }
    for combine_ion_mobility_spectra in [true, false] {
        let config = rawbridge_msdata::io::ReaderConfig {
            combine_ion_mobility_spectra,
            ..Default::default()
        };
        mutate_source_with("Mobilion", "CCS Calibration_02.mbi", &p, &[""], 48, &config);
    }
}

#[test]
fn sciex_wiff_stream_headers() {
    mutate_streams("ABI", "PressureTrace1.wiff", &["/"], 48);
}

/// A public SCIEX file under `~/Data/public/rawbridge/sciex/<accession>/` (the round-2 modes'
/// oracle inputs), skipped when absent.
fn public_sciex(accession: &str, wiff: &str) -> Option<PathBuf> {
    let Some(p) = home().map(|h| h.join(format!("Data/public/rawbridge/sciex/{accession}/{wiff}")))
    else {
        require_fixtures::skip(format!("SCIEX {accession}/{wiff}: no HOME or USERPROFILE"));
        return None;
    };
    if !p.exists() {
        require_fixtures::skip(format!("{} is missing", p.display()));
        return None;
    }
    Some(p)
}

/// Bytes of the `.wiff` and its `.wiff.scan`, then the `.wiff`'s stream headers.
fn sciex_public(accession: &str, wiff: &str, cases: usize, stream_cases: usize) {
    let Some(p) = public_sciex(accession, wiff) else {
        return;
    };
    let scan = format!("{wiff}.scan");
    let name = format!("{wiff} ({accession})");
    mutate_source("ABI", &name, &p, &["", &scan], cases);
    if stream_cases > 0 {
        mutate_streams_source("ABI", &name, &p, &["/"], stream_cases);
    }
}

/// Scheduled MRM switching polarity between experiments (QTRAP 6500).
#[test]
fn sciex_wiff_polarity_switching_mrm() {
    sciex_public("MTBLS14720", "e11.wiff", 64, 48);
}

/// Twenty samples: a run finds its own through `SampleIdxTable`.
#[test]
fn sciex_wiff_many_samples() {
    sciex_public("ZEN22807392", "Data_1_4-HNE_SWY_CRFD_20.wiff", 64, 48);
}

/// Scheduled MRM without stored windows (QTRAP 6500+; Triple Quad 7500, three experiments).
#[test]
fn sciex_wiff_scheduled_mrm_method_windows() {
    sciex_public("ZEN7845394", "QC-1.wiff", 64, 48);
    sciex_public("MTBLS14273", "001_Blank_1.wiff", 64, 48);
}

/// Enhanced MS, enhanced resolution and EPI scans (4000 QTRAP).
#[test]
fn sciex_wiff_ion_trap_survey_with_epi() {
    let wiff = "02222013_Ecoli_MP_standardCond_chymo_wash2.wiff";
    sciex_public("PXD001824", wiff, 48, 48);
}

/// Precursor ion and neutral loss scans over three periods (QTRAP 5500).
#[test]
fn sciex_wiff_periods() {
    let wiff = "51803_R014_SGP_PL_20121126.wiff";
    let Some(p) = public_sciex("MTBLS143", wiff) else {
        return;
    };
    let name = format!("{wiff} (MTBLS143)");
    mutate_source("ABI", &name, &p, &["", &format!("{wiff}.scan")], 32);
}

/// Negative-polarity MRM (QTRAP 5500).
#[test]
fn sciex_wiff_negative_mrm() {
    sciex_public("ZEN22807392", "Data_1_4-HNE_SWY_CRFD_20.wiff", 64, 48);
}

/// Per-sample acquisition methods: Q1, product ion and MRM samples in one file (QTRAP 5500).
#[test]
fn sciex_wiff_q1_and_product_ion_scans() {
    sciex_public("MTBLS15115", "C13-AKG-NEG.wiff", 64, 64);
}

/// MRM-triggered EPI (QTRAP 5500).
#[test]
fn sciex_wiff_mrm_triggered_epi_5500() {
    sciex_public("PXD009850", "B5801_rep2.wiff", 48, 48);
}

/// MRM-triggered EPI (QTRAP 6500+).
#[test]
fn sciex_wiff_mrm_triggered_epi_6500_plus() {
    sciex_public("PXD022088", "Rcor2KOESC1.wiff", 48, 48);
}

/// SWATH with rolling collision energy (TripleTOF 5600, 87,000 spectra: few cases).
#[test]
fn sciex_wiff_swath_rolling_ce() {
    sciex_public("PXD066161", "SWATH_mFPE_no_15.wiff", 16, 0);
}

/// Fixed precursors (TripleTOF 6600): stream headers only, the scan file is 196 MB.
#[test]
fn sciex_wiff_fixed_precursors() {
    let wiff = "20150520_MRM_HIS_AS_13_S6_240min_prop_try.wiff";
    let Some(p) = public_sciex("PXD002537", wiff) else {
        return;
    };
    let dir = "/MethodSubtree/Method1/DeviceMethod0/";
    mutate_streams_source(
        "ABI",
        &format!("{wiff} (PXD002537)"),
        &p,
        &[
            &format!("{dir}SWATHMethod"),
            &format!("{dir}Period0/Experiment1/"),
        ],
        16,
    );
}

/// Data-dependent QSTAR Elite, the mass spectrometer in the method's second device.
#[test]
fn sciex_wiff_qstar_elite() {
    sciex_public("PXD001561", "110606_phosbabu_c2.wiff", 16, 16);
}

/// The scans in the `.wiff` itself, without a `.wiff.scan`.
#[test]
fn sciex_wiff_scans_inside() {
    let wiff = "KIT3-0-5504_1020804084_71_1_1_1_00_1020803910.wiff";
    let Some(p) = public_sciex("MTBLS664", wiff) else {
        return;
    };
    let name = format!("{wiff} (MTBLS664)");
    mutate_source("ABI", &name, &p, &[""], 64);
    mutate_streams_source("ABI", &name, &p, &["/"], 64);
}

/// Negative-polarity SWATH (TripleTOF 5600).
#[test]
fn sciex_wiff_negative_swath() {
    sciex_public("MTBLS851", "fresh_Mar1_neg.wiff", 16, 0);
}

/// Precursor ion and neutral loss scans (QTRAP 5500, 51 experiments a method): bytes of both
/// files, then the stream headers of the first precursor ion and the neutral loss experiment.
#[test]
fn sciex_wiff_precursor_ion_and_neutral_loss() {
    let wiff = "51803_R014_SGN_PL_20121126.wiff";
    let Some(p) = public_sciex("MTBLS143", wiff) else {
        return;
    };
    let name = format!("{wiff} (MTBLS143)");
    mutate_source("ABI", &name, &p, &["", &format!("{wiff}.scan")], 32);
    mutate_streams_source(
        "ABI",
        &name,
        &p,
        &[
            "/MethodSubtree/Method1/DeviceMethod0/Period0/Experiment0/",
            "/MethodSubtree/Method1/DeviceMethod0/Period0/Experiment50/",
            "/SampleTable",
        ],
        48,
    );
}
