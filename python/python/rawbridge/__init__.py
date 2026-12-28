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
    IonMobility,
    IonMobilityArray,
    MassAnalyzer,
    Precursor,
    QuadrupoleRangeArray,
    ReadReport,
    Run,
    RunInfo,
    Software,
    Spectra,
    Spectrum,
    __version__,
    detect,
    open,
)

__all__ = [
    "Chromatogram",
    "ChromatogramIterator",
    "Chromatograms",
    "CorruptError",
    "Error",
    "InvalidInputError",
    "IoError",
    "IonMobility",
    "IonMobilityArray",
    "MassAnalyzer",
    "MissingFileError",
    "Precursor",
    "QuadrupoleRangeArray",
    "ReadReport",
    "ReaderWarning",
    "Run",
    "RunInfo",
    "Software",
    "Spectra",
    "Spectrum",
    "UnsupportedError",
    "__version__",
    "detect",
    "open",
]
