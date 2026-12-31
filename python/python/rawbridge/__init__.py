"""Read mass spectrometry files of every vendor, without vendor software.

>>> import rawbridge
>>> with rawbridge.open("sample.raw") as run:  # doctest: +SKIP
...     for spectrum in run.ms_level(2):
...         print(spectrum.rt, spectrum.mz, spectrum.intensity, spectrum.precursors)
"""

from rawbridge._errors import (
    CorruptError,
    Error,
    InvalidInputError,
    IoError,
    MissingFileError,
    ReaderWarning,
    UnsupportedError,
)
from rawbridge._rawbridge import (
    Chromatogram,
    ChromatogramIterator,
    Chromatograms,
    CvTerm,
    InstrumentConfiguration,
    IonMobility,
    IonMobilityArray,
    MassAnalyzer,
    Precursor,
    PrecursorSpectra,
    PrecursorSpectrum,
    QuadrupoleRangeArray,
    ReadReport,
    Run,
    RunInfo,
    Software,
    Spectra,
    Spectrum,
    TdfFrame,
    TdfFrames,
    TdfReader,
    __version__,
    detect,
    open,
)

__all__ = [
    "Chromatogram",
    "ChromatogramIterator",
    "Chromatograms",
    "CorruptError",
    "CvTerm",
    "Error",
    "InstrumentConfiguration",
    "InvalidInputError",
    "IoError",
    "IonMobility",
    "IonMobilityArray",
    "MassAnalyzer",
    "MissingFileError",
    "Precursor",
    "PrecursorSpectra",
    "PrecursorSpectrum",
    "QuadrupoleRangeArray",
    "ReadReport",
    "ReaderWarning",
    "Run",
    "RunInfo",
    "Software",
    "Spectra",
    "Spectrum",
    "TdfFrame",
    "TdfFrames",
    "TdfReader",
    "UnsupportedError",
    "__version__",
    "detect",
    "open",
]
