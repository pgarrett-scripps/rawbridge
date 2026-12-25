//! Panics as values. No Python here, so that `tests/guard.rs` runs without an interpreter.

use std::panic::{AssertUnwindSafe, catch_unwind};

/// The value of `f`, or the message of its panic.
///
/// Nothing `f` shares with the caller may be used in a half-changed state after a panic. The runs
/// are safe: a `rawbridge::Run` is read through `&self`, and its locks ignore poisoning.
pub fn guarded<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(f)).map_err(|panic| {
        let message = panic
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| panic.downcast_ref::<&str>().copied());
        message.unwrap_or("no message").to_string()
    })
}
