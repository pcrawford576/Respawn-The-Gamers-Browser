use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tauri::AppHandle;

/// A named login you can reopen even after its tab was closed.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct SavedAccount {
    /// Login storage slot (see `account_dir`).
    pub slot: u32,
    pub name: String,
    /// Page to open it on (last page the account's tab was on).
    pub url: String,
    /// Clan Corner clan it's grouped under (0 = no clan), and that clan's name (kept for when signed out).
    pub clan_id: i64,
    pub clan_name: String,
    /// The Clan Corner linked game account it's paired with (0 = none), and that account's name.
    pub game_account_id: i64,
    pub game_account_name: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    /// duckduckgo | google | bing | brave
    pub search_engine: String,
    /// Network-level ad/tracker blocking (applies on restart).
    pub adblock: bool,
    /// Automatically unload background tabs (RAM cap, idle timer, Game Mode).
    /// Off by default: background tabs hibernate but stay loaded.
    pub auto_unload: bool,
    /// When the browser uses more RAM than this, the least-recently-used
    /// background tab is put to sleep.
    pub mem_cap_mb: u64,
    /// Tighter cap used while Game Mode is on.
    pub game_mem_cap_mb: u64,
    /// Sleep background tabs untouched for this many minutes (0 = never).
    pub discard_idle_min: u64,
    /// Max renderer processes (0 = Chromium default). Applies on restart.
    pub renderer_limit: u32,
    /// Extra domains to block, one per entry. Applies on restart.
    pub extra_blocked: Vec<String>,
    /// Remember visited sites for address-bar autofill.
    pub save_history: bool,
    /// Reopen the tabs you had open last time.
    pub restore_session: bool,
    /// Q / W switch to the previous / next tab, even inside pages.
    pub tab_keys: bool,
    /// Number of account slots created (1 = only the main account).
    pub accounts: u32,
    /// Names you gave account slots (older versions; no longer shown on tabs).
    pub account_names: std::collections::BTreeMap<u32, String>,
    /// Every tab you open gets its own login storage, so tabs can be signed in
    /// to different accounts of the same site.
    pub isolate_tabs: bool,
    /// One-time upgrade of tabs that used to share the main login has run.
    pub isolation_migrated: bool,
    /// Named accounts (logins kept even when their tab is closed).
    pub saved_accounts: Vec<SavedAccount>,
    /// Discord: servers/channels in the Chat sidebar, conversation in one tab.
    pub discord_split: bool,
    /// Your DeepL API key (stored only in this settings file on your PC).
    pub deepl_key: String,
    /// Language incoming chat is translated into (DeepL code, e.g. EN-US).
    pub translate_to: String,
    /// Language Alt+T translates your own message into.
    pub reply_lang: String,
    /// Translate new chat messages automatically.
    pub auto_translate: bool,
    /// Keyboard shortcuts: action -> keys (e.g. "next_tab" -> "W").
    pub keybinds: std::collections::BTreeMap<String, String>,
    /// Which round of default-key changes the saved shortcuts have had (keys::upgrade).
    /// Missing in older settings files, so it reads as 0 there.
    #[serde(default)]
    pub keys_rev: u32,
    /// Last version whose "What's new" notes you've seen.
    pub last_seen_version: String,
    /// Auto clicker: milliseconds between left clicks.
    pub autoclick_ms: u64,
    /// Clan Corner website the toolbar's Clan Corner account signs in to.
    pub clan_corner_url: String,
    /// Clan the Clan Corner sidebar shows (0 = your first clan).
    pub clan_corner_clan: i64,
    /// Width you dragged each sidebar panel to (logical pixels), by panel id.
    pub panel_widths: std::collections::BTreeMap<String, f64>,
    /// Order of the clan groups in the saved accounts list (clan ids; clans not listed come after).
    pub clan_order: Vec<i64>,
    /// The tab strip shows every tab instead of only the clan of the tab you're on.
    pub tabs_all: bool,
    /// Per clan: the saved account (slot) you were last on, so "Go to this clan" can reopen it.
    pub clan_last_account: std::collections::BTreeMap<i64, u32>,
    /// Clan picker: each clan opens a submenu of its accounts (true), or clicking a clan just goes to it (false).
    pub clan_submenus: bool,
    /// Private messages in Total Battle: Windows notification, and the taskbar icon, tab and clan flash (chat.rs).
    pub chat_alerts: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            search_engine: "duckduckgo".into(),
            adblock: true,
            auto_unload: false,
            mem_cap_mb: 3000,
            game_mem_cap_mb: 1500,
            discard_idle_min: 30,
            renderer_limit: 0,
            extra_blocked: vec![],
            save_history: true,
            restore_session: true,
            tab_keys: true,
            accounts: 1,
            account_names: Default::default(),
            isolate_tabs: true,
            isolation_migrated: false,
            saved_accounts: vec![],
            discord_split: true,
            deepl_key: String::new(),
            translate_to: "EN-US".into(),
            reply_lang: "DE".into(),
            auto_translate: true,
            keybinds: crate::keys::defaults(),
            keys_rev: crate::keys::KEYS_REV,
            last_seen_version: String::new(),
            autoclick_ms: 100,
            clan_corner_url: crate::clancorner::DEFAULT_SITE.into(),
            clan_corner_clan: 0,
            panel_widths: Default::default(),
            clan_order: vec![],
            tabs_all: false,
            clan_last_account: Default::default(),
            clan_submenus: true,
            chat_alerts: true,
        }
    }
}

fn path(app: &AppHandle) -> Option<PathBuf> {
    crate::portable::config_dir(app).map(|d| d.join("settings.json"))
}

pub fn load(app: &AppHandle) -> Settings {
    let mut s: Settings = path(app)
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    crate::keys::upgrade(&mut s.keybinds, &mut s.keys_rev);
    crate::keys::complete(&mut s.keybinds);
    s
}

pub fn save(app: &AppHandle, s: &Settings) {
    if let Some(p) = path(app) {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_string_pretty(s) {
            let _ = std::fs::write(p, json);
        }
    }
}

pub fn search_url(engine: &str, query: &str) -> String {
    let q: String = query
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            b' ' => "+".to_string(),
            _ => format!("%{:02X}", b),
        })
        .collect();
    match engine {
        "google" => format!("https://www.google.com/search?q={q}"),
        "bing" => format!("https://www.bing.com/search?q={q}"),
        "brave" => format!("https://search.brave.com/search?q={q}"),
        _ => format!("https://duckduckgo.com/?q={q}"),
    }
}

/// Saved accounts by clan group, in your order: clan groups as in `clan_order` (then in the order they first appear),
/// accounts in list order, and accounts without a clan last. (clan id, clan name, accounts)
pub fn account_groups(s: &Settings) -> Vec<(i64, String, Vec<SavedAccount>)> {
    let mut ids: Vec<i64> = s.clan_order.iter().copied().filter(|id| s.saved_accounts.iter().any(|a| a.clan_id == *id)).collect();
    for a in &s.saved_accounts {
        if a.clan_id != 0 && !ids.contains(&a.clan_id) {
            ids.push(a.clan_id);
        }
    }
    let mut groups: Vec<(i64, String, Vec<SavedAccount>)> = ids
        .into_iter()
        .map(|id| {
            let list: Vec<SavedAccount> = s.saved_accounts.iter().filter(|a| a.clan_id == id).cloned().collect();
            let name = list.iter().map(|a| a.clan_name.clone()).find(|n| !n.is_empty()).unwrap_or_else(|| format!("Clan {id}"));
            (id, name, list)
        })
        .collect();
    let none: Vec<SavedAccount> = s.saved_accounts.iter().filter(|a| a.clan_id == 0).cloned().collect();
    if !none.is_empty() {
        groups.push((0, String::new(), none));
    }
    groups
}

/// The clan group a tab belongs to: its saved account's clan, or 0 (Other tabs: no clan, or not a saved account).
pub fn tab_group(s: &Settings, account: u32) -> i64 {
    s.saved_accounts.iter().find(|a| a.slot == account).map(|a| a.clan_id).unwrap_or(0)
}

/// A clan group's name (from its saved accounts), or "Other tabs" for group 0.
pub fn group_name(s: &Settings, id: i64) -> String {
    if id == 0 {
        return "Other tabs".into();
    }
    s.saved_accounts
        .iter()
        .find(|a| a.clan_id == id && !a.clan_name.is_empty())
        .map(|a| a.clan_name.clone())
        .unwrap_or_else(|| format!("Clan {id}"))
}

/// Clan groups in your order (Manage saved accounts), then any others, with Other tabs last.
pub fn group_order(s: &Settings) -> Vec<i64> {
    let mut ids: Vec<i64> = account_groups(s).into_iter().map(|(id, _, _)| id).filter(|id| *id != 0).collect();
    ids.push(0);
    ids
}
