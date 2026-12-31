# rawbridge

Open every mass-spec instrument file without vendor software, licences or Windows.

`rawbridge` is the spectra API over the rawbridge reader crates: one call opens a Thermo, Bruker,
Waters, SCIEX, Agilent or Shimadzu acquisition, or an mzML, mzMLb or MGF file, and hands back
spectra a search engine can use. Its first consumer is sage-plus.

rawbridge is not affiliated with or endorsed by Thermo Fisher Scientific, Bruker, Waters, SCIEX,
Agilent or Shimadzu. Product names are trademarks of their owners and are used only to say which
files are read.

## API

```rust
pub fn open(path: impl AsRef<Path>) -> Result<Run>;
pub fn open_with(path: impl AsRef<Path>, settings: &Settings) -> Result<Run>;
pub fn detect(path: impl AsRef<Path>) -> Result<Format>;

impl Run {                                        // Run: Send + Sync
    pub fn format(&self) -> Format;
    pub fn path(&self) -> &Path;
    pub fn len(&self) -> usize;
    pub fn is_empty(&self) -> bool;
    pub fn get(&self, index: usize) -> Result<Spectrum>;
    pub fn get_metadata(&self, index: usize) -> Result<Spectrum>;   // no peaks decoded
    pub fn spectra(&self) -> impl Iterator<Item = Result<Spectrum>> + '_;
    pub fn ms_level(&self, ms_level: u8) -> impl Iterator<Item = Result<Spectrum>> + '_;
    pub fn get_at_level(&self, index: usize, ms_level: u8) -> Result<Option<Spectrum>>;
    pub fn headers(&self) -> impl Iterator<Item = Result<Spectrum>> + '_;   // no peaks decoded
    pub fn find(&self, native_id: &str) -> Option<usize>;
    #[cfg(feature = "rayon")]
    pub fn par_spectra(&self) -> impl IndexedParallelIterator<Item = Result<Spectrum>> + '_;
    pub fn settings_used(&self) -> &Settings;
    pub fn read_report(&self) -> ReadReport;
    #[cfg(feature = "bruker-frames")]
    pub fn tdf(&self) -> Result<&bruker::TdfReader>;                 // timsTOF frames
}

#[cfg(feature = "bruker-frames")]
pub mod bruker { pub use rawbridge_bruker::tdf::*; pub fn open_tdf(path) -> Result<TdfReader>; }
```

Every call takes `&self`: share one `Run` across threads (`Arc<Run>` or scoped threads, or
`par_spectra`). Nothing loads a whole file; `spectra()` holds one spectrum at a time.

`ms_level(2)` yields the MS2 spectra only, asks for no other peaks, and counts each spectrum it
yields once in the read report; `get_at_level(i, 2)` is the same for one index, for use from several
threads. `headers()` is `get_metadata` of every spectrum. `find(id)` gives the index of the spectrum with
that native id without reading one.

Metadata are cheap for Thermo and Bruker BAF only. For the other vendors they include values computed
from the peaks (base peak, total ion current, number of points), so `headers()` takes about as long as
`spectra()`. To read one MS level use `ms_level`, not `headers()` and then `get()`.

Waters and Agilent runs, and mzML written from any run, can hold spectra of a diode array detector:
ultraviolet absorption, with wavelengths in nm in `mz`. They have `ms_level` 0, so no MS level filter
picks them up; `ms_level(0)` gives them, `spectra()` and `get()` return them with the rest, and a note in the
read report says how many were read. (Thermo diode array data are not returned as spectra.)

Small lossless helpers on the values:

- `Spectrum::drop_zero_intensity()` removes the points of zero intensity, with their m/z,
  ion mobility and quadrupole range.
- `Precursor::mz()` is the selected m/z, else the isolation target.
- `Precursor::isolation_window()` is the window as an m/z range, `None` when the file does not give the
  target and both offsets, or gives a window without width.

`Spectrum` (all public fields):

| Field | Type | Notes |
|---|---|---|
| `index`, `native_id` | `usize`, `String` | native id as msconvert writes it |
| `ms_level` | `u8` | 0 only for spectra of a diode array detector (below); 1 for a mass spectrum whose file states no level or 0 |
| `rt` | `f64` | retention time in **seconds** (`rt_minutes()` for minutes) |
| `polarity` | `Polarity` | `Positive`, `Negative`, `Unknown` |
| `centroided` | `bool` | false for profile data |
| `mz`, `intensity` | `Vec<f64>`, `Vec<f32>` | wavelengths in nm for spectra of a diode array detector |
| `ion_mobility` | `Option<IonMobilityArray>` | per-peak values with their unit: 1/K0 in V·s/cm², or drift time in ms. Combined frames keep them through `peak_picking`, and are then in m/z order; `cwt` picks across scans and returns none, with a warning |
| `scan_ion_mobility` | `Option<IonMobility>` | the scan's own mobility, when the spectrum is one mobility scan; `None` for a combined frame |
| `quadrupole_range` | `Option<QuadrupoleRangeArray>` | the m/z range (`lower`, `upper`) a scanning quadrupole passed for each peak: combined Waters SONAR and Bruker Synchro-PASEF frames. Kept through `peak_picking` as `ion_mobility` |
| `ion_mobility_range` | `Option<(f64, f64)>` | (lower, upper) 1/K0 a combined timsTOF spectrum covers; for PASEF MS2, the range of the isolation |
| `faims_cv`, `injection_time_ms`, `tic`, `base_peak_mz`, `base_peak_intensity` | `Option<f64>` | FAIMS CV in volts, injection time in ms. `tic` and the base peak are `None` for a part of a timsTOF frame (a PASEF isolation window, a single mobility scan), `tic` also for a single drift or SONAR bin of a Waters scan: the file has the values of the whole only |
| `scan_window`, `filter_string` | `Option<(f64, f64)>`, `Option<String>` | Thermo filter string when present |
| `mass_analyzer` | `Option<MassAnalyzer>` | the analyzer that recorded the spectrum, as msconvert reports it (below); `None` when the file does not say |
| `precursors` | `Vec<Precursor>` | selected m/z, isolation target and lower/upper offsets, charge, intensity, ion mobility, activation (`Vec<Dissociation>`), collision energy (NCE flag), precursor scan id |
| `metadata_only` | `bool` | peaks deliberately not decoded (`get_metadata`, MS1 with `decode_ms1 = false`) |

`Run::info()` gives `RunInfo`: `instrument_model`, `serial_number`, `start_time` (ISO 8601, with a time zone only when the
file states one), the acquisition `software` and the `acquisition` type (`Dda`, `Dia`, `Prm`, `Srm`), as the file states
them. What it does not say is `None` or `Unknown`. That includes the type of ordinary data-independent Thermo runs: look at
the isolation windows of their spectra.

It also describes the instrument in PSI-MS terms (`CvTerm`: `accession`, `name`), the ones msconvert writes:

| field | content |
|---|---|
| `instrument_model_term` | the model (`Q Exactive Orbitrap` is MS:1001911 "Q Exactive") or its series; `None` where msconvert has only a manufacturer's general term (Waters, Agilent) |
| `instrument_configurations` | ion source, analyzers and detectors, one entry per way to measure a spectrum: an Orbitrap Fusion has an Orbitrap and an ion trap one. Empty for Waters and UIMF |
| `ion_mobility_type` | drift time, inverse reduced ion mobility or FAIMS compensation voltage; `None` without ion mobility, and for mzML, MGF, mzMLb and mz5 |
| `sample_id` | the sample id (Thermo), the sample name (Agilent), the run's sample (mzML) |

Where msconvert writes a value the file does not state, it is missing here: the ion source of SCIEX, Shimadzu and Mobilion
files is always electrospray in its output. Wrong values are corrected: a Bruker impact is not of the maXis series, a
Shimadzu single or triple quadrupole is not a Q-TOF, and an Agilent Jet Stream source is electrospray, not nanoelectrospray.

`rawbridge::read_run_info(path)` gives the same without spectra. It reads only the header of a Thermo file, whatever its
size, so what its scans tell is missing there: `acquisition` is always `Unknown`, the ion sources and the `ion_mobility_type`
are `None`, and an instrument with an unknown model has no configurations. Files of other formats are opened. On the command
line: `rawbridge info --json FILE...`.

`Run::chromatograms()` gives the chromatograms, the ones msconvert writes, with `len()`, `get(i)` and
`iter()`. SRM/MRM data are chromatograms unless `srm_as_spectra` is set (SCIEX and Agilent), so an SRM run can have no
spectra at all.

```rust,no_run
let run = rawbridge::open("srm.raw")?;
for c in run.chromatograms()?.iter() {
    let c = c?;
    println!("{} {:?} {} points", c.native_id, c.kind, c.time.len());
}
# Ok::<(), rawbridge::Error>(())
```

`Chromatogram` has `kind` (`Tic`, `BasePeak`, `Srm`, `Sim`, `Absorption`, `Emission`, `Pressure`, `FlowRate`,
`Temperature`, `Other`), `time` in **seconds**, `values` with their `unit`, `polarity`, `precursor_mz` (Q1),
`product_mz` (Q3) and `collision_energy`. MGF has none. Thermo needs the feature `thermo-msconvert`.

`MassAnalyzer` is a PSI-MS mass analyzer type with `accession()` and `name()`: `Orbitrap`
(MS:1000484), `Fticr` (MS:1000079), `Tof` (MS:1000084), `Astral` (MS:1003379), `Quadrupole`
(MS:1000081), `QuadrupoleIonTrap` (MS:1000082), `RadialEjectionLinearIonTrap` (MS:1000083),
`AxialEjectionLinearIonTrap` (MS:1000078), `LinearIonTrap` (MS:1000291), `IonTrap`
(MS:1000264), `MagneticSector` (MS:1000080), `Other { accession, name }`; `is_ion_trap()`. It
is the last analyzer of the instrument configuration msconvert assigns the scan (its
`instrumentConfigurationRef`), so a Q-TOF scan is `Tof`, and on an Orbitrap Fusion an FTMS scan
is `Orbitrap` and an ITMS scan `RadialEjectionLinearIonTrap`. Thermo follows ProteoWizard
exactly, through `rawbridge_thermo::pwiz` (shared with the Thermo adapter): the
model comes from the InstID block, and a file whose model pwiz does not recognise (anonymised
files) gets FT-ICR for FTMS scans and a single configuration from the first scan's analyzer,
so later scans of another analyzer have none. Waters: always `None` (pwiz's Waters
configuration has no components).

Errors are one `thiserror` enum, `Error`, that fails closed and names the path: `Io`,
`UnknownFormat`, `FeatureDisabled` (names the cargo feature to enable), `Unsupported`, `Truncated`,
`Reader`, `Spectrum`, `Decode`, `Chromatogram`. Two are about the caller and name what was given:
`Settings` (the setting) and `IndexOutOfRange`. `Decode` keeps a reader's typed error as its `source`
(Thermo: a `rawbridge_thermo::Error` to downcast) with a category; `Error::kind()` gives every
error's `ErrorKind` (`Io`, `Corrupt`, `Unsupported`, `InvalidInput`, `Other`). A spectrum that
fails to decode is an `Err` item; the stream goes on.

`ReadReport` (serde) counts every spectrum once, at the best it was read (with peaks, else metadata
only, else failed), however often it is read: spectra in the run, read, metadata-only, by MS level, failed with each
failure kind and count, dropped peaks, spectra returned empty although the file has a profile for them
(`empty_profile_only`, Thermo), MSn without a precursor m/z, what the file holds that is not
a spectrum of this run (`excluded`: Thermo SIM scans with `include_sim = false`; SRM/MRM transitions
and SIM ions read as chromatograms under msconvert's defaults; the other samples of a multi-sample
WIFF, and SCIEX scans of an incomplete last cycle; Waters lock mass scans with `ignore_calibration_scans = true`, and the scans of Waters functions
that give no spectra: SRM/MRM, SIM, neutral loss and gain, unknown types, no `.DAT` file, a lock mass
function without a known calibration), and notes on how the file was read. The notes also hold every warning the reader printed to
stderr, once each, as `warning: ...` (for example UIMF drift times that are not physical, or a TIC that
is not reproduced): those of opening the file at once, those of a spectrum after it is read.

## Format detection

From content, not the extension:

| Content | Format |
|---|---|
| file starting `01 A1` + `Finnigan` (UTF-16) | Thermo `.raw` |
| directory with `_FUNC*.DAT` | Waters `.raw` |
| directory with `analysis.tdf` / `analysis.tsf` / `analysis.baf` (or the file itself, bare or with a directory) | Bruker TDF / TSF / BAF (before `AcqData/`) |
| directory with `AcqData/` holding `MSPeak.bin` or `MSProfile.bin` | Agilent `.d` |
| OLE compound file with `SampleSubtree`/`SampleTable` | SCIEX `.wiff` |
| OLE compound file with `GUMM_Information` or `* Raw Data` storages | Shimadzu `.lcd` |
| SQLite file with a `Frame_Scans` table | UIMF |
| HDF5 file with a `data-cubes` group | Mobilion `.mbi` |
| HDF5 file with an `mzML` dataset | mzMLb |
| HDF5 file with mz5's datasets (`FileInformation`, `Run`, ...) | mz5 (feature `mzmlb`) |
| `<mzML` / `<indexedmzML` in the first 64 KiB | mzML |
| a `BEGIN IONS` line | MGF |
| `.wiff2` extension (no fixed signature) | SCIEX WIFF2 (recognised, refused as unsupported, as `rawbridge convert` does) |

## Features

| Feature | Default | Reads | Pulls in |
|---|---|---|---|
| `thermo` | yes | Thermo `.raw`, directly | rawbridge-thermo |
| `thermo-msconvert` | yes | Thermo chromatograms (`Run::chromatograms`); lets `thermo.precursors = "msconvert"` take precursors from the msconvert Thermo adapter | Thermo adapter (module `adapters::thermo`) |
| `bruker` | yes | Bruker `.d` spectra (TDF, TSF, BAF) + timsTOF frames | `bruker-frames` + the Bruker adapters (rawbridge-bruker `baf` too) |
| `bruker-frames` | via `bruker` | timsTOF frames only (`Run::tdf`, `bruker::open_tdf`, `bruker::TsfReader`) | rawbridge-bruker (TDF) |
| `bruker-minitdf` | no | ProteoScape miniTDF spectra (`bruker::MiniTdfReader`) | Parquet |
| `mzml` | yes | mzML | rawbridge-formats (feature `mzml`) |
| `mgf` | yes | MGF | rawbridge-formats (feature `mgf`) |
| `waters`, `sciex`, `agilent`, `shimadzu` | no | that vendor | the vendor's adapter + rawbridge-<vendor> |
| `uimf` | no | PNNL UIMF (ion mobility TOF) | rawbridge-bruker (its SQLite reader) |
| `mzmlb` | no | mzMLb, mz5 | rawbridge-formats (feature `hdf5fmt`, pure Rust) |
| `rayon` | no | `Run::par_spectra` | rayon |
| `all-formats` | no | everything above | |

`default-features = false, features = ["thermo", "bruker-frames"]` is the leanest build: the two
reader crates and nothing of the msconvert layer. Any adapter-backed feature brings its in-memory
model (rawbridge-msdata, rawbridge-cv with the PSI-MS term table) and rawbridge-filters (peak
picking); no CLI is linked, and of rawbridge-formats only the formats named (mzML/MGF readers share
a module with their writers).

The vendor adapters (pwiz `Reader_*` semantics over the decoder crates) are the module `adapters`, behind the vendor features. It is public only
for rawbridge-cli and the workspace tests, hidden from the docs and not covered by semver.

## Settings

`Settings` has what applies to every format, and one serde struct per vendor
(`#[serde(default, deny_unknown_fields)]`, so a config names only what it changes). In Rust, assign to
the fields of `Settings::default()`: the structs are `#[non_exhaustive]`, so fields can be added.
`Run::settings_used()` returns the whole struct as applied; only the detected vendor's section
matters (`Format::vendor()`).

| Section | Field | Default | Why this default |
|---|---|---|---|
| (all formats) | `combine_ion_mobility_spectra` | `true` | One spectrum per scan or frame (timsTOF: per frame, or precursor or window of a PASEF frame) with the ion mobility of every peak, for Bruker timsTOF, Waters, Agilent, Mobilion and UIMF. `false` gives one spectrum per mobility scan, msconvert's default and millions on a real run. msconvert has no combined UIMF frames; their native id here is `frame=N frameType=T`. No effect on the frames of `Run::tdf`. |
| (all formats) | `decode_ms1` | `true` | `false` returns MS1 spectra as metadata only (retention time, no peaks) and the others with peaks, for searches of MS2 spectra. No effect on the frames of `Run::tdf`. |
| `thermo` | `centroid` | `true` | sage-plus reads with `include_profile = false`: profile scans give the instrument's stored centroids. Scans stored without centroids: see `peak_picking`. `false` returns profile points, as msconvert writes without `peakPicking vendor`. |
| `thermo` | `include_sim` | `true` | sage-plus-raw returns every scan. `false` leaves SIM scans out as msconvert does (it makes them chromatograms) and counts them in `ReadReport::excluded`. |
| `thermo` | `precursors` | `"reader"` | sage-plus-raw's one precursor per scan. `"msconvert"` (feature `thermo-msconvert`) applies pwiz's rules: one precursor per MSX/SPS window, monoisotopic m/z outside the isolation window reset, isolation width from the method, precursor intensity, precursor scan by search. |
| `bruker` | `pass_entire_dia_pasef_frame` | `false` | msconvert's default. |
| `bruker` | `ddapasef_ms2` | `"per_frame"` | One MS2 spectrum per frame and precursor, as msconvert. `{"per_precursor": {}}`: one per ddaPASEF precursor, summed over its frames (below). |
| `waters` | `ignore_calibration_scans` | `false` | msconvert's default: the scans of the lock mass function come back as MS1 spectra among the sample's. They hold the reference compound, not the sample, so in MS1 quantification they add points without the analyte to extracted ion chromatograms and add to the TIC. Set `true` for quantification: the scans are left out and counted in `ReadReport::excluded`. |
| `sciex` | `srm_as_spectra`; `sample` | `false`; `0` | msconvert's defaults. `sample` picks the sample of a multi-sample WIFF (0-based); the report lists the others. |
| `agilent` | `sim_as_spectra`, `srm_as_spectra` | `false` ×2 | msconvert's defaults. |
| (all formats) | `denoise` | `[]` | A list of rules for centroided spectra (timsTOF frames included), below. Off. |
| `peak_picking` | `enabled` | `false` | Off: spectra come back as the reader gives them, profile included. On: profile spectra are centroided by msconvert's `peakPicking` filter (below); for Thermo, the scans stored without centroids. |
| `peak_picking` | `algorithm` | `"local_maximum"` | pwiz's local maximum picker (window 3), `peakPicking true`. `"cwt"`: pwiz's CantWaiT wavelet picker with its defaults (snr 1, peak spacing 0.1). `"gaussian"`: rawbridge's own Gaussian fit picker (fitted m/z), not in pwiz. |
| `peak_picking` | `ms_levels` | `"1-"` | MS levels to centroid, a pwiz int_set (`"2-"`: MS2 and up). msconvert's default. |

Mobilion `.mbi`: a file with `residual_terms` and no `mz_residual_terms` (older files): the
residual m/z correction it stores is not applied, as in msconvert, and m/z can be more than 100
ppm off (up to 137 ppm in the one public file with it). Opening it prints a warning.

### Basic denoising (`denoise`)

Each rule names MS levels and limits; a spectrum goes through every rule of its level, in order, after
centroiding. The limits of a rule apply in this order:

| Field | Keeps |
|---|---|
| `min_intensity` | peaks of at least this intensity |
| `min_relative_intensity` | peaks of at least this fraction (0 to 1) of the most intense peak |
| `top_n_per_window` | the `n` most intense peaks of every window of `width` m/z (default 100) |
| `top_n` | the most intense peaks |

```json
{"denoise": [{"ms_levels": "2-", "min_relative_intensity": 0.01, "top_n_per_window": {"n": 10}}]}
```

The rules only remove peaks, with their ion mobility and quadrupole range. Profile spectra are left as
they are, with a warning. `ReadReport::denoised_peaks` counts what was removed. `tic` and the base peak stay
those from before. msconvert's own filters are in
`rawbridge convert --filter`.

### One MS2 spectrum per ddaPASEF precursor (`bruker.ddapasef_ms2`)

A ddaPASEF precursor is often isolated in several frames. With `per_precursor` the run has one MS2 spectrum
for it, with native id `precursor=N`, after its survey frame. The points of equal TOF index are
summed over the frames, smoothed over `smoothing_window` TOF indices (default 1) and centroided
over `centroiding_window` (default 1); 0 turns a step off. m/z is calibrated, intensities are
normalized to 100 ms as in the per-frame spectra, and `ion_mobility` is the mean 1/K0 of the points
in a peak, weighted by their intensities. `rt` is that of the survey frame. `ion_mobility = false` leaves the
peaks without 1/K0; with `precursor_spectra` the mobility calibration is then not read at all, so a run
whose calibration is not supported still gives its spectra. The run needs it for its other values.

`Run::tdf()?.precursor_spectra(PrecursorMerging::default())` merges the same frames in TOF indices and
stored counts, for a caller with its own m/z scale. The peaks can differ: the run normalizes every
frame to 100 ms before it merges, which can change the more intense of two neighbouring points (in 58
of 13,052 precursors of one run). `rawbridge convert` has no such option.

### Centroiding profile spectra (`peak_picking`)

Waters and Agilent (and some SCIEX, Shimadzu and mzML) files store profile MS2, which a search
engine cannot use as is. With `peak_picking.enabled = true` the run applies msconvert's
`peakPicking` filter (pwiz `SpectrumList_PeakPicker`, the ported filter in `crates/filters`) on
top of the reader, exactly as `msconvert --filter` does, so the spectra equal msconvert's
conversion with:

| `algorithm` | msconvert filter |
|---|---|
| `local_maximum` | `--filter "peakPicking false <ms_levels>"` |
| `cwt` | `--filter "peakPicking cwt msLevel=<ms_levels>"` |
| `gaussian` | `--filter "peakPicking gaussian msLevel=<ms_levels>"`, in `rawbridge convert` only |

`PeakPickingSettings::msconvert_filter()` returns that filter. The read report's notes name the
algorithm, and `ReadReport::centroided` counts the spectra it centroided. Spectra already centroided, and MS levels outside `ms_levels`, pass through unchanged. Except
for `gaussian`, this is pwiz's own peak picking, on every vendor's files. It never returns stored vendor centroids; those
are what `rawbridge convert --filter "peakPicking vendor"` writes (see docs/DIFFERENCES.md, also for
the PSM comparison).

Thermo files usually store centroids beside each profile, and `thermo.centroid = true` returns those,
with `peak_picking` on or off. Some ion-trap scans are stored as a profile only: zoom scans, and full
scans when the method asks for profile data. With `peak_picking` on they are picked, equal to the
filter above. With it off, or at an MS level outside `ms_levels`, they come back without peaks:
`ReadReport::empty_profile_only` counts them, and the run gives one warning with the number of zoom,
full MS1, SIM and MSn scans. `thermo.centroid = false` returns every profile and picks nothing,
with m/z from each scan's own calibration; `thermo.profile_calibration = "msconvert"` gives msconvert's m/z, up to
2e-3 ppm away. A
build with the `thermo` feature alone has no picker and refuses `enabled = true`; any other format's
feature, or `thermo-msconvert`, brings it in.

Measured (`tests/equality.rs`): equal to `rawbridge convert` with the same filter on Waters MSe_Short,
Minimal_DDA, HDDDA_Short_noLM, DDA_IsolationWindow and Agilent RS080806_APCI_PIscan_CE35 (170
MS2, all centroided); equal to pwiz 3.0.26121 itself on RS080806 (local maximum, 170 of 170) and
MSe_Short (local maximum and CWT). One known difference from pwiz: Waters drift-bin (ion
mobility) spectra, whose m/z the Waters reader reproduces within 3e-7 (the most seen) but not bit for bit, so the
pickers can pick a few peaks differently (HDDDA_Short_noLM: 99 of 400 spectra with CWT); the read
report says so for Waters runs.

```toml
[peak_picking]
enabled = true
ms_levels = "2-"   # optional; "1-" (all levels) by default
```

With `precursors = "reader"`, Thermo returns the reader's precursor as is: `selected_mz` is the
selected (monoisotopic) m/z, else the isolation target; a charge of 0 is `None`. sage-plus's
plausibility filter (50 to 20,000 m/z) and its MS3 reporter-ion rule stay in sage-plus. Where the
Thermo defaults differ from msconvert, and why, is measured in `docs/differences/reader-thermo.md`.

`selected_mz` is `None` when no ion was selected: all-ion fragmentation (Waters MSe, HDMSe and SONAR,
Agilent All Ions, Mobilion, Bruker bbCID), UIMF, and constant neutral loss scans. msconvert writes a
placeholder selected ion there (the middle of the scan window, or the loss), and so does
`rawbridge convert`; the library does not pass it on. The isolation window, activation and collision
energy are returned as the file has them.

A Thermo collision energy is normalized (NCE) when `collision_energy_is_normalized` is true: the scan's
trailer states it, beside another number for the volts applied. `false` means electronvolts, or that
the file does not say: the CID energies of ion traps (35) and the HCD energies of older instruments have
no label, and most methods set them as normalized. A photodiode array detector's spectra are not returned;
`ReadReport::excluded` counts them.

### MS level and spectrum type

A SIM scan has MS level 1, so `Run::ms_level(1)` returns it among the survey scans.
`Spectrum::spectrum_type`, a PSI-MS spectrum type term (`Ms1`, `Msn`, `Sim`, `Srm`, ...), tells them apart;
it is `None` when the file does not say. To leave SIM scans out:

```rust
let surveys = run.ms_level(1).filter(|s| !matches!(s, Ok(s) if s.spectrum_type == Some(SpectrumType::Sim)));
```

`thermo.include_sim = false` leaves them out of a Thermo run altogether.

### Order of the peaks

Peaks are in m/z order, except in a spectrum with `ion_mobility`: a combined frame keeps the order msconvert
writes, mostly by mobility. `Spectrum::sort_by_mz()` puts such a spectrum in m/z order, with its mobility and
quadrupole range in step.

## Layering

- **Thermo**: directly on rawbridge-thermo, the reader sage-plus-raw became. This is sage-plus's
  hot path, and reading the same records sage-plus reads today makes the switch an identity: the
  `compare-sage-plus` check finds no difference. Profile padding (`centroid = false`) is shared
  with the msconvert adapter (`Profile::padded_mz_intensity` in rawbridge-thermo), so profile
  points match msconvert's. File structure is parsed once; each thread
  borrows its own file handle from a pool, so reads run in parallel without a lock around
  decoding.
- **timsTOF**: frames directly from rawbridge-bruker's `tdf` module (`Run::tdf`, `rawbridge::bruker`), the
  reader sage-plus-tdf became, re-exported whole. sage-plus keeps its own `BrukerProcessingConfig`
  processing (diaPASEF window splitting, MS1 centroiding, calibrated vs linear scales, dnoise) on
  top of these frames: that is search-engine policy. Merging ddaPASEF MS2 per precursor is here too
  (`TdfReader::precursor_spectra`), with the same peaks as sage-plus. The simple spectra view of a `.d` (`Run::get`) is msconvert's: per frame / per precursor
  with `combine_ion_mobility_spectra`, else per TIMS scan.
- **Everything else** (Waters, SCIEX, Agilent, Shimadzu, Mobilion, Bruker BAF/TSF, mzML, mzMLb, MGF, and
  the Bruker spectra view): the `SpectrumList` adapters of `rawbridge convert`, which are parity-tested against
  ProteoWizard (tier A on the vendor corpus). The adapter builds each spectrum on request through
  `&self`; rawbridge only reads the PSI-MS terms off it. The per-vendor conversion logic exists
  once, in the adapter, so the API's values are msconvert's by construction. Rebuilding those
  conversions on the bare reader crates would duplicate thousands of lines of pwiz-derived logic
  (multi-precursor chains, SIM/SRM handling, lock-mass, drift bins) for no gain in correctness.

## Tests

- `tests/equality.rs`: for one or more fixtures per vendor, `rawbridge convert` converts the file to mzML
  and every spectrum rawbridge reads from the vendor file must equal the one it reads from that
  mzML: native id, MS level, RT, m/z, intensity and precursors, at tier A's relative tolerance
  (1e-6). With `peak_picking` on, the Waters and Agilent profile fixtures equal `rawbridge convert` with
  the same `peakPicking` filter, and pwiz's own output (cached oracle cells and pwiz reference
  mzML) for one Agilent and two Waters files. Also MGF and mzMLb round trips, detection by content, typed errors, the read report, parallel ==
  sequential, and timsTOF frame access. Fixtures: the pwiz vendor-reader test data under
  `~/.cache/msconvert-rs`; a missing fixture is skipped with a message.
- `compare-sage-plus/` (standalone crate, outside the workspace): reads Thermo files and timsTOF
  `.d` directories with both rawbridge and the crates.io readers sage-plus pins
  (sage-plus-raw 0.3.0, sage-plus-tdf 0.3.0) and compares every field sage-plus uses, bit for bit.

## Examples

```sh
cargo run -p rawbridge --example stream -- sample.raw
cargo run -p rawbridge --features rayon --example par -- sample.d
```
