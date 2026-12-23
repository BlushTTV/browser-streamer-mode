//! Tastenkombination zum An- und Ausschalten: kleines Fenster zum Festlegen und die Anmeldung bei Windows.

use crate::lang::t;
use std::sync::Mutex;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

/// Umschalttasten (MOD_...) und Taste; Taste 0 = keine Kombination
pub type Key = (u32, u32);
pub const DEFAULT: Key = (MOD_CONTROL.0 | MOD_ALT.0, b'H' as u32);
pub const WM_CHOSEN: u32 = WM_APP + 9;
/// Das Fenster ist zu: die Kombination darf wieder gelten
pub const WM_CLOSED: u32 = WM_APP + 10;

static HINT: Mutex<String> = Mutex::new(String::new());
static TARGET: Mutex<(isize, isize)> = Mutex::new((0, 0)); // (Empfänger, offenes Fenster)

pub fn register(h: HWND, k: Key) -> bool {
    unsafe {
        let _ = UnregisterHotKey(Some(h), 1);
        k.1 == 0 || RegisterHotKey(Some(h), 1, HOT_KEY_MODIFIERS(k.0) | MOD_NOREPEAT, k.1).is_ok()
    }
}

pub fn name(k: Key) -> String {
    if k.1 == 0 {
        return t("keine", "none").into();
    }
    let mut s = String::new();
    for (m, n) in [(MOD_CONTROL, t("Strg+", "Ctrl+")), (MOD_ALT, "Alt+"), (MOD_SHIFT, t("Umschalt+", "Shift+")), (MOD_WIN, "Win+")] {
        if k.0 & m.0 != 0 {
            s += n;
        }
    }
    let mut b = [0u16; 64];
    let mut scan = unsafe { MapVirtualKeyW(k.1, MAPVK_VK_TO_VSC) } << 16;
    if (0x21..=0x2E).contains(&k.1) || matches!(k.1, 0x6F | 0x90) {
        scan |= 1 << 24; // Pfeile, Bild auf/ab, Entf ...
    }
    let n = unsafe { GetKeyNameTextW(scan as i32, &mut b) };
    s + &if n > 0 { String::from_utf16_lossy(&b[..n as usize]) } else { format!("{} {}", t("Taste", "Key"), k.1) }
}

/// Warum diese Kombination nicht geht (None: alles gut).
pub fn problem(k: Key) -> Option<&'static str> {
    let (mods, vk) = k;
    if vk == 0 {
        return None;
    }
    if vk == VK_F12.0 as u32 || (mods == MOD_ALT.0 && vk == VK_F4.0 as u32) {
        return Some(t("Diese Kombination braucht Windows selbst. Bitte eine andere drücken.", "Windows needs this shortcut itself. Please press another one."));
    }
    if (0x70..=0x87).contains(&vk) {
        return None;
    }
    if mods & !MOD_SHIFT.0 == 0 {
        return Some(t("Bitte mit Strg, Alt oder Win zusammen drücken (oder eine F-Taste).", "Please combine it with Ctrl, Alt or Win (or use an F key)."));
    }
    if mods == MOD_CONTROL.0 {
        return Some(t(
            "Nur Strg brauchen viele Programme selbst (z. B. Kopieren). Bitte Alt oder Umschalt dazunehmen.",
            "Many programs use Ctrl on its own (e.g. copy). Please add Alt or Shift.",
        ));
    }
    // Strg+Alt ist dasselbe wie AltGr: damit werden Zeichen wie @ und € getippt
    if mods & !MOD_SHIFT.0 == MOD_CONTROL.0 | MOD_ALT.0 {
        let mut keys = [0u8; 256];
        keys[VK_CONTROL.0 as usize] = 0x80;
        keys[VK_MENU.0 as usize] = 0x80;
        if mods & MOD_SHIFT.0 != 0 {
            keys[VK_SHIFT.0 as usize] = 0x80;
        }
        let mut b = [0u16; 8];
        // 4 = Tastaturzustand nicht verändern
        let n = unsafe { ToUnicodeEx(vk, MapVirtualKeyW(vk, MAPVK_VK_TO_VSC), &keys, &mut b, 4, Some(GetKeyboardLayout(0))) };
        if n != 0 && b[0] >= 0x20 {
            return Some(t("Damit tippst du ein Zeichen (AltGr). Bitte eine andere drücken.", "This types a character (AltGr). Please press another one."));
        }
    }
    None
}

pub fn is_open() -> bool {
    TARGET.lock().unwrap().1 != 0
}

pub fn pause(h: HWND) {
    unsafe {
        let _ = UnregisterHotKey(Some(h), 1);
    }
}

pub fn set_hint(t: String) {
    *HINT.lock().unwrap() = t;
    let h = TARGET.lock().unwrap().1;
    if h != 0 {
        unsafe {
            let _ = InvalidateRect(Some(HWND(h as _)), None, true);
        }
    }
}

pub fn close() {
    let h = TARGET.lock().unwrap().1;
    if h != 0 {
        unsafe {
            let _ = DestroyWindow(HWND(h as _));
        }
    }
}

extern "system" fn proc_(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let vk = wp.0 as u32;
                let down = |k: VIRTUAL_KEY| GetKeyState(k.0 as i32) < 0;
                let mut mods = 0;
                for (k, f) in [(VK_CONTROL, MOD_CONTROL), (VK_MENU, MOD_ALT), (VK_SHIFT, MOD_SHIFT), (VK_LWIN, MOD_WIN), (VK_RWIN, MOD_WIN)] {
                    if down(k) {
                        mods |= f.0;
                    }
                }
                let is_mod = matches!(vk, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5 | 0x14);
                if is_mod {
                } else if (mods == 0 && vk == VK_ESCAPE.0 as u32) || (mods == MOD_ALT.0 && vk == VK_F4.0 as u32) {
                    let _ = DestroyWindow(h);
                } else if mods == 0 && matches!(VIRTUAL_KEY(vk as u16), VK_DELETE | VK_BACK) {
                    let _ = PostMessageW(Some(HWND(TARGET.lock().unwrap().0 as _)), WM_CHOSEN, WPARAM(0), LPARAM(0));
                } else if let Some(why) = problem((mods, vk)) {
                    set_hint(why.into());
                } else {
                    let _ = PostMessageW(Some(HWND(TARGET.lock().unwrap().0 as _)), WM_CHOSEN, WPARAM(mods as usize), LPARAM(vk as isize));
                }
                LRESULT(0)
            }
            WM_SYSCHAR => LRESULT(0),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                let mut r = RECT::default();
                let _ = GetClientRect(h, &mut r);
                let s = GetDpiForSystem() as i32;
                let font = CreateFontW(-15 * s / 96, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"));
                let old = SelectObject(dc, font.into());
                SetBkMode(dc, TRANSPARENT);
                let mut t: Vec<u16> = HINT.lock().unwrap().encode_utf16().collect();
                let text = crate::lang::t(
                    "Drücke jetzt die gewünschte Tastenkombination.\n\nEntf = keine Kombination     Esc = abbrechen\n\n",
                    "Press the shortcut you want to use.\n\nDel = no shortcut     Esc = cancel\n\n",
                );
                let mut all: Vec<u16> = text.encode_utf16().collect();
                all.append(&mut t);
                let mut tr = RECT { left: 16 * s / 96, top: 18 * s / 96, right: r.right - 16 * s / 96, bottom: r.bottom };
                DrawTextW(dc, &mut all, &mut tr, DT_CENTER | DT_WORDBREAK);
                SelectObject(dc, old);
                let _ = DeleteObject(font.into());
                let _ = EndPaint(h, &ps);
                LRESULT(0)
            }
            WM_DESTROY => {
                let mut t = TARGET.lock().unwrap();
                t.1 = 0;
                let _ = PostMessageW(Some(HWND(t.0 as _)), WM_CLOSED, WPARAM(0), LPARAM(0));
                LRESULT(0)
            }
            _ => DefWindowProcW(h, m, wp, lp),
        }
    }
}

pub fn open(target: HWND, inst: HINSTANCE, icon: HICON, current: Key) {
    unsafe {
        let open = TARGET.lock().unwrap().1;
        if open != 0 {
            let _ = SetForegroundWindow(HWND(open as _));
            return;
        }
        let class = WNDCLASSW {
            lpfnWndProc: Some(proc_),
            hInstance: inst,
            hIcon: icon,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as usize as _),
            lpszClassName: w!("BrowserStreamerModeTaste"),
            ..Default::default()
        };
        RegisterClassW(&class);
        *HINT.lock().unwrap() = format!("{}: {}", t("Zurzeit", "Current"), name(current));
        let s = GetDpiForSystem() as i32;
        let (cx, cy) = (440 * s / 96, 190 * s / 96);
        let (x, y) = ((GetSystemMetrics(SM_CXSCREEN) - cx) / 2, (GetSystemMetrics(SM_CYSCREEN) - cy) / 2);
        if let Ok(h) = CreateWindowExW(WS_EX_TOPMOST, class.lpszClassName, &HSTRING::from(format!("Browser Streamer Mode: {}", t("Tastenkombination", "Shortcut"))), WS_POPUP | WS_CAPTION | WS_SYSMENU, x, y, cx, cy, None, None, Some(inst), None) {
            *TARGET.lock().unwrap() = (target.0 as isize, h.0 as isize);
            let _ = ShowWindow(h, SW_SHOW);
            let _ = SetForegroundWindow(h);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kombinationen() {
        let (c, a, s) = (MOD_CONTROL.0, MOD_ALT.0, MOD_SHIFT.0);
        assert!(problem((0, 0)).is_none());
        assert!(problem((0, 0x78)).is_none()); // F9
        assert!(problem((c | s, b'H' as u32)).is_none());
        assert!(problem((0, b'H' as u32)).is_some());
        assert!(problem((s, b'H' as u32)).is_some());
        assert!(problem((c, b'C' as u32)).is_some());
        assert!(problem((a, VK_F4.0 as u32)).is_some());
        assert!(problem((0, VK_F12.0 as u32)).is_some());
        // nur auf deutscher Tastatur: AltGr+Q = @, AltGr+E = €
        if unsafe { GetKeyboardLayout(0) }.0 as usize & 0xffff == 0x0407 {
            assert!(problem((c | a, b'Q' as u32)).is_some());
            assert!(problem((c | a, b'E' as u32)).is_some());
            assert!(problem(DEFAULT).is_none());
            println!("deutsche Tastatur geprueft");
        }
    }
}
