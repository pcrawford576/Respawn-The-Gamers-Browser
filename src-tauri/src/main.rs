// Hide the console window in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod adblock;
mod autoclick;
mod capture;
mod chat;
mod clancorner;
mod discord;
mod history;
mod keys;
mod listen;
mod march;
mod marchtip;
mod perf;
mod portable;
mod recorder;
mod session;
mod settings;
mod updater;
mod wv2;

use serde::Serialize;
use settings::Settings;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, PhysicalPosition, Url, Webview, WebviewBuilder,
    WebviewUrl, WindowEvent,
};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri_plugin_global_shortcut::ShortcutState;

// Layout of the browser chrome, in logical pixels. Must match ui/style.css.
const TOP: f64 = 84.0; // tab strip (38) + toolbar (46)
const RAIL: f64 = 52.0; // left icon rail
const PANEL: f64 = 400.0; // sidebar panel width (default)
const GRIP: f64 = 6.0; // drag strip between the sidebar panel and the page (drawn by ui/style.css)
const PANEL_MIN: f64 = 280.0;
/// The page beside an open panel keeps at least this much room.
const PAGE_MIN: f64 = 360.0;
const STATUS: f64 = 26.0; // bottom status bar

/// Sidebar panels: (id, url). Mobile/compact pages fit the narrow panel best.
const PANELS: &[(&str, &str)] = &[
    ("discord", "https://discord.com/app"),
    ("twitch", "https://www.twitch.tv/directory/following"),
    ("youtube", "https://m.youtube.com/"),
    ("steam", "https://store.steampowered.com/"),
];

/// Fake host used by injected page scripts to talk to Rust without giving
/// websites any IPC access: navigations to it are intercepted and cancelled.
const BRIDGE_HOST: &str = "respawn.invalid";

pub struct Tab {
    pub id: u32,
    pub url: String,
    pub title: String,
    pub discarded: bool,
    pub loading: bool,
    pub last_active: Instant,
    /// "Keep loaded": never unloaded by the RAM cap, idle timer or Game Mode.
    pub pinned: bool,
    /// Login storage slot: 0 = shared main storage, n = this tab's own storage.
    pub account: u32,
    /// Name you gave this tab (e.g. the in-game account name).
    pub name: Option<String>,
    /// Private messages in the game since you were last on this tab (chat.rs).
    pub chats: u32,
}

pub struct Browser {
    pub tabs: Vec<Tab>,
    pub active: Option<u32>,
    pub next_id: u32,
    pub sidebar: Option<String>,
    pub game_mode: bool,
    /// Full-screen game view (F12): only the page, filling the screen.
    pub fullscreen: bool,
    pub overlay: bool,
    pub settings: Settings,
}

type State<'a> = tauri::State<'a, Mutex<Browser>>;

static LAUNCH_ARGS: OnceLock<String> = OnceLock::new();

pub fn launch_args() -> &'static str {
    LAUNCH_ARGS.get().map(|s| s.as_str()).unwrap_or("")
}

pub fn is_newtab(url: &str) -> bool {
    url == "newtab" || url.contains("tauri.localhost/newtab") || url.starts_with("tauri://localhost/newtab")
}

fn newtab_url() -> Url {
    #[cfg(windows)]
    let s = "http://tauri.localhost/newtab.html";
    #[cfg(not(windows))]
    let s = "tauri://localhost/newtab.html";
    Url::parse(s).unwrap()
}

// ---------- state snapshot sent to the UI ----------

#[derive(Serialize, Clone)]
struct TabInfo {
    id: u32,
    url: String,
    title: String,
    discarded: bool,
    loading: bool,
    pinned: bool,
    account: u32,
    name: Option<String>,
    /// Clan group (its saved account's Clan Corner clan; 0 = Other tabs).
    group: i64,
    /// New private messages in the game: its tab flashes.
    chats: u32,
}

/// A clan group in the tab strip's clan picker.
#[derive(Serialize, Clone)]
struct GroupInfo {
    id: i64,
    name: String,
    /// Open tabs in it.
    tabs: usize,
    /// New private messages for its accounts.
    chats: u32,
}

#[derive(Serialize, Clone)]
struct Snapshot {
    tabs: Vec<TabInfo>,
    /// Clan groups (in your order, Other tabs last) and the one the tab strip shows (the active tab's).
    groups: Vec<GroupInfo>,
    group: i64,
    active: Option<u32>,
    sidebar: Option<String>,
    game_mode: bool,
    fullscreen: bool,
    adblock_active: bool,
    autoclick: bool,
    /// Width of the open sidebar panel (before fitting it to the window).
    panel_width: f64,
    settings: Settings,
}

/// Width the given sidebar panel should be: the one you dragged it to, or its default.
fn panel_width(b: &Browser, panel: &str) -> f64 {
    let default = match panel {
        march::PANEL => march::PANEL_WIDTH,
        p if p.starts_with("cc-") => clancorner::PANEL_WIDTH,
        _ => PANEL,
    };
    b.settings.panel_widths.get(panel).copied().unwrap_or(default).max(PANEL_MIN)
}

/// Fits a panel width to the window, leaving the page beside it at least PAGE_MIN wide.
fn fit_panel(width: f64, window_w: f64, rail: f64) -> f64 {
    width.min(window_w - rail - GRIP - PAGE_MIN).max(PANEL_MIN.min(width))
}

fn snapshot(b: &Browser) -> Snapshot {
    Snapshot {
        tabs: b
            .tabs
            .iter()
            .map(|t| TabInfo {
                id: t.id,
                url: if is_newtab(&t.url) { String::new() } else { t.url.clone() },
                title: if is_newtab(&t.url) { "New Tab".into() } else { t.title.clone() },
                discarded: t.discarded,
                loading: t.loading,
                pinned: t.pinned,
                account: t.account,
                name: t.name.clone(),
                group: settings::tab_group(&b.settings, t.account),
                chats: t.chats,
            })
            .collect(),
        groups: settings::group_order(&b.settings)
            .into_iter()
            .map(|id| GroupInfo {
                id,
                name: settings::group_name(&b.settings, id),
                tabs: b.tabs.iter().filter(|t| settings::tab_group(&b.settings, t.account) == id).count(),
                chats: b.tabs.iter().filter(|t| settings::tab_group(&b.settings, t.account) == id).map(|t| t.chats).sum(),
            })
            .collect(),
        group: b
            .active
            .and_then(|a| b.tabs.iter().find(|t| t.id == a))
            .map(|t| settings::tab_group(&b.settings, t.account))
            .unwrap_or(0),
        active: b.active,
        sidebar: b.sidebar.clone(),
        game_mode: b.game_mode,
        fullscreen: b.fullscreen,
        adblock_active: adblock::enabled(),
        autoclick: autoclick::running(),
        panel_width: b.sidebar.as_deref().map(|p| panel_width(b, p)).unwrap_or(PANEL),
        settings: b.settings.clone(),
    }
}

/// Never call while holding the state lock.
pub fn emit_state(app: &AppHandle) {
    let snap = {
        let st = app.state::<Mutex<Browser>>();
        let b = st.lock().unwrap();
        snapshot(&b)
    };
    let _ = app.emit("state", snap);
    // The Clan Corner sidebar follows the account tab you're on.
    clancorner::troops_follow(app);
    clancorner::follow_active(app);
    // Its "copy next" key works while the march helper is open.
    march::follow_panel(app);
}

fn update_tab(app: &AppHandle, id: u32, f: impl FnOnce(&mut Tab)) {
    {
        let st = app.state::<Mutex<Browser>>();
        let mut b = st.lock().unwrap();
        match b.tabs.iter_mut().find(|t| t.id == id) {
            Some(t) => f(t),
            None => return,
        }
    }
    emit_state(app);
}

// ---------- layout ----------

/// Positions the active tab and open sidebar panel; hides everything else
/// (hidden WebView2 instances are throttled by Chromium, saving CPU/GPU).
fn relayout(app: &AppHandle) {
    let (active, sidebar, overlay, full, wanted) = {
        let st = app.state::<Mutex<Browser>>();
        let b = st.lock().unwrap();
        let wanted = b.sidebar.as_deref().map(|p| panel_width(&b, p)).unwrap_or(PANEL);
        (b.active, b.sidebar.clone(), b.overlay, b.fullscreen, wanted)
    };
    let Some(win) = app.get_window("main") else { return };
    let (Ok(size), Ok(scale)) = (win.inner_size(), win.scale_factor()) else { return };
    let size = size.to_logical::<f64>(scale);

    // Full-screen game view: no bars, no sidebar; the page gets every pixel.
    let sidebar = if full { None } else { sidebar };
    let (top, status, rail) = if full { (0.0, 0.0, 0.0) } else { (TOP, STATUS, RAIL) };
    // The panel sits beside the page (it never covers the game), with a drag strip between them.
    let pw = fit_panel(wanted, size.width, rail);
    let cx = rail + if sidebar.is_some() { pw + GRIP } else { 0.0 };
    let ch = (size.height - top - status).max(50.0);
    let cw = (size.width - cx).max(100.0);

    for (label, wv) in app.webviews() {
        if let Some(id) = label.strip_prefix("tab-").and_then(|s| s.parse::<u32>().ok()) {
            if Some(id) == active && !overlay {
                let _ = wv.set_position(LogicalPosition::new(cx, top));
                let _ = wv.set_size(LogicalSize::new(cw, ch));
                let _ = wv.show();
                wv2::set_hibernate(&wv, false);
            } else {
                // Hibernate: hidden (Chromium stops painting and throttles timers)
                // and asked to use as little memory as possible. Still loaded.
                let _ = wv.hide();
                if !overlay {
                    wv2::set_hibernate(&wv, true);
                }
            }
        } else if let Some(panel) = label.strip_prefix("side-") {
            if sidebar.as_deref() == Some(panel) && !overlay {
                let _ = wv.set_position(LogicalPosition::new(RAIL, TOP));
                let _ = wv.set_size(LogicalSize::new(pw, ch));
                let _ = wv.show();
                wv2::set_hibernate(&wv, false);
            } else {
                let _ = wv.hide();
                if !overlay {
                    wv2::set_hibernate(&wv, true);
                }
            }
        }
    }
}

/// Where a tab's page is on the screen, in physical pixels (left, top, width, height); None while that tab isn't
/// showing. The same sums as `relayout`.
pub fn page_area(app: &AppHandle, tab: u32) -> Option<(i32, i32, i32, i32)> {
    let (panel, full) = {
        let st = app.state::<Mutex<Browser>>();
        let b = st.lock().unwrap();
        if b.active != Some(tab) || b.overlay {
            return None;
        }
        (b.sidebar.as_deref().map(|p| panel_width(&b, p)), b.fullscreen)
    };
    let win = app.get_window("main")?;
    if win.is_minimized().unwrap_or(false) {
        return None;
    }
    let (pos, size, scale) = (win.inner_position().ok()?, win.inner_size().ok()?, win.scale_factor().ok()?);
    let (left, top, bottom) = if full {
        (0.0, 0.0, 0.0)
    } else {
        let width = size.to_logical::<f64>(scale).width;
        (RAIL + panel.map(|p| fit_panel(p, width, RAIL) + GRIP).unwrap_or(0.0), TOP, STATUS)
    };
    let px = |v: f64| (v * scale).round() as i32;
    let (w, h) = (size.width as i32 - px(left), size.height as i32 - px(top) - px(bottom));
    (w > 0 && h > 0).then_some((pos.x + px(left), pos.y + px(top), w, h))
}

// ---------- webview creation ----------

fn base_builder(label: &str, url: WebviewUrl) -> WebviewBuilder<tauri::Wry> {
    // Tauri's own file-drop handler replaces WebView2's on Windows, which blocks web pages' drag and drop (the
    // "circle with a line" cursor: the troop calculator's card rearranging, dragging files into Discord, …).
    // Respawn doesn't use Tauri's drop events, so pages get normal browser drag and drop.
    let mut b = WebviewBuilder::new(label, url)
        .additional_browser_args(launch_args())
        .disable_drag_drop_handler();
    // One-folder installs keep logins in <install>\data (saved-account tabs override this).
    if let Some(dir) = portable::data_root() {
        b = b.data_directory(dir);
    }
    if adblock::enabled() {
        b = b.initialization_script(adblock::COSMETIC_JS);
    }
    b
}

/// Links with target=_blank open as a Respawn tab instead of a bare popup window.
const LINK_JS: &str = r#"
(() => {
  const open = (e) => {
    const a = e.target && e.target.closest && e.target.closest('a[href]');
    if (!a) return;
    const newTab = a.target === '_blank' || e.button === 1 || e.ctrlKey;
    if (!newTab || !/^https?:/i.test(a.href)) return;
    e.preventDefault(); e.stopPropagation();
    location.href = 'https://respawn.invalid/open?u=' + encodeURIComponent(a.href);
  };
  addEventListener('click', open, true);
  addEventListener('auxclick', (e) => { if (e.button === 1) open(e); }, true);
})();
"#;

/// Auto-recover from Unity WebGL game crashes (e.g. "RuntimeError: memory access
/// out of bounds"). Unity reports these with alert(); instead of leaving a dead
/// game behind the dialog, reload right away. Capped at 3 reloads per 2 minutes
/// so a game that crashes on startup can't loop forever.
const GAME_RECOVER_JS: &str = r#"
(() => {
  const KEY = '__respawn_crash_reloads';
  const isUnityCrash = (m) =>
    typeof m === 'string' && m.includes('error occurred running the Unity content');
  const nativeAlert = window.alert;
  window.alert = function (msg) {
    if (isUnityCrash(msg)) {
      try {
        const now = Date.now();
        const recent = JSON.parse(sessionStorage.getItem(KEY) || '[]').filter((t) => now - t < 120000);
        if (recent.length < 3) {
          recent.push(now);
          sessionStorage.setItem(KEY, JSON.stringify(recent));
          console.warn('[Respawn] Game crashed, reloading:', msg);
          setTimeout(() => location.reload(), 250);
          return;
        }
      } catch (e) {}
    }
    return nativeAlert.apply(this, arguments);
  };
})();
"#;

/// Right-click on a link, a Discord server or a channel shows Respawn's menu
/// ("Open in new tab", "More options…" for the site's own menu). Shift+right-click
/// skips straight to the site's menu.
const LINK_MENU_JS: &str = r#"
(() => {
  const open = window.open.bind(window);
  let bypass = false;
  const linkFor = (el) => {
    if (!el || !el.closest) return null;
    const a = el.closest('a[href]');
    if (a && /^https?:/i.test(a.href)) return a.href;
    // Discord server icons aren't links: build the server's address.
    const g = el.closest('[data-list-item-id^="guildsnav___"]');
    if (g && location.hostname.endsWith('discord.com')) {
      const id = (g.getAttribute('data-list-item-id') || '').split('___')[1];
      if (/^\d+$/.test(id)) return location.origin + '/channels/' + id;
      if (id === 'home') return location.origin + '/channels/@me';
    }
    return null;
  };
  addEventListener('contextmenu', (e) => {
    if (bypass || e.shiftKey) return;
    const url = linkFor(e.target);
    if (!url) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    window.__respawnCtx = { el: e.target, x: e.clientX, y: e.clientY };
    open('https://respawn.invalid/linkmenu?u=' + encodeURIComponent(url), '_blank');
  }, true);
  // "More options…": show the site's own right-click menu at the same spot.
  window.__respawnMore = () => {
    const c = window.__respawnCtx;
    if (!c) return;
    bypass = true;
    try {
      c.el.dispatchEvent(new MouseEvent('contextmenu', {
        bubbles: true, cancelable: true, composed: true, button: 2, buttons: 2, clientX: c.x, clientY: c.y,
      }));
    } finally { bypass = false; }
  };
})();
"#;

/// The link that was right-clicked: (webview label, url, login slot).
static PENDING_LINK: Mutex<Option<(String, String, u32)>> = Mutex::new(None);

/// Native right-click menu for a link (drawn above web content).
fn show_link_menu(app: &AppHandle, source: String, url: String, account: u32) {
    *PENDING_LINK.lock().unwrap() = Some((source, url, account));
    let a = app.clone();
    let _ = app.run_on_main_thread(move || {
        let build = || -> tauri::Result<Menu<tauri::Wry>> {
            Menu::with_items(
                &a,
                &[
                    &MenuItem::with_id(&a, "link:open", "Open in new tab", true, None::<&str>)?,
                    &MenuItem::with_id(&a, "link:bg", "Open in new tab (stay here)", true, None::<&str>)?,
                    &PredefinedMenuItem::separator(&a)?,
                    &MenuItem::with_id(&a, "link:more", "More options…", true, None::<&str>)?,
                ],
            )
        };
        if let (Ok(menu), Some(win)) = (build(), a.get_window("main")) {
            let _ = win.popup_menu(&menu);
        }
    });
}

fn handle_link_menu(app: &AppHandle, menu_id: &str) {
    if !menu_id.starts_with("link:") {
        return;
    }
    let Some((source, url, account)) = PENDING_LINK.lock().unwrap().clone() else { return };
    let action = menu_id.to_string();
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        match action.as_str() {
            "link:open" => {
                add_tab(&app, &url, None, false, true, true, account);
            }
            "link:bg" => {
                add_tab(&app, &url, None, false, false, true, account);
                let _ = app.emit("toast", "Opened in a new tab");
            }
            "link:more" => {
                if let Some(wv) = app.get_webview(&source) {
                    let _ = wv.eval("window.__respawnMore && window.__respawnMore()");
                }
            }
            _ => {}
        }
    });
}

/// Handles the page-to-Respawn signals sent with window.open(); true if handled.
fn handle_bridge_window(app: &AppHandle, url: &Url, source: &str, account: u32) -> bool {
    if url.host_str() != Some(BRIDGE_HOST) {
        return false;
    }
    let get = |k: &str| url.query_pairs().find(|(key, _)| key == k).map(|(_, v)| v.into_owned());
    match url.path() {
        "/key" => {
            // A keyboard shortcut pressed inside a page or game.
            if let Some(action) = get("a").filter(|a| keys::is_action(a) && !keys::is_global_action(a)) {
                let a = app.clone();
                tauri::async_runtime::spawn(async move { keys::run_action(&a, &action) });
            }
        }
        "/acctmenu" => {
            // The full-screen account badge was clicked.
            let a = app.clone();
            tauri::async_runtime::spawn(async move { show_accounts_menu(&a) });
        }
        "/linkmenu" => {
            if let Some(target) = get("u").filter(|u| u.starts_with("http")) {
                show_link_menu(app, source.to_string(), target, account);
            }
        }
        _ => {}
    }
    true
}

/// Where an account slot keeps its cookies, logins and saved passwords.
/// Account 0 uses the default profile.
pub fn account_dir(app: &AppHandle, account: u32) -> Option<std::path::PathBuf> {
    if account == 0 {
        return None;
    }
    portable::local_dir(app).map(|d| d.join("accounts").join(format!("account-{}", account + 1)))
}

fn cycle_tab(app: &AppHandle, step: i32) {
    let next = {
        let st = app.state::<Mutex<Browser>>();
        let b = st.lock().unwrap();
        // Only the tabs the strip shows: the active tab's clan (or every tab with "Show all tabs").
        let group = b.active.and_then(|a| b.tabs.iter().find(|t| t.id == a)).map(|t| settings::tab_group(&b.settings, t.account));
        let shown: Vec<u32> = b
            .tabs
            .iter()
            .filter(|t| b.settings.tabs_all || Some(settings::tab_group(&b.settings, t.account)) == group)
            .map(|t| t.id)
            .collect();
        let n = shown.len() as i32;
        if n < 2 {
            return;
        }
        let i = shown.iter().position(|id| Some(*id) == b.active).unwrap_or(0) as i32;
        shown[(i + step).rem_euclid(n) as usize]
    };
    do_activate_tab(app, next);
    // Give the new tab keyboard focus so the next key press reaches it.
    if let Some(wv) = app.get_webview(&format!("tab-{next}")) {
        let _ = wv.set_focus();
    }
}

/// Up / Down: go to the previous / next clan (in the clan picker's order), on the account you
/// were last on there. Clans with nothing open still count if they have saved accounts.
fn cycle_clan(app: &AppHandle, step: i32) {
    let target = {
        let st = app.state::<Mutex<Browser>>();
        let b = st.lock().unwrap();
        let clans: Vec<i64> = settings::group_order(&b.settings)
            .into_iter()
            .filter(|id| clan_go_target(&b.tabs, &b.settings, *id).is_some())
            .collect();
        let current = b.active.and_then(|a| b.tabs.iter().find(|t| t.id == a)).map(|t| settings::tab_group(&b.settings, t.account));
        let n = clans.len() as i32;
        let i = current.and_then(|c| clans.iter().position(|id| *id == c));
        // Already in the only clan there is: nothing to do.
        if n == 0 || (n == 1 && i.is_some()) {
            return;
        }
        let next = match i {
            Some(i) => clans[(i as i32 + step).rem_euclid(n) as usize],
            None if step > 0 => clans[0],
            None => clans[(n - 1) as usize],
        };
        clan_go_target(&b.tabs, &b.settings, next).map(|(t, _)| t)
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        match target {
            Some(ClanGo::Tab(id)) => {
                do_activate_tab(&app, id);
                // Keyboard focus on the new tab, so the next arrow press reaches it.
                if let Some(wv) = app.get_webview(&format!("tab-{id}")) {
                    let _ = wv.set_focus();
                }
            }
            Some(ClanGo::Account(slot)) => open_account(&app, slot),
            None => {}
        }
    });
}

enum Bridge {
    Open(String),
    Search(String),
}

fn bridge_request(u: &Url) -> Option<Bridge> {
    if u.host_str() != Some(BRIDGE_HOST) {
        return None;
    }
    let get = |k: &str| u.query_pairs().find(|(key, _)| key == k).map(|(_, v)| v.into_owned());
    match u.path() {
        "/open" => get("u").map(Bridge::Open),
        "/search" => get("q").map(Bridge::Search),
        _ => None,
    }
}

/// Sign-in pop-ups ("Continue with Google/Facebook/Discord") use window.open and
/// need window.opener to report back, so they must open as real pop-up windows
/// (not tabs). Pop-ups to blocked ad domains are denied.
fn popup_policy(url: Url) -> NewWindowResponse<tauri::Wry> {
    if adblock::is_blocked_url(&url) {
        NewWindowResponse::Deny
    } else {
        NewWindowResponse::Allow
    }
}

fn spawn_tab_webview(app: &AppHandle, id: u32, url: &str) {
    let Some(win) = app.get_window("main") else { return };
    let label = format!("tab-{id}");
    let wurl = match Url::parse(url) {
        Ok(u) if !is_newtab(url) => WebviewUrl::External(u),
        _ => WebviewUrl::App("newtab.html".into()),
    };
    listen::new_page(app, id);
    let (account, binds, awake) = {
        let st = app.state::<Mutex<Browser>>();
        let b = st.lock().unwrap();
        let account = b.tabs.iter().find(|t| t.id == id).map(|t| t.account).unwrap_or(0);
        (account, b.settings.keybinds.clone(), b.settings.chat_alerts)
    };
    let (a1, a2, a3, a4) = (app.clone(), app.clone(), app.clone(), app.clone());

    let mut builder = base_builder(&label, wurl)
        .initialization_script(LINK_JS)
        .initialization_script(LINK_MENU_JS)
        .initialization_script(GAME_RECOVER_JS)
        .initialization_script(keys::FS_BADGE_JS)
        // Chat notifications: the game keeps going in background tabs (the game may be in a frame).
        .initialization_script_for_all_frames(listen::awake_js(awake))
        // Discord: chat-only view + translator (does nothing on other sites).
        .initialization_script(discord::script("tab"));
    // Your keyboard shortcuts work inside pages and games too.
    builder = builder.initialization_script(keys::page_script(&binds));
    if let Some(dir) = account_dir(app, account) {
        let _ = std::fs::create_dir_all(&dir);
        builder = builder.data_directory(dir);
    }
    let builder = builder
        .on_new_window(move |url, _features| {
            if handle_bridge_window(&a4, &url, &format!("tab-{id}"), account) {
                return NewWindowResponse::Deny;
            }
            popup_policy(url)
        })
        .on_navigation(move |u| {
            if let Some(req) = bridge_request(u) {
                let a = a1.clone();
                tauri::async_runtime::spawn(async move {
                    match req {
                        // Links opened from this tab stay signed in to the same account.
                        Bridge::Open(target) => {
                            add_tab(&a, &target, None, false, true, true, account);
                        }
                        Bridge::Search(q) => navigate_tab(&a, id, &q),
                    }
                });
                return false;
            }
            !adblock::is_blocked_url(u)
        })
        .on_page_load(move |_wv, payload| {
            let url = payload.url().to_string();
            let loading = matches!(payload.event(), PageLoadEvent::Started);
            if !loading {
                history::record(&a2, &url);
            }
            update_tab(&a2, id, |t| {
                t.url = url;
                t.loading = loading;
            });
            if loading {
                listen::loading(&a2);
            } else {
                keys::push_fs_badge(&a2);
            }
        })
        .on_document_title_changed(move |_wv, title| {
            update_tab(&a3, id, |t| t.title = title.clone());
            // Single-page apps (YouTube, Twitch) change URL without a page load;
            // a title change is a good moment to resync the address bar + history.
            let a = a3.clone();
            std::thread::spawn(move || {
                if let Some(u) = a.get_webview(&format!("tab-{id}")).and_then(|w| w.url().ok()) {
                    let s = u.to_string();
                    let mut changed = false;
                    update_tab(&a, id, |t| {
                        if t.url != s {
                            t.url = s.clone();
                            changed = true;
                        }
                    });
                    if changed {
                        history::record(&a, &s);
                    }
                    history::set_title(&a, &s, &title);
                }
            });
        });

    match win.add_child(builder, LogicalPosition::new(0.0, 0.0), LogicalSize::new(1.0, 1.0)) {
        Ok(wv) => wv2::configure(&wv),
        Err(e) => eprintln!("failed to create tab webview: {e}"),
    }
}

/// Sites a sidebar panel may navigate within (including their sign-in pages).
fn panel_allows(panel: &str, u: &Url, site_host: Option<&str>) -> bool {
    let Some(host) = u.host_str() else { return true };
    let site: Vec<&str> = site_host.into_iter().chain(["discord.com"]).collect();
    let own: &[&str] = match panel {
        // Clan Corner: its own website, plus Discord for "Sign in with Discord".
        p if p.starts_with("cc-") => &site[..],
        "discord" => &["discord.com", "discordapp.com", "discord.gg", "hcaptcha.com"],
        "twitch" => &["twitch.tv"],
        "youtube" => &["youtube.com", "youtu.be"],
        "steam" => &["steampowered.com", "steamcommunity.com"],
        _ => return true,
    };
    // Sign-in providers may be used by any panel.
    let login = ["accounts.google.com", "google.com", "appleid.apple.com", "facebook.com", "login.live.com"];
    let matches = |d: &&str| host == *d || host.ends_with(&format!(".{d}"));
    u.scheme() != "http" && u.scheme() != "https" || own.iter().any(|d| matches(d)) || login.iter().any(|d| matches(d))
}

fn ensure_panel(app: &AppHandle, panel: &str) {
    let label = format!("side-{panel}");
    if app.get_webview(&label).is_some() {
        return;
    }
    let start = if panel.starts_with("cc-") {
        clancorner::panel_url(app, panel)
    } else {
        PANELS.iter().find(|(p, _)| *p == panel).map(|(_, u)| u.to_string())
    };
    let Some(url) = start.and_then(|u| Url::parse(&u).ok()) else {
        return;
    };
    let site_host = panel.starts_with("cc-").then(|| url.host_str().unwrap_or_default().to_string());
    let Some(win) = app.get_window("main") else { return };
    let (a, a2) = (app.clone(), app.clone());
    let src = label.clone();
    let panel_id = panel.to_string();
    let mut builder = base_builder(&label, WebviewUrl::External(url))
        .initialization_script(LINK_JS)
        .initialization_script(LINK_MENU_JS);
    let binds = app.state::<Mutex<Browser>>().lock().unwrap().settings.keybinds.clone();
    builder = builder.initialization_script(keys::page_script(&binds));
    if panel.starts_with("cc-") {
        // Clan Corner: the website switches to its compact sidebar layout (rs-panel.css).
        builder = builder.initialization_script(clancorner::PANEL_JS);
    }
    if panel == march::PANEL {
        builder = builder.initialization_script(march::JS);
    }
    if panel == "cc-troops" && clancorner::has_march() {
        builder = builder.initialization_script(march::SYNC_JS);
    }
    if panel == "cc-troops" || panel == march::PANEL {
        // After every page load, tell the troop calculator (and the march helper) which game account tab you're on.
        let a3 = app.clone();
        builder = builder.on_page_load(move |_wv, payload| {
            if matches!(payload.event(), PageLoadEvent::Finished) {
                clancorner::send_troops_account(&a3);
            }
        });
    }
    if panel == "discord" {
        // Sidebar shows servers + channels; picking a channel shows it in the chat tab.
        builder = builder.initialization_script(discord::script("panel"));
    }
    let builder = builder
        .on_new_window(move |url, _features| {
            if handle_bridge_window(&a2, &url, &src, 0) {
                return NewWindowResponse::Deny;
            }
            popup_policy(url)
        })
        .on_navigation(move |u| {
            if panel_id == march::PANEL && march::catch_copy(&a, u) {
                return false;
            }
            if let Some(Bridge::Open(target)) = bridge_request(u) {
                let a = a.clone();
                tauri::async_runtime::spawn(async move {
                    open_tab(&a, &target, true);
                });
                return false;
            }
            if adblock::is_blocked_url(u) {
                return false;
            }
            // The panel stays on its own site (switching Discord servers and
            // channels happens right here). Links to other websites open as a tab.
            if !panel_allows(&panel_id, u, site_host.as_deref()) {
                let a = a.clone();
                let target = u.to_string();
                tauri::async_runtime::spawn(async move {
                    open_tab(&a, &target, true);
                });
                return false;
            }
            true
        });
    if let Ok(wv) = win.add_child(builder, LogicalPosition::new(0.0, 0.0), LogicalSize::new(1.0, 1.0)) {
        wv2::configure(&wv);
    }
}

// ---------- tab operations ----------

/// Turns address-bar input into a URL or a search.
fn resolve_input(input: &str, engine: &str) -> String {
    let t = input.trim();
    if t.is_empty() {
        return "newtab".into();
    }
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("file:") {
        return t.into();
    }
    let looks_like_host = !t.contains(' ')
        && (lower.starts_with("localhost") || (t.contains('.') && !t.ends_with('.') && !t.starts_with('.')));
    if looks_like_host {
        format!("https://{t}")
    } else {
        settings::search_url(engine, t)
    }
}

pub fn open_tab(app: &AppHandle, url: &str, activate: bool) -> u32 {
    add_tab(app, url, None, false, activate, true, 0)
}

/// `load = false` creates the tab asleep (no webview until it's clicked);
/// used when restoring a session so startup stays fast.
fn add_tab(
    app: &AppHandle,
    url: &str,
    title: Option<&str>,
    pinned: bool,
    activate: bool,
    load: bool,
    account: u32,
) -> u32 {
    let load = load || activate;
    let id = {
        let st = app.state::<Mutex<Browser>>();
        let mut b = st.lock().unwrap();
        let id = b.next_id;
        b.next_id += 1;
        let now = Instant::now();
        if activate {
            if let Some(prev) = b.active {
                if let Some(t) = b.tabs.iter_mut().find(|t| t.id == prev) {
                    t.last_active = now;
                }
            }
            b.active = Some(id);
        }
        b.tabs.push(Tab {
            id,
            url: url.into(),
            title: match title {
                Some(t) if !t.is_empty() => t.into(),
                _ if is_newtab(url) => "New Tab".into(),
                _ => url.into(),
            },
            discarded: !load,
            loading: load,
            last_active: now,
            pinned,
            account,
            name: None,
            chats: 0,
        });
        id
    };
    if load {
        spawn_tab_webview(app, id, url);
    }
    relayout(app);
    emit_state(app);
    id
}

fn navigate_tab(app: &AppHandle, id: u32, input: &str) {
    let target = {
        let st = app.state::<Mutex<Browser>>();
        let b = st.lock().unwrap();
        resolve_input(input, &b.settings.search_engine)
    };
    let url = if is_newtab(&target) { Some(newtab_url()) } else { Url::parse(&target).ok() };
    let Some(url) = url else { return };
    update_tab(app, id, |t| {
        t.url = url.to_string();
        t.loading = true;
    });
    match app.get_webview(&format!("tab-{id}")) {
        #[allow(unused_mut)]
        Some(mut wv) => {
            let _ = wv.navigate(url);
        }
        None => {
            // Tab was asleep: wake it straight onto the new URL.
            update_tab(app, id, |t| t.discarded = false);
            spawn_tab_webview(app, id, url.as_str());
            relayout(app);
        }
    }
}

fn guard(wv: &Webview) -> Result<(), String> {
    if wv.label() == "ui" {
        Ok(())
    } else {
        Err("not allowed".into())
    }
}

fn active_id(app: &AppHandle) -> Option<u32> {
    app.state::<Mutex<Browser>>().lock().unwrap().active
}

// ---------- commands (only the 'ui' webview may call these) ----------

#[tauri::command]
async fn get_state(webview: Webview, state: State<'_>) -> Result<Snapshot, String> {
    guard(&webview)?;
    let b = state.lock().unwrap();
    Ok(snapshot(&b))
}

#[tauri::command]
async fn new_tab(app: AppHandle, webview: Webview, url: Option<String>) -> Result<u32, String> {
    guard(&webview)?;
    let target = match url {
        Some(u) => {
            let engine = app.state::<Mutex<Browser>>().lock().unwrap().settings.search_engine.clone();
            resolve_input(&u, &engine)
        }
        None => "newtab".into(),
    };
    let account = new_tab_slot(&app);
    Ok(add_tab(&app, &target, None, false, true, true, account))
}

/// A brand-new, empty login storage slot (each tab keeps its own logins).
fn new_slot(app: &AppHandle) -> u32 {
    let s = {
        let st = app.state::<Mutex<Browser>>();
        let mut b = st.lock().unwrap();
        let n = b.settings.accounts.max(1);
        b.settings.accounts = n + 1;
        b.settings.clone()
    };
    settings::save(app, &s);
    s.accounts - 1
}

/// Slot for a tab you open yourself: its own storage, or the shared one if
/// "separate logins per tab" is turned off.
fn new_tab_slot(app: &AppHandle) -> u32 {
    let isolate = app.state::<Mutex<Browser>>().lock().unwrap().settings.isolate_tabs;
    if isolate {
        new_slot(app)
    } else {
        0
    }
}

#[tauri::command]
async fn activate_tab(app: AppHandle, webview: Webview, id: u32) -> Result<(), String> {
    guard(&webview)?;
    do_activate_tab(&app, id);
    Ok(())
}

fn do_activate_tab(app: &AppHandle, id: u32) {
    let wake = {
        let st = app.state::<Mutex<Browser>>();
        let mut b = st.lock().unwrap();
        if !b.tabs.iter().any(|t| t.id == id) {
            return;
        }
        let now = Instant::now();
        if let Some(prev) = b.active {
            if let Some(t) = b.tabs.iter_mut().find(|t| t.id == prev) {
                t.last_active = now;
            }
        }
        b.active = Some(id);
        let t = b.tabs.iter_mut().find(|t| t.id == id).unwrap();
        t.last_active = now;
        let slot = t.account;
        let wake = if t.discarded {
            t.discarded = false;
            Some(t.url.clone())
        } else {
            None
        };
        // Remember this as the clan's last account (for "Go to this clan").
        let group = settings::tab_group(&b.settings, slot);
        let remembered = if group != 0 && b.settings.clan_last_account.get(&group) != Some(&slot) {
            b.settings.clan_last_account.insert(group, slot);
            Some(b.settings.clone())
        } else {
            None
        };
        (wake, remembered)
    };
    let (wake, remembered) = wake;
    if let Some(s) = remembered {
        settings::save(app, &s);
    }
    if let Some(url) = wake {
        spawn_tab_webview(app, id, &url);
    }
    relayout(app);
    emit_state(app);
    keys::push_fs_badge(app);
}

#[tauri::command]
async fn close_tab(app: AppHandle, webview: Webview, id: u32) -> Result<(), String> {
    guard(&webview)?;
    do_close_tab(&app, id);
    Ok(())
}

fn do_close_tab(app: &AppHandle, id: u32) {
    let empty = {
        let st = app.state::<Mutex<Browser>>();
        let mut b = st.lock().unwrap();
        if let Some(pos) = b.tabs.iter().position(|t| t.id == id) {
            b.tabs.remove(pos);
            if b.active == Some(id) {
                b.active = b.tabs.get(pos.min(b.tabs.len().saturating_sub(1))).map(|t| t.id);
            }
        }
        b.tabs.is_empty()
    };
    if let Some(wv) = app.get_webview(&format!("tab-{id}")) {
        let _ = wv.close();
    }
    if empty {
        open_tab(app, "newtab", true);
        return;
    }
    // The newly active tab may have been asleep.
    if let Some(next) = active_id(app) {
        let wake = {
            let st = app.state::<Mutex<Browser>>();
            let mut b = st.lock().unwrap();
            b.tabs.iter_mut().find(|t| t.id == next && t.discarded).map(|t| {
                t.discarded = false;
                t.url.clone()
            })
        };
        if let Some(url) = wake {
            spawn_tab_webview(app, next, &url);
        }
    }
    relayout(app);
    emit_state(app);
}

#[tauri::command]
async fn navigate(app: AppHandle, webview: Webview, input: String) -> Result<(), String> {
    guard(&webview)?;
    match active_id(&app) {
        Some(id) => navigate_tab(&app, id, &input),
        None => {
            let engine = app.state::<Mutex<Browser>>().lock().unwrap().settings.search_engine.clone();
            open_tab(&app, &resolve_input(&input, &engine), true);
        }
    }
    Ok(())
}

#[tauri::command]
async fn nav_action(app: AppHandle, webview: Webview, action: String) -> Result<(), String> {
    guard(&webview)?;
    let Some(id) = active_id(&app) else { return Ok(()) };
    if action == "home" {
        navigate_tab(&app, id, "");
        return Ok(());
    }
    let js = match action.as_str() {
        "back" => "history.back()",
        "forward" => "history.forward()",
        "reload" => "location.reload()",
        "stop" => "window.stop()",
        _ => return Ok(()),
    };
    if let Some(wv) = app.get_webview(&format!("tab-{id}")) {
        let _ = wv.eval(js);
    }
    Ok(())
}

#[tauri::command]
async fn toggle_sidebar(app: AppHandle, webview: Webview, panel: String) -> Result<(), String> {
    guard(&webview)?;
    // Clan Corner pages need the account: sign in first, then the panel opens.
    if clancorner::needs_sign_in(&app, &panel) {
        clancorner::sign_in_then_open(&app, &panel);
        return Ok(());
    }
    // The march helper is only for the two site admins.
    if panel == march::PANEL && !clancorner::has_march() {
        return Err("not allowed".into());
    }
    let open = {
        let st = app.state::<Mutex<Browser>>();
        let mut b = st.lock().unwrap();
        b.sidebar = if b.sidebar.as_deref() == Some(panel.as_str()) { None } else { Some(panel.clone()) };
        b.sidebar.is_some()
    };
    if open {
        ensure_panel(&app, &panel);
    }
    relayout(&app);
    emit_state(&app);
    Ok(())
}

/// "2 open", or "2 open · new message" while private messages in the game wait for you there.
fn open_note(open: &str, chats: u32) -> String {
    match chats {
        0 => open.to_string(),
        1 => format!("{open} · new message"),
        n => format!("{open} · {n} new messages"),
    }
}

/// A clan's open account tabs, in tab order: (tab, the account's name, it's the tab you're on, new messages).
fn open_accounts(tabs: &[Tab], active: Option<u32>, s: &Settings, group: i64) -> Vec<(u32, String, bool, u32)> {
    tabs.iter()
        .filter(|t| group != 0 && settings::tab_group(s, t.account) == group)
        .map(|t| {
            let saved = s.saved_accounts.iter().find(|a| a.slot == t.account).map(|a| a.name.clone());
            let name = saved.filter(|n| !n.trim().is_empty()).or_else(|| t.name.clone()).unwrap_or_else(|| t.title.clone());
            (t.id, name, active == Some(t.id), t.chats)
        })
        .collect()
}

/// The clan picker at the left of the tab strip: pick a clan to see its account tabs.
#[tauri::command]
async fn clan_tabs_menu(app: AppHandle, webview: Webview) -> Result<(), String> {
    guard(&webview)?;
    let (groups, current, all, last_names, submenus) = {
        let st = app.state::<Mutex<Browser>>();
        let b = st.lock().unwrap();
        let current = b.active.and_then(|a| b.tabs.iter().find(|t| t.id == a)).map(|t| settings::tab_group(&b.settings, t.account));
        let saved = settings::account_groups(&b.settings);
        type Group = (i64, String, Vec<(u32, String, bool, u32)>, Vec<settings::SavedAccount>, usize);
        let groups: Vec<Group> = settings::group_order(&b.settings)
            .into_iter()
            .map(|id| {
                let open = b.tabs.iter().filter(|t| settings::tab_group(&b.settings, t.account) == id).count();
                let closed: Vec<settings::SavedAccount> = saved
                    .iter()
                    .filter(|(g, _, _)| *g == id && id != 0)
                    .flat_map(|(_, _, list)| list.iter().filter(|a| !b.tabs.iter().any(|t| t.account == a.slot)).cloned())
                    .collect();
                let chats = b.tabs.iter().filter(|t| settings::tab_group(&b.settings, t.account) == id).map(|t| t.chats).sum();
                let label = format!("{}   ({})", settings::group_name(&b.settings, id), open_note(&format!("{open} open"), chats));
                (id, label, open_accounts(&b.tabs, b.active, &b.settings, id), closed, open)
            })
            .filter(|(id, _, _, closed, open)| *open > 0 || !closed.is_empty() || *id == 0)
            .collect();
        // Per clan: the name of the account "Go to this clan" will take you to.
        let last_names: std::collections::HashMap<i64, String> = groups
            .iter()
            .filter_map(|(id, ..)| clan_go_target(&b.tabs, &b.settings, *id).map(|(_, name)| (*id, name)))
            .collect();
        (groups, current, b.settings.tabs_all, last_names, b.settings.clan_submenus)
    };
    let a = app.clone();
    app.run_on_main_thread(move || {
        let build = || -> tauri::Result<Menu<tauri::Wry>> {
            let menu = Menu::new(&a)?;
            for (id, label, accounts, closed, open) in &groups {
                let label = label.clone();
                if !submenus {
                    // Simple mode: click the clan to go to it (the account you were last on there).
                    let usable = *open > 0 || last_names.contains_key(id);
                    menu.append(&CheckMenuItem::with_id(&a, format!("ctab:go:{id}"), label, usable, current == Some(*id), None::<&str>)?)?;
                } else if accounts.is_empty() && closed.is_empty() {
                    menu.append(&CheckMenuItem::with_id(&a, format!("ctab:go:{id}"), label, *open > 0, current == Some(*id), None::<&str>)?)?;
                } else {
                    // The accounts open in this clan (pick one to go to it), then the saved ones that aren't open yet.
                    let label = if current == Some(*id) { format!("✓ {label}") } else { label };
                    let sub = Submenu::new(&a, label, true)?;
                    // Top: go to the clan, on the account you were last on there.
                    let go = match last_names.get(id) {
                        Some(acc) => format!("Go to this clan   ({acc})"),
                        None => "Go to this clan".to_string(),
                    };
                    sub.append(&MenuItem::with_id(&a, format!("ctab:go:{id}"), go, true, None::<&str>)?)?;
                    sub.append(&PredefinedMenuItem::separator(&a)?)?;
                    for (tab, acc, here, chats) in accounts {
                        sub.append(&CheckMenuItem::with_id(&a, format!("ctab:tab:{tab}"), format!("{acc}   ({})", open_note("open", *chats)), true, *here, None::<&str>)?)?;
                    }
                    if !accounts.is_empty() && !closed.is_empty() {
                        sub.append(&PredefinedMenuItem::separator(&a)?)?;
                    }
                    for acc in closed {
                        sub.append(&MenuItem::with_id(&a, format!("acct:open:{}", acc.slot), format!("{}   (closed)", acc.name), true, None::<&str>)?)?;
                    }
                    menu.append(&sub)?;
                }
            }
            menu.append(&PredefinedMenuItem::separator(&a)?)?;
            menu.append(&CheckMenuItem::with_id(&a, "ctab:all", "Show all tabs", true, all, None::<&str>)?)?;
            menu.append(&CheckMenuItem::with_id(&a, "ctab:submenus", "Pick accounts from a submenu", true, submenus, None::<&str>)?)?;
            menu.append(&MenuItem::with_id(&a, "acct:manage", "Manage saved accounts…", true, None::<&str>)?)?;
            Ok(menu)
        };
        if let (Ok(menu), Some(win)) = (build(), a.get_window("main")) {
            let _ = win.popup_menu(&menu);
        }
    })
    .map_err(|e| e.to_string())
}

/// Where "Go to this clan" goes.
enum ClanGo {
    /// An open tab: switch to it.
    Tab(u32),
    /// A saved account with no open tab: open it.
    Account(u32),
}

/// "Go to this clan": the clan's most recently used open tab; with none open, the account you were last on
/// there (or its first saved account). Also returns that account's name for the menu.
fn clan_go_target(tabs: &[Tab], s: &settings::Settings, group: i64) -> Option<(ClanGo, String)> {
    let name_of = |slot: u32, fallback: &str| {
        s.saved_accounts.iter().find(|a| a.slot == slot).map(|a| a.name.clone()).unwrap_or_else(|| fallback.to_string())
    };
    if let Some(t) = tabs.iter().filter(|t| settings::tab_group(s, t.account) == group).max_by_key(|t| t.last_active) {
        let fallback = t.name.clone().unwrap_or_else(|| t.title.clone());
        return Some((ClanGo::Tab(t.id), name_of(t.account, &fallback)));
    }
    if group == 0 {
        return None;
    }
    let in_clan = |slot: u32| s.saved_accounts.iter().any(|a| a.slot == slot && a.clan_id == group);
    let slot = s
        .clan_last_account
        .get(&group)
        .copied()
        .filter(|slot| in_clan(*slot))
        .or_else(|| s.saved_accounts.iter().find(|a| a.clan_id == group).map(|a| a.slot))?;
    Some((ClanGo::Account(slot), name_of(slot, "")))
}

fn handle_clan_tabs_menu(app: &AppHandle, menu_id: &str) {
    let Some(rest) = menu_id.strip_prefix("ctab:") else { return };
    let app = app.clone();
    let rest = rest.to_string();
    tauri::async_runtime::spawn(async move {
        if rest == "submenus" {
            let s = {
                let st = app.state::<Mutex<Browser>>();
                let mut b = st.lock().unwrap();
                b.settings.clan_submenus = !b.settings.clan_submenus;
                b.settings.clone()
            };
            settings::save(&app, &s);
            emit_state(&app);
        } else if rest == "all" {
            let s = {
                let st = app.state::<Mutex<Browser>>();
                let mut b = st.lock().unwrap();
                b.settings.tabs_all = !b.settings.tabs_all;
                b.settings.clone()
            };
            settings::save(&app, &s);
            emit_state(&app);
        } else if let Some(id) = rest.strip_prefix("tab:").and_then(|s| s.parse::<u32>().ok()) {
            do_activate_tab(&app, id);
        } else if let Some(group) = rest.strip_prefix("go:").and_then(|s| s.parse::<i64>().ok()) {
            let target = {
                let st = app.state::<Mutex<Browser>>();
                let b = st.lock().unwrap();
                clan_go_target(&b.tabs, &b.settings, group).map(|(t, _)| t)
            };
            match target {
                Some(ClanGo::Tab(id)) => do_activate_tab(&app, id),
                Some(ClanGo::Account(slot)) => open_account(&app, slot),
                None => {}
            }
        }
    });
}

/// Opens a sidebar panel (or keeps it open).
pub fn open_sidebar(app: &AppHandle, panel: &str) {
    app.state::<Mutex<Browser>>().lock().unwrap().sidebar = Some(panel.to_string());
    ensure_panel(app, panel);
    relayout(app);
    emit_state(app);
}

/// Closes the sidebar if one of the given panels is showing.
pub fn close_sidebar_if(app: &AppHandle, f: impl Fn(&str) -> bool) {
    let closed = {
        let st = app.state::<Mutex<Browser>>();
        let mut b = st.lock().unwrap();
        let hit = b.sidebar.as_deref().is_some_and(&f);
        if hit {
            b.sidebar = None;
        }
        hit
    };
    if closed {
        relayout(app);
        emit_state(app);
    }
}

/// The sidebar panel was dragged to a new width (saved per panel).
#[tauri::command]
async fn set_panel_width(app: AppHandle, webview: Webview, panel: String, width: f64) -> Result<(), String> {
    guard(&webview)?;
    if !width.is_finite() {
        return Ok(());
    }
    let s = {
        let st = app.state::<Mutex<Browser>>();
        let mut b = st.lock().unwrap();
        b.settings.panel_widths.insert(panel, width.clamp(PANEL_MIN, 3000.0).round());
        b.settings.clone()
    };
    settings::save(&app, &s);
    relayout(&app);
    emit_state(&app);
    Ok(())
}

#[tauri::command]
async fn toggle_game_mode(app: AppHandle, webview: Webview) -> Result<(), String> {
    guard(&webview)?;
    let on = !app.state::<Mutex<Browser>>().lock().unwrap().game_mode;
    perf::set_game_mode(&app, on);
    Ok(())
}

#[tauri::command]
async fn save_settings(app: AppHandle, webview: Webview, settings: Settings) -> Result<(), String> {
    guard(&webview)?;
    let mut settings = settings;
    keys::complete(&mut settings.keybinds);
    settings.autoclick_ms = settings.autoclick_ms.max(autoclick::MIN_INTERVAL_MS);
    settings::save(&app, &settings);
    if !settings.chat_alerts {
        chat::clear_all(&app);
    }
    app.state::<Mutex<Browser>>().lock().unwrap().settings = settings;
    emit_state(&app);
    listen::settings_changed(&app);
    discord::refresh_pages(&app);
    keys::apply(&app);
    Ok(())
}

/// "Keep loaded" pin: pinned tabs hibernate in the background but are never unloaded.
#[tauri::command]
async fn toggle_pin(app: AppHandle, webview: Webview, id: u32) -> Result<(), String> {
    guard(&webview)?;
    do_toggle_pin(&app, id);
    Ok(())
}

fn do_toggle_pin(app: &AppHandle, id: u32) {
    let wake = {
        let st = app.state::<Mutex<Browser>>();
        let mut b = st.lock().unwrap();
        let Some(t) = b.tabs.iter_mut().find(|t| t.id == id) else { return };
        t.pinned = !t.pinned;
        let _ = app.emit("toast", if t.pinned { "Keep loaded: this tab is never unloaded" } else { "Tab may be unloaded when auto-unload is on" });
        // Pinning a sleeping tab loads it so it's ready when you come back.
        if t.pinned && t.discarded {
            t.discarded = false;
            Some(t.url.clone())
        } else {
            None
        }
    };
    if let Some(url) = wake {
        spawn_tab_webview(app, id, &url);
        relayout(app);
    }
    emit_state(app);
}

/// Drag-and-drop reordering from the tab strip.
#[tauri::command]
async fn move_tab(app: AppHandle, webview: Webview, id: u32, index: usize) -> Result<(), String> {
    guard(&webview)?;
    {
        let st = app.state::<Mutex<Browser>>();
        let mut b = st.lock().unwrap();
        if let Some(from) = b.tabs.iter().position(|t| t.id == id) {
            let t = b.tabs.remove(from);
            let to = index.min(b.tabs.len());
            b.tabs.insert(to, t);
        }
    }
    emit_state(&app);
    Ok(())
}

// ---------- tab right-click menu ----------

/// Shows a native context menu for a tab (native so it draws above web content).
#[tauri::command]
async fn tab_menu(app: AppHandle, webview: Webview, id: u32) -> Result<(), String> {
    guard(&webview)?;
    let (pinned, others, saved) = {
        let st = app.state::<Mutex<Browser>>();
        let b = st.lock().unwrap();
        let Some(t) = b.tabs.iter().find(|t| t.id == id) else { return Ok(()) };
        (t.pinned, b.tabs.len() > 1, b.settings.saved_accounts.iter().any(|a| a.slot == t.account))
    };
    let save_label = if saved { "Edit saved account…" } else { "Save account…" };
    let a = app.clone();
    app.run_on_main_thread(move || {
        let build = || -> tauri::Result<Menu<tauri::Wry>> {
            Menu::with_items(
                &a,
                &[
                    &MenuItem::with_id(&a, format!("tab:rename:{id}"), save_label, true, None::<&str>)?,
                    &MenuItem::with_id(&a, format!("tab:dup:{id}"), "Duplicate tab", true, None::<&str>)?,
                    &MenuItem::with_id(&a, format!("tab:reload:{id}"), "Reload", true, None::<&str>)?,
                    &CheckMenuItem::with_id(&a, format!("tab:pin:{id}"), "Keep loaded", true, pinned, None::<&str>)?,
                    &PredefinedMenuItem::separator(&a)?,
                    &MenuItem::with_id(&a, format!("tab:freshlogin:{id}"), "Log in with a different account (fresh login)", true, None::<&str>)?,
                    &PredefinedMenuItem::separator(&a)?,
                    &MenuItem::with_id(&a, format!("tab:close:{id}"), "Close tab", true, None::<&str>)?,
                    &MenuItem::with_id(&a, format!("tab:others:{id}"), "Close other tabs", others, None::<&str>)?,
                ],
            )
        };
        if let (Ok(menu), Some(win)) = (build(), a.get_window("main")) {
            let _ = win.popup_menu(&menu);
        }
    })
    .map_err(|e| e.to_string())
}

fn handle_tab_menu(app: &AppHandle, menu_id: &str) {
    let mut parts = menu_id.split(':');
    if parts.next() != Some("tab") {
        return;
    }
    let (Some(action), Some(id)) = (parts.next().map(str::to_string), parts.next().and_then(|s| s.parse::<u32>().ok()))
    else {
        return;
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        match action.as_str() {
            "rename" => {
                let (name, slot) = {
                    let st = app.state::<Mutex<Browser>>();
                    let b = st.lock().unwrap();
                    b.tabs
                        .iter()
                        .find(|t| t.id == id)
                        .map(|t| (t.name.clone().unwrap_or_default(), t.account))
                        .unwrap_or_default()
                };
                // Save account: name, clan and linked game account are picked in a box in the browser UI.
                let _ = app.emit("rename-tab", serde_json::json!({ "id": id, "name": name, "slot": slot }));
                clancorner::refresh_soon(&app);
            }
            "dup" => duplicate_tab(&app, id),
            "reload" => {
                if let Some(wv) = app.get_webview(&format!("tab-{id}")) {
                    let _ = wv.eval("location.reload()");
                } else {
                    do_activate_tab(&app, id);
                }
            }
            "pin" => do_toggle_pin(&app, id),
            "freshlogin" => {
                let slot = new_slot(&app);
                set_tab_account(&app, id, slot);
                let _ = app.emit("toast", "This tab now has its own empty login — sign in with the account you want");
            }
            "close" => do_close_tab(&app, id),
            "others" => {
                do_activate_tab(&app, id);
                let others: Vec<u32> = {
                    let st = app.state::<Mutex<Browser>>();
                    let b = st.lock().unwrap();
                    b.tabs.iter().filter(|t| t.id != id).map(|t| t.id).collect()
                };
                for other in others {
                    do_close_tab(&app, other);
                }
            }
            _ => {}
        }
    });
}

/// The Clan Corner clan and linked game account a saved account goes with (0 / "" = none).
#[derive(serde::Deserialize, Default, Clone)]
#[serde(default, rename_all = "camelCase")]
struct AccountLinks {
    clan_id: i64,
    clan_name: String,
    game_account_id: i64,
    game_account_name: String,
}

/// "Save account…" on a tab: names the tab, and saves its login as an account in a clan group, paired with a linked
/// game account. `slot` = an existing saved account picked from the dropdown: the tab switches to that account's login.
#[tauri::command]
async fn save_account(
    app: AppHandle,
    webview: Webview,
    id: u32,
    name: String,
    slot: Option<u32>,
    links: AccountLinks,
) -> Result<(), String> {
    guard(&webview)?;
    let mut name: String = name.trim().chars().take(40).collect();
    if name.is_empty() && links.game_account_id != 0 {
        // No name typed: the linked game account's name.
        name = links.game_account_name.trim().chars().take(40).collect();
    }

    if let Some(slot) = slot {
        // Already open in another tab? Go there instead of logging in twice.
        let other = {
            let st = app.state::<Mutex<Browser>>();
            let b = st.lock().unwrap();
            b.tabs.iter().find(|t| t.account == slot && t.id != id).map(|t| t.id)
        };
        if let Some(other) = other {
            do_activate_tab(&app, other);
            let _ = app.emit("toast", "That account is already open — switched to its tab");
            return Ok(());
        }
        set_tab_account(&app, id, slot);
    }
    update_tab(&app, id, |t| t.name = (!name.is_empty()).then(|| name.clone()));
    if !name.is_empty() {
        save_account_for_tab(&app, id, &name, &links);
    }
    keys::push_fs_badge(&app);
    Ok(())
}

/// Records (or updates) the saved account for a tab's login slot. A linked game account goes with one saved account
/// only: pairing it here takes it off any other.
fn save_account_for_tab(app: &AppHandle, id: u32, name: &str, links: &AccountLinks) {
    let s = {
        let st = app.state::<Mutex<Browser>>();
        let mut b = st.lock().unwrap();
        let Some((slot, url)) = b.tabs.iter().find(|t| t.id == id).map(|t| (t.account, t.url.clone())) else { return };
        let url = if url.starts_with("http") { url } else { String::new() };
        if links.game_account_id != 0 {
            for other in b.settings.saved_accounts.iter_mut().filter(|a| a.slot != slot && a.game_account_id == links.game_account_id) {
                other.game_account_id = 0;
                other.game_account_name.clear();
            }
        }
        let a = match b.settings.saved_accounts.iter().position(|a| a.slot == slot) {
            Some(i) => &mut b.settings.saved_accounts[i],
            None => {
                b.settings.saved_accounts.push(settings::SavedAccount { slot, ..Default::default() });
                b.settings.saved_accounts.last_mut().unwrap()
            }
        };
        a.name = name.into();
        if !url.is_empty() {
            a.url = url;
        }
        a.clan_id = links.clan_id;
        a.clan_name = if links.clan_id != 0 { links.clan_name.clone() } else { String::new() };
        a.game_account_id = if links.clan_id != 0 { links.game_account_id } else { 0 };
        a.game_account_name = if a.game_account_id != 0 { links.game_account_name.clone() } else { String::new() };
        b.settings.clone()
    };
    settings::save(app, &s);
    emit_state(app);
}

/// "Manage saved accounts": the whole list as arranged there (order, clan groups, linked accounts, names; accounts
/// left out are forgotten). Only accounts that already exist are kept - this never makes new logins.
#[tauri::command]
async fn save_accounts_layout(
    app: AppHandle,
    webview: Webview,
    accounts: Vec<settings::SavedAccount>,
    clan_order: Vec<i64>,
) -> Result<(), String> {
    guard(&webview)?;
    let (s, renames) = {
        let st = app.state::<Mutex<Browser>>();
        let mut b = st.lock().unwrap();
        let old = b.settings.saved_accounts.clone();
        let mut list: Vec<settings::SavedAccount> = vec![];
        let mut paired = std::collections::HashSet::new();
        for mut a in accounts {
            let Some(was) = old.iter().find(|o| o.slot == a.slot) else { continue };
            if list.iter().any(|x| x.slot == a.slot) {
                continue;
            }
            a.name = a.name.trim().chars().take(40).collect();
            if a.name.is_empty() {
                a.name = was.name.clone();
            }
            a.url = was.url.clone();
            if a.clan_id == 0 {
                a.clan_name.clear();
                a.game_account_id = 0;
            }
            // One saved account per linked game account.
            if a.game_account_id != 0 && !paired.insert(a.game_account_id) {
                a.game_account_id = 0;
            }
            if a.game_account_id == 0 {
                a.game_account_name.clear();
            }
            list.push(a);
        }
        let renames: Vec<(u32, String)> = list.iter().map(|a| (a.slot, a.name.clone())).collect();
        b.settings.saved_accounts = list;
        b.settings.clan_order = clan_order;
        (b.settings.clone(), renames)
    };
    settings::save(&app, &s);
    // Open tabs of renamed accounts show the new name.
    {
        let st = app.state::<Mutex<Browser>>();
        let mut b = st.lock().unwrap();
        for t in b.tabs.iter_mut() {
            if let Some((_, n)) = renames.iter().find(|(slot, _)| *slot == t.account && t.name.is_some()) {
                t.name = Some(n.clone());
            }
        }
    }
    keys::push_fs_badge(&app);
    emit_state(&app);
    Ok(())
}

/// Opens a saved account: switches to its tab if open, otherwise opens a new
/// tab signed in to it.
fn open_account(app: &AppHandle, slot: u32) {
    let (open, acct) = {
        let st = app.state::<Mutex<Browser>>();
        let b = st.lock().unwrap();
        (
            b.tabs.iter().find(|t| t.account == slot).map(|t| t.id),
            b.settings.saved_accounts.iter().find(|a| a.slot == slot).cloned(),
        )
    };
    if let Some(id) = open {
        do_activate_tab(app, id);
        return;
    }
    let Some(acct) = acct else { return };
    let url = if acct.url.is_empty() { "https://totalbattle.com/en/".to_string() } else { acct.url };
    let id = add_tab(app, &url, None, false, true, true, slot);
    update_tab(app, id, |t| t.name = Some(acct.name.clone()));
}

fn forget_account(app: &AppHandle, slot: u32) {
    let s = {
        let st = app.state::<Mutex<Browser>>();
        let mut b = st.lock().unwrap();
        b.settings.saved_accounts.retain(|a| a.slot != slot);
        b.settings.clone()
    };
    settings::save(app, &s);
    let _ = app.emit("toast", "Account forgotten (its login is deleted once no tab uses it)");
    emit_state(app);
}

/// The toolbar's Accounts ▾ menu.
#[tauri::command]
async fn accounts_menu(app: AppHandle, webview: Webview) -> Result<(), String> {
    guard(&webview)?;
    show_accounts_menu(&app);
    Ok(())
}

/// Saved accounts menu (toolbar button, or the full-screen account badge).
pub fn show_accounts_menu(app: &AppHandle) {
    let (accounts, open_slots, active_slot, full, others) = {
        let st = app.state::<Mutex<Browser>>();
        let b = st.lock().unwrap();
        let open: std::collections::HashSet<u32> = b.tabs.iter().map(|t| t.account).collect();
        let active = b.active.and_then(|a| b.tabs.iter().find(|t| t.id == a)).map(|t| t.account);
        // In full screen also list open tabs that aren't saved accounts.
        let others: Vec<(u32, String, bool)> = b
            .tabs
            .iter()
            .filter(|t| !b.settings.saved_accounts.iter().any(|a| a.slot == t.account))
            .map(|t| (t.id, t.name.clone().unwrap_or_else(|| t.title.clone()), Some(t.id) == b.active))
            .collect();
        (settings::account_groups(&b.settings), open, active, b.fullscreen, others)
    };
    let any_saved = accounts.iter().any(|(_, _, list)| !list.is_empty());
    let grouped = accounts.iter().any(|(id, _, _)| *id != 0);
    let a = app.clone();
    let _ = app.run_on_main_thread(move || {
        let build = || -> tauri::Result<Menu<tauri::Wry>> {
            let menu = Menu::new(&a)?;
            if !any_saved {
                menu.append(&MenuItem::with_id(&a, "acct:none", "No saved accounts yet — right-click a tab → Save account…", false, None::<&str>)?)?;
            }
            // Grouped under your Clan Corner clans (headings), in the order set in Manage saved accounts.
            for (i, (clan_id, clan_name, list)) in accounts.iter().enumerate() {
                if grouped {
                    if i > 0 {
                        menu.append(&PredefinedMenuItem::separator(&a)?)?;
                    }
                    let heading = if *clan_id == 0 { "No clan".to_string() } else { clan_name.to_uppercase() };
                    menu.append(&MenuItem::with_id(&a, format!("acct:head:{i}"), heading, false, None::<&str>)?)?;
                }
                for acc in list {
                    let mut label = if grouped { format!("   {}", acc.name) } else { acc.name.clone() };
                    if acc.game_account_id != 0 && !acc.game_account_name.eq_ignore_ascii_case(&acc.name) {
                        label.push_str(&format!("  · {}", acc.game_account_name));
                    }
                    if open_slots.contains(&acc.slot) {
                        label.push_str("   (open)");
                    }
                    menu.append(&CheckMenuItem::with_id(&a, format!("acct:open:{}", acc.slot), label, true, active_slot == Some(acc.slot), None::<&str>)?)?;
                }
            }
            if full && !others.is_empty() {
                menu.append(&PredefinedMenuItem::separator(&a)?)?;
                for (id, label, on) in &others {
                    let label: String = label.chars().take(50).collect();
                    menu.append(&CheckMenuItem::with_id(&a, format!("acct:tab:{id}"), label, true, *on, None::<&str>)?)?;
                }
            }
            menu.append(&PredefinedMenuItem::separator(&a)?)?;
            menu.append(&MenuItem::with_id(&a, "acct:new", "New tab with a fresh login", true, None::<&str>)?)?;
            if any_saved {
                menu.append(&MenuItem::with_id(&a, "acct:manage", "Manage saved accounts…", true, None::<&str>)?)?;
                let forget = Submenu::new(&a, "Forget account", true)?;
                for acc in accounts.iter().flat_map(|(_, _, list)| list) {
                    forget.append(&MenuItem::with_id(&a, format!("acct:forget:{}", acc.slot), &acc.name, true, None::<&str>)?)?;
                }
                menu.append(&forget)?;
            }
            if full {
                menu.append(&PredefinedMenuItem::separator(&a)?)?;
                menu.append(&MenuItem::with_id(&a, "acct:exitfs", "Exit full screen", true, None::<&str>)?)?;
            }
            Ok(menu)
        };
        if let (Ok(menu), Some(win)) = (build(), a.get_window("main")) {
            let _ = win.popup_menu(&menu);
        }
    });
}

fn handle_accounts_menu(app: &AppHandle, menu_id: &str) {
    let parts: Vec<&str> = menu_id.split(':').collect();
    if parts.first() != Some(&"acct") {
        return;
    }
    let app = app.clone();
    let action = parts.get(1).map(|s| s.to_string()).unwrap_or_default();
    let slot = parts.get(2).and_then(|s| s.parse::<u32>().ok());
    tauri::async_runtime::spawn(async move {
        match (action.as_str(), slot) {
            ("open", Some(slot)) => open_account(&app, slot),
            ("tab", Some(id)) => do_activate_tab(&app, id),
            ("exitfs", _) => keys::toggle_fullscreen(&app),
            ("forget", Some(slot)) => forget_account(&app, slot),
            ("manage", _) => {
                // The list is arranged in a box in the browser UI.
                let _ = app.emit("manage-accounts", ());
                clancorner::refresh_soon(&app);
            }
            ("new", _) => {
                let slot = new_slot(&app);
                add_tab(&app, "https://totalbattle.com/en/", None, false, true, true, slot);
            }
            _ => {}
        }
    });
}

/// Moves a tab to another login storage slot and reloads it there.
fn set_tab_account(app: &AppHandle, id: u32, account: u32) {
    let reload = {
        let st = app.state::<Mutex<Browser>>();
        let mut b = st.lock().unwrap();
        let Some(t) = b.tabs.iter_mut().find(|t| t.id == id) else { return };
        if t.account == account {
            return;
        }
        t.account = account;
        t.loading = !t.discarded;
        (!t.discarded).then(|| t.url.clone())
    };
    if let Some(wv) = app.get_webview(&format!("tab-{id}")) {
        let _ = wv.close();
    }
    if let Some(url) = reload {
        spawn_tab_webview(app, id, &url);
        relayout(app);
    }
    emit_state(app);
}

/// Opens a copy of the tab right next to it and switches to it.
fn duplicate_tab(app: &AppHandle, id: u32) {
    let src = {
        let st = app.state::<Mutex<Browser>>();
        let b = st.lock().unwrap();
        b.tabs.iter().find(|t| t.id == id).map(|t| (t.url.clone(), t.title.clone(), t.account))
    };
    let Some((url, title, _account)) = src else { return };
    let account = new_tab_slot(app);
    let new_id = add_tab(app, &url, Some(&title), false, true, true, account);
    {
        let st = app.state::<Mutex<Browser>>();
        let mut b = st.lock().unwrap();
        let src_pos = b.tabs.iter().position(|t| t.id == id);
        let new_pos = b.tabs.iter().position(|t| t.id == new_id);
        if let (Some(sp), Some(np)) = (src_pos, new_pos) {
            let t = b.tabs.remove(np);
            let at = (sp + 1).min(b.tabs.len());
            b.tabs.insert(at, t);
        }
    }
    emit_state(app);
}

// ---------- screen capture & markup ----------

/// Captures what's on screen in the page area (the game included) and returns
/// it as raw RGBA: 4 bytes width, 4 bytes height (little-endian), then pixels.
#[tauri::command]
async fn capture_page(app: AppHandle, webview: Webview) -> Result<tauri::ipc::Response, String> {
    guard(&webview)?;
    let (sidebar_open, full) = {
        let st = app.state::<Mutex<Browser>>();
        let b = st.lock().unwrap();
        (b.sidebar.is_some(), b.fullscreen)
    };
    let win = app.get_window("main").ok_or("no window")?;
    let pos = win.inner_position().map_err(|e| e.to_string())?;
    let size = win.inner_size().map_err(|e| e.to_string())?;
    let scale = win.scale_factor().map_err(|e| e.to_string())?;

    let (left, top, bottom) = if full {
        (0, 0, 0)
    } else {
        (
            ((RAIL + if sidebar_open { PANEL } else { 0.0 }) * scale).round() as i32,
            (TOP * scale).round() as i32,
            (STATUS * scale).round() as i32,
        )
    };
    let w = size.width as i32 - left;
    let h = size.height as i32 - top - bottom;

    let rgba = capture::grab(pos.x + left, pos.y + top, w, h).ok_or("Screen capture failed")?;
    let mut out = Vec::with_capacity(rgba.len() + 8);
    out.extend_from_slice(&(w as u32).to_le_bytes());
    out.extend_from_slice(&(h as u32).to_le_bytes());
    out.extend_from_slice(&rgba);
    Ok(tauri::ipc::Response::new(out))
}

/// Saves a finished markup (PNG bytes in the request body) to Pictures\Respawn.
#[tauri::command]
async fn save_capture(app: AppHandle, webview: Webview, request: tauri::ipc::Request<'_>) -> Result<String, String> {
    guard(&webview)?;
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("expected image bytes".into());
    };
    let name = request
        .headers()
        .get("x-file-name")
        .and_then(|v| v.to_str().ok())
        .map(capture::clean_name)
        .unwrap_or_else(|| capture::clean_name(""));
    let dir = capture::captures_dir(&app).ok_or("no Pictures folder")?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut path = dir.join(&name);
    let mut n = 2;
    while path.exists() {
        path = dir.join(name.replace(".png", &format!(" ({n}).png")));
        n += 1;
    }
    std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().to_string())
}

#[tauri::command]
async fn open_captures_folder(app: AppHandle, webview: Webview) -> Result<(), String> {
    guard(&webview)?;
    let dir = capture::captures_dir(&app).ok_or("no Pictures folder")?;
    let _ = std::fs::create_dir_all(&dir);
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer").arg(&dir).spawn();
    Ok(())
}

// ---------- version & "What's new" ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppInfo {
    version: String,
    last_seen: String,
    /// Installed by Respawn Setup (false: running from a build folder).
    installed: bool,
}

#[tauri::command]
async fn app_info(app: AppHandle, webview: Webview) -> Result<AppInfo, String> {
    guard(&webview)?;
    let last_seen = app.state::<Mutex<Browser>>().lock().unwrap().settings.last_seen_version.clone();
    let installed = portable::install_dir().is_some();
    Ok(AppInfo { version: app.package_info().version.to_string(), last_seen, installed })
}

/// Is Respawn pinned to the Windows taskbar? (A shortcut named Respawn among the taskbar's pinned shortcuts.)
/// Used to skip the one-time "pin to taskbar" tip.
#[tauri::command]
async fn is_pinned_to_taskbar(webview: Webview) -> Result<bool, String> {
    guard(&webview)?;
    let Some(appdata) = std::env::var_os("APPDATA") else { return Ok(false) };
    let dir = std::path::Path::new(&appdata).join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar");
    let Ok(entries) = std::fs::read_dir(dir) else { return Ok(false) };
    Ok(entries.flatten().any(|e| {
        let name = e.file_name().to_string_lossy().to_lowercase();
        name.starts_with("respawn") && name.ends_with(".lnk")
    }))
}

/// The toolbar's Help (?) button: tour, what's new, updates, uninstall.
#[tauri::command]
async fn help_menu(app: AppHandle, webview: Webview) -> Result<(), String> {
    guard(&webview)?;
    let a = app.clone();
    let _ = app.run_on_main_thread(move || {
        let installed = portable::install_dir().is_some();
        let build = || -> tauri::Result<Menu<tauri::Wry>> {
            let menu = Menu::with_items(
                &a,
                &[
                    &MenuItem::with_id(&a, "help:tour", "Take the tour", true, None::<&str>)?,
                    &MenuItem::with_id(&a, "help:whatsnew", "What's new", true, None::<&str>)?,
                    &PredefinedMenuItem::separator(&a)?,
                    &MenuItem::with_id(&a, "help:update", "Check for updates…", true, None::<&str>)?,
                    &PredefinedMenuItem::separator(&a)?,
                    &MenuItem::with_id(&a, "help:about", "About Respawn", true, None::<&str>)?,
                ],
            )?;
            if installed {
                menu.append(&PredefinedMenuItem::separator(&a)?)?;
                menu.append(&MenuItem::with_id(&a, "help:uninstall", "Uninstall Respawn…", true, None::<&str>)?)?;
            }
            Ok(menu)
        };
        if let (Ok(menu), Some(win)) = (build(), a.get_window("main")) {
            let _ = win.popup_menu(&menu);
        }
    });
    Ok(())
}

fn handle_help_menu(app: &AppHandle, menu_id: &str) {
    let Some(item) = menu_id.strip_prefix("help:") else { return };
    match item {
        // Uninstall Respawn.exe asks first, and offers to close Respawn itself.
        "uninstall" => {
            if let Some(exe) = portable::install_dir().map(|d| d.join("Uninstall Respawn.exe")) {
                if std::process::Command::new(&exe).spawn().is_err() {
                    let _ = app.emit("toast", "Couldn't find Uninstall Respawn.exe in Respawn's folder");
                }
            }
        }
        // The rest happen in the browser bar (tour, what's new, update window).
        other => {
            let _ = app.emit("help", other.to_string());
        }
    }
}

/// Called once the "What's new" notes for this version have been shown.
#[tauri::command]
async fn mark_version_seen(app: AppHandle, webview: Webview) -> Result<(), String> {
    guard(&webview)?;
    let version = app.package_info().version.to_string();
    let s = {
        let st = app.state::<Mutex<Browser>>();
        let mut b = st.lock().unwrap();
        b.settings.last_seen_version = version;
        b.settings.clone()
    };
    settings::save(&app, &s);
    Ok(())
}

/// A keyboard shortcut pressed in the browser bar.
#[tauri::command]
async fn run_action(app: AppHandle, webview: Webview, action: String) -> Result<(), String> {
    guard(&webview)?;
    if keys::is_action(&action) {
        keys::run_action(&app, &action);
    }
    Ok(())
}

/// Inline autofill for the address bar.
#[tauri::command]
async fn complete(app: AppHandle, webview: Webview, input: String) -> Result<Option<history::Completion>, String> {
    guard(&webview)?;
    Ok(history::complete(&app, &input))
}

#[tauri::command]
async fn clear_history(app: AppHandle, webview: Webview) -> Result<(), String> {
    guard(&webview)?;
    history::clear(&app);
    let _ = app.emit("toast", "Browsing history cleared");
    Ok(())
}

/// The UI calls this while a modal is open so web content doesn't cover it.
#[tauri::command]
async fn set_overlay(app: AppHandle, webview: Webview, open: bool) -> Result<(), String> {
    guard(&webview)?;
    app.state::<Mutex<Browser>>().lock().unwrap().overlay = open;
    relayout(&app);
    Ok(())
}

// ---------- global hotkeys (work while a game has focus) ----------

fn main() {
    tauri::Builder::default()
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    if event.state() != ShortcutState::Pressed {
                        return;
                    }
                    let app = app.clone();
                    let sc = shortcut.clone();
                    tauri::async_runtime::spawn(async move {
                        // Game Mode and the auto clicker work in any program.
                        if let Some(action) = keys::global_action(&sc) {
                            keys::run_action(&app, &action);
                        }
                    });
                })
                .build(),
        )
        .manage(Mutex::new(Browser {
            tabs: vec![],
            active: None,
            next_id: 1,
            sidebar: None,
            game_mode: false,
            fullscreen: false,
            overlay: false,
            settings: Settings::default(),
        }))
        .invoke_handler(tauri::generate_handler![
            get_state,
            new_tab,
            activate_tab,
            close_tab,
            navigate,
            nav_action,
            toggle_sidebar,
            toggle_game_mode,
            save_settings,
            set_overlay,
            complete,
            clear_history,
            toggle_pin,
            tab_menu,
            move_tab,
            save_account,
            save_accounts_layout,
            accounts_menu,
            capture_page,
            save_capture,
            open_captures_folder,
            discord::discord_prefs,
            discord::discord_set_prefs,
            discord::discord_translate,
            discord::discord_navigated,
            run_action,
            app_info,
            is_pinned_to_taskbar,
            mark_version_seen,
            clancorner::cc_account,
            clancorner::cc_menu,
            help_menu,
            updater::check_update,
            updater::install_update,
            set_panel_width,
            clan_tabs_menu,
            recorder::toggle_recorder,
            recorder::rec_status,
            recorder::rec_start,
            recorder::rec_stop,
            recorder::rec_reload,
            recorder::rec_open_folder,
            recorder::rec_close
        ])
        .on_menu_event(|app, event| {
            handle_tab_menu(app, event.id().as_ref());
            handle_accounts_menu(app, event.id().as_ref());
            handle_link_menu(app, event.id().as_ref());
            clancorner::handle_menu(app, event.id().as_ref());
            handle_clan_tabs_menu(app, event.id().as_ref());
            handle_help_menu(app, event.id().as_ref());
        })
        .setup(|app| {
            let handle = app.handle().clone();
            // Just updated? Tidy up the old Respawn.exe and the downloaded installer
            // (after a moment, so the installer has finished exiting).
            std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_secs(15));
                portable::clean_up_after_update();
            });
            let s = settings::load(&handle);
            let _ = LAUNCH_ARGS.set(adblock::init(&s));
            app.state::<Mutex<Browser>>().lock().unwrap().settings = s;
            app.manage(Mutex::new(history::load(&handle)));

            let win = tauri::window::WindowBuilder::new(app, "main")
                .title("Respawn · The Gamers Browser")
                .inner_size(1360.0, 860.0)
                .min_inner_size(900.0, 560.0)
                .build()?;

            // The browser chrome fills the window; tabs and panels sit on top of it.
            let mut ui = WebviewBuilder::new("ui", WebviewUrl::App("index.html".into()))
                .additional_browser_args(launch_args())
                .auto_resize();
            if let Some(dir) = portable::data_root() {
                ui = ui.data_directory(dir);
            }
            win.add_child(ui, PhysicalPosition::new(0, 0), win.inner_size()?)?;

            let h = handle.clone();
            win.on_window_event(move |event| match event {
                WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                    let h = h.clone();
                    tauri::async_runtime::spawn(async move { relayout(&h) });
                }
                WindowEvent::Destroyed => {
                    // Safety net: if shutting down gets stuck (a web page or WebView2 not letting
                    // go), end the process anyway so Respawn never lingers in the background
                    // with no window (that blocked installs and updates).
                    std::thread::spawn(|| {
                        std::thread::sleep(std::time::Duration::from_secs(5));
                        std::process::exit(0);
                    });
                    history::flush(&h);
                    session::save(&h);
                    h.exit(0)
                }
                _ => {}
            });

            // Reopen last session's tabs: the active one and any "Keep loaded"
            // tabs load now, the rest stay asleep until clicked.
            let restore = app.state::<Mutex<Browser>>().lock().unwrap().settings.restore_session;
            let mut saved = if restore { session::load(&handle) } else { session::Session::default() };
            session::prepare_slots(&handle, &mut saved);
            if saved.tabs.is_empty() {
                open_tab(&handle, "newtab", true);
            } else {
                let active = saved.active.min(saved.tabs.len() - 1);
                let mut active_id = None;
                for (i, t) in saved.tabs.iter().enumerate() {
                    let id = add_tab(&handle, &t.url, Some(&t.title), t.pinned, false, t.pinned, t.account);
                    if t.name.is_some() {
                        update_tab(&handle, id, |tab| tab.name = t.name.clone());
                    }
                    if i == active {
                        active_id = Some(id);
                    }
                }
                if let Some(id) = active_id {
                    let wake = {
                        let st = app.state::<Mutex<Browser>>();
                        let mut b = st.lock().unwrap();
                        b.active = Some(id);
                        b.tabs.iter_mut().find(|t| t.id == id && t.discarded).map(|t| {
                            t.discarded = false;
                            t.loading = true;
                            t.url.clone()
                        })
                    };
                    if let Some(url) = wake {
                        spawn_tab_webview(&handle, id, &url);
                    }
                    relayout(&handle);
                    emit_state(&handle);
                }
            }

            let binds = app.state::<Mutex<Browser>>().lock().unwrap().settings.keybinds.clone();
            keys::register_globals(&handle, &binds);

            perf::start_monitor(handle);
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running Respawn");
}
