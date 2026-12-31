"""The compiled part of rawbridge. Import its names from `rawbridge`."""

from os import PathLike
from pathlib import Path
from types import TracebackType
from typing import Any, Literal, NoReturn, Self, SupportsIndex, final, overload

import numpy as np
from numpy.typing import ArrayLike, NDArray

__version__: str

type _Path = str | bytes | PathLike[str] | PathLike[bytes]
type _Unit = Literal["inverse_k0_vs_per_cm2", "drift_time_ms"]

def open(path: _Path, *, settings: dict[str, Any] | None = None) -> Run:
    """Open an acquisition. The format is detected from the content, not the file name.

    `settings` has the keys of the Rust `Settings`, for example
    `{"peak_picking": {"enabled": True}, "denoise": [{"ms_levels": "2-", "top_n": 150}]}`.
    What is not named keeps its default. An unknown key or a wrong value is an `InvalidInputError`,
    also a `ValueError`, that names the setting. Numbers and booleans of numpy are accepted.
    """

def detect(path: _Path) -> str:
    """Return the format of a path, as `Run.format` names it, without opening it."""

@final
class Run:
    """An open acquisition. Only the index is in memory; spectra are read when asked for.

    One run can be read from several threads at once: reading does not hold the GIL. A run cannot
    be pickled: open the path in each process. Its spectra can be.
    """

    @property
    def path(self) -> Path:
        """The path that was opened (for a Bruker `analysis.tdf`, its `.d` directory)."""
    @property
    def format(self) -> str:
        """The detected format, such as `"Thermo RAW"`, `"Bruker TDF"` or `"mzML"`."""
    @property
    def info(self) -> RunInfo:
        """What the file says about the run: instrument, software, start time, acquisition type."""
    @property
    def closed(self) -> bool:
        """Whether the run was closed. Reading a closed run is a `ValueError`."""
    def close(self) -> None:
        """Close the file. Spectra already read keep their arrays."""
    def __enter__(self) -> Self: ...
    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        traceback: TracebackType | None,
        /,
    ) -> None: ...
    def __len__(self) -> int: ...
    def __bool__(self) -> Literal[True]: ...
    @overload
    def __getitem__(self, index: SupportsIndex, /) -> Spectrum: ...
    @overload
    def __getitem__(self, index: slice, /) -> list[Spectrum]: ...
    def __iter__(self) -> Spectra: ...
    def __reduce__(self) -> NoReturn: ...
    def header(self, index: SupportsIndex) -> Spectrum:
        """Read the spectrum at `index` without its peaks (`metadata_only` is set)."""
    def ms_level(self, ms_level: int) -> Spectra:
        """Iterate over the spectra of one MS level, with peaks.

        The peaks of other levels are not decoded. Level 1 includes SIM scans, which
        `Spectrum.spectrum_type` tells from survey scans. Level 0 holds the spectra that are not
        mass spectra: those of a diode array detector (Waters, Agilent, mzML), with wavelengths in
        `mz`.
        """
    def headers(self) -> Spectra:
        """Iterate over the spectra without their peaks: `header` of each."""
    def chromatograms(self) -> Chromatograms:
        """Return the chromatograms: TIC, SRM transitions, SIM ions, pump and detector traces.

        SRM data are chromatograms unless a setting of the vendor says otherwise, so such a run
        can have no spectra at all.

        A Thermo SRM transition measured in both polarities has one chromatogram for each.
        msconvert puts the negative scans in the positive one as well: add the points of the
        negative chromatogram of the same `precursor_mz` and `product_mz`, and sort by time.
        """
    def tdf(self) -> TdfReader:
        """Return the frames and tables of a timsTOF run. `UnsupportedError` for other formats."""
    def find(self, native_id: str) -> int | None:
        """Return the index of the spectrum with this native id, `None` when there is none.

        The whole id must match. If several spectra have it, the first one is returned.
        """
    def settings_used(self) -> dict[str, Any]:
        """Return the settings the run was opened with, defaults included."""
    def read_report(self) -> ReadReport:
        """Return what has been read so far: counts, failures and warnings."""

@final
class RunInfo:
    """What a file says about its run. A value it does not hold is `None`, never a stand-in."""

    @property
    def instrument_model(self) -> str | None:
        """Instrument model as the file names it."""
    @property
    def instrument_model_term(self) -> CvTerm | None:
        """The PSI-MS term of the instrument model.

        `None` when no term is known for it, or only a manufacturer's general one. It can name a
        series.
        """
    @property
    def instrument_configurations(self) -> tuple[InstrumentConfiguration, ...]:
        """The ways the instrument can measure a spectrum.

        An Orbitrap Fusion has one that ends in the Orbitrap and one that ends in the ion trap.
        Empty when the instrument is not known well enough.
        """
    @property
    def sample_id(self) -> str | None:
        """Id of the sample.

        Of a Thermo file it is the sample id of the sequence row, of an Agilent file the sample
        name, of an mzML file the id of the run's sample.
        """
    @property
    def ion_mobility_type(self) -> CvTerm | None:
        """The kind of ion mobility value the spectra of the file have.

        Drift time, inverse reduced ion mobility (timsTOF) or FAIMS compensation voltage. `None` for
        a file without ion mobility, and for mzML and MGF, where only the spectra tell.
        """
    @property
    def serial_number(self) -> str | None:
        """Instrument serial number."""
    @property
    def start_time(self) -> str | None:
        """Start of the acquisition, ISO 8601. It has a time zone only when the file states one."""
    @property
    def software(self) -> tuple[Software, ...]:
        """The acquisition software."""
    @property
    def acquisition(self) -> Literal["dda", "dia", "prm", "srm", "unknown"]:
        """The kind of acquisition, from what the file states.

        Ordinary data-independent runs of Thermo instruments are `"unknown"`: look at the isolation
        windows of the spectra.
        """

@final
class CvTerm:
    """A term of the PSI-MS vocabulary."""

    @property
    def accession(self) -> str:
        """Accession, for example `MS:1001911`."""
    @property
    def name(self) -> str:
        """Name, for example `Q Exactive`."""
    def __eq__(self, other: object, /) -> bool: ...
    def __hash__(self) -> int: ...

@final
class InstrumentConfiguration:
    """Ion source, mass analyzers and detectors, in the order the ions pass them."""

    @property
    def ion_source(self) -> CvTerm | None:
        """The ionization, `None` when the file does not state it."""
    @property
    def analyzers(self) -> tuple[CvTerm, ...]:
        """Mass analyzers. A triple quadrupole has three."""
    @property
    def detectors(self) -> tuple[CvTerm, ...]:
        """Detectors."""

@final
class Software:
    """A program and its version."""

    @property
    def name(self) -> str:
        """Name of the program."""
    @property
    def version(self) -> str | None:
        """Version, when the file states one."""

@final
class Spectra:
    """An iterator over the spectra of a run, one in memory at a time.

    A spectrum that cannot be read raises. The iterator stays usable: `next` goes on with the
    spectrum after it. Threads may share one iterator; each spectrum goes to one of them.
    """

    def __iter__(self) -> Self: ...
    def __next__(self) -> Spectrum: ...

@final
class Spectrum:
    """One spectrum. The arrays belong to it and outlive the run."""

    @property
    def index(self) -> int:
        """Position in the run, from 0."""
    @property
    def native_id(self) -> str:
        """The id msconvert writes, such as `controllerType=0 controllerNumber=1 scan=17`."""
    @property
    def ms_level(self) -> int:
        """The MS level, 1 for a survey spectrum.

        0 only for what is not a mass spectrum: a spectrum of a diode array detector, whose `mz`
        holds wavelengths. A mass spectrum whose file states no level, or 0, has 1. A SIM scan has 1
        too: see `spectrum_type`.
        """
    @property
    def spectrum_type(self) -> str | None:
        """The PSI-MS spectrum type; `None` when the file does not say.

        `"ms1"`, `"msn"`, `"sim"`, `"srm"`, `"crm"`, `"precursor_ion"`, `"constant_neutral_loss"`,
        `"constant_neutral_gain"`, `"calibration"`, `"electromagnetic_radiation"`, `"absorption"`,
        `"emission"`, or the PSI-MS name of another type.
        """
    @property
    def rt(self) -> float:
        """Retention time in seconds."""
    @property
    def rt_minutes(self) -> float:
        """Retention time in minutes."""
    @property
    def polarity(self) -> Literal["positive", "negative", "unknown"]:
        """The polarity of the scan."""
    @property
    def centroided(self) -> bool:
        """Whether the peaks are centroids; false for profile data."""
    @property
    def mz(self) -> NDArray[np.float64]:
        """m/z values, ascending. With `ion_mobility` they are not in m/z order: see `sorted_by_mz`.

        For a spectrum of a diode array detector (`ms_level` 0) these are wavelengths in nm.
        """
    @property
    def intensity(self) -> NDArray[np.float32]:
        """Intensities, one per m/z value.

        timsTOF: normalized to an accumulation time of 100 ms, frame by frame. The intensities of
        `Run.tdf()` are stored counts, not normalized.
        """
    @property
    def ion_mobility(self) -> IonMobilityArray | None:
        """The ion mobility of every peak, when the spectrum has one."""
    @property
    def scan_ion_mobility(self) -> IonMobility | None:
        """The ion mobility of the whole scan; `None` for a combined frame."""
    @property
    def quadrupole_range(self) -> QuadrupoleRangeArray | None:
        """The m/z range a scanning quadrupole passed for each peak.

        Combined Waters SONAR and Bruker Synchro-PASEF frames have it.
        """
    @property
    def ion_mobility_range(self) -> tuple[float, float] | None:
        """The mobility range (lower, upper) a combined timsTOF spectrum covers, as 1/K0 in V·s/cm².
        For PASEF MS2 it is the range of the isolation.
        """
    @property
    def faims_cv(self) -> float | None:
        """FAIMS compensation voltage in volts."""
    @property
    def injection_time_ms(self) -> float | None:
        """Ion injection time in milliseconds."""
    @property
    def tic(self) -> float | None:
        """Total ion current, from before `denoise`: the peaks can add up to less. `None` for a part
        of a timsTOF frame (a PASEF isolation window, a single mobility scan) or a drift
        or SONAR bin of a Waters scan: the file has the values of the whole only.
        """
    @property
    def base_peak_mz(self) -> float | None:
        """m/z of the most intense peak, from before `denoise`. `None` where `tic` is."""
    @property
    def base_peak_intensity(self) -> float | None:
        """Intensity of the most intense peak, from before `denoise`. `None` where `tic` is."""
    @property
    def scan_window(self) -> tuple[float, float] | None:
        """The scanned m/z range (lower, upper).

        `None` when the file gives none or an impossible one.
        """
    @property
    def filter_string(self) -> str | None:
        """The Thermo filter string, as in msconvert, or another vendor's scan description."""
    @property
    def mass_analyzer(self) -> MassAnalyzer | None:
        """The analyzer that recorded the spectrum; `None` when the file does not say."""
    @property
    def precursors(self) -> tuple[Precursor, ...]:
        """The precursors, empty for MS1.

        A Thermo MS3 or higher scan has one, the ion isolated for its last stage.
        """
    @property
    def metadata_only(self) -> bool:
        """Whether the peaks were left out on purpose."""
    def drop_zero_intensity(self) -> Spectrum:
        """Return a copy without the points of zero intensity.

        m/z, ion mobility and quadrupole range stay in step. `tic` and the base peak are unchanged.
        """
    def sorted_by_mz(self) -> Spectrum:
        """Return a copy with the peaks in m/z order, for example for `numpy.searchsorted`.

        Intensity, ion mobility and quadrupole range stay in step. Peaks of equal m/z keep their
        order.
        """
    def __len__(self) -> int: ...
    def __bool__(self) -> Literal[True]: ...

@final
class Precursor:
    """One precursor of an MSn spectrum."""

    @property
    def mz(self) -> float | None:
        """The selected ion's m/z, else the target of the isolation window."""
    @property
    def isolation_window(self) -> tuple[float, float] | None:
        """The isolation window as an m/z range (lower, upper); `None` when it is not known."""
    @property
    def selected_mz(self) -> float | None:
        """The selected ion's m/z.

        `None` for all-ion fragmentation and for precursor ion and neutral loss scans.
        """
    @property
    def isolation_target_mz(self) -> float | None:
        """The target m/z of the isolation window."""
    @property
    def isolation_lower_offset(self) -> float | None:
        """Distance from the target to the lower end of the window, a positive number."""
    @property
    def isolation_upper_offset(self) -> float | None:
        """Distance from the target to the upper end of the window, a positive number."""
    @property
    def charge(self) -> int | None:
        """The charge state, when known."""
    @property
    def intensity(self) -> float | None:
        """The precursor's intensity, when the file has it. Always None for Thermo files."""
    @property
    def ion_mobility(self) -> IonMobility | None:
        """The precursor's ion mobility, when the file has it.

        timsTOF: 1/K0 of the precursor's apex (ddaPASEF), or the value the method states for the
        target (prmPASEF). None for diaPASEF.
        """
    @property
    def activation(self) -> tuple[str, ...]:
        """The dissociation methods in file order: `"cid"`, `"hcd"`, `"etd"`, `"ecd"`, ..."""
    @property
    def collision_energy(self) -> float | None:
        """Collision energy in eV, or normalized (see `collision_energy_is_normalized`)."""
    @property
    def collision_energy_is_normalized(self) -> bool:
        """Whether `collision_energy` is a normalized collision energy (Thermo NCE).

        False also when a Thermo file does not say: ion trap CID (35) and HCD of older instruments.
        """
    @property
    def spectrum_ref(self) -> str | None:
        """The native id of the precursor's spectrum, for `Run.find`."""

@final
class IonMobility:
    """An ion mobility value and its unit."""

    @property
    def value(self) -> float:
        """The value, in `unit`."""
    @property
    def unit(self) -> _Unit:
        """1/K0 in V·s/cm² (timsTOF), or drift time in milliseconds."""

@final
class IonMobilityArray:
    """The ion mobility of every peak and their unit."""

    @property
    def values(self) -> NDArray[np.float64]:
        """One value per peak, in `unit`."""
    @property
    def unit(self) -> _Unit:
        """1/K0 in V·s/cm² (timsTOF), or drift time in milliseconds."""

@final
class QuadrupoleRangeArray:
    """The m/z range a scanning quadrupole passed for each peak."""

    @property
    def lower(self) -> NDArray[np.float64]:
        """Lower end of the range in m/z, one per peak."""
    @property
    def upper(self) -> NDArray[np.float64]:
        """Upper end of the range in m/z, one per peak."""

@final
class Chromatograms:
    """The chromatograms of a run, a sequence that reads each one when asked for."""

    def __len__(self) -> int: ...
    @overload
    def __getitem__(self, index: SupportsIndex, /) -> Chromatogram: ...
    @overload
    def __getitem__(self, index: slice, /) -> list[Chromatogram]: ...
    def __iter__(self) -> ChromatogramIterator: ...

@final
class ChromatogramIterator:
    """An iterator over chromatograms. One that cannot be read raises; `next` goes on after it."""

    def __iter__(self) -> Self: ...
    def __next__(self) -> Chromatogram: ...

@final
class Chromatogram:
    """One chromatogram. The arrays belong to it and outlive the run."""

    @property
    def index(self) -> int:
        """Position in the run, from 0."""
    @property
    def native_id(self) -> str:
        """The id msconvert writes, such as `TIC` or `SRM SIC Q1=500.2 Q3=614.3`."""
    @property
    def kind(self) -> str:
        """What it shows.

        `"tic"`, `"base_peak"`, `"srm"`, `"sim"`, `"absorption"`, `"emission"`, `"pressure"`,
        `"flow_rate"`, `"temperature"`, or the PSI-MS name of another kind.
        """
    @property
    def time(self) -> NDArray[np.float64]:
        """Times in seconds."""
    @property
    def values(self) -> NDArray[np.float64]:
        """Intensities or measured values in `unit`, one per time."""
    @property
    def unit(self) -> str | None:
        """The unit of `values` as the file has it, `None` when it does not say.

        `"counts"`, `"absorbance_unit"`, `"pascal"`, `"bar"`, `"psi"`, `"microliters_per_minute"`,
        `"degree_celsius"`, `"percent"`, or the name of another unit.
        """
    @property
    def polarity(self) -> Literal["positive", "negative", "unknown"]:
        """The polarity."""
    @property
    def precursor_mz(self) -> float | None:
        """Q1 m/z of an SRM transition, or the m/z of a SIM ion."""
    @property
    def product_mz(self) -> float | None:
        """Q3 m/z of an SRM transition."""
    @property
    def collision_energy(self) -> float | None:
        """Collision energy in eV."""
    def __len__(self) -> int: ...
    def __bool__(self) -> Literal[True]: ...

@final
class MassAnalyzer:
    """A PSI-MS mass analyzer type."""

    @property
    def accession(self) -> str:
        """The PSI-MS accession, such as `MS:1000484`."""
    @property
    def name(self) -> str:
        """The PSI-MS name, such as `orbitrap`."""
    @property
    def is_ion_trap(self) -> bool:
        """Whether it is an ion trap. An Orbitrap or an FT-ICR cell is not one here."""

@final
class ReadReport:
    """What a run has read so far. `str` gives the counts and the notes.

    Every spectrum counts once, at the best it was read: with peaks, else without, else failed.
    """

    @property
    def format(self) -> str | None:
        """The detected format."""
    @property
    def spectra(self) -> int:
        """Spectra in the run."""
    @property
    def read(self) -> int:
        """Spectra read with peaks."""
    @property
    def metadata_only(self) -> int:
        """Spectra read only without peaks."""
    @property
    def by_ms_level(self) -> dict[int, int]:
        """Spectra read with or without peaks, by MS level."""
    @property
    def failed(self) -> int:
        """Spectra that could not be read."""
    @property
    def failures(self) -> dict[str, int]:
        """Each kind of failure (digits masked) and how often it happened."""
    @property
    def centroided(self) -> int:
        """Spectra that `peak_picking` centroided. The notes name the algorithm."""
    @property
    def dropped_peaks(self) -> int:
        """Peaks left out for an invalid m/z or intensity."""
    @property
    def denoised_peaks(self) -> int:
        """Peaks removed by the `denoise` rules."""
    @property
    def empty_profile_only(self) -> int:
        """Spectra returned without peaks because the file has only a profile of them (Thermo).

        With `{"peak_picking": {"enabled": True}}` they are centroided instead.
        """
    @property
    def msn_without_precursor_mz(self) -> int:
        """MSn spectra without a selected ion m/z."""
    @property
    def excluded(self) -> dict[str, int]:
        """What the file has that is not a spectrum of this run, why, and how many."""
    @property
    def notes(self) -> list[str]:
        """How the file was read, and every warning once."""

@final
class TdfReader:
    """The timsTOF frames and tables of a run, as stored. Made by `Run.tdf`.

    It reads through the run: once that is closed, reading is a `ValueError`. Scans count from 0 and
    scan ranges leave their end out. Tables are dictionaries of numpy columns, ready for a data
    frame, with the names of the Rust structs. A column whose values can be missing is float64, with
    NaN for a missing one.
    """

    @property
    def acquisition_type(self) -> Literal["dda_pasef", "dia_pasef", "prm_pasef", "unknown"]:
        """The acquisition type, from the MS/MS types of the frames."""
    @property
    def metadata(self) -> dict[str, int | float | str | bytes | None]:
        """The `GlobalMetadata` table."""
    def frame(self, id: int) -> TdfFrame:
        """Read the frame with this `Frames.Id`. `KeyError` when the run has none."""
    def frames(self, *, ms_level: int | None = None) -> TdfFrames:
        """Iterate over the frames by id, or over those of one MS level."""
    def frame_table(self) -> dict[str, NDArray[Any]]:
        """Return the `Frames` table: `id`, `rt` in seconds, `msms_type`, `ms_level`, `polarity`
        (1 or -1), `scan_count`, `peak_count`, `max_intensity`, `summed_intensities`,
        `accumulation_time_ms` and `ramp_time_ms`.
        """
    def pasef_windows(self) -> dict[str, NDArray[Any]]:
        """Return `PasefFrameMsMsInfo`, the isolations of a ddaPASEF run: `frame`, `scan_num_begin`,
        `scan_num_end`, `isolation_mz`, `isolation_width`, `collision_energy` and `precursor`.
        """
    def precursors(self) -> dict[str, NDArray[Any]]:
        """Return `Precursors` of a ddaPASEF run: `id`, `largest_peak_mz`, `average_mz`,
        `monoisotopic_mz`, `charge`, `scan_number` (the apex, with a fraction), `intensity` and
        `parent`, the survey frame.
        """
    def dia_frames(self) -> dict[str, NDArray[Any]]:
        """Return `DiaFrameMsMsInfo` of a diaPASEF run: `frame` and `window_group`."""
    def dia_windows(self) -> dict[str, NDArray[Any]]:
        """Return `DiaFrameMsMsWindows` of a diaPASEF run: `window_group`, `scan_num_begin`,
        `scan_num_end`, `isolation_mz`, `isolation_width` and `collision_energy`.
        """
    def precursor_spectra(
        self,
        *,
        smoothing_window: int = 1,
        centroiding_window: int = 1,
        ion_mobility: bool = True,
    ) -> PrecursorSpectra:
        """Return the MS2 spectra of a ddaPASEF run, merged per precursor over its frames.

        The points of equal TOF index are summed, every sum gets those up to `smoothing_window` TOF
        indices away added, and of two peaks up to `centroiding_window` apart the more intense one
        is kept. 0 turns a step off. `UnsupportedError` for another acquisition type.

        A mobility calibration that is not supported is an `UnsupportedError` when a spectrum is
        read. With `ion_mobility=False` the calibration is not read, and `one_over_k0` and
        `precursor_one_over_k0` are `None`.
        """

@final
class TdfFrames:
    """An iterator over the frames of a run, one in memory at a time."""

    def __iter__(self) -> Self: ...
    def __next__(self) -> TdfFrame: ...

@final
class TdfFrame:
    """One timsTOF frame. The arrays belong to it and outlive the run.

    The points of scan `i` are `scan_offsets[i]:scan_offsets[i + 1]`.
    """

    @property
    def id(self) -> int:
        """`Frames.Id`."""
    @property
    def rt(self) -> float:
        """Retention time in seconds."""
    @property
    def ms_level(self) -> int | None:
        """1, or 2 for an MS/MS frame, with or without PASEF; `None` for an unknown type."""
    @property
    def accumulation_time_ms(self) -> float | None:
        """Accumulation time in milliseconds."""
    @property
    def scan_offsets(self) -> NDArray[np.uintp]:
        """Where each scan starts in the point arrays; one entry more than there are scans."""
    @property
    def tof_indices(self) -> NDArray[np.uint32]:
        """The TOF index of every point, ascending within a scan."""
    @property
    def intensities(self) -> NDArray[np.uint32]:
        """The counts of every point as stored, not normalized to an accumulation time."""
    def scan_indices(self) -> NDArray[np.uint32]:
        """Return the scan of every point."""
    def mz(self, tof_indices: ArrayLike | None = None) -> NDArray[np.float64]:
        """Return the calibrated m/z of TOF indices, by default of every point of the frame."""
    def one_over_k0(self, scans: ArrayLike | None = None) -> NDArray[np.float64]:
        """Return the calibrated 1/K0 of scans in V·s/cm², by default of every scan of the frame.

        `frame.one_over_k0()[frame.scan_indices()]` has one value per point.
        """
    def tof_index(self, mz: ArrayLike) -> NDArray[np.float64]:
        """Return the TOF indices, with a fraction, of m/z values."""
    def scan_number(self, one_over_k0: ArrayLike) -> NDArray[np.float64]:
        """Return the scans, with a fraction, of 1/K0 values."""
    def __len__(self) -> int: ...
    def __bool__(self) -> Literal[True]: ...

@final
class PrecursorSpectra:
    """The merged MS2 spectra of a ddaPASEF run, by precursor id. Each is read when asked for."""

    @property
    def precursor_ids(self) -> NDArray[np.uint64]:
        """`Precursors.Id` of every spectrum."""
    def find(self, precursor_id: int) -> int | None:
        """Return the index of the spectrum of this precursor. None when it was not isolated."""
    def __len__(self) -> int: ...
    @overload
    def __getitem__(self, index: SupportsIndex, /) -> PrecursorSpectrum: ...
    @overload
    def __getitem__(self, index: slice, /) -> list[PrecursorSpectrum]: ...

@final
class PrecursorSpectrum:
    """The MS2 spectrum of one ddaPASEF precursor, merged over its frames."""

    @property
    def precursor_id(self) -> int:
        """`Precursors.Id`."""
    @property
    def monoisotopic_mz(self) -> float | None:
        """The precursor's monoisotopic m/z as recorded, when it was found."""
    @property
    def charge(self) -> int | None:
        """The precursor's charge state, when known."""
    @property
    def scan_number(self) -> float | None:
        """The scan of the precursor's apex, with a fraction."""
    @property
    def precursor_intensity(self) -> float:
        """The precursor's intensity in the survey frame."""
    @property
    def parent(self) -> int | None:
        """The survey frame."""
    @property
    def rt(self) -> float | None:
        """The retention time of the survey frame in seconds, when the file has the frame."""
    @property
    def polarity(self) -> Literal["positive", "negative", "unknown"]:
        """The polarity of the precursor's MS2 frames."""
    @property
    def precursor_one_over_k0(self) -> float | None:
        """The 1/K0 of the precursor's apex in V·s/cm².

        `None` when the file has no apex, or when read with `ion_mobility=False`.
        """
    @property
    def windows(self) -> dict[str, NDArray[Any]]:
        """The precursor's isolations, with the columns of `TdfReader.pasef_windows`: scans,
        isolation window and collision energy.
        """
    @property
    def frames(self) -> NDArray[np.uint64]:
        """The frame of each isolation, without the frames that have no points."""
    @property
    def tof_indices(self) -> NDArray[np.uint32]:
        """The TOF index of every peak, ascending."""
    @property
    def intensities(self) -> NDArray[np.uint64]:
        """The summed stored counts of every peak, not normalized to an accumulation time.

        A run opened with `ddapasef_ms2` normalizes every frame to 100 ms before it merges. That can
        change the more intense of two neighbouring points, so a few peaks can differ.
        """
    @property
    def mz(self) -> NDArray[np.float64]:
        """The calibrated m/z of every peak."""
    @property
    def one_over_k0(self) -> NDArray[np.float64] | None:
        """The 1/K0 of every peak in V·s/cm², the mean over its points weighted by
        their intensities.

        `None` when read with `ion_mobility=False`.
        """
    def __len__(self) -> int: ...
    def __bool__(self) -> Literal[True]: ...
