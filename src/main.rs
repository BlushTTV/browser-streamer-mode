//! Browser Streamer Mode: verdeckt die Adresszeile (auf Wunsch auch die Tabs) aller Browser-Fenster.
//!
//! Aufbau: EIN Fenster liegt über allen Monitoren, lässt Klicks durch und trägt ein künstliches
//! Milchglas-Muster. Sichtbar geschaltet werden davon nur die Flächen, die `scan.rs` ausrechnet.
//! Das Muster entsteht aus Zufallszahlen, es enthält nichts vom echten Bildschirminhalt.
#![windows_subsystem = "windows"]

mod autostart;
mod hotkey;
mod icon;
mod inner;
mod lang;
mod scan;
mod uia;

use lang::t;
use scan::Scanner;
use std::cell::RefCell;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCSTR, PCWSTR, w};

const WM_TRAY: u32 = WM_APP + 1;
const WM_UPDATE: u32 = WM_APP + 2;
const ID_ON: usize = 1;
const ID_TABS: usize = 2;
const ID_QUIT: usize = 3;
const ID_KEY: usize = 6;
const ID_ABOUT: usize = 7;
const ID_AUTOSTART: usize = 8;
const ID_GERMAN: usize = 9;
const ID_ENGLISH: usize = 10;
const VERSION: &str = concat!("v", env!("CARGO_PKG_VERSION_MAJOR"), ".", env!("CARGO_PKG_VERSION_MINOR"));

struct App {
    overlay: HWND,
    tray: HWND,
    scanner: Scanner,
    on: bool,
    dark: bool,
    region: HRGN,
    shown: bool,
    origin: POINT,
    pending: bool,
    last: Instant,
    /// Nur zur Messung: Anzahl, Summe und Höchstwert der Rechenzeit
    count: u32,
    sum: Duration,
    max: Duration,
    taskbar_created: u32,
    key: hotkey::Key,
    key_ok: bool,
    /// Gerade ist ein Fenster aufgetaucht: so lange nicht ausruhen
    wake_until: Instant,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Zugriff auf den Programmzustand; bei verschachteltem Aufruf passiert nichts (der Takt holt es nach).
fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

/// Neben dem Programm; ist der Ordner schreibgeschützt, im Benutzerordner.
fn settings_files() -> [std::path::PathBuf; 2] {
    let near = std::env::current_exe().unwrap_or_default().with_file_name("einstellungen.txt");
    let own = std::path::PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("Browser Streamer Mode").join("einstellungen.txt");
    [near, own]
}

/// Eine Einstellung pro Zeile; Leerzeichen und Großschreibung sind egal.
fn load_settings() -> Vec<String> {
    let [near, own] = settings_files();
    let raw = std::fs::read(own).or_else(|_| std::fs::read(near)).unwrap_or_default();
    let text = String::from_utf8_lossy(&raw);
    text.trim_start_matches('\u{feff}').lines().map(|l| l.split_whitespace().collect::<String>().to_lowercase()).collect()
}

fn dark_mode() -> bool {
    dark_setting(w!("AppsUseLightTheme"))
}

fn menu_dark() -> bool {
    dark_setting(w!("SystemUsesLightTheme")) && std::env::var_os("VERDECKER_TEST_HELL").is_none()
}

/// Stellt das Menü auf hell oder dunkel, passend zur Taskleiste.
/// Dafür gibt es keinen offiziellen Weg: Funktion 135 und 136 der uxtheme.dll nutzen viele Programme.
fn theme_menu() {
    let dark = menu_dark();
    unsafe {
        let Ok(lib) = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else { return };
        if let (Some(set), Some(flush)) = (GetProcAddress(lib, PCSTR(135 as _)), GetProcAddress(lib, PCSTR(136 as _))) {
            let set: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(set);
            let flush: unsafe extern "system" fn() = std::mem::transmute(flush);
            set(if dark { 2 } else { 3 }); // 2 = dunkel, 3 = hell
            flush();
        }
        let _ = FreeLibrary(lib);
    }
}

fn dark_setting(name: PCWSTR) -> bool {
    let mut v = 1u32;
    let mut n = 4u32;
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            name,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut _ as *mut _),
            Some(&mut n),
        );
    }
    v == 0
}

/// Weiches, kachelbares Zufallsmuster (Werte 0..1).
fn noise(x: usize, y: usize, cw: usize, ch: usize, nx: usize, ny: usize, seed: u32) -> f32 {
    let hash = |a: usize, b: usize| {
        let mut v = (a % nx) as u32 ^ ((b % ny) as u32).wrapping_mul(0x9E37_79B1) ^ seed;
        v = (v ^ (v >> 15)).wrapping_mul(0x85EB_CA6B);
        v = (v ^ (v >> 13)).wrapping_mul(0xC2B2_AE35);
        ((v ^ (v >> 16)) & 0xffff) as f32 / 65535.0
    };
    let (gx, gy) = (x / cw, y / ch);
    let smooth = |t: f32| t * t * (3.0 - 2.0 * t);
    let (tx, ty) = (smooth((x % cw) as f32 / cw as f32), smooth((y % ch) as f32 / ch as f32));
    let a = hash(gx, gy) * (1.0 - tx) + hash(gx + 1, gy) * tx;
    let b = hash(gx, gy + 1) * (1.0 - tx) + hash(gx + 1, gy + 1) * tx;
    a * (1.0 - ty) + b * ty
}

pub const TW: usize = 1280;
pub const TH: usize = 640;

pub fn texture(dark: bool) -> Vec<u32> {
    let mut t = vec![0u32; TW * TH];
    for y in 0..TH {
        for x in 0..TW {
            let soft = noise(x, y, 160, 80, TW / 160, TH / 80, 7);
            let smear = noise(x, y, 64, 16, TW / 64, TH / 16, 99);
            let tint = noise(x, y, 320, 160, TW / 320, TH / 160, 1234);
            let v = soft * 0.55 + smear * 0.45;
            let (lo, hi) = if dark { (38.0, 92.0) } else { (176.0, 240.0) };
            let g = lo + (hi - lo) * v;
            let c = |k: f32| (g + k).clamp(0.0, 255.0) as u32;
            t[y * TW + x] = 0xFF00_0000 | c(tint * 10.0 - 6.0) << 16 | c(0.0) << 8 | c(8.0 + tint * 8.0);
        }
    }
    t
}

impl App {
    fn save(&self) {
        let yn = |b: bool| if b { "ja" } else { "nein" };
        let s = &self.scanner;
        let text = format!(
            "tabs_verdecken={}\r\ntaste={},{}\r\nsprache={}\r\n",
            yn(s.cover_tabs), self.key.0, self.key.1, t("de", "en")
        );
        let [near, own] = settings_files();
        if std::fs::write(near, &text).is_ok() {
            let _ = std::fs::remove_file(own);
        } else if let Some(dir) = own.parent() {
            let _ = std::fs::create_dir_all(dir);
            let _ = std::fs::write(own, text);
        }
    }

    /// Alle Browser-Fenster haben ihren eigenen Balken: der äußere hat nichts zu tun.
    fn resting(&self) -> bool {
        Instant::now() > self.wake_until && self.scanner.idle && inner::all_active(&self.scanner.mains)
    }

    /// Malt das Muster einmal über alle Monitore. Danach wird nur noch der sichtbare Ausschnitt geändert.
    fn paint(&mut self) {
        unsafe {
            let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
            let (cx, cy) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: cx,
                    biHeight: -cy,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = null_mut();
            let Ok(bmp) = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else { return };
            let tile = texture(self.dark);
            let buf = std::slice::from_raw_parts_mut(bits as *mut u32, cx as usize * cy as usize);
            for (row, line) in buf.chunks_exact_mut(cx as usize).enumerate() {
                let src = &tile[(row % TH) * TW..][..TW];
                for part in line.chunks_mut(TW) {
                    let n = part.len();
                    part.copy_from_slice(&src[..n]);
                }
            }
            let dc = CreateCompatibleDC(None);
            let old = SelectObject(dc, bmp.into());
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: 255, ..Default::default() };
            let _ = UpdateLayeredWindow(
                self.overlay,
                None,
                Some(&POINT { x, y }),
                Some(&SIZE { cx, cy }),
                Some(dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_OPAQUE,
            );
            SelectObject(dc, old);
            let _ = DeleteDC(dc);
            let _ = DeleteObject(bmp.into());
            self.origin = POINT { x, y };
            // Ausschnitt nach Monitorwechsel neu setzen
            let _ = SetRectRgn(self.region, 0, 0, 0, 0);
        }
    }

    fn update(&mut self) {
        self.pending = false;
        self.last = Instant::now();
        self.count += 1;
        inner::set_mode(inner::Mode { on: self.on, tabs: self.scanner.cover_tabs, dark: self.dark });
        unsafe {
            let rgn = if self.on { self.scanner.compute() } else { CreateRectRgn(0, 0, 0, 0) };
            let _ = OffsetRgn(rgn, -self.origin.x, -self.origin.y);
            let mut bx = RECT::default();
            let empty = GetRgnBox(rgn, &mut bx) == NULLREGION;
            if !EqualRgn(rgn, self.region).as_bool() || empty == self.shown {
                CombineRgn(Some(self.region), Some(rgn), None, RGN_COPY);
                SetWindowRgn(self.overlay, Some(rgn), true); // Windows übernimmt rgn
                if empty == self.shown {
                    let _ = ShowWindow(self.overlay, if empty { SW_HIDE } else { SW_SHOWNA });
                    self.shown = !empty;
                }
            } else {
                let _ = DeleteObject(rgn.into());
            }
            if self.on && !empty && self.scanner.needs_raise {
                let _ = SetWindowPos(self.overlay, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
        self.sum += self.last.elapsed();
        self.max = self.max.max(self.last.elapsed());
    }

    /// Kurzer Hinweis neben der Uhr
    fn warn(&self, title: &str, text: &str) {
        let mut d = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.tray, uID: 1, uFlags: NIF_INFO, dwInfoFlags: NIIF_WARNING, ..Default::default() };
        let put = |to: &mut [u16], t: &str| {
            let n = to.len() - 1;
            to[..n].iter_mut().zip(t.encode_utf16()).for_each(|(a, b)| *a = b);
        };
        put(&mut d.szInfoTitle, title);
        put(&mut d.szInfo, text);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
        }
    }

    fn tray_icon(&self, msg: NOTIFY_ICON_MESSAGE) {
        if std::env::var_os("VERDECKER_TEST_LOG").is_some() {
            return; // Messlauf: kein Symbol, damit niemand dazwischen umschaltet
        }
        let mut d = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.tray,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: make_icon(self.on),
            ..Default::default()
        };
        let tip = if self.on { t("Browser Streamer Mode: AN", "Browser Streamer Mode: ON") } else { t("Browser Streamer Mode: AUS – Adressen sichtbar!", "Browser Streamer Mode: OFF – addresses visible!") };
        for (a, b) in d.szTip.iter_mut().zip(tip.encode_utf16()) {
            *a = b;
        }
        unsafe {
            let _ = Shell_NotifyIconW(msg, &d);
            let _ = DestroyIcon(d.hIcon);
        }
    }
}

/// Symbol neben der Uhr: farbig = an, grau mit rotem Zeichen = aus.
fn make_icon(on: bool) -> HICON {
    unsafe {
        let n = GetSystemMetrics(SM_CXSMICON).clamp(16, 64);
        let px = icon::draw(n as usize, on);
        let mask = vec![0u8; ((n + 15) / 16 * 2 * n) as usize];
        let color = CreateBitmap(n, n, 1, 32, Some(px.as_ptr() as *const _));
        let mask = CreateBitmap(n, n, 1, 1, Some(mask.as_ptr() as *const _));
        let ic = CreateIconIndirect(&ICONINFO { fIcon: true.into(), hbmMask: mask, hbmColor: color, ..Default::default() });
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        ic.unwrap_or_default()
    }
}

static MENU: AtomicIsize = AtomicIsize::new(0);
static SUBMENU: AtomicIsize = AtomicIsize::new(0);
static ABOUT_CLICKED: AtomicBool = AtomicBool::new(false);

/// Die unterste Menüzeile ist grau, und graue Zeilen nehmen keine Klicks an: hier wird der Klick abgefangen.
unsafe extern "system" fn menu_filter(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if code == MSGF_MENU as i32 {
            let msg = &*(lp.0 as *const MSG);
            let m = HMENU(MENU.load(Ordering::Relaxed) as _);
            if msg.message == WM_LBUTTONUP
                && MenuItemFromPoint(None, m, msg.pt) == GetMenuItemCount(Some(m)) - 1
                && MenuItemFromPoint(None, HMENU(SUBMENU.load(Ordering::Relaxed) as _), msg.pt) < 0
            {
                ABOUT_CLICKED.store(true, Ordering::Relaxed);
                let _ = EndMenu();
                return LRESULT(1);
            }
        }
        CallNextHookEx(None, code, wp, lp)
    }
}

fn menu(h: HWND) {
    let Some((on, tabs, key, key_ok)) = with(|a| (a.on, a.scanner.cover_tabs, a.key, a.key_ok)) else { return };
    theme_menu();
    let check = |b: bool| if b { MF_STRING | MF_CHECKED } else { MF_STRING };
    let cmd = unsafe {
        let (Ok(m), Ok(sub)) = (CreatePopupMenu(), CreatePopupMenu()) else { return };
        let text = |de: &'static str, en: &'static str| HSTRING::from(t(de, en));
        let name = t("Abdeckung", "Cover");
        let label = if key.1 == 0 { name.to_string() } else { format!("{name}\t{}", hotkey::name(key)) };
        let _ = AppendMenuW(m, check(on), ID_ON, &HSTRING::from(label));
        let _ = AppendMenuW(m, check(tabs), ID_TABS, &text("Tabs verdecken", "Cover tabs"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        let label = if key_ok { text("Tastenkombi …", "Shortcut …") } else { text("Tastenkombi … (schon belegt!)", "Shortcut … (already in use!)") };
        let _ = AppendMenuW(sub, MF_STRING, ID_KEY, &label);
        let _ = AppendMenuW(sub, check(autostart::enabled()), ID_AUTOSTART, &text("Mit Windows starten", "Start with Windows"));
        let _ = AppendMenuW(sub, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(sub, MF_STRING, ID_GERMAN, w!("Deutsch"));
        let _ = AppendMenuW(sub, MF_STRING, ID_ENGLISH, w!("English"));
        let now = if lang::english() { ID_ENGLISH } else { ID_GERMAN };
        let _ = CheckMenuRadioItem(sub, ID_GERMAN as u32, ID_ENGLISH as u32, now as u32, MF_BYCOMMAND.0);
        let _ = AppendMenuW(m, MF_POPUP, sub.0 as usize, &text("Einstellungen", "Settings"));
        let _ = AppendMenuW(m, MF_STRING, ID_QUIT, &text("Beenden", "Quit"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(m, MF_STRING | MF_GRAYED, ID_ABOUT, &HSTRING::from(format!("© BlushTTV\t{VERSION}")));
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let _ = SetForegroundWindow(h);
        MENU.store(m.0 as isize, Ordering::Relaxed);
        SUBMENU.store(sub.0 as isize, Ordering::Relaxed);
        ABOUT_CLICKED.store(false, Ordering::Relaxed);
        let hook = SetWindowsHookExW(WH_MSGFILTER, Some(menu_filter), None, GetCurrentThreadId());
        let c = TrackPopupMenu(m, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, p.x, p.y, None, h, None);
        if let Ok(k) = hook {
            let _ = UnhookWindowsHookEx(k);
        }
        let _ = DestroyMenu(m);
        if ABOUT_CLICKED.load(Ordering::Relaxed) { ID_ABOUT } else { c.0 as usize }
    };
    if cmd != 0 {
        unsafe {
            let _ = PostMessageW(Some(h), WM_COMMAND, WPARAM(cmd), LPARAM(0));
        }
    }
}

fn command(h: HWND, id: usize) {
    match id {
        ID_ON => {
            with(|a| {
                a.on = !a.on;
                if !a.on {
                    a.scanner.release();
                }
                a.update();
                a.tray_icon(NIM_MODIFY);
            });
        }
        ID_TABS => {
            with(|a| {
                a.scanner.cover_tabs = !a.scanner.cover_tabs;
                a.save();
                a.update();
            });
        }
        ID_KEY => {
            if let Some(k) = with(|a| a.key) {
                unsafe {
                    let inst = GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default();
                    hotkey::open(h, inst, LoadIconW(Some(inst), PCWSTR(1 as _)).unwrap_or_default(), k);
                }
                // Sonst schaltet die alte Kombination beim Ausprobieren die Abdeckung aus
                if hotkey::is_open() {
                    hotkey::pause(h);
                }
            }
        }
        ID_AUTOSTART => {
            if !autostart::set(!autostart::enabled()) {
                with(|a| {
                    a.warn(
                        t("Autostart geht nicht", "Autostart failed"),
                        t("Windows hat die Änderung nicht zugelassen.", "Windows did not allow this change."),
                    )
                });
            }
        }
        ID_GERMAN | ID_ENGLISH => {
            hotkey::close();
            lang::set_english(id == ID_ENGLISH);
            with(|a| {
                a.save();
                a.tray_icon(NIM_MODIFY);
            });
        }
        ID_ABOUT => unsafe {
            ShellExecuteW(None, w!("open"), w!("https://github.com/BlushTTV"), None, None, SW_SHOWNORMAL);
        },
        ID_QUIT => unsafe {
            let _ = DestroyWindow(h);
        },
        _ => {}
    }
}

extern "system" fn tray_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WM_UPDATE => {
            with(|a| a.update());
        }
        WM_TIMER => {
            with(|a| {
                let now = Instant::now();
                // Steckt in jedem Browser-Fenster ein Balken, reicht ab und zu ein Kontrollblick
                let due = if a.resting() {
                    now - a.last >= Duration::from_millis(250)
                } else {
                    let gap = if now < a.scanner.busy_until { 0 } else { 14 };
                    a.scanner.look_ahead() || now - a.last >= Duration::from_millis(gap)
                };
                if a.on && due {
                    a.update();
                }
            });
        }
        WM_TRAY => {
            if matches!(lp.0 as u32, WM_RBUTTONUP | WM_LBUTTONUP) {
                menu(h);
            }
        }
        WM_COMMAND => command(h, wp.0 & 0xffff),
        WM_HOTKEY => command(h, ID_ON),
        hotkey::WM_CHOSEN => {
            let new = (wp.0 as u32, lp.0 as u32);
            let done = with(|a| {
                let ok = hotkey::register(h, new);
                if ok {
                    a.key = new;
                    a.key_ok = true;
                    a.save();
                } else {
                    a.key_ok = false; // gilt wieder, sobald das Fenster zu ist
                }
                ok
            });
            if done == Some(true) {
                hotkey::close();
            } else {
                hotkey::set_hint(format!(
                    "{} {}",
                    hotkey::name(new),
                    t("ist schon von einem anderen Programm belegt. Bitte eine andere drücken.", "is already used by another program. Please press another one.")
                ));
            }
        }
        hotkey::WM_CLOSED => {
            with(|a| a.key_ok = hotkey::register(h, a.key));
        }
        // Alt+F4 soll das unsichtbare Fenster nicht treffen; ordentlich beendet wird über WM_CLOSE oder das Menü
        WM_SYSCOMMAND if wp.0 as u32 & 0xFFF0 == SC_CLOSE => {}
        WM_DISPLAYCHANGE => {
            with(|a| {
                a.paint();
                a.update();
            });
        }
        WM_SETTINGCHANGE => {
            with(|a| {
                if dark_mode() != a.dark {
                    a.dark = !a.dark;
                    a.paint();
                    a.update();
                }
            });
        }
        WM_DESTROY => {
            with(|a| {
                a.on = false;
                inner::set_mode(Default::default());
                if let Ok(p) = std::env::var("VERDECKER_TEST_LOG") {
                    let _ = std::fs::write(p, format!("{} Updates, Mittel {:?}, Max {:?}", a.count, a.sum / a.count.max(1), a.max));
                }
                a.scanner.release();
                a.tray_icon(NIM_DELETE);
            });
            inner::wait_gone();
            unsafe { PostQuitMessage(0) };
        }
        _ => {
            if with(|a| a.taskbar_created == m).unwrap_or(false) {
                with(|a| a.tray_icon(NIM_ADD));
            }
            return unsafe { DefWindowProcW(h, m, wp, lp) };
        }
    }
    LRESULT(0)
}

extern "system" fn overlay_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        _ => unsafe { DefWindowProcW(h, m, wp, lp) },
    }
}

/// Windows meldet: irgendwo ist ein Fenster erschienen, verschwunden, bewegt oder nach vorn geholt worden.
unsafe extern "system" fn on_event(_: HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, child: i32, _: u32, _: u32) {
    if obj != 0 || child != 0 || h.is_invalid() {
        return; // Mauszeiger, Schreibmarke usw.
    }
    with(|a| {
        if !a.on || h == a.overlay {
            return;
        }
        // Im Ruhezustand zählt nur, ob ein Fenster auftaucht
        let appears = matches!(ev, EVENT_SYSTEM_FOREGROUND | EVENT_SYSTEM_MINIMIZEEND | EVENT_OBJECT_SHOW | EVENT_OBJECT_UNCLOAKED);
        if !appears && a.resting() {
            return;
        }
        let root = unsafe { GetAncestor(h, GA_ROOT) };
        if appears && root == h {
            a.wake_until = Instant::now() + Duration::from_millis(300);
        }
        if a.pending {
            return;
        }
        if ev == EVENT_SYSTEM_FOREGROUND || ev == EVENT_OBJECT_REORDER {
            a.scanner.busy_until = a.scanner.busy_until.max(Instant::now() + Duration::from_millis(150));
        }
        if ev == EVENT_SYSTEM_FOREGROUND || root == h || root.is_invalid() || a.scanner.is_browser(root) {
            a.pending = unsafe { PostMessageW(Some(a.tray), WM_UPDATE, WPARAM(0), LPARAM(0)) }.is_ok();
        }
    });
}

fn main() -> windows::core::Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let settings = load_settings();
        let set = |s: &str| settings.iter().any(|l| l == s);
        lang::set_english(set("sprache=en") || (!set("sprache=de") && lang::windows_is_english()));
        let _mutex = CreateMutexW(None, true, w!("Local\\BrowserStreamerMode"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            MessageBoxW(None, &HSTRING::from(t("Browser Streamer Mode läuft bereits. Sein Symbol ist neben der Uhr.", "Browser Streamer Mode is already running. Its icon is next to the clock.")), w!("Browser Streamer Mode"), MB_OK | MB_ICONINFORMATION);
            return Ok(());
        }
        let inst: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = |name: PCWSTR, proc_: WNDPROC| WNDCLASSW { lpfnWndProc: proc_, hInstance: inst, lpszClassName: name, ..Default::default() };
        RegisterClassW(&class(w!("BrowserStreamerModeTray"), Some(tray_proc)));
        RegisterClassW(&class(w!("BrowserStreamerModeOverlay"), Some(overlay_proc)));
        inner::register(inst);

        let overlay = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("BrowserStreamerModeOverlay"),
            w!("Browser Streamer Mode"),
            WS_POPUP,
            0, 0, 10, 10,
            None, None, Some(inst), None,
        )?;
        let tray = CreateWindowExW(WS_EX_TOOLWINDOW, w!("BrowserStreamerModeTray"), w!("Browser Streamer Mode"), WS_POPUP, 0, 0, 0, 0, None, None, Some(inst), None)?;

        autostart::refresh();
        let tabs = set("tabs_verdecken=ja");
        let key = settings
            .iter()
            .find_map(|l| l.strip_prefix("taste=")?.split_once(','))
            .and_then(|(m, k)| Some((m.parse().ok()?, k.parse().ok()?)))
            .filter(|k| hotkey::problem(*k).is_none())
            .unwrap_or(hotkey::DEFAULT);
        // Darf sich vordrängeln, auch wenn ein Spiel den Prozessor auslastet (rechnet je nur ~1 ms)
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        uia::start();
        let mut app = App {
            overlay,
            tray,
            scanner: Scanner::new(overlay, tabs),
            on: true,
            dark: dark_mode(),
            region: CreateRectRgn(0, 0, 0, 0),
            shown: false,
            origin: POINT::default(),
            pending: false,
            last: Instant::now(),
            count: 0,
            sum: Duration::ZERO,
            max: Duration::ZERO,
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
            key,
            key_ok: hotkey::register(tray, key),
            wake_until: Instant::now(),
        };
        app.paint();
        app.update();
        app.tray_icon(NIM_ADD);
        if !app.key_ok {
            app.warn(
                t("Tastenkombination geht nicht", "Shortcut not available"),
                &format!(
                    "{} {}",
                    hotkey::name(key),
                    t("ist schon von einem anderen Programm belegt. Über das Menü kannst du eine andere festlegen.", "is already used by another program. You can choose another one in the menu.")
                ),
            );
        }
        APP.with(|a| *a.borrow_mut() = Some(app));

        let flags = WINEVENT_OUTOFCONTEXT;
        for (a, b) in [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_CREATE, EVENT_OBJECT_REORDER),
            (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
        ] {
            let _ = SetWinEventHook(a, b, None, Some(on_event), 0, 0, flags);
        }
        SetTimer(Some(tray), 1, 15, None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}
