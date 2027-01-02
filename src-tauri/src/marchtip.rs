//! March helper: the troop you're entering now, shown above the mouse while it's over the game.
//!
//! A small see-through window of Respawn's own (ui/marchtip.html) that follows the mouse. Clicks go through it and it
//! never takes the keyboard. It isn't part of the game's page, and nothing is sent to the game.
//!
//! While it shows, it also notices when you press Ctrl+V over the game, so the panel can copy the next count by itself
//! (a tick box there), and Ctrl+Z, so the panel can go back a step. It only looks at those keys; your own key press is
//! what pastes.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

const WINDOW: &str = "marchtip";
const WIDTH: f64 = 380.0;
const HEIGHT: f64 = 34.0;
/// Where it waits, out of sight. It's moved rather than hidden: showing a window again could take the keyboard.
const AWAY: i32 = -32000;

/// The troop and its count; None = no label.
static TEXT: Mutex<Option<(String, String)>> = Mutex::new(None);
/// After the last count there is no label, but Ctrl+Z still works until then.
static UNDO_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);
static FOLLOWING: AtomicBool = AtomicBool::new(false);
/// One window at a time.
static OPENING: Mutex<()> = Mutex::new(());

/// Shows this troop above the mouse, until the next one or `hide`.
pub fn show(app: &AppHandle, name: String, count: String) {
    *TEXT.lock().unwrap() = Some((name, count));
    *UNDO_UNTIL.lock().unwrap() = None;
    if app.get_webview_window(WINDOW).is_some() {
        write(app);
    } else if !open(app) {
        return;
    }
    if !FOLLOWING.swap(true, Ordering::SeqCst) {
        let app = app.clone();
        std::thread::spawn(move || follow(&app));
    }
}

/// Makes the window (out of sight) when the panel opens, so the first label is there at once and the first paste is
/// noticed.
pub fn prepare(app: &AppHandle) {
    if app.get_webview_window(WINDOW).is_some() {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || open(&app));
}

pub fn hide() {
    *UNDO_UNTIL.lock().unwrap() = None;
    *TEXT.lock().unwrap() = None;
}

/// Every count is done: the label goes, Ctrl+Z is noticed a minute longer.
pub fn finish() {
    *UNDO_UNTIL.lock().unwrap() = Some(Instant::now() + Duration::from_secs(60));
    *TEXT.lock().unwrap() = None;
}

fn undo_only() -> bool {
    UNDO_UNTIL.lock().unwrap().is_some_and(|t| Instant::now() < t)
}

fn write(app: &AppHandle) {
    let Some((name, count)) = TEXT.lock().unwrap().clone() else { return };
    if let Some(w) = app.get_webview_window(WINDOW) {
        // As JSON, so a name can only ever be text.
        let _ = w.eval(format!("window.__tip && window.__tip({}, {})", serde_json::json!(name), serde_json::json!(count)));
    }
}

fn open(app: &AppHandle) -> bool {
    let _one = OPENING.lock().unwrap();
    if app.get_webview_window(WINDOW).is_some() {
        write(app);
        return true;
    }
    let Some(main) = app.get_window("main") else { return false };
    let a = app.clone();
    let mut b = WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::App("marchtip.html".into()))
        .title("Battle Center")
        .inner_size(WIDTH, HEIGHT)
        .position(AWAY as f64, AWAY as f64)
        .decorations(false)
        .shadow(false)
        .transparent(true)
        .resizable(false)
        .skip_taskbar(true)
        .focused(false)
        .focusable(false)
        .on_page_load(move |_w, p| {
            if matches!(p.event(), PageLoadEvent::Finished) {
                write(&a);
            }
        })
        // Same profile as the 'ui' webview, so WebView2 needs the same launch arguments.
        .additional_browser_args(crate::launch_args());
    if let Some(dir) = crate::portable::data_root() {
        b = b.data_directory(dir);
    }
    // Stays above Respawn (not above other programs), and minimizes and closes with it.
    #[cfg(windows)]
    if let Ok(hwnd) = main.hwnd() {
        b = b.owner_raw(hwnd);
    }
    #[cfg(not(windows))]
    let _ = &main;
    match b.build() {
        Ok(w) => w.set_ignore_cursor_events(true).is_ok(),
        Err(e) => {
            eprintln!("failed to create the march label: {e}");
            false
        }
    }
}

/// Keeps the label above the mouse while there's something to show.
fn follow(app: &AppHandle) {
    let handles = || {
        let tip = app.get_webview_window(WINDOW)?;
        let main = app.get_window("main")?;
        os::handles(&tip, &main)
    };
    if let Some((tip, main)) = handles() {
        let mut area = None;
        let mut looked: Option<Instant> = None;
        let mut last = (AWAY, AWAY);
        let mut held = os::keys(); // clears what was pressed before
        loop {
            let label = TEXT.lock().unwrap().is_some();
            if !label && !undo_only() {
                break;
            }
            // Where the game is: asked now and then, the mouse is asked for every time.
            if looked.is_none_or(|t| t.elapsed() > Duration::from_millis(250)) {
                looked = Some(Instant::now());
                if app.get_webview_window(WINDOW).is_none() {
                    break;
                }
                let tab = app.state::<Mutex<crate::Browser>>().lock().unwrap().active;
                area = tab.and_then(|t| crate::page_area(app, t));
            }
            // Where the label goes: only while the mouse is over the game.
            let over = os::mouse(main).zip(area).and_then(|(m, a)| place(m, os::size(tip), a));
            let to = over.filter(|_| label).unwrap_or((AWAY, AWAY));
            let down = os::keys();
            if over.is_some() {
                if down.0 && !held.0 && label {
                    crate::march::pasted(app);
                }
                if down.1 && !held.1 {
                    crate::march::undone(app);
                }
            }
            held = down;
            if to != last {
                os::put(tip, to);
                last = to;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        os::put(tip, (AWAY, AWAY));
    }
    FOLLOWING.store(false, Ordering::SeqCst);
    // A troop was copied just as this ended.
    if TEXT.lock().unwrap().is_some()
        && app.get_webview_window(WINDOW).is_some()
        && !FOLLOWING.swap(true, Ordering::SeqCst)
    {
        let app = app.clone();
        std::thread::spawn(move || follow(&app));
    }
}

/// The label's top left corner: centered above the mouse, or below it at the top of the game. None when the mouse
/// isn't over the game (left, top, width, height).
fn place((mx, my): (i32, i32), (w, h): (i32, i32), (l, t, aw, ah): (i32, i32, i32, i32)) -> Option<(i32, i32)> {
    if mx < l || my < t || mx >= l + aw || my >= t + ah {
        return None;
    }
    let x = (mx - w / 2).min(l + aw - w).max(l);
    let above = my - h - h / 2;
    Some((x, if above >= t { above } else { my + h }))
}

#[cfg(windows)]
mod os {
    use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetForegroundWindow, GetWindowRect, SetWindowPos, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    };

    pub fn handles(tip: &tauri::WebviewWindow, main: &tauri::Window) -> Option<(isize, isize)> {
        Some((tip.hwnd().ok()?.0 as isize, main.hwnd().ok()?.0 as isize))
    }

    /// The mouse, while Respawn is the program you're using.
    pub fn mouse(main: isize) -> Option<(i32, i32)> {
        let mut p = POINT { x: 0, y: 0 };
        unsafe { (GetForegroundWindow() as isize == main && GetCursorPos(&mut p) != 0).then_some((p.x, p.y)) }
    }

    /// Ctrl+V, Ctrl+Z: down, or pressed since the last time this was asked.
    pub fn keys() -> (bool, bool) {
        let pressed = |key: i32| unsafe { GetAsyncKeyState(key) as u16 & 0x8001 != 0 };
        let (ctrl, v, z) = (pressed(0x11), pressed(0x56), pressed(0x5A));
        (ctrl && v, ctrl && z)
    }

    pub fn size(tip: isize) -> (i32, i32) {
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        unsafe { GetWindowRect(tip as HWND, &mut r) };
        (r.right - r.left, r.bottom - r.top)
    }

    pub fn put(tip: isize, (x, y): (i32, i32)) {
        let flags = SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER;
        unsafe { SetWindowPos(tip as HWND, std::ptr::null_mut(), x, y, 0, 0, flags) };
    }
}

#[cfg(not(windows))]
mod os {
    pub fn handles(_tip: &tauri::WebviewWindow, _main: &tauri::Window) -> Option<(isize, isize)> {
        None
    }
    pub fn mouse(_main: isize) -> Option<(i32, i32)> {
        None
    }
    pub fn keys() -> (bool, bool) {
        (false, false)
    }
    pub fn size(_tip: isize) -> (i32, i32) {
        (0, 0)
    }
    pub fn put(_tip: isize, _to: (i32, i32)) {}
}

#[cfg(test)]
mod tests {
    use super::place;

    #[test]
    fn stays_over_the_game_and_off_the_mouse() {
        let game = (400, 100, 1000, 800);
        assert_eq!(place((900, 500), (300, 34), game), Some((750, 449)));
        assert_eq!(place((410, 500), (300, 34), game), Some((400, 449))); // left edge
        assert_eq!(place((1390, 500), (300, 34), game), Some((1100, 449))); // right edge
        assert_eq!(place((900, 110), (300, 34), game), Some((750, 144))); // no room above
        assert_eq!(place((200, 500), (300, 34), game), None); // over the panel
    }
}
