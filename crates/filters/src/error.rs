//! Filter errors, split the way msconvert treats them.
//!
//! pwiz throws `pwiz::util::user_error` for mistakes in the filter text that the
//! user must fix (unknown filter name, bad keyword, malformed argument list);
//! msconvert prints those and exits with code 1. Every other exception
//! (`std::runtime_error`, `bad_lexical_cast`, `[parseKeyValuePair]` errors,
//! IntegerSet syntax errors, ...) fails only the current input file.

use std::fmt;

/// Error from parsing or constructing a filter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FilterError {
    /// pwiz `user_error`: the driver aborts the whole run with exit code 1.
    User(String),
    /// Any other pwiz exception: the driver fails the current file only.
    Runtime(String),
}

impl FilterError {
    /// Shorthand for [`FilterError::User`].
    pub fn user(msg: impl Into<String>) -> Self {
        FilterError::User(msg.into())
    }

    /// Shorthand for [`FilterError::Runtime`].
    pub fn runtime(msg: impl Into<String>) -> Self {
        FilterError::Runtime(msg.into())
    }

    /// True for a pwiz `user_error`.
    pub fn is_user_error(&self) -> bool {
        matches!(self, FilterError::User(_))
    }

    /// Message text (pwiz `what()`).
    pub fn what(&self) -> &str {
        match self {
            FilterError::User(m) | FilterError::Runtime(m) => m,
        }
    }
}

impl fmt::Display for FilterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.what())
    }
}

impl std::error::Error for FilterError {}

impl From<rawbridge_msdata::model::Error> for FilterError {
    fn from(e: rawbridge_msdata::model::Error) -> Self {
        FilterError::Runtime(e.what().to_string())
    }
}

/// Result alias for this crate.
pub type Result<T> = std::result::Result<T, FilterError>;
