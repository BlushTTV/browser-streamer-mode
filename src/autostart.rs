//! Start mit Windows: ein Eintrag beim angemeldeten Benutzer, Administratorrechte sind nicht nötig.

use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, PCWSTR, w};

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
/// Hier merkt sich Windows, ob der Eintrag im Task-Manager abgeschaltet wurde
const APPROVED: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");
const NAME: PCWSTR = w!("BrowserStreamerMode");

fn command() -> String {
    format!("\"{}\"", std::env::current_exe().unwrap_or_default().display())
}

fn entry() -> Option<String> {
    let mut b = [0u16; 1024];
    let mut n = size_of_val(&b) as u32;
    let ok = unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, NAME, RRF_RT_REG_SZ, None, Some(b.as_mut_ptr() as *mut _), Some(&mut n)) };
    ok.is_ok().then(|| String::from_utf16_lossy(&b[..(n as usize / 2).saturating_sub(1)]))
}

pub fn enabled() -> bool {
    let mut b = [0u8; 64];
    let mut n = b.len() as u32;
    let known = unsafe { RegGetValueW(HKEY_CURRENT_USER, APPROVED, NAME, RRF_RT_REG_BINARY, None, Some(b.as_mut_ptr() as *mut _), Some(&mut n)) };
    // ungerade erste Zahl = im Task-Manager abgeschaltet
    entry().is_some() && !(known.is_ok() && b[0] & 1 == 1)
}

/// Rückgabe: hat es geklappt?
pub fn set(on: bool) -> bool {
    unsafe {
        if on {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, APPROVED, NAME);
            let c = HSTRING::from(command());
            let bytes = (c.len() as u32 + 1) * 2;
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, RUN, NAME, REG_SZ.0, Some(c.as_ptr() as *const _), bytes);
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME);
        }
    }
    enabled() == on
}

/// Wurde die EXE verschoben, zeigt der Eintrag sonst ins Leere.
pub fn refresh() {
    if entry().is_some_and(|e| e != command()) && enabled() {
        set(true);
    }
}
