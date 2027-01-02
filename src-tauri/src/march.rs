//! Battle Center (first called the march helper): your troop counts from the Clan Corner calculator, in a panel beside the game (march.js).
//!
//! You pick a saved profile and enter your leadership, authority and dominance; it lists each troop's count in the
//! game's order. Clicking one copies it, and you put it in the game yourself: the helper never touches the game's tab.
//! The "copy next" key (F9, changeable in Settings) copies the next count without going back to the panel. It's a
//! system-wide hotkey, so it works while the game has the keyboard, but only while the panel is open.
//!
//! Only two people have it: the two site admins of Clan Corner. It takes both the website saying the account is a site
//! admin and the account being one of the two (kept as fingerprints, because Respawn's source code is public).

use crate::{clancorner, marchtip, Browser, BRIDGE_HOST};
use sha2::{Digest, Sha256};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, Url};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut};

pub const PANEL: &str = "cc-march";
pub const PANEL_WIDTH: f64 = 360.0;
pub const JS: &str = include_str!("march.js");
/// For the Troops panel: follows the profile picked in the Battle Center.
pub const SYNC_JS: &str = include_str!("marchsync.js");

/// SHA-256 of "respawn-march:" and the name (the part before the @ if it's an e-mail address) in lower case.
const SECOND_ADMIN: &str = "90f583aa7eaa844a5143352d0db290338f6522b542e3fca93ca7e23391f921a9";

pub fn allowed(site_admin: bool, username: &str, email: Option<&str>) -> bool {
    site_admin
        && (crate::recorder::is_owner(email) || [Some(username), email].into_iter().flatten().any(is_second_admin))
}

fn is_second_admin(name: &str) -> bool {
    let name = name.trim().to_lowercase();
    let name = name.split('@').next().unwrap_or_default();
    let hash = Sha256::digest(format!("respawn-march:{name}").as_bytes());
    hash.iter().map(|b| format!("{b:02x}")).collect::<String>() == SECOND_ADMIN
}

// ---------- the "copy next" key ----------

/// The key that's registered now: as set in Settings, and for Windows.
static KEY: Mutex<Option<(String, Shortcut)>> = Mutex::new(None);
/// The key that didn't work, so it's only mentioned once.
static FAILED: Mutex<Option<String>> = Mutex::new(None);
/// One change at a time. Separate from KEY, which a key press reads.
static CHANGING: Mutex<()> = Mutex::new(());

pub fn is_key(sc: &Shortcut) -> bool {
    KEY.lock().unwrap().as_ref().is_some_and(|(_, k)| k == sc)
}

/// The panel is showing (the full-screen game view hides it).
fn panel_open(app: &AppHandle) -> bool {
    let st = app.state::<Mutex<Browser>>();
    let b = st.lock().unwrap();
    !b.fullscreen && b.sidebar.as_deref() == Some(PANEL)
}

/// The key Settings asks for, while the panel is open.
fn wanted(app: &AppHandle) -> Option<String> {
    if !panel_open(app) {
        return None;
    }
    let combo = {
        let st = app.state::<Mutex<Browser>>();
        let b = st.lock().unwrap();
        b.settings.keybinds.get("march_next").cloned().unwrap_or_default()
    };
    (!combo.is_empty() && clancorner::has_march()).then_some(combo)
}

/// Turns the key on when the panel opens and off when it closes. Called after every change of state; does nothing
/// unless something changed.
pub fn follow_panel(app: &AppHandle) {
    let same = |want: &Option<String>| {
        let now = KEY.lock().unwrap().as_ref().map(|(c, _)| c.clone());
        now == *want || (now.is_none() && want.is_some() && *FAILED.lock().unwrap() == *want)
    };
    let want = wanted(app);
    if want.is_none() {
        *FAILED.lock().unwrap() = None;
    }
    if !panel_open(app) {
        marchtip::hide();
    } else if clancorner::has_march() {
        marchtip::prepare(app);
    }
    if same(&want) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let _one = CHANGING.lock().unwrap();
        let want = wanted(&app);
        if same(&want) {
            return;
        }
        let old = KEY.lock().unwrap().take();
        if let Some((_, old)) = old {
            let _ = app.global_shortcut().unregister(old);
        }
        let Some(combo) = want else { return };
        let done = combo.parse::<Shortcut>().map_err(|e| e.to_string()).and_then(|sc| {
            app.global_shortcut().register(sc).map_err(|e| e.to_string())?;
            Ok(sc)
        });
        match done {
            Ok(sc) => {
                *FAILED.lock().unwrap() = None;
                *KEY.lock().unwrap() = Some((combo, sc));
            }
            Err(e) => {
                let _ = app.emit("toast", format!("{combo} can't be used for the Battle Center: {e}"));
                *FAILED.lock().unwrap() = Some(combo);
            }
        }
    });
}

/// The key as Settings shows it, like "F9".
fn key_name() -> String {
    KEY.lock().unwrap().as_ref().map(|(c, _)| c.clone()).unwrap_or_default()
}

/// The key was pressed: the panel answers with the next count (catch_copy).
pub fn next(app: &AppHandle) {
    if wanted(app).is_none() {
        return;
    }
    if let Some(wv) = app.get_webview("side-cc-march") {
        let _ = wv.eval(format!("window.__respawnMarchNext && window.__respawnMarchNext({})", serde_json::json!(key_name())));
    }
}

/// You pressed Ctrl+V over the game: the panel may copy the next count (its tick box). A moment later, so the game has
/// read the clipboard by then.
pub fn pasted(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(120));
        if let (true, Some(wv)) = (panel_open(&app) && clancorner::has_march(), app.get_webview("side-cc-march")) {
            let _ = wv.eval("window.__respawnMarchPasted && window.__respawnMarchPasted()");
        }
    });
}

/// You pressed Ctrl+Z over the game: the panel goes back a step. It waits a little longer than `pasted`, so a paste just
/// before it has been handled.
pub fn undone(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(150));
        if let (true, Some(wv)) = (panel_open(&app) && clancorner::has_march(), app.get_webview("side-cc-march")) {
            let _ = wv.eval("window.__respawnMarchUndo && window.__respawnMarchUndo()");
        }
    });
}

/// Signals from the panel:
/// - march-copy?n=312&t=Wind Lord VII puts the count on the clipboard and tells the panel. (The panel can't do it itself
///   then, because the game has the keyboard.) Only ever a whole number.
///   The label shows c instead of n: the game pastes one behind, so the clipboard can be a troop ahead (march.js).
///   With ready=1 it asks for the one extra paste that gets that going (ready=2: the paste itself moves on).
/// - march-tip?n=…&t=… only shows the label above the mouse (you clicked a troop in the panel); without t it goes away
///   (undo=1: every count is done, but Ctrl+Z is still noticed for a minute).
pub fn catch_copy(app: &AppHandle, u: &Url) -> bool {
    if u.host_str() != Some(BRIDGE_HOST) || !matches!(u.path(), "/march-copy" | "/march-tip") {
        return false;
    }
    let get = |key: &str| u.query_pairs().find(|(k, _)| k == key).map(|(_, v)| v.into_owned()).unwrap_or_default();
    let (n, name) = (get("n"), get("t").chars().take(60).collect::<String>());
    let count = if get("ready") == "2" {
        "paste once to get ready".to_string()
    } else if !get("ready").is_empty() {
        let key = key_name();
        if key.is_empty() { "paste once first".to_string() } else { format!("paste once, then {key}") }
    } else {
        // x: how many trainings, like "x2 (1 of 2)" (Training tab).
        let count = grouped(&if get("c").is_empty() { n.clone() } else { get("c") });
        format!("{count} {}", get("x").chars().take(20).collect::<String>()).trim_end().to_string()
    };
    if u.path() == "/march-tip" {
        if name.is_empty() && get("undo") == "1" {
            marchtip::finish();
        } else if name.is_empty() {
            marchtip::hide();
        } else {
            let app = app.clone();
            std::thread::spawn(move || marchtip::show(&app, name, count));
        }
        return true;
    }
    if !n.is_empty() && n.len() <= 12 && n.bytes().all(|b| b.is_ascii_digit()) {
        let app = app.clone();
        std::thread::spawn(move || {
            let ok = set_clipboard(&app, &n);
            if let Some(wv) = app.get_webview("side-cc-march") {
                let _ = wv.eval(format!("window.__respawnMarchCopied && window.__respawnMarchCopied({ok})"));
            }
            if ok && !name.is_empty() {
                marchtip::show(&app, name, count);
            }
        });
    }
    true
}

/// "2529" as "2,529", for the label.
fn grouped(n: &str) -> String {
    let digits: Vec<char> = n.chars().filter(char::is_ascii_digit).take(12).collect();
    let mut out = String::new();
    for (i, d) in digits.iter().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(*d);
    }
    out
}

#[cfg(windows)]
fn set_clipboard(app: &AppHandle, text: &str) -> bool {
    // The clipboard needs an owner: without a window, Windows may refuse the text after emptying it.
    let Some(owner) = app.get_window("main").and_then(|w| w.hwnd().ok()).map(|h| h.0 as isize) else { return false };
    put_on_clipboard(owner, text)
}

#[cfg(windows)]
fn put_on_clipboard(owner: isize, text: &str) -> bool {
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    const CF_UNICODETEXT: u32 = 13;
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2);
        if mem.is_null() {
            return false;
        }
        let to = GlobalLock(mem) as *mut u16;
        if to.is_null() {
            GlobalFree(mem);
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), to, wide.len());
        GlobalUnlock(mem);
        // Another program may have the clipboard open for a moment.
        for _ in 0..10 {
            if OpenClipboard(owner as _) != 0 {
                EmptyClipboard();
                let ok = !SetClipboardData(CF_UNICODETEXT, mem).is_null();
                CloseClipboard();
                if !ok {
                    GlobalFree(mem);
                }
                return ok; // Windows owns the memory now
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        GlobalFree(mem);
        false
    }
}

#[cfg(not(windows))]
fn set_clipboard(_app: &AppHandle, _text: &str) -> bool {
    false
}
