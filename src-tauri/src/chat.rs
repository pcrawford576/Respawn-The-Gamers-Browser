//! Chat notifications: when somebody sends one of your Total Battle accounts a private message, Windows shows a
//! notification (clan, account, message), Respawn's taskbar icon flashes, and so do the account's tab and its clan in
//! the tab strip until you go to that tab. Clicking the notification takes you there.
//!
//! - It reads what the game's chat server (Sendbird) tells the game, along with Attack Alert (attack.rs does the
//!   listening). Nothing is sent, and nothing is marked as read. Messages aren't saved or sent anywhere by Respawn.
//! - Only private messages: clan, realm and group rooms are "super" channels, private ones aren't.
//! - Not for the tab you're looking at: there the game shows the message itself.

use crate::{attack, settings, Browser};
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Manager, UserAttentionType};

/// The longest message shown in a notification (Windows cuts it off well before this).
const LONGEST: usize = 300;

/// Turned on in Settings.
pub fn on(app: &AppHandle) -> bool {
    app.state::<Mutex<Browser>>().lock().unwrap().settings.chat_alerts
}

// ---------- reading the chat server's messages ----------

/// A private message somebody sent this account.
#[derive(Debug, PartialEq, Clone)]
pub struct Note {
    pub id: u64,
    /// Who it's for (the chat server's user id), if known.
    pub to: Option<String>,
    /// The sender's in-game name.
    pub from: String,
    pub text: String,
}

/// One tab's chat.
#[derive(Default)]
pub struct Chat {
    /// The account's own id on the chat server, to tell its own messages apart.
    me: Option<String>,
}

impl Chat {
    /// Something the chat server said: four letters for what it is, then its contents (`MESG{"channel_id":…}`).
    pub fn heard(&mut self, frame: &str) -> Option<Note> {
        let kind = frame.get(..4)?;
        if !matches!(kind, "LOGI" | "READ" | "MESG") {
            return None;
        }
        let v: Value = serde_json::from_str(frame[4..].trim()).ok()?;
        if kind == "LOGI" {
            if let Some(id) = v["user_id"].as_str() {
                self.me = Some(id.to_string());
            }
            return None;
        }
        let user = &v["user"];
        let sender = user["guest_id"].as_str().unwrap_or("");
        // The answer to something this page did carries the page's own number for it.
        if v["req_id"].as_str().is_some_and(|r| !r.is_empty()) {
            if !sender.is_empty() {
                self.me = Some(sender.to_string());
            }
            return None;
        }
        let private = v["channel_type"] == "group" && v["is_super"] == false && v["custom_type"] == "user";
        let hidden = v["silent"] == true || user["is_blocked_by_me"] == true;
        // (sent from this account somewhere else, like the phone)
        let own = self.me.as_deref() == Some(sender);
        if kind != "MESG" || !private || hidden || own {
            return None;
        }
        Some(Note {
            id: v["msg_id"].as_u64()?,
            to: self.me.clone(),
            from: user["name"].as_str().filter(|n| !n.trim().is_empty()).unwrap_or("Somebody").trim().to_string(),
            text: one_line(v["message"].as_str().unwrap_or("")),
        })
    }
}

/// On one line, not too long, and only characters that are allowed in a notification.
fn one_line(s: &str) -> String {
    let clean: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let line = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= LONGEST {
        return line;
    }
    line.chars().take(LONGEST).chain(['…']).collect()
}

// ---------- telling you ----------

/// The same account can be open in two tabs: one notification per message.
fn first_time(note: &Note) -> bool {
    static SHOWN: Mutex<VecDeque<(Option<String>, u64)>> = Mutex::new(VecDeque::new());
    let key = (note.to.clone(), note.id);
    let mut shown = SHOWN.lock().unwrap();
    if shown.contains(&key) {
        return false;
    }
    shown.push_back(key);
    if shown.len() > 200 {
        shown.pop_front();
    }
    true
}

/// A private message came in on this tab. Off the main thread.
pub fn arrived(app: &AppHandle, tab: u32, note: Note) {
    if !on(app) || (attack::active_tab(app) == Some(tab) && in_front(app)) {
        return;
    }
    let account = attack::tab_name(app, tab);
    let clan = {
        let st = app.state::<Mutex<Browser>>();
        let mut b = st.lock().unwrap();
        let Some(t) = b.tabs.iter_mut().find(|t| t.id == tab) else { return };
        t.chats += 1;
        let slot = t.account;
        match settings::tab_group(&b.settings, slot) {
            0 => "Total Battle".to_string(),
            id => settings::group_name(&b.settings, id),
        }
    };
    crate::emit_state(app);
    clear_when_seen(app);
    if !first_time(&note) {
        return;
    }
    // The taskbar icon flashes until you come to Respawn.
    if let Some(w) = app.get_window("main") {
        let _ = w.request_user_attention(Some(UserAttentionType::Critical));
    }
    let text = if note.text.is_empty() { "sent a message".to_string() } else { note.text };
    toast::show(app, tab, [&clan, &account, &format!("{}: {text}", note.from)]);
}

/// Waits for you to look at the tabs with new messages, and stops their flashing.
fn clear_when_seen(app: &AppHandle) {
    static WAITING: AtomicBool = AtomicBool::new(false);
    if WAITING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(300));
        let front = in_front(&app);
        let (seen, left) = {
            let st = app.state::<Mutex<Browser>>();
            let mut b = st.lock().unwrap();
            let active = b.active.filter(|_| front);
            let mut seen = false;
            for t in b.tabs.iter_mut().filter(|t| t.chats > 0 && Some(t.id) == active) {
                t.chats = 0;
                seen = true;
            }
            let left = b.tabs.iter().any(|t| t.chats > 0);
            if !left {
                // (with the tabs still locked, so a message coming in now starts a new wait)
                WAITING.store(false, Ordering::SeqCst);
            }
            (seen, left)
        };
        if seen {
            crate::emit_state(&app);
        }
        if !left {
            return;
        }
    });
}

/// Turned off: nothing flashes any more.
pub fn clear_all(app: &AppHandle) {
    let st = app.state::<Mutex<Browser>>();
    st.lock().unwrap().tabs.iter_mut().for_each(|t| t.chats = 0);
}

/// Respawn is the program you're using.
fn in_front(app: &AppHandle) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
        let main = app.get_window("main").and_then(|w| w.hwnd().ok()).map(|h| h.0 as isize);
        main == Some(unsafe { GetForegroundWindow() } as isize)
    }
    #[cfg(not(windows))]
    {
        app.get_window("main").and_then(|w| w.is_focused().ok()).unwrap_or(false)
    }
}

/// The notification was clicked.
#[cfg(windows)]
fn go_to(app: &AppHandle, tab: u32) {
    if let Some(w) = app.get_window("main") {
        if w.is_minimized().unwrap_or(false) {
            let _ = w.unminimize();
        }
        let _ = w.set_focus();
    }
    crate::do_activate_tab(app, tab);
}

/// Three lines of text as a Windows notification.
#[cfg(any(windows, test))]
fn toast_xml(lines: [&str; 3]) -> String {
    let safe = |s: &str| one_line(s).replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let text: String = lines.iter().map(|l| format!("<text>{}</text>", safe(l))).collect();
    format!("<toast><visual><binding template=\"ToastGeneric\">{text}</binding></visual></toast>")
}

#[cfg(windows)]
mod toast {
    use crate::portable;
    use std::collections::VecDeque;
    use std::sync::{Mutex, Once};
    use tauri::AppHandle;
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Foundation::TypedEventHandler;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    use windows_core::{Result, HSTRING};

    /// Respawn's name for Windows' notifications (the installer's uninstall removes it).
    const APP: &str = "gg.respawn.browser";
    const ICON: &[u8] = include_bytes!("../icons/128x128.png");

    /// Clicks on a notification only arrive while it's kept.
    static KEPT: Mutex<VecDeque<ToastNotification>> = Mutex::new(VecDeque::new());

    pub fn show(app: &AppHandle, tab: u32, lines: [&str; 3]) {
        if let Err(e) = try_show(app, tab, lines) {
            eprintln!("couldn't show the notification: {e}");
        }
    }

    fn try_show(app: &AppHandle, tab: u32, lines: [&str; 3]) -> Result<()> {
        let xml = XmlDocument::new()?;
        xml.LoadXml(&HSTRING::from(super::toast_xml(lines)))?;
        let toast = ToastNotification::CreateToastNotification(&xml)?;
        let a = app.clone();
        toast.Activated(&TypedEventHandler::new(move |_, _| {
            let a = a.clone();
            std::thread::spawn(move || super::go_to(&a, tab));
            Ok(())
        }))?;
        let notifier = if portable::is_store() {
            ToastNotificationManager::CreateToastNotifier()?
        } else {
            static ONCE: Once = Once::new();
            ONCE.call_once(|| register(app));
            ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP))?
        };
        notifier.Show(&toast)?;
        let mut kept = KEPT.lock().unwrap();
        kept.push_back(toast);
        if kept.len() > 30 {
            kept.pop_front();
        }
        Ok(())
    }

    /// Windows only shows notifications of programs it knows: gives it Respawn's name and icon (this user only).
    fn register(app: &AppHandle) {
        set("DisplayName", "Respawn");
        let Some(icon) = portable::config_dir(app).map(|d| d.join("notification.png")) else { return };
        if icon.is_file() || std::fs::write(&icon, ICON).is_ok() {
            set("IconUri", &icon.to_string_lossy());
        }
    }

    fn set(name: &str, value: &str) {
        use windows_sys::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (key, name, value) = (wide(&format!(r"Software\Classes\AppUserModelId\{APP}")), wide(name), wide(value));
        let size = (value.len() * 2) as u32;
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_SZ, value.as_ptr().cast(), size) };
    }
}

#[cfg(not(windows))]
mod toast {
    pub fn show(_app: &tauri::AppHandle, _tab: u32, _lines: [&str; 3]) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOGIN: &str = r#"LOGI{"user_id":"tb:1","nickname":"Basketkase","ping_interval":15}"#;

    fn message(from: &str, name: &str, more: &str) -> String {
        format!(
            r#"MESG{{"channel_id":3,"user":{{"name":"{name}","guest_id":"{from}","is_blocked_by_me":false}},"silent":false,"channel_type":"group","custom_type":"user","message":"Hi\n there","msg_id":17{more}}}
"#
        )
    }

    #[test]
    fn private_message() {
        let mut c = Chat::default();
        assert_eq!(c.heard(LOGIN), None);
        let n = c.heard(&message("tb:2", "Elynnu", r#","is_super":false"#)).unwrap();
        assert_eq!(n, Note { id: 17, to: Some("tb:1".into()), from: "Elynnu".into(), text: "Hi there".into() });
    }

    #[test]
    fn not_your_own() {
        let mut c = Chat::default();
        // Sent from this page, before knowing who you are.
        assert_eq!(c.heard(&message("tb:1", "Basketkase", r#","is_super":false,"req_id":"5""#)), None);
        // Sent from your phone.
        assert_eq!(c.heard(&message("tb:1", "Basketkase", r#","is_super":false"#)), None);
        assert!(c.heard(&message("tb:2", "Elynnu", r#","is_super":false"#)).is_some());
    }

    #[test]
    fn not_rooms_or_other_things() {
        let mut c = Chat::default();
        assert_eq!(c.heard(&message("tb:2", "Elynnu", r#","is_super":true"#)), None);
        for f in ["", "ping message", "PONG{\"ts\":1}", "MESG", "MESG{", "é", "ééé"] {
            assert_eq!(c.heard(f), None);
        }
    }

    #[test]
    fn toast_text() {
        let x = toast_xml(["[WoS] Us & Them", "Basketkase", "Elynnu: <3\u{1}"]);
        assert!(x.contains("<text>[WoS] Us &amp; Them</text><text>Basketkase</text><text>Elynnu: &lt;3</text>"));
    }

    /// Run with a Recording window's network file: RESPAWN_REC=… cargo test
    #[test]
    fn recorded() {
        let Ok(path) = std::env::var("RESPAWN_REC") else { return };
        let mut c = Chat::default();
        let mut found = vec![];
        for l in std::fs::read_to_string(path).unwrap().lines() {
            let v: Value = serde_json::from_str(l).unwrap();
            if v["kind"] == "ws-in" {
                // (the recorder hides some values as bare ***)
                found.extend(v["text"].as_str().and_then(|t| c.heard(&t.replace(":***", ":null"))));
            }
        }
        println!("{found:?}");
        assert_eq!(found.len(), 1);
    }
}
