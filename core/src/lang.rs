//! Language of the messages: Portuguese unless told otherwise.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

static ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn set_english(on: bool) {
    ENGLISH.store(on, Relaxed);
}

pub fn english() -> bool {
    ENGLISH.load(Relaxed)
}

/// `format!` with the text in Portuguese and in English; both take the same arguments.
#[macro_export]
macro_rules! t {
    ($pt:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::lang::english() { format!($en $(, $arg)*) } else { format!($pt $(, $arg)*) }
    };
}
