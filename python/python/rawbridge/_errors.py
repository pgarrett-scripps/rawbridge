"""The exceptions and the warning category of rawbridge."""


class Error(Exception):
    """A file or a spectrum could not be read. The base of the other exceptions."""


class IoError(Error, OSError):
    """The file system refused a read."""


class MissingFileError(IoError, FileNotFoundError):
    """The path does not exist."""


class CorruptError(Error):
    """The file is damaged: cut short, or with values that cannot be right."""


class UnsupportedError(Error):
    """The content is not a format rawbridge knows, or uses a mode it does not read."""


class InvalidInputError(Error, ValueError):
    """The caller asked for something that does not exist."""


class ReaderWarning(UserWarning):
    """A reader left something out, or read it in a way worth knowing."""


for _class in (
    Error,
    IoError,
    MissingFileError,
    CorruptError,
    UnsupportedError,
    InvalidInputError,
    ReaderWarning,
):
    _class.__module__ = "rawbridge"
