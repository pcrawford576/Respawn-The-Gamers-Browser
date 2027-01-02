//! Keyboard shortcuts (changeable in Settings) and the full-screen game view.
//!
//! Shortcuts work everywhere in Respawn: in the browser bar (app.js), and inside
//! web pages and games via a small injected script that signals Rust through the
//! respawn.invalid bridge. Game Mode and the auto clicker are system-wide
//! hotkeys so they also work while a desktop game has focus. The march helper's
//! key is one too, but only while its panel is open (march.rs).

use crate::{add_tab, autoclick, cycle_clan, cycle_tab, do_close_tab, emit_state, perf, relayout, Browser};
use std::collections::BTreeMap;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut};

/// (action, default keys). Labels live in the Settings screen.
pub const ACTIONS: &[(&str, &str)] = &[
    ("prev_tab", "Left"),
    ("next_tab", "Right"),
    ("prev_clan", "Up"),
    ("next_clan", "Down"),
    ("fullscreen", "F12"),
    ("game_mode", "Ctrl+Shift+G"),
    ("capture", "Ctrl+Shift+X"),
    ("new_tab", "Ctrl+T"),
    ("close_tab", "Ctrl+W"),
    ("reload", "Ctrl+R"),
    ("address", "Ctrl+L"),
    ("autoclick", "F11"),
    ("march_next", "F9"),
];

/// Handled system-wide (work in any program), so pages and the bar skip them.
pub const GLOBAL_ACTIONS: &[&str] = &["game_mode", "autoclick", "march_next"];

pub fn is_global_action(a: &str) -> bool {
    GLOBAL_ACTIONS.contains(&a)
}

pub fn defaults() -> BTreeMap<String, String> {
    ACTIONS.iter().map(|(a, k)| (a.to_string(), k.to_string())).collect()
}

/// Fills in any action missing from saved settings (e.g. added in an update).
pub fn complete(map: &mut BTreeMap<String, String>) {
    for (a, k) in ACTIONS {
        if !map.contains_key(*a) {
            // A new shortcut doesn't take a key you already use for something else.
            let taken = map.values().any(|v| v == k);
            map.insert(a.to_string(), if taken { String::new() } else { k.to_string() });
        }
    }
    map.retain(|a, _| ACTIONS.iter().any(|(x, _)| x == a));
}

/// Bump when a default key changes, so saved settings can follow (see `upgrade`).
pub const KEYS_REV: u32 = 1;

/// One-time move of saved shortcuts to new defaults: if you still had the old Q / W for
/// previous / next tab, they become ← / →. Keys you changed yourself are left alone.
pub fn upgrade(map: &mut BTreeMap<String, String>, rev: &mut u32) {
    if *rev < 1 {
        if map.get("prev_tab").map(String::as_str) == Some("Q") && map.get("next_tab").map(String::as_str) == Some("W") {
            map.insert("prev_tab".into(), "Left".into());
            map.insert("next_tab".into(), "Right".into());
        }
    }
    *rev = KEYS_REV;
}

pub fn is_action(a: &str) -> bool {
    ACTIONS.iter().any(|(x, _)| *x == a)
}

/// Script for web pages: keys → action, ignoring single keys while typing.
const KEYS_JS: &str = r#"
(() => {
  const open = window.open.bind(window);
  let map = __MAP__;
  window.__respawnSetKeys = (m) => { map = m; };
  const name = (e) => {
    const c = e.code || '';
    if (/^Key[A-Z]$/.test(c)) return c.slice(3);
    if (/^Digit\d$/.test(c)) return c.slice(5);
    if (/^F\d{1,2}$/.test(c)) return c;
    const named = { Tab: 'Tab', Space: 'Space', Enter: 'Enter', Backquote: '`', Minus: '-', Equal: '=',
      BracketLeft: '[', BracketRight: ']', Semicolon: ';', Quote: "'", Comma: ',', Period: '.', Slash: '/',
      Backslash: '\\', PageUp: 'PageUp', PageDown: 'PageDown', Home: 'Home', End: 'End', Insert: 'Insert',
      Delete: 'Delete', ArrowLeft: 'Left', ArrowRight: 'Right', ArrowUp: 'Up', ArrowDown: 'Down' };
    if (named[c]) return named[c];
    if (/^Numpad\d$/.test(c)) return 'Num' + c.slice(6);
    return null;
  };
  addEventListener('keydown', (e) => {
    if (e.repeat) return;
    const k = name(e);
    if (!k) return;
    const combo = (e.ctrlKey ? 'Ctrl+' : '') + (e.altKey ? 'Alt+' : '') + (e.shiftKey ? 'Shift+' : '') + k;
    const action = map[combo];
    if (!action) return;
    // Plain keys (like Q) still type normally in text boxes and chat.
    const plain = !e.ctrlKey && !e.altKey && !/^F\d/.test(k);
    const t = e.composedPath ? e.composedPath()[0] : e.target;
    if (plain && t && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName || ''))) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    open('https://respawn.invalid/key?a=' + action, '_blank');
  }, true);
})();
"#;

/// combo → action, without the system-wide ones.
fn page_map(binds: &BTreeMap<String, String>) -> String {
    let m: BTreeMap<&str, &str> = binds
        .iter()
        .filter(|(a, k)| !is_global_action(a) && !k.is_empty())
        .map(|(a, k)| (k.as_str(), a.as_str()))
        .collect();
    serde_json::to_string(&m).unwrap_or_else(|_| "{}".into())
}

pub fn page_script(binds: &BTreeMap<String, String>) -> String {
    KEYS_JS.replace("__MAP__", &page_map(binds))
}

/// After the shortcuts change: update every open page and the global hotkeys.
pub fn apply(app: &AppHandle) {
    let binds = app.state::<Mutex<Browser>>().lock().unwrap().settings.keybinds.clone();
    let js = format!("window.__respawnSetKeys && window.__respawnSetKeys({})", page_map(&binds));
    for (label, wv) in app.webviews() {
        if label.starts_with("tab-") || label.starts_with("side-") {
            let _ = wv.eval(&js);
        }
    }
    register_globals(app, &binds);
    crate::march::follow_panel(app);
}

/// Registered system-wide hotkeys and the action each one runs.
static GLOBAL: Mutex<Vec<(Shortcut, String)>> = Mutex::new(Vec::new());

/// (Re)registers the system-wide hotkeys (Game Mode, auto clicker).
pub fn register_globals(app: &AppHandle, binds: &BTreeMap<String, String>) {
    let gs = app.global_shortcut();
    let mut cur = GLOBAL.lock().unwrap();
    for (old, _) in cur.drain(..) {
        let _ = gs.unregister(old);
    }
    for action in GLOBAL_ACTIONS.iter().filter(|a| **a != "march_next") {
        let combo = binds.get(*action).map(String::as_str).unwrap_or("");
        if combo.is_empty() {
            continue;
        }
        match combo.parse::<Shortcut>() {
            Ok(sc) => match gs.register(sc.clone()) {
                Ok(()) => cur.push((sc, action.to_string())),
                Err(e) => {
                    let _ = app.emit("toast", format!("{combo} is already used by another program: {e}"));
                }
            },
            Err(_) => {
                let _ = app.emit("toast", format!("{combo} can't be used as a system-wide shortcut"));
            }
        }
    }
}

/// The action for a pressed system-wide hotkey, if it is one of ours.
pub fn global_action(sc: &Shortcut) -> Option<String> {
    if crate::march::is_key(sc) {
        return Some("march_next".into());
    }
    GLOBAL.lock().unwrap().iter().find(|(s, _)| s == sc).map(|(_, a)| a.clone())
}

/// Runs a shortcut's action.
pub fn run_action(app: &AppHandle, action: &str) {
    match action {
        "prev_tab" => cycle_tab(app, -1),
        "next_tab" => cycle_tab(app, 1),
        "prev_clan" => cycle_clan(app, -1),
        "next_clan" => cycle_clan(app, 1),
        "fullscreen" => toggle_fullscreen(app),
        "game_mode" => {
            let on = !app.state::<Mutex<Browser>>().lock().unwrap().game_mode;
            perf::set_game_mode(app, on);
        }
        "autoclick" => autoclick::toggle(app),
        "march_next" => crate::march::next(app),
        "capture" => {
            let _ = app.emit("capture-request", ());
        }
        "new_tab" => {
            let slot = crate::new_tab_slot(app);
            add_tab(app, "newtab", None, false, true, true, slot);
        }
        "close_tab" => {
            let active = app.state::<Mutex<Browser>>().lock().unwrap().active;
            if let Some(id) = active {
                do_close_tab(app, id);
            }
        }
        "reload" => {
            let active = app.state::<Mutex<Browser>>().lock().unwrap().active;
            if let Some(wv) = active.and_then(|id| app.get_webview(&format!("tab-{id}"))) {
                let _ = wv.eval("location.reload()");
            }
        }
        "address" => {
            if app.state::<Mutex<Browser>>().lock().unwrap().fullscreen {
                toggle_fullscreen(app);
            }
            if let Some(ui) = app.get_webview("ui") {
                let _ = ui.set_focus();
            }
            let _ = app.emit("focus-address", ());
        }
        _ => {}
    }
}

/// The floating account badge shown on top of the page in full screen.
/// Clicking it opens the saved-accounts menu.
pub const FS_BADGE_JS: &str = r#"
(() => {
  if (window.top !== window) return;
  const open = window.open.bind(window);
  let host = null, nameEl = null, posEl = null, fade = 0;
  const wake = () => {
    if (!host) return;
    host.style.opacity = '1';
    clearTimeout(fade);
    fade = setTimeout(() => { if (host) host.style.opacity = '.35'; }, 3000);
  };
  const build = () => {
    host = document.createElement('respawn-badge');
    host.style.cssText = 'position:fixed;top:10px;left:50%;transform:translateX(-50%);z-index:2147483647;' +
      'transition:opacity .4s;opacity:1;pointer-events:auto;';
    const root = host.attachShadow({ mode: 'closed' });
    root.innerHTML = `<style>
      button { display:flex; align-items:center; gap:8px; height:30px; padding:0 12px 0 10px; border-radius:99px;
        background:rgba(10,11,16,.82); color:#e7e9f3; border:1px solid rgba(61,245,167,.55); cursor:pointer;
        font:600 13px "Segoe UI", system-ui, sans-serif; box-shadow:0 4px 14px rgba(0,0,0,.45); backdrop-filter:blur(6px); }
      button:hover { border-color:#3df5a7; background:rgba(10,11,16,.95); }
      .dot { width:8px; height:8px; border-radius:50%; background:#3df5a7; box-shadow:0 0 8px #3df5a7; }
      .pos { color:#8b90a8; font-weight:500; font-size:12px; }
      .caret { color:#3df5a7; font-size:11px; }
    </style><button title="Switch account (Respawn)"><span class="dot"></span><span class="name"></span><span class="pos"></span><span class="caret">▼</span></button>`;
    nameEl = root.querySelector('.name');
    posEl = root.querySelector('.pos');
    root.querySelector('button').addEventListener('click', (e) => {
      e.stopPropagation();
      open('https://respawn.invalid/acctmenu', '_blank');
    });
    host.addEventListener('mouseenter', wake);
  };
  window.__respawnFs = (s) => {
    if (!s || !s.show) { if (host) { host.remove(); host = null; } return; }
    if (!host) build();
    if (!host.isConnected) (document.body || document.documentElement).appendChild(host);
    nameEl.textContent = s.name;
    posEl.textContent = s.pos || '';
    wake();
  };
})();
"#;

/// Shows the account badge on the active tab in full screen (hides it elsewhere).
pub fn push_fs_badge(app: &AppHandle) {
    let (full, active, info) = {
        let st = app.state::<Mutex<Browser>>();
        let b = st.lock().unwrap();
        let info = b.active.and_then(|id| {
            let i = b.tabs.iter().position(|t| t.id == id)?;
            let t = &b.tabs[i];
            let saved = b.settings.saved_accounts.iter().find(|a| a.slot == t.account).map(|a| a.name.clone());
            let name = t.name.clone().or(saved).unwrap_or_else(|| {
                let title = t.title.split([':', '|']).next().unwrap_or("").trim().to_string();
                if title.is_empty() { "Tab".into() } else { title }
            });
            Some((name, if b.tabs.len() > 1 { format!("{}/{}", i + 1, b.tabs.len()) } else { String::new() }))
        });
        (b.fullscreen, b.active, info)
    };
    for (label, wv) in app.webviews() {
        let Some(id) = label.strip_prefix("tab-").and_then(|s| s.parse::<u32>().ok()) else { continue };
        let js = match (&info, full && Some(id) == active) {
            (Some((name, pos)), true) => format!(
                "window.__respawnFs && window.__respawnFs({})",
                serde_json::json!({ "show": true, "name": name, "pos": pos })
            ),
            _ => "window.__respawnFs && window.__respawnFs({show:false})".to_string(),
        };
        let _ = wv.eval(&js);
    }
}

/// Full-screen game view: the page fills the whole screen, all browser bars hide.
pub fn toggle_fullscreen(app: &AppHandle) {
    let on = {
        let st = app.state::<Mutex<Browser>>();
        let mut b = st.lock().unwrap();
        b.fullscreen = !b.fullscreen;
        b.fullscreen
    };
    if let Some(win) = app.get_window("main") {
        let _ = win.set_fullscreen(on);
    }
    relayout(app);
    emit_state(app);
    push_fs_badge(app);
    // Keep the keyboard in the page so the tab keys and F12 keep working.
    let active = app.state::<Mutex<Browser>>().lock().unwrap().active;
    if let Some(wv) = active.and_then(|id| app.get_webview(&format!("tab-{id}"))) {
        let _ = wv.set_focus();
    }
}
