//! Clan Corner account: sign in to Respawn with your clancorner.com account (the same account as the website).
//!
//! Signing in opens the website's own sign-in page in a small window, so every way the website offers works here
//! too: email + password, a new account with an emailed code, a site admin's reset code, Google, Discord, Facebook.
//! The window starts at {site}/api/app/connect?state=…; once signed in, the website sends it to
//! https://respawn.invalid/cc-connected?state=…&token=…, which Respawn catches (it never leaves the PC). Only that
//! window, with the state Respawn made up, is listened to.
//!
//! The token is an ordinary Clan Corner session. It's kept in clancorner-session.bin, encrypted with Windows (DPAPI)
//! so only this Windows user can read it, and sent to the website as "Authorization: Bearer …".
//!
//! The window uses the main login storage (like account 0 tabs), so the Clan Corner sidebar panels and Clan Corner
//! tabs opened from the menu are signed in too.
//!
//! Sidebar panels (left rail, beside the game): cc-home (the clan's Dashboard), cc-chat (clan chat), cc-events
//! (Event Calendar) and cc-troops (Troop Stack Calculator). They show the clan picked in the account menu.

use crate::{guard, launch_args, open_tab, Browser, BRIDGE_HOST};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Emitter, Manager, Url, Webview, WebviewUrl, WebviewWindowBuilder};

pub const DEFAULT_SITE: &str = "https://www.clancorner.com";
const WINDOW: &str = "clancorner-signin";
/// Default width of a Clan Corner sidebar panel (wider than the others: the website's pages need the room).
pub const PANEL_WIDTH: f64 = 560.0;
/// Runs before each page of a Clan Corner sidebar panel: tells the website it's in Respawn's sidebar, so it uses its
/// compact layout (side by side where it fits, never wider than the panel). The website's own pages read this.
pub const PANEL_JS: &str = "window.__respawnPanel = true;";
/// The website's sign-in cookie (cleared on sign-out, so the sidebar panels are signed out too).
const SITE_COOKIE: &str = "cc_session";

/// The signed-in session token (None = signed out). Loaded from disk on first use.
static TOKEN: Mutex<Option<Option<String>>> = Mutex::new(None);
/// The account as last read from the website, for the menu and when the website can't be reached.
static ACCOUNT: Mutex<Option<CcAccount>> = Mutex::new(None);
/// The state of the sign-in window that's open, if any.
static PENDING: Mutex<Option<String>> = Mutex::new(None);
/// The clan and linked account (city) the sidebar last switched to for the tab you're on.
static FOLLOW: Mutex<Option<(i64, Option<String>)>> = Mutex::new(None);
/// The saved game account (login slot) the troop calculator panel follows: the last account tab you were on.
static TROOPS_ACCT: Mutex<Option<u32>> = Mutex::new(None);
/// A sidebar panel to open once the sign-in finishes.
static PANEL_AFTER: Mutex<Option<String>> = Mutex::new(None);

#[derive(Serialize, Clone, Default, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CcClan {
    pub id: i64,
    pub name: String,
    pub role: String,
    /// Your linked (verified) game accounts in this clan.
    pub accounts: Vec<CcGameAccount>,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct CcGameAccount {
    pub id: i64,
    pub name: String,
    #[serde(skip_serializing)]
    pub status: String,
}

// /api/me/game-accounts: every clan you're in, with your game accounts in it.
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct LinkedClan {
    clan_id: i64,
    accounts: Vec<CcGameAccount>,
}

/// What the toolbar shows.
#[derive(Serialize, Clone, Default, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CcAccount {
    pub signed_in: bool,
    /// Signed in, but the website couldn't be reached just now (showing what we knew).
    pub offline: bool,
    pub username: String,
    pub game_name: Option<String>,
    pub email: Option<String>,
    /// Picture to show: an https address or a data: URL (an uploaded picture needs the sign-in to fetch).
    pub avatar: Option<String>,
    pub clans: Vec<CcClan>,
    /// The clan the sidebar shows (0 = none yet).
    pub clan: i64,
    pub site: String,
    /// This account has the Record button (recorder.rs): the two site admins.
    pub recorder: bool,
    /// This account has the march helper (march.rs).
    pub march: bool,
}

impl CcAccount {
    fn display_name(&self) -> String {
        self.game_name.clone().filter(|g| !g.trim().is_empty()).unwrap_or_else(|| self.username.clone())
    }
}

// /api/me, as the website sends it.
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct MeUser {
    username: String,
    game_name: Option<String>,
    email: Option<String>,
    avatar: Option<String>,
    site_admin: bool,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct MeClan {
    id: i64,
    name: String,
    role: String,
    member: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Me {
    user: MeUser,
    clans: Vec<MeClan>,
}

// ---------- settings & storage ----------

/// The website's address (Settings → Clan Corner), without a trailing slash.
pub fn site(app: &AppHandle) -> String {
    let s = app.state::<Mutex<Browser>>().lock().unwrap().settings.clan_corner_url.trim().trim_end_matches('/').to_string();
    if s.starts_with("https://") || s.starts_with("http://") {
        s
    } else {
        DEFAULT_SITE.into()
    }
}

/// The clan the sidebar shows: the one picked in the menu if you're still in it, else your first clan.
fn sidebar_clan(app: &AppHandle, clans: &[CcClan]) -> i64 {
    let picked = app.state::<Mutex<Browser>>().lock().unwrap().settings.clan_corner_clan;
    if clans.iter().any(|c| c.id == picked) {
        picked
    } else {
        clans.first().map(|c| c.id).unwrap_or(0)
    }
}

/// Where a Clan Corner sidebar panel opens.
pub fn panel_url(app: &AppHandle, panel: &str) -> Option<String> {
    let base = site(app);
    let clan = ACCOUNT.lock().unwrap().as_ref().map(|a| a.clan).unwrap_or(0);
    let tab = match panel {
        // The march helper makes its own page there (march.js), with the calculator's own maths.
        crate::march::PANEL => {
            let acct = TROOPS_ACCT.lock().unwrap().map(|s| format!("?rsacct={s}")).unwrap_or_default();
            return Some(format!("{base}/troops-engine.js{acct}"));
        }
        // The troop calculator opens the profile the game account tab you're on used last.
        "cc-troops" => {
            let acct = TROOPS_ACCT.lock().unwrap().map(|s| format!("?rsacct={s}")).unwrap_or_default();
            return Some(format!("{base}/troops.html{acct}"));
        }
        "cc-home" => "dashboard",
        "cc-chat" => "chat",
        "cc-events" => "events",
        _ => return None,
    };
    // The linked account of the tab you're on: the Dashboard shows that city.
    let city = FOLLOW.lock().unwrap().clone().filter(|(c, _)| *c == clan).and_then(|(_, city)| city);
    let city = city.map(|c| format!("&city={}", url_encode(&c))).unwrap_or_default();
    Some(if clan > 0 { format!("{base}/?clan={clan}&tab={tab}{city}") } else { format!("{base}/") })
}

/// Clan Corner panels other than the troop calculator need the account.
pub fn needs_sign_in(app: &AppHandle, panel: &str) -> bool {
    panel.starts_with("cc-") && panel != "cc-troops" && token(app).is_none()
}

/// Signs in, then opens the panel.
pub fn sign_in_then_open(app: &AppHandle, panel: &str) {
    *PANEL_AFTER.lock().unwrap() = Some(panel.to_string());
    start_sign_in(app);
}

/// Panels that show the clan you picked: not the troop calculator and the march helper.
fn shows_clan(panel: &str) -> bool {
    panel.starts_with("cc-") && panel != "cc-troops" && panel != crate::march::PANEL
}

/// Sends the open Clan Corner panels back to their start pages (another clan picked, or just signed in).
fn reload_panels(app: &AppHandle) {
    for (label, wv) in app.webviews() {
        if let Some(panel) = label.strip_prefix("side-").filter(|p| shows_clan(p)) {
            if let Some(url) = panel_url(app, panel).and_then(|u| Url::parse(&u).ok()) {
                let _ = wv.navigate(url);
            }
        }
    }
}

/// The signed-in account has the network recorder.
pub fn has_recorder() -> bool {
    ACCOUNT.lock().unwrap().as_ref().is_some_and(|a| a.signed_in && a.recorder)
}

/// The signed-in account has the march helper.
pub fn has_march() -> bool {
    ACCOUNT.lock().unwrap().as_ref().is_some_and(|a| a.signed_in && a.march)
}

fn token_file(app: &AppHandle) -> Option<PathBuf> {
    crate::portable::config_dir(app).map(|d| d.join("clancorner-session.bin"))
}

fn token(app: &AppHandle) -> Option<String> {
    let mut t = TOKEN.lock().unwrap();
    if t.is_none() {
        let loaded = token_file(app)
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| protect(&b, false))
            .and_then(|b| String::from_utf8(b).ok())
            .filter(|s| !s.is_empty());
        *t = Some(loaded);
    }
    t.clone().flatten()
}

fn set_token(app: &AppHandle, value: Option<String>) {
    if let Some(p) = token_file(app) {
        match &value {
            Some(v) => {
                if let Some(dir) = p.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                if let Some(enc) = protect(v.as_bytes(), true) {
                    let _ = std::fs::write(&p, enc);
                }
            }
            None => {
                let _ = std::fs::remove_file(&p);
            }
        }
    }
    *TOKEN.lock().unwrap() = Some(value);
}

/// Windows DPAPI: encrypt (or decrypt) for this Windows user only.
#[cfg(windows)]
fn protect(data: &[u8], encrypt: bool) -> Option<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    let ok = unsafe {
        if encrypt {
            CryptProtectData(&input, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&input, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        }
    };
    if ok == 0 || out.pbData.is_null() {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec() };
    unsafe { LocalFree(out.pbData as _) };
    Some(bytes)
}

#[cfg(not(windows))]
fn protect(data: &[u8], _encrypt: bool) -> Option<Vec<u8>> {
    Some(data.to_vec())
}

fn random_state() -> String {
    let mut b = [0u8; 24];
    if getrandom::getrandom(&mut b).is_err() {
        // Never expected; still unguessable enough for a one-off window that only lives a few minutes.
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        b[..16].copy_from_slice(&n.to_le_bytes());
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn http(app: &AppHandle) -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent(format!("Respawn/{}", app.package_info().version))
        .build()
        .unwrap_or_default()
}

// ---------- talking to the website ----------

fn signed_out(app: &AppHandle) -> CcAccount {
    CcAccount { site: site(app), ..Default::default() }
}

/// Reads the account from the website (or says signed out), remembers it, and tells the toolbar.
pub async fn refresh(app: &AppHandle) -> CcAccount {
    let acct = read_account(app).await;
    if acct.signed_in && !acct.offline {
        sync_saved_names(app, &acct);
    }
    *ACCOUNT.lock().unwrap() = Some(acct.clone());
    crate::attack::sync_soon(app); // Attack Alert starts or stops with the account
    if !has_recorder() {
        crate::recorder::shut(app);
    }
    if !has_march() {
        crate::close_sidebar_if(app, |p| p == crate::march::PANEL);
        if let Some(wv) = app.get_webview("side-cc-march") {
            let _ = wv.close();
        }
    }
    // Linked accounts just arrived: an unpaired tab may now match one by name.
    let unresolved = matches!(&*FOLLOW.lock().unwrap(), Some((_, None)) | None);
    if unresolved {
        *FOLLOW.lock().unwrap() = None;
        follow_active(app);
    }
    // (following the tab may have switched the sidebar's clan)
    let acct = ACCOUNT.lock().unwrap().clone().unwrap_or(acct);
    let _ = app.emit("cc-account", acct.clone());
    acct
}

async fn read_account(app: &AppHandle) -> CcAccount {
    let Some(tok) = token(app) else { return signed_out(app) };
    let base = site(app);
    let client = http(app);
    let offline = || {
        let mut a = ACCOUNT.lock().unwrap().clone().filter(|a| a.signed_in).unwrap_or_else(|| CcAccount {
            signed_in: true,
            username: "Clan Corner".into(),
            site: base.clone(),
            ..Default::default()
        });
        a.offline = true;
        a
    };
    let res = match client.get(format!("{base}/api/me")).bearer_auth(&tok).send().await {
        Ok(r) => r,
        Err(_) => return offline(),
    };
    if res.status() == reqwest::StatusCode::UNAUTHORIZED {
        // Signed out on the website (password changed, signed out everywhere, or expired).
        set_token(app, None);
        return signed_out(app);
    }
    if !res.status().is_success() {
        return offline();
    }
    let Ok(me) = res.json::<Me>().await else { return offline() };
    // A site admin sees every clan; the menu and sidebar use the ones they're in.
    let clans: Vec<CcClan> = me
        .clans
        .into_iter()
        .filter(|c| c.member != Some(false))
        .map(|c| CcClan { id: c.id, name: c.name, role: c.role, accounts: vec![] })
        .collect();
    let mut clans = clans;
    // Your linked game accounts (only the verified ones), for pairing with saved accounts.
    if let Ok(r) = client.get(format!("{base}/api/me/game-accounts")).bearer_auth(&tok).send().await {
        if let Ok(linked) = r.error_for_status().map(|r| r.json::<Vec<LinkedClan>>()) {
            if let Ok(linked) = linked.await {
                for lc in linked {
                    if let Some(c) = clans.iter_mut().find(|c| c.id == lc.clan_id) {
                        c.accounts = lc.accounts.into_iter().filter(|a| a.status == "verified").collect();
                    }
                }
            }
        }
    }
    let clan = sidebar_clan(app, &clans);

    let avatar = match me.user.avatar.as_deref() {
        Some(p) if p.starts_with("/api/") => fetch_picture(&client, &base, p, &tok).await,
        Some(p) if p.starts_with('/') => Some(format!("{base}{p}")),
        _ => None,
    };
    CcAccount {
        signed_in: true,
        offline: false,
        recorder: crate::march::allowed(me.user.site_admin, &me.user.username, me.user.email.as_deref()),
        march: crate::march::allowed(me.user.site_admin, &me.user.username, me.user.email.as_deref()),
        username: me.user.username,
        game_name: me.user.game_name,
        email: me.user.email,
        avatar,
        clans,
        clan,
        site: base,
    }
}

/// An uploaded picture only loads with the sign-in, so it's fetched here and handed to the toolbar as a data: URL.
async fn fetch_picture(client: &reqwest::Client, base: &str, path: &str, tok: &str) -> Option<String> {
    use base64::Engine;
    let res = client.get(format!("{base}{path}")).bearer_auth(tok).send().await.ok()?;
    if !res.status().is_success() {
        return None;
    }
    let kind = res
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .filter(|v| v.starts_with("image/"))
        .unwrap_or("image/png")
        .to_string();
    let bytes = res.bytes().await.ok()?;
    if bytes.len() > 2_000_000 {
        return None;
    }
    Some(format!("data:{kind};base64,{}", base64::engine::general_purpose::STANDARD.encode(&bytes)))
}

// ---------- signing in and out ----------

/// Opens the Clan Corner sign-in window (or brings it forward).
pub fn start_sign_in(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(WINDOW) {
        let _ = w.set_focus();
        return;
    }
    let state = random_state();
    *PENDING.lock().unwrap() = Some(state.clone());
    let Ok(url) = Url::parse(&format!("{}/api/app/connect?state={state}", site(app))) else {
        let _ = app.emit("toast", "The Clan Corner address in Settings isn't a web address");
        return;
    };
    let (a1, a2) = (app.clone(), app.clone());
    let mut builder = WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::External(url));
    // One-folder installs: same profile folder as account 0 tabs.
    if let Some(dir) = crate::portable::data_root() {
        builder = builder.data_directory(dir);
    }
    let built = builder
        .title("Sign in to Clan Corner")
        .inner_size(500.0, 760.0)
        .min_inner_size(380.0, 520.0)
        .center()
        // Same profile as account 0 tabs, so WebView2 needs the same launch arguments.
        .additional_browser_args(launch_args())
        // The website's hand-over is a redirect to respawn.invalid: caught here and never sent anywhere.
        .on_navigation(move |u| !catch_handover(&a1, u))
        .on_page_load(move |_w, p| {
            catch_handover(&a2, p.url());
        })
        .build();
    if let Err(e) = built {
        eprintln!("failed to open the Clan Corner sign-in window: {e}");
        let _ = app.emit("toast", "Couldn't open the Clan Corner sign-in window");
    }
}

/// True for any respawn.invalid address (cancelled). Takes the token only with this window's state.
fn catch_handover(app: &AppHandle, u: &Url) -> bool {
    if u.host_str() != Some(BRIDGE_HOST) {
        return false;
    }
    if u.path() == "/cc-connected" {
        let get = |k: &str| u.query_pairs().find(|(key, _)| key == k).map(|(_, v)| v.into_owned());
        let expected = PENDING.lock().unwrap().clone();
        if let (Some(state), Some(tok), Some(expected)) = (get("state"), get("token"), expected) {
            if state == expected && !tok.is_empty() {
                *PENDING.lock().unwrap() = None;
                let a = app.clone();
                tauri::async_runtime::spawn(async move {
                    set_token(&a, Some(tok));
                    if let Some(w) = a.get_webview_window(WINDOW) {
                        let _ = w.close();
                    }
                    let acct = refresh(&a).await;
                    let _ = a.emit("toast", format!("Signed in to Clan Corner as {}", acct.display_name()));
                    reload_panels(&a);
                    let after = PANEL_AFTER.lock().unwrap().take();
                    if let Some(panel) = after {
                        crate::open_sidebar(&a, &panel);
                    }
                });
            }
        }
    }
    true
}

/// Ends Respawn's session on the website and forgets it here. The website's own sign-in in Respawn's main login
/// storage goes too, so the sidebar panels (and Clan Corner tabs on the main login) are signed out as well.
pub async fn sign_out(app: &AppHandle) {
    if let Some(tok) = token(app) {
        let _ = http(app)
            .post(format!("{}/api/auth/logout", site(app)))
            .bearer_auth(&tok)
            .header("X-Requested-With", "chests") // the website's check that a request isn't from another site
            .send()
            .await;
    }
    set_token(app, None);
    // The ui webview shares the main login storage with the panels and the sign-in window.
    if let Some(ui) = app.get_webview("ui") {
        let base = site(app);
        crate::wv2::delete_cookie(&ui, SITE_COOKIE, &format!("{base}/"));
    }
    crate::close_sidebar_if(app, |p| p.starts_with("cc-") && p != "cc-troops");
    for (label, wv) in app.webviews() {
        if label.starts_with("side-cc-") && label != "side-cc-troops" {
            let _ = wv.close();
        }
    }
    refresh(app).await;
    let _ = app.emit("toast", "Signed out of Clan Corner");
}

// ---------- toolbar button and its menu ----------

/// The toolbar asks who's signed in (on start, and when Respawn's window comes back to the front).
#[tauri::command]
pub async fn cc_account(app: AppHandle, webview: Webview) -> Result<CcAccount, String> {
    guard(&webview)?;
    Ok(refresh(&app).await)
}

#[tauri::command]
pub async fn cc_menu(app: AppHandle, webview: Webview) -> Result<(), String> {
    guard(&webview)?;
    show_menu(&app);
    Ok(())
}

fn show_menu(app: &AppHandle) {
    let acct = ACCOUNT.lock().unwrap().clone().unwrap_or_else(|| signed_out(app));
    let a = app.clone();
    let _ = app.run_on_main_thread(move || {
        let build = || -> tauri::Result<Menu<tauri::Wry>> {
            let menu = Menu::new(&a)?;
            if !acct.signed_in {
                menu.append(&MenuItem::with_id(&a, "cc:signin", "Sign in to Clan Corner…", true, None::<&str>)?)?;
                menu.append(&MenuItem::with_id(&a, "cc:signup", "Create a Clan Corner account…", true, None::<&str>)?)?;
                menu.append(&PredefinedMenuItem::separator(&a)?)?;
                menu.append(&MenuItem::with_id(&a, "cc:open", "Open Clan Corner in a tab", true, None::<&str>)?)?;
                return Ok(menu);
            }
            let who = if acct.display_name() != acct.username {
                format!("Signed in as {} ({})", acct.display_name(), acct.username)
            } else {
                format!("Signed in as {}", acct.username)
            };
            menu.append(&MenuItem::with_id(&a, "cc:who", who, false, None::<&str>)?)?;
            if acct.offline {
                menu.append(&MenuItem::with_id(&a, "cc:offline", "Clan Corner can't be reached right now", false, None::<&str>)?)?;
            }
            menu.append(&PredefinedMenuItem::separator(&a)?)?;
            if acct.clans.len() > 1 {
                let clans = Submenu::new(&a, "Clan in the sidebar", true)?;
                for c in &acct.clans {
                    clans.append(&CheckMenuItem::with_id(&a, format!("cc:pick:{}", c.id), &c.name, true, c.id == acct.clan, None::<&str>)?)?;
                }
                menu.append(&clans)?;
            } else if let Some(c) = acct.clans.first() {
                menu.append(&MenuItem::with_id(&a, "cc:clanname", format!("Clan: {}", c.name), false, None::<&str>)?)?;
            }
            menu.append(&MenuItem::with_id(&a, "cc:open", "Open Clan Corner in a tab", true, None::<&str>)?)?;
            if acct.recorder {
                menu.append(&MenuItem::with_id(&a, "cc:record", "Recording window", true, None::<&str>)?)?;
            }
            menu.append(&PredefinedMenuItem::separator(&a)?)?;
            menu.append(&MenuItem::with_id(&a, "cc:signout", "Sign out of Clan Corner", true, None::<&str>)?)?;
            Ok(menu)
        };
        if let (Ok(menu), Some(win)) = (build(), a.get_window("main")) {
            let _ = win.popup_menu(&menu);
        }
    });
}

pub fn handle_menu(app: &AppHandle, menu_id: &str) {
    let Some(rest) = menu_id.strip_prefix("cc:") else { return };
    let app = app.clone();
    let rest = rest.to_string();
    tauri::async_runtime::spawn(async move {
        let base = site(&app);
        match rest.as_str() {
            "signin" | "signup" => start_sign_in(&app),
            "open" => {
                let clan = ACCOUNT.lock().unwrap().as_ref().map(|a| a.clan).unwrap_or(0);
                let url = if clan > 0 { format!("{base}/?clan={clan}") } else { format!("{base}/") };
                open_tab(&app, &url, true);
            }
            "record" => crate::recorder::toggle(&app),
            "signout" => sign_out(&app).await,
            other => {
                if let Some(id) = other.strip_prefix("pick:").and_then(|s| s.parse::<i64>().ok()) {
                    pick_clan(&app, id);
                }
            }
        }
    });
}

/// The clan the sidebar shows was changed in the menu: remembered, and the open panels switch to it.
fn pick_clan(app: &AppHandle, id: i64) {
    let s = {
        let st = app.state::<Mutex<Browser>>();
        let mut b = st.lock().unwrap();
        b.settings.clan_corner_clan = id;
        b.settings.clone()
    };
    crate::settings::save(app, &s);
    let acct = {
        let mut cached = ACCOUNT.lock().unwrap();
        if let Some(a) = cached.as_mut() {
            a.clan = id;
        }
        cached.clone()
    };
    if let Some(a) = acct {
        let _ = app.emit("cc-account", a);
    }
    reload_panels(app);
}

/// Keeps the clan and game account names on saved accounts up to date (a clan or a player renamed in the game).
fn sync_saved_names(app: &AppHandle, acct: &CcAccount) {
    let changed = {
        let st = app.state::<Mutex<Browser>>();
        let mut b = st.lock().unwrap();
        let mut changed = false;
        for a in b.settings.saved_accounts.iter_mut() {
            let Some(c) = acct.clans.iter().find(|c| c.id == a.clan_id) else { continue };
            if a.clan_name != c.name {
                a.clan_name = c.name.clone();
                changed = true;
            }
            if let Some(g) = c.accounts.iter().find(|g| g.id == a.game_account_id) {
                if a.game_account_name != g.name {
                    a.game_account_name = g.name.clone();
                    changed = true;
                }
            }
        }
        changed.then(|| b.settings.clone())
    };
    if let Some(s) = changed {
        crate::settings::save(app, &s);
        crate::emit_state(app);
    }
}

/// Reads the account again in the background (fresh clans and linked game accounts for the account boxes).
pub fn refresh_soon(app: &AppHandle) {
    if token(app).is_none() {
        return;
    }
    let a = app.clone();
    tauri::async_runtime::spawn(async move {
        refresh(&a).await;
    });
}

fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The sidebar follows the tab you're on (Pat, Dec 12): a saved account in a clan switches the Clan Corner panels to
/// that clan, and the Dashboard to its linked account. Called after every tab change; does nothing unless it changed.
/// The troop calculator keeps a most-recently-used profile list per game account: tells it when you switch to
/// another saved account's tab (other tabs, like YouTube, leave it on the last account).
pub fn troops_follow(app: &AppHandle) {
    let slot = {
        let st = app.state::<Mutex<Browser>>();
        let b = st.lock().unwrap();
        let Some(t) = b.active.and_then(|a| b.tabs.iter().find(|t| t.id == a)) else { return };
        if !b.settings.saved_accounts.iter().any(|a| a.slot == t.account) {
            return;
        }
        t.account
    };
    {
        let mut cur = TROOPS_ACCT.lock().unwrap();
        if *cur == Some(slot) {
            return;
        }
        *cur = Some(slot);
    }
    send_troops_account(app);
}

/// Tells the troop calculator and march helper panels (if open) which game account it's for.
pub fn send_troops_account(app: &AppHandle) {
    let Some(slot) = *TROOPS_ACCT.lock().unwrap() else { return };
    for label in ["side-cc-troops", "side-cc-march"] {
        if let Some(wv) = app.get_webview(label) {
            let _ = wv.eval(format!("window.__respawnSlot='{slot}';window.__respawnTroopsAccount&&window.__respawnTroopsAccount('{slot}')"));
        }
    }
}

pub fn follow_active(app: &AppHandle) {
    let target = {
        let st = app.state::<Mutex<Browser>>();
        let b = st.lock().unwrap();
        let Some(t) = b.active.and_then(|a| b.tabs.iter().find(|t| t.id == a)) else { return };
        let Some(acc) = b.settings.saved_accounts.iter().find(|a| a.slot == t.account && a.clan_id != 0) else { return };
        let paired = (acc.game_account_id != 0).then(|| acc.game_account_name.clone()).filter(|n| !n.is_empty());
        // Not paired: a linked account in that clan with the saved account's name (or the tab's name) counts.
        let city = paired.or_else(|| {
            let cached = ACCOUNT.lock().unwrap();
            let clan = cached.as_ref()?.clans.iter().find(|c| c.id == acc.clan_id)?;
            let names = [Some(acc.name.as_str()), t.name.as_deref()];
            clan.accounts
                .iter()
                .find(|g| names.iter().flatten().any(|n| n.trim().eq_ignore_ascii_case(g.name.trim())))
                .map(|g| g.name.clone())
        });
        (acc.clan_id, city)
    };
    {
        let mut f = FOLLOW.lock().unwrap();
        if f.as_ref() == Some(&target) {
            return;
        }
        *f = Some(target.clone());
    }
    let (clan, city) = target;
    // Remember it as the sidebar's clan (also for when Respawn starts again) and show it in the account menu.
    let changed = {
        let st = app.state::<Mutex<Browser>>();
        let mut b = st.lock().unwrap();
        (b.settings.clan_corner_clan != clan).then(|| {
            b.settings.clan_corner_clan = clan;
            b.settings.clone()
        })
    };
    if let Some(s) = changed {
        crate::settings::save(app, &s);
    }
    let acct = {
        let mut cached = ACCOUNT.lock().unwrap();
        match cached.as_mut() {
            Some(a) if a.clans.iter().any(|c| c.id == clan) && a.clan != clan => {
                a.clan = clan;
                Some(a.clone())
            }
            _ => None,
        }
    };
    if let Some(a) = acct {
        let _ = app.emit("cc-account", a);
    }
    // Open panels switch in place when they can (same clan: just the city), else load the clan's page.
    let city_js = serde_json::to_string(&city).unwrap_or_else(|_| "null".into());
    for (label, wv) in app.webviews() {
        let Some(panel) = label.strip_prefix("side-").filter(|p| shows_clan(p)) else { continue };
        let Some(url) = panel_url(app, panel) else { continue };
        let url_js = serde_json::to_string(&url).unwrap_or_default();
        let _ = wv.eval(format!(
            "(function(c,city,url){{try{{if(window.__respawnShow&&window.__respawnShow(c,city))return}}catch(e){{}}location.href=url}})({clan},{city_js},{url_js})"
        ));
    }
}
