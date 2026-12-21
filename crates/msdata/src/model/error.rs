//! Error type for the model crate.
//!
//! pwiz counterpart: the C++ exceptions pwiz throws (`std::runtime_error`,
//! `std::out_of_range`, `std::invalid_argument`, `boost::bad_lexical_cast`).
//! Messages keep pwiz's exception text so logs and tests can be compared.

use std::fmt;

/// Error raised by model operations. Variant = the pwiz exception type.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// pwiz `std::runtime_error`.
    Runtime(String),
    /// pwiz `std::out_of_range`.
    OutOfRange(String),
    /// pwiz `std::invalid_argument`.
    InvalidArgument(String),
    /// pwiz `boost::bad_lexical_cast` (value text that could not be converted).
    BadLexicalCast(String),
}

impl Error {
    /// Shorthand for [`Error::Runtime`].
    pub fn runtime(msg: impl Into<String>) -> Self {
        Error::Runtime(msg.into())
    }

    /// Returns the message text (pwiz `what()`).
    pub fn what(&self) -> &str {
        match self {
            Error::Runtime(m) | Error::OutOfRange(m) | Error::InvalidArgument(m) => m,
            Error::BadLexicalCast(_) => {
                "bad lexical cast: source type value could not be interpreted as target"
            }
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::BadLexicalCast(v) => write!(f, "{} (\"{}\")", self.what(), v),
            _ => f.write_str(self.what()),
        }
    }
}

impl std::error::Error for Error {}

impl From<rawbridge_cv::CvError> for Error {
    fn from(e: rawbridge_cv::CvError) -> Self {
        Error::OutOfRange(e.0)
    }
}

/// Result alias used throughout the crate.
pub type Result<T> = std::result::Result<T, Error>;
