//! Hilfs-Thread: fragt über die Windows-Bedienungshilfen, wo das Adressfeld liegt,
//! und bei Firefox auch, wo die Webseite beginnt.
//! Läuft getrennt, damit ein langsamer Browser die Abdeckung nie ausbremst.

use crate::scan::Kind;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::Interface;

struct Info {
    /// Seitenbereich relativ zur Fensterecke, mit der Fenstergröße, für die er gilt
    content: Option<(RECT, i32, i32)>,
}

struct Bar {
    /// Abstand links/oben/unten zur linken oberen Ecke, rechts zum rechten Fensterrand
    r: RECT,
    /// Fensterbreite und Skalierung, bei denen gemessen wurde
    width: i32,
    dpi: i32,
    /// seit wann das Feld nicht mehr zu finden ist
    lost: Option<Instant>,
}

struct Shared {
    targets: Vec<(isize, Kind)>,
    bars: Option<HashMap<isize, Bar>>,
    info: Option<HashMap<isize, Info>>,
    /// Lebenszeichen des Hilfs-Threads
    beat: Option<Instant>,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared { targets: Vec::new(), bars: None, info: None, beat: None });

fn beat() {
    SHARED.lock().unwrap().beat = Some(Instant::now());
}

/// Lage des Adressfelds, wenn das Fenster bei `win` steht (None: unbekannt).
pub fn bar(h: HWND, win: &RECT) -> Option<RECT> {
    let dpi = (unsafe { GetDpiForWindow(h) } as i32).max(48);
    let s = SHARED.lock().unwrap();
    if s.beat.is_none_or(|t| t.elapsed() > Duration::from_millis(2500)) {
        return None; // Messung hängt: lieber die ganze Zeile verdecken als eine alte Stelle
    }
    let b = s.bars.as_ref()?.get(&(h.0 as isize))?;
    let sc = |v: i32| v * dpi / b.dpi;
    // Das Feld wächst nicht gleichmäßig mit: bis zur nächsten Messung etwas Reserve je Seite
    let pad = ((win.right - win.left - sc(b.width)).abs() * 15 / 100).min(120);
    let r = RECT {
        left: win.left + (sc(b.r.left) - pad).max(0),
        top: win.top + sc(b.r.top),
        right: win.right - (sc(b.r.right) - pad).max(0),
        bottom: win.top + sc(b.r.bottom),
    };
    (r.right - r.left > 40).then_some(r)
}

/// Durchsucht die Bedienelemente, aber nie den Inhalt der Webseite.
fn search(walker: &IUIAutomationTreeWalker, e: &IUIAutomationElement, kind: Kind, depth: u32, budget: &mut u32) -> Option<IUIAutomationElement> {
    let mut cur = unsafe { walker.GetFirstChildElement(e) }.ok();
    while let Some(c) = cur {
        if *budget == 0 {
            return None;
        }
        *budget -= 1;
        unsafe {
            let ty = c.CurrentControlType().unwrap_or_default();
            if ty != UIA_DocumentControlTypeId {
                // Das Adressfeld von Firefox meldet sich je nach Version als Textfeld oder Auswahlfeld
                let hit = match kind {
                    Kind::Firefox => ty == UIA_EditControlTypeId || ty == UIA_ComboBoxControlTypeId,
                    _ => ty == UIA_EditControlTypeId && is_omnibox(&c),
                };
                if hit {
                    return Some(c);
                }
                if depth > 0 && let Some(x) = search(walker, &c, kind, depth - 1, budget) {
                    return Some(x);
                }
            }
            cur = walker.GetNextSiblingElement(&c).ok();
        }
    }
    None
}

fn is_omnibox(e: &IUIAutomationElement) -> bool {
    unsafe { e.CurrentClassName() }.is_ok_and(|n| String::from_utf16_lossy(&n).contains("Omnibox"))
}

/// Sucht das Adressfeld und gibt dessen Rahmen (samt Schloss-Symbol) zurück.
unsafe fn find_bar(auto: &IUIAutomation, walker: &IUIAutomationTreeWalker, h: HWND, kind: Kind) -> Option<IUIAutomationElement> {
    unsafe {
        let root = auto.ElementFromHandle(h).ok()?;
        // Schneller Weg für Chrome & Co.; es muss wirklich das Adressfeld sein, kein Textfeld einer Webseite
        let quick = if kind == Kind::Firefox {
            None
        } else {
            let cond = auto.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_EditControlTypeId.0)).ok()?;
            root.FindFirst(TreeScope_Descendants, &cond).ok().filter(is_omnibox)
        };
        let e = match quick {
            Some(e) => e,
            None => search(walker, &root, kind, 14, &mut 400)?,
        };
        let parent = walker.GetParentElement(&e).ok()?;
        let (a, b) = (e.CurrentBoundingRectangle().ok()?, parent.CurrentBoundingRectangle().ok()?);
        // Der Rahmen darf kaum höher sein als das Feld selbst
        Some(if b.bottom - b.top <= (a.bottom - a.top) * 2 { parent } else { e })
    }
}

/// Liest die aktuelle Lage; None, wenn sie nicht zu einem Adressfeld passt.
unsafe fn read_bar(e: &IUIAutomationElement, h: HWND) -> Option<Bar> {
    unsafe {
        let (mut a, mut b) = (RECT::default(), RECT::default());
        GetWindowRect(h, &mut a).ok()?;
        let r = e.CurrentBoundingRectangle().ok()?;
        GetWindowRect(h, &mut b).ok()?;
        let s = GetDpiForWindow(h) as i32;
        let ok = a == b && r.left >= a.left && r.right <= a.right && r.right - r.left > 40 && r.top >= a.top && r.bottom > r.top && r.bottom <= a.top + 180 * s / 96;
        ok.then_some(Bar {
            r: RECT { left: r.left - a.left, top: r.top - a.top, right: a.right - r.right, bottom: r.bottom - a.top },
            width: a.right - a.left,
            dpi: s.max(48),
            lost: None,
        })
    }
}

pub fn set_targets(t: Vec<(isize, Kind)>) {
    SHARED.lock().unwrap().targets = t;
}

pub fn content(h: HWND, w: i32, hgt: i32) -> Option<RECT> {
    let s = SHARED.lock().unwrap();
    let (r, iw, ih) = s.info.as_ref()?.get(&(h.0 as isize))?.content?;
    (iw == w && ih == hgt).then_some(r)
}

fn walk(walker: &IUIAutomationTreeWalker, e: &IUIAutomationElement, depth: u32, budget: &mut u32, best: &mut Option<RECT>) {
    let mut cur = unsafe { walker.GetFirstChildElement(e) }.ok();
    while let Some(c) = cur {
        if *budget == 0 {
            return;
        }
        *budget -= 1;
        unsafe {
            if c.CurrentControlType().is_ok_and(|t| t == UIA_DocumentControlTypeId) {
                if let Ok(r) = c.CurrentBoundingRectangle() {
                    let area = |r: &RECT| (r.right - r.left) as i64 * (r.bottom - r.top) as i64;
                    if area(&r) > 2500 && best.is_none_or(|b| area(&r) > area(&b)) {
                        *best = Some(r);
                    }
                }
            } else if depth > 0 {
                walk(walker, &c, depth - 1, budget, best);
            }
            cur = walker.GetNextSiblingElement(&c).ok();
        }
    }
}

pub fn start() {
    std::thread::spawn(|| unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(auto) = CoCreateInstance::<_, IUIAutomation>(&CUIAutomation8, None, CLSCTX_INPROC_SERVER) else {
            return;
        };
        // Ein hängender Browser darf die Messung der anderen nicht lange aufhalten
        if let Ok(a) = auto.cast::<IUIAutomation2>() {
            let _ = a.SetConnectionTimeout(1000);
            let _ = a.SetTransactionTimeout(1000);
        }
        let Ok(walker) = auto.ControlViewWalker() else { return };
        let mut elems: HashMap<isize, IUIAutomationElement> = HashMap::new();
        let mut tried: HashMap<isize, (Instant, u32)> = HashMap::new();
        let mut last = Instant::now() - Duration::from_secs(9);
        loop {
            std::thread::sleep(Duration::from_millis(60));
            let targets = SHARED.lock().unwrap().targets.clone();
            {
                // Gemerkt wird, solange es das Fenster gibt: auch minimiert, damit der Balken danach sofort sitzt
                let mut s = SHARED.lock().unwrap();
                s.beat = Some(Instant::now());
                s.bars.get_or_insert_default().retain(|h, _| IsWindow(Some(HWND(*h as _))).as_bool());
            }
            if targets.is_empty() {
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
            elems.retain(|h, _| IsWindow(Some(HWND(*h as _))).as_bool());
            tried.retain(|h, _| targets.iter().any(|t| t.0 == *h));
            let mut found: Vec<(isize, Option<Bar>)> = Vec::new();
            for (h, kind) in &targets {
                let hw = HWND(*h as _);
                beat();
                // Vollbild (ohne Titelleiste) oder hängendes Fenster: gemerkte Lage behalten
                if GetWindowLongPtrW(hw, GWL_STYLE) as u32 & WS_CAPTION.0 != WS_CAPTION.0 || IsHungAppWindow(hw).as_bool() {
                    continue;
                }
                let mut wr = RECT::default();
                let (mut w2, _) = (RECT::default(), GetWindowRect(hw, &mut wr));
                let mut r = elems.get(h).and_then(|e| read_bar(e, hw));
                if r.is_none() {
                    // Neu suchen ist teurer: höchstens zweimal pro Sekunde, nach vielen Fehlschlägen seltener
                    let n = tried.get(h).map_or(0, |t| t.1);
                    let pause = if n < 10 { 500 } else { 3000 };
                    if tried.get(h).is_some_and(|t| t.0.elapsed() < Duration::from_millis(pause)) {
                        continue;
                    }
                    tried.insert(*h, (Instant::now(), n + 1));
                    elems.remove(h);
                    if let Some(e) = find_bar(&auto, &walker, hw, *kind) {
                        r = read_bar(&e, hw);
                        elems.insert(*h, e);
                    }
                }
                if r.is_some() {
                    tried.remove(h);
                }
                let _ = GetWindowRect(hw, &mut w2);
                // Während der Bewegung gilt die letzte bekannte Lage weiter
                if r.is_some() || wr == w2 {
                    found.push((*h, r));
                }
            }
            {
                let mut s = SHARED.lock().unwrap();
                let bars = s.bars.get_or_insert_default();
                for (h, r) in found {
                    if let Some(r) = r {
                        bars.insert(h, r);
                    } else if let Some(b) = bars.get_mut(&h) {
                        // Einzelne Aussetzer überbrücken, erst nach zwei Sekunden gilt das Feld als weg
                        if b.lost.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(2) {
                            bars.remove(&h);
                        }
                    }
                }
            }
            if last.elapsed() < Duration::from_millis(300) {
                continue;
            }
            last = Instant::now();
            let mut map = HashMap::new();
            for (h, kind) in &targets {
                if *kind != Kind::Firefox || SHARED.lock().unwrap().bars.as_ref().is_some_and(|b| b.contains_key(h)) {
                    continue; // nur nötig, solange das Adressfeld nicht gefunden ist
                }
                let hw = HWND(*h as _);
                let mut a = RECT::default();
                let mut b = RECT::default();
                let _ = GetWindowRect(hw, &mut a);
                let mut best = None;
                if let Ok(e) = auto.ElementFromHandle(hw) {
                    walk(&walker, &e, 14, &mut 500, &mut best);
                }
                let _ = GetWindowRect(hw, &mut b);
                // Nur gültig, wenn sich das Fenster währenddessen nicht bewegt hat
                let content = best.filter(|_| a == b).map(|r| {
                    let rel = RECT { left: r.left - a.left, top: r.top - a.top, right: r.right - a.left, bottom: r.bottom - a.top };
                    (rel, a.right - a.left, a.bottom - a.top)
                });
                map.insert(*h, Info { content });
            }
            SHARED.lock().unwrap().info = Some(map);
        }
    });
}
