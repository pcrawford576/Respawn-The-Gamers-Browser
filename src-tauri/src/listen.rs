//! Listens to what Total Battle's chat server tells the game in the open game tabs, for the chat notifications (chat.rs).
//! Listening only, and only to the chat: the game server's own replies aren't read.
//!
//! A hidden page stops drawing, and with it the game goes quiet. `awake_js` keeps it going, slowly.

use crate::chat::{self, Chat};
use crate::{recorder, Browser};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Manager, Url, Webview};

/// No replies are read, so next to none are kept.
const NETWORK_SETTINGS: &str = r#"{"maxTotalBufferSize":262144,"maxResourceBufferSize":65536}"#;

fn is_game(url: &str) -> bool {
    Url::parse(url).ok().and_then(|u| u.host_str().map(|h| h == "totalbattle.com" || h.ends_with(".totalbattle.com"))) == Some(true)
}

// ---------- the tabs being listened to ----------

struct Watch {
    /// Its own number: a tab that slept comes back as a new page.
    serial: u64,
    tab: u32,
    tx: Mutex<Sender<Msg>>,
}

enum Msg {
    Event { name: &'static str, json: String },
    End,
}

static WATCHES: Mutex<Option<HashMap<u32, Arc<Watch>>>> = Mutex::new(None);
static SERIAL: AtomicU64 = AtomicU64::new(1);
/// One change at a time.
static CHANGING: Mutex<()> = Mutex::new(());

fn watch_of(tab: u32) -> Option<Arc<Watch>> {
    WATCHES.lock().unwrap().as_ref()?.get(&tab).cloned()
}

impl Watch {
    fn send(&self, m: Msg) {
        let _ = self.tx.lock().unwrap().send(m);
    }
}

/// Starts listening to the game tabs when chat notifications are on, and stops the rest. Off the main thread.
fn sync(app: &AppHandle) {
    let _one = CHANGING.lock().unwrap();
    let games = if chat::on(app) { games(app) } else { vec![] };
    let old: Vec<Arc<Watch>> = {
        let mut w = WATCHES.lock().unwrap();
        let w = w.get_or_insert_with(HashMap::new);
        let gone: Vec<u32> = w.keys().copied().filter(|id| !games.contains(id)).collect();
        gone.iter().filter_map(|id| w.remove(id)).collect()
    };
    for w in old {
        w.send(Msg::End);
        browser::forget(app, w.serial, Some(w.tab));
    }
    for tab in games {
        if watch_of(tab).is_some() {
            continue;
        }
        let Some(wv) = app.get_webview(&format!("tab-{tab}")) else { continue };
        let (tx, rx) = channel();
        let w = Arc::new(Watch { serial: SERIAL.fetch_add(1, Ordering::Relaxed), tab, tx: Mutex::new(tx.clone()) });
        WATCHES.lock().unwrap().get_or_insert_with(HashMap::new).insert(tab, w.clone());
        let (a, v) = (app.clone(), wv.clone());
        std::thread::spawn(move || read_loop(a, v, tab, rx));
        browser::listen(&wv, w.serial, tx, !recorder::recording(tab));
    }
}

/// The open game tabs that aren't asleep.
fn games(app: &AppHandle) -> Vec<u32> {
    let st = app.state::<Mutex<Browser>>();
    let b = st.lock().unwrap();
    b.tabs.iter().filter(|t| !t.discarded && is_game(&t.url)).map(|t| t.id).collect()
}

pub fn sync_soon(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || sync(&app));
}

/// A tab started loading a page.
pub fn loading(app: &AppHandle) {
    sync_soon(app);
}

/// The tab's page is being made anew (it was asleep): what was listening went with the old one.
pub fn new_page(app: &AppHandle, tab: u32) {
    let old = WATCHES.lock().unwrap().as_mut().and_then(|w| w.remove(&tab));
    if let Some(w) = old {
        w.send(Msg::End);
        browser::forget(app, w.serial, None);
    }
}

/// A recording ended, which turned the tab's network events off.
pub fn recording_ended(app: &AppHandle, tab: u32) {
    if let (Some(_), Some(wv)) = (watch_of(tab), app.get_webview(&format!("tab-{tab}"))) {
        browser::enable(&wv);
    }
}

fn read_loop(app: AppHandle, wv: Webview, tab: u32, rx: Receiver<Msg>) {
    let mut talk = Chat::default();
    while let Ok(Msg::Event { name, json }) = rx.recv() {
        let Ok(e) = serde_json::from_str::<Value>(&json) else { continue };
        match name {
            "Network.webSocketFrameReceived" => {
                if let Some(note) = e["response"]["payloadData"].as_str().and_then(|said| talk.heard(said)) {
                    chat::arrived(&app, tab, note);
                }
            }
            // The game's frames and workers.
            "Target.attachedToTarget" => {
                if let (Some(sid), false) = (e["sessionId"].as_str(), recorder::recording(tab)) {
                    let sid = Some(sid.to_string());
                    recorder::browser::call(&wv, sid.clone(), "Network.enable", NETWORK_SETTINGS.into(), None);
                    recorder::browser::call(&wv, sid, "Target.setAutoAttach", recorder::AUTO_ATTACH.into(), None);
                }
            }
            _ => {}
        }
    }
}

/// The account's name, as on its tab.
pub fn tab_name(app: &AppHandle, tab: u32) -> String {
    let st = app.state::<Mutex<Browser>>();
    let b = st.lock().unwrap();
    let Some(t) = b.tabs.iter().find(|t| t.id == tab) else { return "your account".into() };
    let saved = b.settings.saved_accounts.iter().find(|a| a.slot == t.account).map(|a| a.name.clone());
    t.name.clone().or(saved).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| t.title.clone())
}

pub fn active_tab(app: &AppHandle) -> Option<u32> {
    app.state::<Mutex<Browser>>().lock().unwrap().active
}

// ---------- keeping the game going ----------

/// Chat notifications were turned on or off: tells the open game tabs, and starts or stops listening.
pub fn settings_changed(app: &AppHandle) {
    let awake = chat::on(app);
    for id in games(app) {
        if let Some(wv) = app.get_webview(&format!("tab-{id}")) {
            let _ = wv.eval(format!("window.__respawnAwake && window.__respawnAwake({awake})"));
        }
    }
    sync_soon(app);
}

/// Keeps the game going (twice a second) while its tab is hidden. Does nothing on other sites or while it's off.
pub fn awake_js(on: bool) -> String {
    include_str!("gameawake.js").replace("__ON__", if on { "true" } else { "false" })
}

// ---------- listening ----------

#[cfg(windows)]
mod browser {
    use super::{Msg, NETWORK_SETTINGS};
    use crate::recorder::{self, AUTO_ATTACH};
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::sync::mpsc::Sender;
    use tauri::{AppHandle, Manager, Webview};
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2DevToolsProtocolEventReceiver;
    use webview2_com::{take_pwstr, DevToolsProtocolEventReceivedEventHandler};
    use windows_core::{HSTRING, PWSTR};

    const EVENTS: &[&str] = &["Target.attachedToTarget", "Network.webSocketFrameReceived"];

    type Listening = Vec<(ICoreWebView2DevToolsProtocolEventReceiver, i64)>;
    thread_local! {
        /// By watch (WebView2 lives on the main thread).
        static LISTENING: RefCell<HashMap<u64, Listening>> = RefCell::new(HashMap::new());
    }

    pub fn listen(wv: &Webview, serial: u64, tx: Sender<Msg>, turn_on: bool) {
        let _ = wv.with_webview(move |pw| unsafe {
            let Ok(core) = pw.controller().CoreWebView2() else { return };
            for name in EVENTS.iter().copied() {
                let Ok(receiver) = core.GetDevToolsProtocolEventReceiver(&HSTRING::from(name)) else { continue };
                let tx = tx.clone();
                let handler = DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let mut text = PWSTR::null();
                    args.ParameterObjectAsJson(&mut text)?;
                    let json = take_pwstr(text);
                    let _ = tx.send(Msg::Event { name, json });
                    Ok(())
                }));
                let mut token = 0i64;
                if receiver.add_DevToolsProtocolEventReceived(&handler, &mut token).is_ok() {
                    LISTENING.with(|l| l.borrow_mut().entry(serial).or_default().push((receiver, token)));
                }
            }
        });
        // (a recording that's on has turned them on already, with room for more)
        if turn_on {
            enable(wv);
        }
    }

    pub fn enable(wv: &Webview) {
        recorder::browser::call(wv, None, "Network.enable", NETWORK_SETTINGS.into(), None);
        recorder::browser::call(wv, None, "Target.setAutoAttach", AUTO_ATTACH.into(), None);
    }

    /// Stops listening; with `tab`, its page is still there and its network events are turned off.
    pub fn forget(app: &AppHandle, serial: u64, tab: Option<u32>) {
        let _ = app.run_on_main_thread(move || {
            let old = LISTENING.with(|l| l.borrow_mut().remove(&serial));
            for (receiver, token) in old.into_iter().flatten() {
                let _ = unsafe { receiver.remove_DevToolsProtocolEventReceived(token) };
            }
        });
        let Some(wv) = tab.filter(|t| !recorder::recording(*t)).and_then(|t| app.get_webview(&format!("tab-{t}"))) else { return };
        let off = r#"{"autoAttach":false,"waitForDebuggerOnStart":false,"flatten":true}"#;
        recorder::browser::call(&wv, None, "Target.setAutoAttach", off.into(), None);
        recorder::browser::call(&wv, None, "Network.disable", "{}".into(), None);
    }
}

#[cfg(not(windows))]
mod browser {
    use super::Msg;
    use std::sync::mpsc::Sender;
    use tauri::{AppHandle, Webview};
    pub fn listen(_wv: &Webview, _serial: u64, _tx: Sender<Msg>, _turn_on: bool) {}
    pub fn enable(_wv: &Webview) {}
    pub fn forget(_app: &AppHandle, _serial: u64, _tab: Option<u32>) {}
}
