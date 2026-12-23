//! Hängt den Balken als Teil direkt in das Browser-Fenster. Dadurch bewegt er sich ohne Verzögerung mit
//! und ist auch zu sehen, wenn in Discord nur das Browser-Fenster übertragen wird.
//! Jedes Browser-Fenster bekommt einen eigenen Thread, damit sich Browser nie gegenseitig ausbremsen.

use crate::{scan, uia};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

#[derive(Clone, Copy, PartialEq, Default)]
pub struct Mode {
    pub on: bool,
    pub tabs: bool,
    pub dark: bool,
}

struct Shared {
    mode: Mode,
    /// Browser-Fenster -> seit wann der Balken darin zu sehen ist
    bars: Option<HashMap<isize, Option<Instant>>>,
}
static SHARED: Mutex<Shared> = Mutex::new(Shared { mode: Mode { on: false, tabs: false, dark: false }, bars: None });

/// Liegt in diesem Fenster gerade verlässlich ein Balken?
pub fn active(h: HWND) -> bool {
    let s = SHARED.lock().unwrap();
    s.bars.as_ref().and_then(|b| b.get(&(h.0 as isize))).is_some_and(|t| t.is_some_and(|t| t.elapsed() > Duration::from_millis(150)))
}

/// Deckt der Balken in allen diesen Fenstern?
pub fn all_active(windows: &[isize]) -> bool {
    windows.iter().all(|h| active(HWND(*h as _)))
}

pub fn set_mode(m: Mode) {
    SHARED.lock().unwrap().mode = m;
}

/// Sorgt dafür, dass jedes dieser Browser-Fenster seinen Balken hat.
pub fn ensure(windows: impl Iterator<Item = HWND>) {
    let mut s = SHARED.lock().unwrap();
    if !s.mode.on {
        return;
    }
    let bars = s.bars.get_or_insert_default();
    // Nur für Tests: Balken ausschließlich in dieses eine Fenster hängen
    let only = std::env::var("VERDECKER_TEST_NUR").ok().and_then(|v| v.parse::<isize>().ok());
    for h in windows.filter(|h| only.is_none_or(|o| o == h.0 as isize)) {
        let k = h.0 as isize;
        if let std::collections::hash_map::Entry::Vacant(e) = bars.entry(k) {
            e.insert(None);
            std::thread::spawn(move || run(k));
        }
    }
}

/// Wartet kurz, bis alle Balken aus den Browsern entfernt sind.
pub fn wait_gone() {
    for _ in 0..50 {
        if SHARED.lock().unwrap().bars.as_ref().is_none_or(|b| b.is_empty()) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

unsafe extern "system" fn proc_(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => unsafe {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut ps);
            let mut r = RECT::default();
            let _ = GetClientRect(h, &mut r);
            fill(dc, r.right, r.bottom);
            let _ = EndPaint(h, &ps);
            LRESULT(0)
        },
        _ => unsafe { DefWindowProcW(h, m, wp, lp) },
    }
}

pub fn register(inst: HINSTANCE) {
    let c = WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: inst, lpszClassName: w!("BrowserStreamerModeBalken"), ..Default::default() };
    unsafe { RegisterClassW(&c) };
}

/// Lage des Balkens auf dem Bildschirm, ob die Ecken rund sein dürfen und die Fensterlage, für die das gilt.
fn wanted(p: HWND, m: Mode) -> Option<(RECT, bool, RECT)> {
    let mut wr = RECT::default();
    unsafe { GetWindowRect(p, &mut wr) }.ok()?;
    let style = unsafe { GetWindowLongPtrW(p, GWL_STYLE) } as u32;
    if style & WS_CAPTION.0 != WS_CAPTION.0 || unsafe { IsIconic(p) }.as_bool() {
        return None; // Vollbild: keine Adresszeile
    }
    let s = unsafe { GetDpiForWindow(p) } as f32 / 96.0;
    let px = |v: f32| (v * s).ceil() as i32;
    let bar = uia::bar(p, &wr);
    let mut r = match bar {
        Some(b) => RECT { left: b.left - px(3.0), top: b.top - px(3.0), right: b.right + px(3.0), bottom: b.bottom + px(3.0) },
        // Adressfeld (noch) nicht gefunden: vorsichtshalber die ganze Zeile
        None => match scan::content_rect(p).map(|c| c.top) {
            Some(t) if t - wr.top >= px(60.0) => RECT { top: wr.top + px(34.0), bottom: t.min(wr.top + px(96.0)), ..wr },
            Some(t) if t - wr.top >= px(25.0) => RECT { bottom: t, ..wr },
            _ => RECT { top: wr.top + px(34.0), bottom: wr.top + px(96.0), ..wr },
        },
    };
    if m.tabs {
        r = RECT { left: wr.left, top: wr.top, right: wr.right, bottom: r.bottom };
    }
    Some((r, bar.is_some() && !m.tabs, wr))
}

/// Das Muster je Helligkeit, einmal berechnet und von allen Threads geteilt: 0xRRGGBB, crate::TW x crate::TH
static TILES: Mutex<[Option<Arc<Vec<u32>>>; 2]> = Mutex::new([None, None]);

fn tile(dark: bool) -> Arc<Vec<u32>> {
    TILES.lock().unwrap()[dark as usize].get_or_insert_with(|| Arc::new(crate::texture(dark))).clone()
}

thread_local! {
    /// Muster, das der Balken dieses Threads gerade zeigt
    static TILE: std::cell::RefCell<Option<Arc<Vec<u32>>>> = const { std::cell::RefCell::new(None) };
}

/// Füllt die Fläche mit dem Milchglas-Muster. Rückgabe: hat das Malen geklappt?
fn fill(dc: HDC, cx: i32, cy: i32) -> bool {
    TILE.with(|t| {
        let t = t.borrow();
        let Some(t) = t.as_ref() else { return false };
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: crate::TW as i32,
                biHeight: -(crate::TH as i32),
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let (tw, th) = (crate::TW as i32, crate::TH as i32);
        let mut ok = true;
        for y in (0..cy).step_by(th as usize) {
            for x in (0..cx).step_by(tw as usize) {
                ok &= unsafe { SetDIBitsToDevice(dc, x, y, tw as u32, th as u32, 0, 0, 0, th as u32, t.as_ptr() as *const _, &bmi, DIB_RGB_COLORS) } != 0;
            }
        }
        ok
    })
}
/// Sieht im fertigen Fensterbild nach, ob an der Stelle des Balkens wirklich das Muster zu sehen ist.
/// Das Bild bleibt nur kurz im Arbeitsspeicher und wird sofort verworfen.
fn really_visible(p: HWND, bar: &RECT) -> bool {
    unsafe {
        let mut wr = RECT::default();
        if GetWindowRect(p, &mut wr).is_err() {
            return false;
        }
        let (cx, cy) = (wr.right - wr.left, bar.bottom - wr.top);
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, cx, cy);
        let old = SelectObject(dc, bmp.into());
        let mut ok = PrintWindow(p, dc, PRINT_WINDOW_FLAGS(2)).as_bool(); // 2 = PW_RENDERFULLCONTENT
        TILE.with(|t| {
            let t = t.borrow();
            let Some(t) = t.as_ref() else {
                ok = false;
                return;
            };
            let (bw, bh) = (bar.right - bar.left, bar.bottom - bar.top);
            for i in 1..40 {
                let (x, y) = (bw * i / 40, bh * (3 + i % 5) / 10);
                let got = GetPixel(dc, bar.left - wr.left + x, bar.top - wr.top + y).0;
                let want = t[(y as usize % crate::TH) * crate::TW + x as usize % crate::TW];
                let near = |a: u32, b: u32| (a & 255).abs_diff(b & 255) <= 3;
                ok &= near(got, want >> 16) && near(got >> 8, want >> 8) && near(got >> 16, want);
            }
        });
        SelectObject(dc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        ok
    }
}

fn set_shown(k: isize, shown: bool) {
    if let Some(e) = SHARED.lock().unwrap().bars.as_mut().and_then(|b| b.get_mut(&k)) {
        if shown != e.is_some() {
            *e = shown.then(Instant::now);
        }
    }
}

fn run(k: isize) {
    let p = HWND(k as _);
    unsafe {
        let inst = GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default();
        // Vorher berechnen: ab dem Einhängen soll der Browser nie auf uns warten
        let dark_now = SHARED.lock().unwrap().mode.dark;
        tile(dark_now);
        // Deaktiviert + durchlässig: Mausklicks bekommt immer der Browser
        let made = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOPARENTNOTIFY | WS_EX_NOACTIVATE,
            w!("BrowserStreamerModeBalken"),
            None,
            WS_CHILD | WS_DISABLED | WS_CLIPSIBLINGS,
            0, 0, 1, 1,
            Some(p), None, Some(inst), None,
        );
        if let Ok(h) = made {
            let mut look: Option<(i32, i32, bool, bool)> = None;
            let mut place = RECT::default();
            let mut visible = false;
            let layered = SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA).is_ok();
            let mut dark = None;
            let mut painted = false;
            // Erst wenn der Balken nachweislich deckt, darf der äußere Balken weichen
            let mut checked = false;
            let mut next_check = Instant::now() + Duration::from_millis(120);
            let mut width = (0, Instant::now() - Duration::from_secs(5));
            let mut lost: Option<Instant> = None;
            let mut tries = 0;
            loop {
                let mode = SHARED.lock().unwrap().mode;
                if !layered || !mode.on || !IsWindow(Some(p)).as_bool() || !IsWindow(Some(h)).as_bool() {
                    break;
                }
                match wanted(p, mode) {
                    Some((mut r, round, wr)) => {
                        lost = None;
                        if wr.right - wr.left != width.0 {
                            width = (wr.right - wr.left, Instant::now());
                        }
                        // Beim Ändern der Breite rückt das Feld verzögert nach: kurz breiter abdecken
                        if width.1.elapsed() < Duration::from_millis(250) {
                            r.left -= 50;
                            r.right += 50;
                        }
                        let mut o = POINT { x: r.left, y: r.top };
                        let _ = ScreenToClient(p, &mut o);
                        // Fenster hat sich mitten in der Rechnung bewegt: gleich noch einmal
                        let mut wr2 = RECT::default();
                        let _ = GetWindowRect(p, &mut wr2);
                        if wr2 != wr && tries < 5 {
                            tries += 1;
                            continue;
                        }
                        tries = 0;
                        let (cx, cy) = ((r.right - r.left).max(1), (r.bottom - r.top).max(1));
                        let new = RECT { left: o.x, top: o.y, right: o.x + cx, bottom: o.y + cy };
                        let changed = look != Some((cx, cy, round, mode.dark));
                        if dark != Some(mode.dark) {
                            TILE.with(|t| *t.borrow_mut() = Some(tile(mode.dark)));
                            dark = Some(mode.dark);
                        }
                        if changed {
                            let d = if round { cy * 3 / 4 } else { 0 };
                            let rgn = if round { CreateRoundRectRgn(0, 0, cx + 1, cy + 1, d, d) } else { CreateRectRgn(0, 0, cx, cy) };
                            SetWindowRgn(h, Some(rgn), false);
                            look = Some((cx, cy, round, mode.dark));
                        }
                        let on_top = GetWindow(h, GW_HWNDPREV).is_err();
                        if new != place || !visible || !on_top {
                            let _ = SetWindowPos(h, Some(HWND_TOP), o.x, o.y, cx, cy, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                            place = new;
                            visible = true;
                        }
                        if changed || !painted {
                            let dc = GetDC(Some(h));
                            painted = fill(dc, cx, cy);
                            ReleaseDC(Some(h), dc);
                        }
                        if painted && !checked && !changed && Instant::now() > next_check {
                            checked = really_visible(p, &r);
                            next_check = Instant::now() + Duration::from_millis(700);
                        }
                        set_shown(k, painted && checked);
                    }
                    // Minimiert: einfach drinlassen, dann ist er beim Wiederherstellen sofort da
                    None if IsIconic(p).as_bool() => {}
                    None => {
                        let since = *lost.get_or_insert_with(Instant::now);
                        if visible && since.elapsed() > Duration::from_millis(150) {
                            let _ = ShowWindow(h, SW_HIDE);
                            visible = false;
                        }
                        set_shown(k, false);
                    }
                }
                MsgWaitForMultipleObjects(None, false, if IsIconic(p).as_bool() { 30 } else { 12 }, QS_ALLINPUT);
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
            }
            let _ = DestroyWindow(h);
        } else {
            // Hat nicht geklappt: der normale Balken übernimmt. Erst nach einer Pause neu versuchen.
            std::thread::sleep(Duration::from_secs(5));
        }
    }
    if let Some(b) = SHARED.lock().unwrap().bars.as_mut() {
        b.remove(&k);
    }
}