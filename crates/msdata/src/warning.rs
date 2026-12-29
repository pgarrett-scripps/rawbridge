//! Reader warnings: printed to stderr, as pwiz does, and collectable by a caller that wants to
//! show them itself.
//!
//! The readers do their work on the caller's thread, so a thread-local collector sees every
//! warning of the call it wraps and none of another run's.

use crate::model::{
    CVID, CVID_Unknown, Chromatogram, ChromatogramIdentity, MS_number_of_detector_counts,
    UO_minute, UserParam,
};
use std::cell::{Cell, RefCell};
use std::fmt::Display;

thread_local! {
    static COLLECTED: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
    static CAPTURED: Cell<bool> = const { Cell::new(false) };
}

/// Print `msg` to stderr, unless inside a [`capture`], and hand it to the enclosing [`collect`], if
/// there is one.
pub fn warn(msg: &str) {
    if !CAPTURED.get() {
        eprintln!("{msg}");
    }
    COLLECTED.with_borrow_mut(|c| {
        if let Some(messages) = c {
            messages.push(msg.to_string());
        }
    });
}

/// `message` without the name of the reader class that gives it, which pwiz's messages start with
/// (`[SpectrumList_Thermo::spectrum()] `).
pub fn without_source(message: &str) -> &str {
    let rest = message.strip_prefix('[').and_then(|m| m.split_once(']'));
    match rest {
        Some((source, text)) if source.contains('_') && !source.contains(' ') => {
            text.strip_prefix(':').unwrap_or(text).trim_start()
        }
        _ => message,
    }
}

/// `result`'s value, or `None` with the warning `<what> left out: <error>`.
///
/// For what the spectra do not need: an LC or detector trace, a label, a date, method text. Such a
/// part never refuses a run. Call it once per cause, and name the part in `what` so that the user
/// can see what is missing. Not for anything that changes a spectrum, its m/z, intensities,
/// precursor, retention time or ion mobility: those stay errors.
pub fn optional<T, E: Display>(what: &str, result: Result<T, E>) -> Option<T> {
    result
        .map_err(|e| warn(&format!("{what} left out: {e}")))
        .ok()
}

/// The chromatogram to return for a trace that fails only when its data are read, after the list
/// has been indexed: its identity and type, no points, and the reason as the user parameter
/// `unreadable chromatogram`. The writers have already written the number of chromatograms by then,
/// so it cannot be left out. The caller warns, once per trace (`warn_once` of its list).
///
/// Only for a trace beside the spectra. When the chromatograms are the data (SRM, SIM), or pwiz
/// fails in the same place, return the error.
pub fn unreadable_chromatogram(
    identity: &ChromatogramIdentity,
    chromatogram_type: CVID,
    error: &dyn Display,
) -> Chromatogram {
    let mut c = Chromatogram {
        identity: identity.clone(),
        ..Chromatogram::default()
    };
    c.params.set_cv(chromatogram_type);
    // mzML requires both arrays; they are equally long, so this cannot fail
    let _ = c.set_time_intensity_arrays(&[], &[], UO_minute, MS_number_of_detector_counts);
    c.params.user_params.push(UserParam::new(
        "unreadable chromatogram",
        error.to_string(),
        "xsd:string",
        CVID_Unknown,
    ));
    c
}

/// Run `f` and return its result with the warnings this thread printed through [`warn()`]
/// meanwhile, in order. An enclosing `collect` gets them too.
pub fn collect<T>(f: impl FnOnce() -> T) -> (T, Vec<String>) {
    /// Puts the enclosing collector back, also when `f` panics.
    struct Restore(Option<Vec<String>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            COLLECTED.set(self.0.take());
        }
    }
    let mut outer = Restore(COLLECTED.replace(Some(Vec::new())));
    let result = f();
    let messages = COLLECTED.take().unwrap_or_default();
    if let Some(enclosing) = &mut outer.0 {
        enclosing.extend_from_slice(&messages);
    }
    (result, messages)
}

/// [`collect`] without printing: for a caller that shows the warnings in its own way, such as
/// Python's `warnings`.
pub fn capture<T>(f: impl FnOnce() -> T) -> (T, Vec<String>) {
    /// Puts the enclosing state back, also when `f` panics.
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            CAPTURED.set(self.0);
        }
    }
    let _outer = Restore(CAPTURED.replace(true));
    collect(f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_capture_gets_what_inner_collections_got_and_ends() {
        let (inner, messages) = capture(|| {
            assert!(CAPTURED.get());
            capture(|| warn("a"));
            assert!(CAPTURED.get());
            collect(|| warn("b")).1
        });
        assert_eq!(inner, ["b"]);
        assert_eq!(messages, ["a", "b"]);
        assert!(!CAPTURED.get());
        let caught = std::panic::catch_unwind(|| capture(|| panic!("expected by this test")));
        assert!(caught.is_err());
        assert!(!CAPTURED.get());
    }

    #[test]
    fn collects_what_is_warned_inside_only() {
        warn("before");
        let (value, messages) = collect(|| {
            warn("a");
            std::thread::spawn(|| warn("another thread"))
                .join()
                .unwrap();
            let (_, inner) = collect(|| warn("b"));
            assert_eq!(inner, ["b"]);
            7
        });
        assert_eq!((value, messages), (7, vec!["a".to_string(), "b".into()]));
        assert_eq!(collect(|| ()).1, Vec::<String>::new());
    }

    #[test]
    fn an_optional_part_is_left_out_with_a_warning() {
        let (value, messages) = collect(|| {
            (
                optional("pump trace \"A\"", Ok::<_, String>(1)),
                optional::<i32, _>("pump trace \"B\"", Err("unit 99")),
            )
        });
        assert_eq!(value, (Some(1), None));
        assert_eq!(messages, ["pump trace \"B\" left out: unit 99"]);
    }

    #[test]
    fn an_unreadable_chromatogram_keeps_its_name_and_says_why() {
        let identity = ChromatogramIdentity {
            index: 3,
            id: "Pump Pressure 1".into(),
            ..Default::default()
        };
        let c = unreadable_chromatogram(&identity, crate::model::MS_pressure_chromatogram, &"cut");
        assert_eq!((c.identity.index, &*c.identity.id), (3, "Pump Pressure 1"));
        assert_eq!(c.default_array_length, 0);
        assert_eq!(c.binary_data_array_ptrs.len(), 2);
        assert_eq!(c.params.user_params[0].value, "cut");
    }

    #[test]
    fn a_panic_ends_the_collection() {
        let caught = std::panic::catch_unwind(|| collect(|| panic!("expected by this test")));
        assert!(caught.is_err());
        assert!(COLLECTED.with_borrow(Option::is_none));
    }
}
