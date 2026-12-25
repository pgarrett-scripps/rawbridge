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
    IonMobility,
    IonMobilityArray,
    MassAnalyzer,
    Precursor,
    ReadReport,
    Run,
    Spectra,
    Spectrum,
    __version__,
    detect,
    open,
)

__all__ = [
    "CorruptError",
    "Error",
    "InvalidInputError",
    "IoError",
    "IonMobility",
    "IonMobilityArray",
    "MassAnalyzer",
    "MissingFileError",
    "Precursor",
    "ReadReport",
    "ReaderWarning",
    "Run",
    "Spectra",
    "Spectrum",
    "UnsupportedError",
    "__version__",
    "detect",
    "open",
]
