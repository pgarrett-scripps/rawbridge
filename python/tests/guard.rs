//! A panic in a reader becomes a message, not the end of the process.

#[path = "../src/guard.rs"]
mod guard;

use guard::guarded;

#[test]
fn a_value_passes() {
    assert_eq!(guarded(|| 7), Ok(7));
}

#[test]
fn a_panic_is_its_message() {
    let frame = 9;
    let formatted: Result<(), _> = guarded(|| panic!("frame {frame}"));
    assert_eq!(formatted, Err("frame 9".to_string()));
    let literal: Result<(), _> = guarded(|| panic!("no index"));
    assert_eq!(literal, Err("no index".to_string()));
    let other: Result<(), _> = guarded(|| std::panic::panic_any(3));
    assert_eq!(other, Err("no message".to_string()));
    let empty: Vec<u8> = Vec::new();
    let index = guarded(|| empty[std::hint::black_box(2)]);
    assert!(index.unwrap_err().contains("out of bounds"));
}
