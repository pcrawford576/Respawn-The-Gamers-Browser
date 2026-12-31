//! Attack Alert: when somebody marches on one of your trees or your city, Respawn goes to that account's tab and opens
//! the place that's being attacked. It never sends or recalls troops: what to do about it is up to you.
//!
//! - It reads what the game's server tells the game (the same way the recorder does: listening only). The game follows
//!   your armies' squares wherever the map is, so this works for tabs in the background too. attack_data.rs decides.
//! - To open the tree it clicks the game's own "Show" button in the queue at the top. (Show on the red "Enemy march" row
//!   goes to the attacker, so it takes your army's row.) It looks for the buttons in a picture of the page, and knows it
//!   has the right one when the game asks its server about that tree. If not, it closes the window and tries the next.
//! - A hidden page stops drawing, and with it the game stops asking its server. `awake_js` keeps it going, slowly.
//!
//! For the same two accounts as the Battle Center (march.rs), and off until turned on with the button in the left bar.
//! The listening here is also what the chat notifications (chat.rs, for everybody) use.

use crate::attack_data::{self, Attack, Board, Row};
use crate::chat::{self, Chat};
use crate::{clancorner, recorder, settings, Browser};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, Url, UserAttentionType, Webview};

/// The game's replies are small; this only has to hold them until they're read.
const NETWORK_SETTINGS: &str = r#"{"maxTotalBufferSize":67108864,"maxResourceBufferSize":16777216}"#;
/// With only the chat notifications on no replies are read, so next to none are kept.
const NETWORK_SETTINGS_CHAT: &str = r#"{"maxTotalBufferSize":262144,"maxResourceBufferSize":65536}"#;
/// The tabs are being watched for attacks too (not only for chat).
static ATTACKS: AtomicBool = AtomicBool::new(false);

fn network_settings() -> &'static str {
    if ATTACKS.load(Ordering::SeqCst) { NETWORK_SETTINGS } else { NETWORK_SETTINGS_CHAT }
}

/// After going to an account, stay there this long before another attack may take you to a different one.
const STAY: Duration = Duration::from_secs(12);

/// Turned on, and the signed-in account has it.
fn on(app: &AppHandle) -> bool {
    let set = app.state::<Mutex<Browser>>().lock().unwrap().settings.attack_alert;
    set && clancorner::has_march()
}

fn is_game(url: &str) -> bool {
    Url::parse(url).ok().and_then(|u| u.host_str().map(|h| h == "totalbattle.com" || h.ends_with(".totalbattle.com"))) == Some(true)
}

/// Only the game's own server: "https://game-us59.totalbattle.com/…".
fn is_game_server(url: &str) -> bool {
    Url::parse(url).ok().and_then(|u| u.host_str().map(|h| h.starts_with("game-") && h.ends_with(".totalbattle.com"))) == Some(true)
}

// ---------- the tabs being watched ----------

pub struct Watch {
    /// Its own number: a tab that slept comes back as a new page.
    serial: u64,
    tab: u32,
    tx: Mutex<Sender<Msg>>,
    /// The last time the game's server said something.
    heard: Mutex<Option<Instant>>,
    /// The tree whose window should open, and whether the game asked about it.
    looking: Mutex<Option<i64>>,
    seen: AtomicBool,
}

pub enum Msg {
    Event { name: &'static str, json: String, session: Option<String> },
    Reply(Result<String, String>),
    Sent(Result<String, String>),
    /// The page is loading again.
    Fresh,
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

/// Starts watching the game tabs that should be, and stops the rest. Off the main thread.
fn sync(app: &AppHandle) {
    let _one = CHANGING.lock().unwrap();
    let attacks = on(app);
    // Watching for something else than before: start over.
    let anew = ATTACKS.swap(attacks, Ordering::SeqCst) != attacks;
    let games: Vec<u32> = if attacks || chat::on(app) {
        let st = app.state::<Mutex<Browser>>();
        let b = st.lock().unwrap();
        b.tabs.iter().filter(|t| !t.discarded && is_game(&t.url)).map(|t| t.id).collect()
    } else {
        vec![]
    };
    let old: Vec<Arc<Watch>> = {
        let mut w = WATCHES.lock().unwrap();
        let w = w.get_or_insert_with(HashMap::new);
        let gone: Vec<u32> = w.keys().copied().filter(|id| anew || !games.contains(id)).collect();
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
        let w = Arc::new(Watch {
            serial: SERIAL.fetch_add(1, Ordering::Relaxed),
            tab,
            tx: Mutex::new(tx.clone()),
            heard: Mutex::new(None),
            looking: Mutex::new(None),
            seen: AtomicBool::new(false),
        });
        WATCHES.lock().unwrap().get_or_insert_with(HashMap::new).insert(tab, w.clone());
        let (a, v, serial) = (app.clone(), wv.clone(), w.serial);
        std::thread::spawn(move || read_loop(a, v, w, rx));
        browser::listen(&wv, serial, tx, !recorder::recording(tab));
    }
}

pub fn sync_soon(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || sync(&app));
}

/// A tab started loading a page.
pub fn loading(app: &AppHandle, tab: u32) {
    if let Some(w) = watch_of(tab) {
        w.send(Msg::Fresh);
    }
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

// ---------- reading what the game's server says ----------

fn read_loop(app: AppHandle, wv: Webview, w: Arc<Watch>, rx: Receiver<Msg>) {
    let mut board = Board::default();
    let mut talk = Chat::default();
    // Requests to the game's server that aren't answered yet.
    let mut waiting: HashMap<String, ()> = HashMap::new();
    let key = |session: &Option<String>, id: &str| format!("{}|{id}", session.as_deref().unwrap_or(""));
    while let Ok(m) = rx.recv() {
        let found = match m {
            Msg::End => return,
            Msg::Fresh => {
                board = Board::default();
                waiting.clear();
                vec![]
            }
            Msg::Event { name: "Network.webSocketFrameReceived", json, .. } => {
                let said = serde_json::from_str::<Value>(&json).ok();
                let note = said.and_then(|e| talk.heard(e["response"]["payloadData"].as_str()?));
                if let Some(note) = note {
                    chat::arrived(&app, w.tab, note);
                }
                vec![]
            }
            // Only chat notifications are on: nothing else to read.
            Msg::Event { name, .. } if name.starts_with("Network.") && !ATTACKS.load(Ordering::SeqCst) => vec![],
            Msg::Event { name, json, session } => {
                let Ok(e) = serde_json::from_str::<Value>(&json) else { continue };
                let id = e["requestId"].as_str().unwrap_or("").to_string();
                match name {
                    "Target.attachedToTarget" => {
                        if let (Some(sid), false) = (e["sessionId"].as_str(), recorder::recording(w.tab)) {
                            let sid = Some(sid.to_string());
                            recorder::browser::call(&wv, sid.clone(), "Network.enable", network_settings().into(), None);
                            recorder::browser::call(&wv, sid, "Target.setAutoAttach", recorder::AUTO_ATTACH.into(), None);
                        }
                    }
                    "Network.requestWillBeSent" => {
                        let req = &e["request"];
                        if req["method"] == json!("POST") && is_game_server(req["url"].as_str().unwrap_or("")) {
                            waiting.insert(key(&session, &id), ());
                            // What the game asked is only needed to know whose tab it is, or which window opened.
                            if !board.knows_player() || w.looking.lock().unwrap().is_some() {
                                let tx = w.tx.lock().unwrap().clone();
                                let done: recorder::Answer = Box::new(move |r| drop(tx.send(Msg::Sent(r))));
                                let p = json!({ "requestId": id }).to_string();
                                recorder::browser::call(&wv, session, "Network.getRequestPostData", p, Some(done));
                            }
                        }
                    }
                    "Network.loadingFinished" => {
                        if waiting.remove(&key(&session, &id)).is_some() {
                            let tx = w.tx.lock().unwrap().clone();
                            let done: recorder::Answer = Box::new(move |r| drop(tx.send(Msg::Reply(r))));
                            let p = json!({ "requestId": id }).to_string();
                            recorder::browser::call(&wv, session, "Network.getResponseBody", p, Some(done));
                        }
                    }
                    "Network.loadingFailed" => drop(waiting.remove(&key(&session, &id))),
                    _ => {}
                }
                vec![]
            }
            Msg::Sent(r) => {
                let Some(b) = bytes(r, "postData") else { continue };
                if let Some(tree) = *w.looking.lock().unwrap() {
                    if b.windows(8).any(|x| x == tree.to_le_bytes()) {
                        w.seen.store(true, Ordering::SeqCst);
                    }
                }
                attack_data::player(&b).map(|me| board.set_player(me)).unwrap_or_default()
            }
            Msg::Reply(r) => {
                let Some(b) = bytes(r, "body") else { continue };
                *w.heard.lock().unwrap() = Some(Instant::now());
                board.reply(&b)
            }
        };
        for attack in found {
            announce(&app, w.tab, attack);
        }
    }
}

/// The contents from the browser's answer.
fn bytes(answer: Result<String, String>, field: &str) -> Option<Vec<u8>> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let v: Value = serde_json::from_str(&answer.ok()?).ok()?;
    let data = v[field].as_str()?;
    if v["base64Encoded"] == json!(true) {
        return STANDARD.decode(data).ok();
    }
    // One character per byte.
    data.chars().map(|c| u8::try_from(c as u32).ok()).collect()
}

// ---------- going there ----------

struct Job {
    tab: u32,
    attack: Attack,
    lands: Instant,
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

fn time_left(secs: u64) -> String {
    if secs >= 60 { format!("{} min {} s", secs / 60, secs % 60) } else { format!("{secs} s") }
}

fn tell(app: &AppHandle, text: String, secs: u64) {
    let _ = app.emit("attack", json!({ "text": text, "secs": secs }));
}

fn describe(app: &AppHandle, j: &Job) -> String {
    let what = if j.attack.tree.is_some() { "tree" } else { "city" };
    let left = j.lands.saturating_duration_since(Instant::now()).as_secs();
    format!("⚔ {}: attack on your {what} at X:{} Y:{}, lands in {}", tab_name(app, j.tab), j.attack.at.x, j.attack.at.y, time_left(left))
}

/// A new attack: says so right away, and puts it in line to go there.
fn announce(app: &AppHandle, tab: u32, attack: Attack) {
    static LINE: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();
    let lands = Instant::now() + Duration::from_secs(attack.left.clamp(0, 86_400) as u64);
    let j = Job { tab, attack, lands };
    tell(app, describe(app, &j), j.attack.left.max(0) as u64);
    alarm();
    if let Some(w) = app.get_window("main") {
        let _ = w.request_user_attention(Some(UserAttentionType::Critical));
    }
    let line = LINE.get_or_init(|| {
        let (tx, rx) = channel();
        let app = app.clone();
        std::thread::spawn(move || go_loop(app, rx));
        Mutex::new(tx)
    });
    let _ = line.lock().unwrap().send(j);
}

fn go_loop(app: AppHandle, rx: Receiver<Job>) {
    let mut last: Option<(u32, Instant)> = None;
    while let Ok(j) = rx.recv() {
        // Two accounts attacked at once: time to deal with the first one, unless the second one can't wait.
        if let Some((tab, at)) = last.filter(|(t, _)| *t != j.tab) {
            while at.elapsed() < STAY
                && active_tab(&app) == Some(tab)
                && j.lands.saturating_duration_since(Instant::now()) > Duration::from_secs(15)
            {
                std::thread::sleep(Duration::from_millis(250));
            }
        }
        if !on(&app) || Instant::now() >= j.lands || watch_of(j.tab).is_none() {
            continue;
        }
        if active_tab(&app) != Some(j.tab) {
            crate::do_activate_tab(&app, j.tab);
        }
        if let Some(w) = app.get_window("main") {
            if w.is_minimized().unwrap_or(false) {
                let _ = w.unminimize();
            }
        }
        last = Some((j.tab, Instant::now()));
        let Some(tree) = j.attack.tree else { continue };
        if !open_tree(&app, &j, tree) && active_tab(&app) == Some(j.tab) {
            let text = format!("{}. Couldn't open it: use Show on its Resource gathering row", describe(&app, &j));
            tell(&app, text, j.lands.saturating_duration_since(Instant::now()).as_secs());
        }
        last = Some((j.tab, Instant::now()));
    }
}

/// Opens the attacked tree's window with your army's "Show" button. Stops if you go to another tab.
fn open_tree(app: &AppHandle, j: &Job, tree: i64) -> bool {
    let (Some(w), Some(wv)) = (watch_of(j.tab), app.get_webview(&format!("tab-{}", j.tab))) else { return false };
    let until = j.lands.min(Instant::now() + Duration::from_secs(20));
    let mut tried: Vec<usize> = vec![];
    let mut empty = 0;
    std::thread::sleep(Duration::from_millis(500)); // a tab that was hidden draws again first
    while Instant::now() < until && active_tab(app) == Some(j.tab) && on(app) {
        // Behind a dialog of Respawn's, or minimized.
        if crate::page_area(app, j.tab).is_none() {
            std::thread::sleep(Duration::from_millis(300));
            continue;
        }
        let (rows, middle, unit) = look(&wv).unwrap_or_default();
        let yours: Vec<Row> = rows.iter().copied().filter(|r| !r.enemy).collect();
        // The red row shows the queue knows about the attack, so the rows won't move any more.
        if yours.is_empty() || yours.len() == rows.len() {
            empty += 1;
            if empty > 25 {
                return false;
            }
            std::thread::sleep(Duration::from_millis(300));
            continue;
        }
        // The likely row first, then the others from the top.
        let Some(n) = std::iter::once(j.attack.row).chain(0..yours.len()).find(|n| *n < yours.len() && !tried.contains(n)) else {
            return false;
        };
        tried.push(n);
        w.seen.store(false, Ordering::SeqCst);
        *w.looking.lock().unwrap() = Some(tree);
        click(&wv, middle + yours[n].x * unit, yours[n].y * unit);
        let clicked = Instant::now();
        while !w.seen.load(Ordering::SeqCst) && clicked.elapsed() < Duration::from_millis(1600) {
            std::thread::sleep(Duration::from_millis(40));
        }
        *w.looking.lock().unwrap() = None;
        if w.seen.load(Ordering::SeqCst) {
            return true;
        }
        if active_tab(app) == Some(j.tab) {
            escape(&wv); // another tree's window
            std::thread::sleep(Duration::from_millis(350));
        }
    }
    false
}

/// A command to the page, and its answer. Off the main thread.
fn ask(wv: &Webview, method: &'static str, params: Value) -> Option<Value> {
    let (tx, rx) = channel();
    let done: recorder::Answer = Box::new(move |r| drop(tx.send(r)));
    recorder::browser::call(wv, None, method, params.to_string(), Some(done));
    serde_json::from_str(&rx.recv_timeout(Duration::from_secs(4)).ok()?.ok()?).ok()
}

/// The queue's "Show" buttons, the page's middle, and how big the game's pixels are on the page.
fn look(wv: &Webview) -> Option<(Vec<Row>, f64, f64)> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let size = ask(wv, "Page.getLayoutMetrics", json!({}))?;
    let middle = (size["cssLayoutViewport"]["clientWidth"].as_f64()? / 2.0).floor();
    let (left, top, w, h) = attack_data::QUEUE;
    let clip = json!({ "x": middle + left, "y": top, "width": w, "height": h, "scale": 1 });
    let shot = ask(wv, "Page.captureScreenshot", json!({ "format": "png", "clip": clip }))?;
    let png = STANDARD.decode(shot["data"].as_str()?).ok()?;
    let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let step = match info.color_type {
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        _ => return None,
    };
    // Windows' display scaling makes the picture bigger than the page; the game may or may not scale with it.
    let scale = info.width as f64 / w;
    [1.0, 1.0 / scale].into_iter().find_map(|unit| {
        let rows = attack_data::rows(|x, y| {
            let (px, py) = ((x * unit - left) * scale, (y * unit - top) * scale);
            if px < 0.0 || py < 0.0 || px >= info.width as f64 || py >= info.height as f64 {
                return None;
            }
            let i = py as usize * info.line_size + px as usize * step;
            Some([*buf.get(i)?, *buf.get(i + 1)?, *buf.get(i + 2)?])
        });
        (!rows.is_empty()).then_some((rows, middle, unit))
    })
}

/// A click sent straight into the page: your own mouse stays where it is.
fn click(wv: &Webview, x: f64, y: f64) {
    let ev = |kind: &str, buttons: u8| {
        let button = if kind == "mouseMoved" { "none" } else { "left" };
        let p = json!({ "type": kind, "x": x, "y": y, "button": button, "buttons": buttons, "clickCount": 1 });
        recorder::browser::call(wv, None, "Input.dispatchMouseEvent", p.to_string(), None);
        std::thread::sleep(Duration::from_millis(70)); // the game looks once per picture it draws
    };
    ev("mouseMoved", 0);
    ev("mousePressed", 1);
    ev("mouseReleased", 0);
}

fn escape(wv: &Webview) {
    for kind in ["rawKeyDown", "keyUp"] {
        let p = json!({ "type": kind, "key": "Escape", "code": "Escape", "windowsVirtualKeyCode": 27 });
        recorder::browser::call(wv, None, "Input.dispatchKeyEvent", p.to_string(), None);
        std::thread::sleep(Duration::from_millis(70));
    }
}

/// Windows' own alarm sound, three times.
fn alarm() {
    #[cfg(windows)]
    std::thread::spawn(|| {
        use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
        use windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONHAND;
        for _ in 0..3 {
            unsafe { MessageBeep(MB_ICONHAND) };
            std::thread::sleep(Duration::from_millis(700));
        }
    });
}

// ---------- the button in the left bar ----------

#[tauri::command]
pub async fn toggle_attack_alert(app: AppHandle, webview: Webview) -> Result<(), String> {
    crate::guard(&webview)?;
    if !clancorner::has_march() {
        return Err("not allowed".into());
    }
    let (now_on, s, games) = {
        let st = app.state::<Mutex<Browser>>();
        let mut b = st.lock().unwrap();
        b.settings.attack_alert = !b.settings.attack_alert;
        let games: Vec<u32> = b.tabs.iter().filter(|t| !t.discarded && is_game(&t.url)).map(|t| t.id).collect();
        (b.settings.attack_alert, b.settings.clone(), games)
    };
    settings::save(&app, &s);
    crate::emit_state(&app);
    settings_changed(&app);
    let text = match (now_on, games.is_empty()) {
        (true, false) => "Attack Alert is on. Reload each open game tab once (Ctrl+R), so it learns where your troops are",
        (true, true) => "Attack Alert is on",
        _ => "Attack Alert is off",
    };
    tell(&app, text.into(), 0);
    Ok(())
}

/// The game has to keep going in background tabs.
pub fn awake(s: &settings::Settings) -> bool {
    s.attack_alert || s.chat_alerts
}

/// Attack Alert or the chat notifications were turned on or off: tells the open game tabs, and starts or stops watching.
pub fn settings_changed(app: &AppHandle) {
    let (awake, games) = {
        let st = app.state::<Mutex<Browser>>();
        let b = st.lock().unwrap();
        let games: Vec<u32> = b.tabs.iter().filter(|t| !t.discarded && is_game(&t.url)).map(|t| t.id).collect();
        (awake(&b.settings), games)
    };
    for id in games {
        if let Some(wv) = app.get_webview(&format!("tab-{id}")) {
            let _ = wv.eval(format!("window.__respawnAwake && window.__respawnAwake({awake})"));
        }
    }
    sync_soon(app);
}

/// For the button's tooltip: each game tab, and whether the game is still talking to its server.
#[tauri::command]
pub async fn attack_status(app: AppHandle, webview: Webview) -> Result<Vec<String>, String> {
    crate::guard(&webview)?;
    if !on(&app) {
        return Ok(vec![]);
    }
    let games: Vec<(u32, bool)> = {
        let st = app.state::<Mutex<Browser>>();
        let b = st.lock().unwrap();
        b.tabs.iter().filter(|t| is_game(&t.url)).map(|t| (t.id, t.discarded)).collect()
    };
    Ok(games
        .into_iter()
        .map(|(id, asleep)| {
            let heard = watch_of(id).and_then(|w| *w.heard.lock().unwrap()).map(|h| h.elapsed().as_secs());
            let how = match (asleep, heard) {
                (true, _) => "not open yet, so not watched".to_string(),
                (_, None) => "waiting for the game".to_string(),
                (_, Some(s)) if s <= 20 => format!("watching (heard {s} s ago)"),
                (_, Some(s)) => format!("quiet for {}, may miss an attack", time_left(s)),
            };
            format!("{}: {how}", tab_name(&app, id))
        })
        .collect())
}

/// Keeps the game going (twice a second) while its tab is hidden. Does nothing on other sites or while it's off.
pub fn awake_js(on: bool) -> String {
    include_str!("attackawake.js").replace("__ON__", if on { "true" } else { "false" })
}

// ---------- listening ----------

#[cfg(windows)]
mod browser {
    use super::{network_settings, Msg};
    use crate::recorder::{self, AUTO_ATTACH};
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::sync::mpsc::Sender;
    use tauri::{AppHandle, Manager, Webview};
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2DevToolsProtocolEventReceivedEventArgs2, ICoreWebView2DevToolsProtocolEventReceiver,
    };
    use webview2_com::{take_pwstr, DevToolsProtocolEventReceivedEventHandler};
    use windows_core::{Interface, HSTRING, PWSTR};

    const EVENTS: &[&str] = &[
        "Target.attachedToTarget",
        "Network.requestWillBeSent",
        "Network.loadingFinished",
        "Network.loadingFailed",
        "Network.webSocketFrameReceived",
    ];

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
                    let session = args.cast::<ICoreWebView2DevToolsProtocolEventReceivedEventArgs2>().ok().and_then(|a2| {
                        let mut sid = PWSTR::null();
                        a2.SessionId(&mut sid).ok()?;
                        Some(take_pwstr(sid)).filter(|s| !s.is_empty())
                    });
                    let _ = tx.send(Msg::Event { name, json, session });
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
        recorder::browser::call(wv, None, "Network.enable", network_settings().into(), None);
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
