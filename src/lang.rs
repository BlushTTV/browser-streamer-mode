//! Sprache der Oberfläche: Deutsch oder Englisch.

use std::sync::atomic::{AtomicBool, Ordering};

static ENGLISH: AtomicBool = AtomicBool::new(false);

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetUserDefaultUILanguage() -> u16;
}

/// Sprache von Windows: alles außer Deutsch bekommt Englisch.
pub fn windows_is_english() -> bool {
    (unsafe { GetUserDefaultUILanguage() }) & 0x3FF != 0x07
}

pub fn set_english(on: bool) {
    ENGLISH.store(on, Ordering::Relaxed);
}

pub fn english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

/// Der passende von zwei Texten
pub fn t(de: &'static str, en: &'static str) -> &'static str {
    if english() { en } else { de }
}
