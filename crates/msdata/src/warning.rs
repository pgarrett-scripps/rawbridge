//! Reader warnings: printed to stderr, as pwiz does, and collectable by a caller that wants to
//! show them itself.
//!
//! The readers do their work on the caller's thread, so a thread-local collector sees every
//! warning of the call it wraps and none of another run's.

use std::cell::RefCell;

thread_local! {
    static COLLECTED: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

/// Print `msg` to stderr and hand it to the enclosing [`collect`], if there is one.
pub fn warn(msg: &str) {
    eprintln!("{msg}");
    COLLECTED.with_borrow_mut(|c| {
        if let Some(messages) = c {
            messages.push(msg.to_string());
        }
    });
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn a_panic_ends_the_collection() {
        let caught = std::panic::catch_unwind(|| collect(|| panic!("expected by this test")));
        assert!(caught.is_err());
        assert!(COLLECTED.with_borrow(Option::is_none));
    }
}
