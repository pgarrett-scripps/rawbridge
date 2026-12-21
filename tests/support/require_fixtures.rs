//! `RAWBRIDGE_REQUIRE_FIXTURES`: turn "fixture missing, test skipped" into a failure.
//!
//! Vendor oracle and real-data tests read local data (the pwiz checkout, the fixture and oracle
//! caches under `~/.cache/msconvert-rs`, the public corpus under `~/Data/public/rawbridge`) and
//! skip with a message when it is missing, so a fresh checkout and CI stay green. With
//! `RAWBRIDGE_REQUIRE_FIXTURES=1` every such skip panics instead, naming what is missing, so a
//! local gate cannot pass on a machine whose data went away. CI does not set it.
//!
//! Integration tests in every crate include this one file with
//! `#[path = ".../tests/support/require_fixtures.rs"] mod require_fixtures;` (the `tests/`
//! directories are excluded from the published packages, so nothing published depends on it).

#![allow(dead_code)]

/// The environment variable that makes missing fixtures fail.
pub const ENV: &str = "RAWBRIDGE_REQUIRE_FIXTURES";

/// True when `RAWBRIDGE_REQUIRE_FIXTURES` is set to anything but empty or `0`.
pub fn required() -> bool {
    std::env::var_os(ENV).is_some_and(|v| !v.is_empty() && v != "0")
}

/// Report a skipped test or case because `what` (a path, or an unset variable naming one) is
/// missing. Prints `skipped: <what>`, or panics when [`required`] is true.
#[track_caller]
pub fn skip(what: impl std::fmt::Display) {
    assert!(!required(), "{ENV} is set and a fixture is missing: {what}");
    eprintln!("skipped: {what}");
}
