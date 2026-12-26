//! Findet alle Browser-Fenster und berechnet, welche Bildschirmflächen verdeckt werden müssen.
//! Grundregel: im Zweifel zu viel verdecken.

use crate::{inner, uia};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PWSTR};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Chromium,
    /// Zeichnet Adress-Vorschläge evtl. direkt im Hauptfenster.
    Opera,
    /// Kein eigenes Fenster für den Seitenbereich; Vorschläge und Link-Anzeige im Hauptfenster.
    Firefox,
    /// Bildschirmfoto-Werkzeuge: durchsichtig, zählen nie als "davorliegend".
    SeeThrough,
    Other,
}

struct Track {
    rect: RECT,
    /// Zeitpunkte und Größe der letzten Bewegungen
    moves: Vec<(Instant, i32)>,
    /// seit wann das Fenster (nach einem Sprung) ruhig zu sehen ist
    settled_from: Instant,
    seen: u64,
}

struct Browser {
    first_seen: Instant,
    heights: Vec<(Instant, i32)>,
    reveal_top: Option<Instant>,
    /// Fensterlagen der letzten Augenblicke, neueste zuletzt
    trail: Vec<(Instant, RECT)>,
    seen: u64,
}

struct Win {
    h: HWND,
    kind: Kind,
    style: u32,
    ex: u32,
    raw: RECT,
    /// sichtbarer Rahmen ohne unsichtbare Ränder
    rect: RECT,
}

/// Kurze Eingabe-Zustände (nur "wurde gerade eine Adresszeilen-Taste gedrückt?", nichts wird gespeichert).
#[derive(Default, Clone, Copy)]
struct Input {
    pt: POINT,
    click: bool,
    addr_key: bool,
    end_key: bool,
}

pub struct Scanner {
    pub overlay: HWND,
    pub cover_tabs: bool,
    pids: HashMap<(isize, u32), Kind>,
    pids_at: Instant,
    tracks: HashMap<isize, Track>,
    browsers: HashMap<isize, Browser>,
    gen_no: u64,
    cursor: POINT,
    /// Vorausschauend: gleich könnten Browser nach vorn kommen, sich öffnen oder die Größe wechseln
    ahead_all: Instant,
    ahead_one: Option<(isize, bool, Instant)>,
    was_down: bool,
    was_keys: bool,
    last_press: Instant,
    last_press_at: POINT,
    /// Win+Pfeiltaste: das vordere Fenster springt gleich
    ahead_snap: Instant,
    /// Bis dahin muss häufig neu gerechnet werden.
    pub busy_until: Instant,
    /// Zuletzt gab es für den äußeren Balken nichts abzudecken
    pub idle: bool,
    /// Browser-Fenster, die zuletzt zu sehen waren
    pub mains: Vec<isize>,
    /// Ein Browser-Teil liegt über dem Overlay -> Overlay nach vorn holen.
    pub needs_raise: bool,
}

const MOVE_WINDOW: Duration = Duration::from_millis(220);
const SETTLE: Duration = Duration::from_millis(280);

fn w(r: &RECT) -> i32 {
    r.right - r.left
}
fn hgt(r: &RECT) -> i32 {
    r.bottom - r.top
}
fn inside(r: &RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}
fn far(a: &RECT, b: &RECT) -> i32 {
    (a.left - b.left).abs().max((a.top - b.top).abs()).max((a.right - b.right).abs()).max((a.bottom - b.bottom).abs())
}
fn hull(a: &RECT, b: &RECT) -> RECT {
    RECT { left: a.left.min(b.left), top: a.top.min(b.top), right: a.right.max(b.right), bottom: a.bottom.max(b.bottom) }
}
/// Der Browser zeichnet sein Bild etwas später als Windows das Fenster bewegt. Deshalb werden während
/// der Bewegung auch die letzten Lagen und die voraussichtlich nächste abgedeckt.
fn trail_rects(h: HWND, trail: &[(Instant, RECT)], out: &mut Vec<RECT>) {
    let Some((_, cur)) = trail.last().copied() else { return };
    // Nur die letzten ein, zwei Bilder zählen, sonst zieht der Balken eine Schlange hinter sich her
    let now = Instant::now();
    let mut path: Vec<RECT> = trail.iter().filter(|t| now - t.0 < Duration::from_millis(35)).map(|t| t.1).collect();
    if path.last() != Some(&cur) {
        path.push(cur);
    }
    if let [.., prev, _] = path[..] && far(&prev, &cur) < 200 {
        path.push(RECT {
            left: cur.left * 2 - prev.left,
            top: cur.top * 2 - prev.top,
            right: cur.right * 2 - prev.right,
            bottom: cur.bottom * 2 - prev.bottom,
        });
    }
    let bars: Vec<RECT> = path.iter().filter_map(|r| uia::bar(h, r)).collect();
    for p in bars.windows(2) {
        if far(&p[0], &p[1]) < 200 {
            out.push(hull(&p[0], &p[1]));
        } else {
            out.extend_from_slice(p);
        }
    }
    // altes Bild (alte Breite) noch im schon geänderten Fenster
    for (_, r) in trail {
        if w(r) != w(&cur) && let Some(b) = uia::bar(h, &RECT { right: cur.left + w(r), ..cur }) {
            out.push(RECT { right: b.right.min(cur.right), ..b });
        }
    }
}
fn grow(r: RECT, m: i32) -> RECT {
    RECT { left: r.left - m, top: r.top - m, right: r.right + m, bottom: r.bottom + m }
}

pub fn class_name(h: HWND) -> String {
    let mut b = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

fn kind_of(h: HWND, pid: u32) -> Kind {
    unsafe {
        if let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            let mut b = [0u16; 1024];
            let mut n = b.len() as u32;
            let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n);
            let _ = CloseHandle(p);
            if ok.is_ok() {
                let path = String::from_utf16_lossy(&b[..n as usize]).to_lowercase();
                let exe = path.rsplit('\\').next().unwrap_or("");
                // Nur für Tests: einen anderen Browser wie Firefox behandeln.
                if std::env::var("VERDECKER_TEST_FIREFOX").is_ok_and(|v| v == exe) {
                    return Kind::Firefox;
                }
                return match exe {
                    "chrome.exe" | "msedge.exe" | "brave.exe" | "chromium.exe" | "vivaldi.exe" | "thorium.exe" => Kind::Chromium,
                    "opera.exe" => Kind::Opera,
                    "firefox.exe" | "librewolf.exe" | "waterfox.exe" | "floorp.exe" | "zen.exe" => Kind::Firefox,
                    "snippingtool.exe" | "screenclippinghost.exe" => Kind::SeeThrough,
                    _ => Kind::Other,
                };
            }
        }
    }
    if class_name(h) == "MozillaWindowClass" { Kind::Firefox } else { Kind::Other }
}

unsafe extern "system" fn collect(h: HWND, l: LPARAM) -> BOOL {
    unsafe { (*(l.0 as *mut Vec<HWND>)).push(h) };
    true.into()
}

pub fn content_rect(h: HWND) -> Option<RECT> {
    let mut kids: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumChildWindows(Some(h), Some(collect), LPARAM(&mut kids as *mut _ as isize));
    }
    let mut best: Option<RECT> = None;
    for k in kids {
        if !unsafe { IsWindowVisible(k) }.as_bool() || class_name(k) != "Chrome_RenderWidgetHostHWND" {
            continue;
        }
        let mut r = RECT::default();
        if unsafe { GetWindowRect(k, &mut r) }.is_err() || w(&r) < 50 || hgt(&r) < 50 {
            continue;
        }
        let area = |r: &RECT| w(r) as i64 * hgt(r) as i64;
        if best.is_none_or(|b| area(&r) > area(&b)) {
            best = Some(r);
        }
    }
    best
}

fn monitor_of(r: &RECT) -> (RECT, f32) {
    unsafe {
        let m = MonitorFromRect(r, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(m, &mut mi);
        let (mut x, mut y) = (96, 96);
        let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y);
        (mi.rcMonitor, x as f32 / 96.0)
    }
}

/// Fenster-Animationen (Maximieren/Minimieren) eines Browsers aus- oder wieder einschalten.
/// Sonst würde die Adresszeile beim Animieren kurz neben der Abdeckung erscheinen.
fn set_animation(h: HWND, enabled: bool) {
    let v = BOOL::from(!enabled);
    unsafe {
        let _ = DwmSetWindowAttribute(
            h,
            DWMWA_TRANSITIONS_FORCEDISABLED,
            &v as *const _ as *const _,
            size_of::<BOOL>() as u32,
        );
    }
}

impl Track {
    fn moving(&self, now: Instant) -> Option<i32> {
        self.moves.iter().filter(|m| now - m.0 < MOVE_WINDOW).map(|m| m.1).max()
    }
}

impl Scanner {
    pub fn new(overlay: HWND, cover_tabs: bool) -> Self {
        let now = Instant::now();
        Scanner {
            overlay,
            cover_tabs,
            pids: HashMap::new(),
            pids_at: now,
            tracks: HashMap::new(),
            browsers: HashMap::new(),
            gen_no: 0,
            cursor: POINT::default(),
            ahead_all: now,
            ahead_one: None,
            was_down: false,
            was_keys: false,
            last_press: now - Duration::from_secs(5),
            last_press_at: POINT::default(),
            ahead_snap: now,
            busy_until: now,
            idle: false,
            mains: Vec::new(),
            needs_raise: false,
        }
    }

    /// Beim Ausschalten/Beenden: Animationen der Browser wiederherstellen und alles vergessen.
    pub fn release(&mut self) {
        for h in self.browsers.keys() {
            set_animation(HWND(*h as _), true);
        }
        self.browsers.clear();
        self.tracks.clear();
        uia::set_targets(Vec::new());
    }

    pub fn is_browser(&self, h: HWND) -> bool {
        self.browsers.contains_key(&(h.0 as isize))
    }

    fn list(&mut self) -> Vec<Win> {
        let mut all: Vec<HWND> = Vec::with_capacity(600);
        unsafe {
            let _ = EnumWindows(Some(collect), LPARAM(&mut all as *mut _ as isize));
        }
        let mut out = Vec::with_capacity(64);
        for h in all {
            unsafe {
                if h == self.overlay {
                    // Platzhalter, damit man die Reihenfolge kennt
                    out.push(Win { h, kind: Kind::Other, style: 0, ex: 0, raw: RECT::default(), rect: RECT::default() });
                    continue;
                }
                if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
                    continue;
                }
                let mut raw = RECT::default();
                if GetWindowRect(h, &mut raw).is_err() || w(&raw) <= 1 || hgt(&raw) <= 1 {
                    continue;
                }
                let mut cloaked = 0u32;
                let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
                if cloaked != 0 {
                    continue;
                }
                let mut rect = raw;
                if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut rect as *mut _ as *mut _, size_of::<RECT>() as u32).is_err()
                    || w(&rect) <= 0
                    || hgt(&rect) <= 0
                {
                    rect = raw;
                }
                let mut pid = 0u32;
                GetWindowThreadProcessId(h, Some(&mut pid));
                let kind = *self.pids.entry((h.0 as isize, pid)).or_insert_with(|| kind_of(h, pid));
                out.push(Win {
                    h,
                    kind,
                    style: GetWindowLongPtrW(h, GWL_STYLE) as u32,
                    ex: GetWindowLongPtrW(h, GWL_EXSTYLE) as u32,
                    raw,
                    rect,
                });
            }
        }
        out
    }

    fn track(&mut self, win: &Win, now: Instant, button: bool) {
        let gen_no = self.gen_no;
        let t = self.tracks.entry(win.h.0 as isize).or_insert(Track {
            rect: win.rect,
            moves: Vec::new(),
            settled_from: now,
            seen: 0,
        });
        // War das Fenster zwischendurch weg (minimiert, versteckt)? Dann gilt es als neu.
        if t.seen != 0 && t.seen + 1 != gen_no {
            t.settled_from = now;
        }
        t.seen = gen_no;
        if t.rect != win.rect {
            let (a, b) = (&t.rect, &win.rect);
            let d = (a.left - b.left)
                .abs()
                .max((a.top - b.top).abs())
                .max((a.right - b.right).abs())
                .max((a.bottom - b.bottom).abs());
            if d > 150 && !button {
                t.settled_from = now;
            }
            t.moves.retain(|m| now - m.0 < MOVE_WINDOW);
            t.moves.push((now, d));
            t.rect = win.rect;
            self.busy_until = self.busy_until.max(now + Duration::from_millis(600));
        }
        if now - t.settled_from < SETTLE {
            self.busy_until = self.busy_until.max(now + Duration::from_millis(50));
        }
    }

    /// Fläche, die dieses Fenster sicher undurchsichtig verdeckt (oder None).
    fn occluder(&self, win: &Win, now: Instant) -> Option<HRGN> {
        if win.kind == Kind::SeeThrough || win.ex & WS_EX_TRANSPARENT.0 != 0 {
            return None;
        }
        if win.ex & WS_EX_LAYERED.0 != 0 {
            let mut alpha = 0u8;
            let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
            let ok = unsafe { GetLayeredWindowAttributes(win.h, None, Some(&mut alpha), Some(&mut flags)) };
            if ok.is_err() || flags.0 & LWA_COLORKEY.0 != 0 || (flags.0 & LWA_ALPHA.0 != 0 && alpha != 255) {
                return None;
            }
        }
        let framed = win.style & WS_CAPTION.0 == WS_CAPTION.0 || win.style & WS_THICKFRAME.0 != 0;
        let browser = matches!(win.kind, Kind::Chromium | Kind::Opera | Kind::Firefox);
        if !framed {
            let cls = class_name(win.h);
            let known = matches!(cls.as_str(), "#32768" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd");
            // Randloses Vollbild (Spiel, Video): nur wenn es wirklich im Vordergrund ist
            let mon = monitor_of(&win.raw).0;
            let full = win.raw.left <= mon.left
                && win.raw.top <= mon.top
                && win.raw.right >= mon.right
                && win.raw.bottom >= mon.bottom
                && unsafe { GetForegroundWindow() } == win.h;
            if !known && !full {
                return None;
            }
            if browser && !full {
                return None;
            }
        }
        let t = self.tracks.get(&(win.h.0 as isize))?;
        // Gerade erschienen oder gesprungen: könnte noch halb durchsichtig eingeblendet werden.
        if now - t.settled_from < SETTLE {
            return None;
        }
        let shrink = t.moving(now).map_or(2, |d| (d * 5 / 2).clamp(16, 400));
        let r = grow(win.rect, -shrink);
        if w(&r) <= 0 || hgt(&r) <= 0 {
            return None;
        }
        // Runde Ecken aussparen
        let c = if framed && !unsafe { IsZoomed(win.h) }.as_bool() {
            (20.0 * monitor_of(&win.rect).1) as i32
        } else {
            0
        };
        Some(unsafe {
            if c > 0 {
                CreateRoundRectRgn(r.left, r.top, r.right + 1, r.bottom + 1, c, c)
            } else {
                CreateRectRgn(r.left, r.top, r.right, r.bottom)
            }
        })
    }

    /// Verdeckte Flächen eines Browser-Hauptfensters. Rückgabe: Flächen und Unterkante der Leiste.
    fn main_pieces(&mut self, win: &Win, now: Instant, inp: &Input, out: &mut Vec<RECT>) -> i32 {
        let key = win.h.0 as isize;
        let (mon, ms) = monitor_of(&win.rect);
        let s = ms.max(unsafe { GetDpiForWindow(win.h) } as f32 / 96.0);
        let px = |v: f32| (v * s).ceil() as i32;
        let zoomed = unsafe { IsZoomed(win.h) }.as_bool();
        let mut f = win.rect;
        if zoomed {
            f.left = f.left.max(mon.left);
            f.top = f.top.max(mon.top);
            f.right = f.right.min(mon.right);
            f.bottom = f.bottom.min(mon.bottom);
        }
        let covers_mon = win.raw.left <= mon.left && win.raw.top <= mon.top && win.raw.right >= mon.right && win.raw.bottom >= mon.bottom;
        let fs = covers_mon && win.style & WS_CAPTION.0 != WS_CAPTION.0;
        let foreground = unsafe { GetForegroundWindow() } == win.h;

        let gen_no = self.gen_no;
        if !self.browsers.contains_key(&key) {
            set_animation(win.h, false);
        }
        let b = self.browsers.entry(key).or_insert(Browser {
            first_seen: now,
            heights: Vec::new(),
            reveal_top: None,
            trail: Vec::new(),
            seen: 0,
        });
        if b.seen != 0 && b.seen + 1 != gen_no {
            b.first_seen = now; // war minimiert oder versteckt
        }
        b.seen = gen_no;

        // Wo beginnt die Webseite?
        let content = match win.kind {
            Kind::Firefox => uia::content(win.h, w(&win.raw), hgt(&win.raw)).map(|r| RECT {
                left: win.raw.left + r.left,
                top: win.raw.top + r.top,
                right: win.raw.left + r.right,
                bottom: win.raw.top + r.bottom,
            }),
            _ => content_rect(win.h),
        };
        let generous = px(150.0);
        let mut h = match content {
            Some(c) => c.top - f.top + 2,
            None if fs => 0,
            None => generous,
        };
        if !fs {
            if h < px(25.0) || win.kind == Kind::Firefox || now - b.first_seen < Duration::from_millis(500) {
                h = h.max(generous);
            }
        } else if h < px(8.0) {
            h = 0;
        }

        // Kleiner werden erst nach kurzer Wartezeit (die Leiste könnte noch gezeichnet sein)
        b.heights.retain(|e| now - e.0 < Duration::from_millis(400));
        if b.heights.last().is_none_or(|e| e.1 != h || now - e.0 > Duration::from_millis(100)) {
            b.heights.push((now, h));
        }
        h = b.heights.iter().map(|e| e.1).max().unwrap_or(h);

        // Vollbild: Leiste, die beim Antippen des Randes erscheint
        if fs {
            let over = inside(&f, inp.pt);
            if over && (inp.pt.y < f.top + px(8.0) || (b.reveal_top.is_some() && inp.pt.y < f.top + px(240.0))) {
                b.reveal_top = Some(now + Duration::from_millis(1200));
            }
            if foreground && inp.addr_key {
                b.reveal_top = Some(now + Duration::from_secs(45));
            }
            if inp.end_key || (inp.click && inp.pt.y > f.top + px(240.0)) {
                b.reveal_top = b.reveal_top.map(|t| t.min(now + Duration::from_millis(1200)));
            }
            if b.reveal_top.is_some_and(|t| t < now) {
                b.reveal_top = None;
            }
            if b.reveal_top.is_some() {
                h = h.max(px(160.0));
            }
        } else {
            b.reveal_top = None;
        }

        // Senkrechte Tabs links neben der Webseite
        let vertical = match content {
            Some(c) => c.left - f.left >= px(30.0),
            None => win.kind == Kind::Firefox && !fs,
        };

        let bottom_edge = f.top + h;
        // Der Balken steckt schon im Browser-Fenster selbst: hier ist nichts mehr zu tun
        if !fs && inner::active(win.h) {
            b.trail.clear();
            return bottom_edge;
        }
        if h > 0 {
            let mut top = f.top;
            if !self.cover_tabs && !fs && !vertical && h >= px(60.0) {
                top += px(34.0);
            }
            out.push(RECT { left: f.left, top, right: f.right, bottom: bottom_edge });
        }
        // Nur die Adresszeile: höchstens die Zeile direkt unter den Tabs
        for p in out.iter_mut() {
            p.bottom = p.bottom.min(f.top + px(if win.kind == Kind::Chromium { 86.0 } else { 96.0 }));
        }
        // Lage des Adressfelds bekannt: Balken links, rechts, oben und unten darauf kürzen
        if !fs && h >= px(60.0) && let Some(bar) = uia::bar(win.h, &win.raw) {
            out.clear();
            if self.cover_tabs {
                out.push(RECT { left: f.left, top: f.top, right: f.right, bottom: bar.top });
            }
            out.push(bar);
            let keep = b.trail.iter().rposition(|e| now - e.0 > MOVE_WINDOW).unwrap_or(0);
            b.trail.drain(..keep);
            if b.trail.last().is_none_or(|e| e.1 != win.raw) {
                // Zeitpunkt der vorigen Lage auffrischen: bis eben galt sie noch
                if let Some(l) = b.trail.last_mut() {
                    l.0 = now;
                }
                b.trail.push((now, win.raw));
            }
            if now - b.trail[0].0 > MOVE_WINDOW && b.trail.len() > 1 {
                b.trail.remove(0);
            }
            let moving = b.trail.len() > 1;
            if moving {
                trail_rects(win.h, &b.trail, out);
            }
            // Nach einer Größenänderung liegt das Feld im Bild kurz noch etwas versetzt
            let resized = b.trail.iter().any(|e| w(&e.1) != w(&win.raw));
            let (mx, my) = if resized { (px(60.0), px(14.0)) } else if moving { (px(6.0), px(6.0)) } else { (px(3.0), px(3.0)) };
            for p in out.iter_mut() {
                *p = RECT { left: p.left - mx, top: p.top - my, right: p.right + mx, bottom: p.bottom + my };
            }
        } else if let Some(d) = self.tracks.get(&key).and_then(|t| t.moving(now)) {
            let m = (d * 5 / 2).clamp(px(8.0), px(80.0));
            for p in out.iter_mut() {
                *p = grow(*p, m);
            }
        }
        bottom_edge
    }

    /// Läuft alle 15 ms: erkennt Mausdruck/Tastengriffe, die gleich ein Browser-Fenster hervorholen
    /// oder umformen. Rückgabe true = sofort neu rechnen.
    pub fn look_ahead(&mut self) -> bool {
        let now = Instant::now();
        let down = |k: VIRTUAL_KEY| unsafe { GetAsyncKeyState(k.0 as i32) } < 0;
        let left = down(VK_LBUTTON);
        let win = down(VK_LWIN) || down(VK_RWIN);
        let keys = win || (down(VK_MENU) && (down(VK_TAB) || down(VK_ESCAPE)));
        let mut hit = false;
        if win && (down(VK_LEFT) || down(VK_RIGHT) || down(VK_UP) || down(VK_DOWN)) {
            self.ahead_snap = now + Duration::from_millis(500);
        }
        if keys {
            self.ahead_all = now + Duration::from_millis(500);
            hit = !self.was_keys;
        }
        if left && !self.was_down {
            let mut p = POINT::default();
            let root = unsafe {
                let _ = GetCursorPos(&mut p);
                GetAncestor(WindowFromPoint(p), GA_ROOT)
            };
            // Echter Doppelklick nur an derselben Stelle, nicht beim schnellen Wechseln zwischen Tabs
            let q = self.last_press_at;
            let double = now - self.last_press < Duration::from_millis(600) && (p.x - q.x).abs() < 5 && (p.y - q.y).abs() < 5;
            self.last_press_at = p;
            self.last_press = now;
            if self.is_browser(root) {
                let mut r = RECT::default();
                let _ = unsafe { GetWindowRect(root, &mut r) };
                let s = monitor_of(&r).1;
                // Knöpfe oben rechts oder Doppelklick auf die Titelleiste
                let resize = p.y < r.top + (60.0 * s) as i32 && (double || p.x > r.right - (170.0 * s) as i32);
                self.ahead_one = Some((root.0 as isize, resize, now + Duration::from_millis(500)));
            } else if !self.tracks.contains_key(&(root.0 as isize)) || class_name(root).starts_with("Shell_") || class_name(root).starts_with("Xaml") {
                self.ahead_all = now + Duration::from_millis(500);
            }
            hit = true;
        }
        // solange gedrückt gehalten wird, weiter vorausschauen
        if left && let Some(a) = &mut self.ahead_one {
            a.2 = a.2.max(now + Duration::from_millis(400));
        }
        self.was_down = left;
        self.was_keys = keys;
        if now < self.ahead_all || self.ahead_one.is_some_and(|a| now < a.2) {
            self.busy_until = self.busy_until.max(now + Duration::from_millis(50));
        }
        hit
    }

    /// Fläche mit runden Ecken; bei erweiterter Abdeckung eckig, damit an den Nähten nichts durchscheint.
    fn shape(&self, p: &RECT) -> HRGN {
        unsafe {
            if self.cover_tabs {
                CreateRectRgn(p.left, p.top, p.right, p.bottom)
            } else {
                let d = (hgt(p) * 3 / 4).min((28.0 * monitor_of(p).1) as i32);
                CreateRoundRectRgn(p.left, p.top, p.right + 1, p.bottom + 1, d, d)
            }
        }
    }

    /// Höhe des Balkens unter der Fensteroberkante (von, bis), bei 100 % Skalierung.
    fn rows(&self) -> (f32, f32) {
        (if self.cover_tabs { 0.0 } else { 34.0 }, 96.0)
    }

    /// Leisten an allen Stellen, an denen das Fenster gleich stehen könnte (normal, maximiert).
    fn future_strips(&self, h: HWND, out: &mut Vec<RECT>) {
        let (y0, y1) = self.rows();
        let mut wp = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        if unsafe { GetWindowPlacement(h, &mut wp) }.is_err() {
            return;
        }
        // rcNormalPosition zählt ab dem Arbeitsbereich (Taskleiste oben/links): etwas Reserve
        let n = wp.rcNormalPosition;
        let (mon, s) = monitor_of(&n);
        let px = |v: f32| (v * s) as i32;
        let mut cur = RECT::default();
        if !self.cover_tabs && let Some(b) = uia::bar(h, &n) {
            let on = if unsafe { IsIconic(h) }.as_bool() { mon } else {
                let _ = unsafe { GetWindowRect(h, &mut cur) };
                monitor_of(&cur).0
            };
            out.push(grow(b, px(6.0)));
            // maximierte Fenster ragen rundum 8 Pixel über den Rand
            if let Some(b) = uia::bar(h, &grow(on, px(8.0))) {
                out.push(grow(b, px(6.0)));
            }
            return;
        }
        out.push(RECT { left: n.left - px(8.0), top: n.top + px(y0), right: n.right + px(8.0), bottom: n.top + px(y1) });
        let on = if !unsafe { IsIconic(h) }.as_bool() && unsafe { GetWindowRect(h, &mut cur) }.is_ok() { monitor_of(&cur).0 } else { mon };
        out.push(RECT { top: on.top + px(y0), bottom: on.top + px(y1), ..on });
    }

    fn read_input(&mut self) -> Input {
        let mut pt = POINT::default();
        let down = |k: VIRTUAL_KEY| unsafe { GetAsyncKeyState(k.0 as i32) } < 0;
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
        if pt != self.cursor {
            self.cursor = pt;
        }
        let key = |c: u8| down(VIRTUAL_KEY(c as u16));
        Input {
            pt,
            click: down(VK_LBUTTON) || down(VK_MBUTTON),
            addr_key: (down(VK_CONTROL) && (key(b'L') || key(b'T') || key(b'K') || key(b'E'))) || (down(VK_MENU) && key(b'D')) || down(VK_F6),
            end_key: down(VK_RETURN) || down(VK_ESCAPE),
        }
    }

    /// Rechnet die komplette Abdeckung aus. Der Aufrufer gibt die Region wieder frei.
    pub fn compute(&mut self) -> HRGN {
        let now = Instant::now();
        self.gen_no += 1;
        if now - self.pids_at > Duration::from_secs(2) {
            self.pids.clear();
            self.pids_at = now;
        }
        let inp = self.read_input();
        let wins = self.list();
        let overlay = self.overlay;
        for win in wins.iter().filter(|x| x.h != overlay) {
            self.track(win, now, inp.click);
        }

        let is_b = |k: Kind| matches!(k, Kind::Chromium | Kind::Opera | Kind::Firefox);
        // Zuerst alle Hauptfenster, damit die Zusatzfenster wissen, wo die Leiste liegt
        let mut mains: Vec<(HWND, RECT, i32)> = Vec::new();
        let mut pieces: HashMap<isize, Vec<RECT>> = HashMap::new();
        let mut targets = Vec::new();
        for win in wins.iter().filter(|x| is_b(x.kind)) {
            let mon = monitor_of(&win.raw).0;
            let full = win.raw.left <= mon.left && win.raw.top <= mon.top && win.raw.right >= mon.right && win.raw.bottom >= mon.bottom;
            let known = self.browsers.contains_key(&(win.h.0 as isize));
            let owned = unsafe { GetWindow(win.h, GW_OWNER) }.is_ok_and(|o| !o.is_invalid());
            if !owned && (win.style & WS_CAPTION.0 == WS_CAPTION.0 || full || known) {
                let mut v = Vec::new();
                let edge = self.main_pieces(win, now, &inp, &mut v);
                mains.push((win.h, win.rect, edge));
                pieces.insert(win.h.0 as isize, v);
                targets.push((win.h.0 as isize, win.kind));
            }
        }
        uia::set_targets(targets);
        inner::ensure(mains.iter().map(|m| m.0));
        self.mains = mains.iter().map(|m| m.0.0 as isize).collect();

        self.needs_raise = false;
        let mut above_overlay = true;
        unsafe {
            let total = CreateRectRgn(0, 0, 0, 0);
            let occ = CreateRectRgn(0, 0, 0, 0);
            for win in &wins {
                if win.h == self.overlay {
                    above_overlay = false;
                    continue;
                }
                if is_b(win.kind) {
                    for p in pieces.remove(&(win.h.0 as isize)).unwrap_or_default() {
                        let r = self.shape(&p);
                        CombineRgn(Some(r), Some(r), Some(occ), RGN_DIFF);
                        CombineRgn(Some(total), Some(total), Some(r), RGN_OR);
                        let _ = DeleteObject(r.into());
                        self.needs_raise |= above_overlay;
                    }
                }
                if let Some(o) = self.occluder(win, now) {
                    CombineRgn(Some(occ), Some(occ), Some(o), RGN_OR);
                    let _ = DeleteObject(o.into());
                }
            }
            // Vorausschauend abgedeckte Flächen: hier zählt nicht, was gerade noch davor liegt
            let mut ahead = Vec::new();
            let all = now < self.ahead_all;
            for h in self.browsers.keys() {
                let hw = HWND(*h as _);
                let one = self.ahead_one.filter(|a| a.0 == *h && now < a.2);
                if !IsWindow(Some(hw)).as_bool() || (!all && one.is_none()) || inner::active(hw) {
                    continue;
                }
                let main = mains.iter().find(|m| m.0 == hw);
                // Vollbild ohne Leiste: ein Klick ins Bild darf keinen Balken hervorholen
                if main.is_some_and(|m| m.2 <= m.1.top) {
                    continue;
                }
                if let Some(m) = main {
                    let s = monitor_of(&m.1).1;
                    let (y0, y1) = self.rows();
                    let r = RECT { top: m.1.top + (y0 * s) as i32, bottom: m.2.min(m.1.top + (y1 * s) as i32), ..m.1 };
                    let bar = if self.cover_tabs { None } else { let mut raw = m.1; let _ = GetWindowRect(hw, &mut raw); uia::bar(hw, &raw) };
                    if let Some(b) = bar {
                        ahead.push(grow(b, 3));
                    } else if r.bottom > r.top {
                        ahead.push(r);
                    }
                }
                if (all && IsIconic(hw).as_bool()) || one.is_some_and(|a| a.1) || (now < self.ahead_snap && hw == GetForegroundWindow()) {
                    self.future_strips(hw, &mut ahead);
                }
            }
            for p in ahead {
                let r = self.shape(&p);
                CombineRgn(Some(total), Some(total), Some(r), RGN_OR);
                let _ = DeleteObject(r.into());
            }
            let _ = DeleteObject(occ.into());
            let mut bx = RECT::default();
            self.idle = GetRgnBox(total, &mut bx) == NULLREGION && mains.iter().all(|m| inner::active(m.0));
            let g = self.gen_no;
            self.tracks.retain(|h, t| t.seen + 50 > g || IsWindow(Some(HWND(*h as _))).as_bool());
            self.browsers.retain(|h, b| b.seen + 50 > g || IsWindow(Some(HWND(*h as _))).as_bool());
            total
        }
    }
}
