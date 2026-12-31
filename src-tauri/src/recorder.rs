//! "Record": the Chest Collector's click + network recorder, for the game tab in Respawn.
//!
//! Only the two site admins see it (`march::allowed`). The Record button in the left bar opens a small Recording window
//! and closes it again; closing the window ends the recording. While it's on, the tab you started it on is recorded:
//!
//! - the network: what the game page sends to and receives from its server, read through the browser's own DevTools
//!   events (page, frames and workers). It only listens, it never sends anything to the game.
//! - your clicks: a screenshot as you press the mouse and one 1.5 seconds later.
//!
//! The files have the same names and lines as the Chest Collector's (ClickRecorder.cs, NetworkCapture.cs), so whatever
//! reads those reads these. They go to Documents\Clan Corner Recordings\Respawn and are kept until you delete them:
//!   rec007_WoS-Walking-on-Sunshine-Main_2026-12-19_12-06-33\
//!     rec007_0000_2026-12-19_12-06-36-120_start.jpg
//!     rec007_0012_2026-12-19_12-07-45-123_click_x960-y540_1-before.jpg
//!     rec007_0012_2026-12-19_12-07-46-890_click_x960-y540_2-after.jpg
//!     rec007_network_2026-12-19_12-06-34.jsonl
//!     rec007_steps.jsonl
//! What you type is never recorded. Passwords, tokens and session ids in readable text are written as ***.

use crate::{autoclick, capture, clancorner, launch_args, Browser};
use chrono::{DateTime, Local};
use regex::Regex;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, Webview, WebviewUrl, WebviewWindowBuilder, WindowEvent};

const WINDOW: &str = "recorder";
const AFTER_DELAY: Duration = Duration::from_millis(1500);
/// Turns of the mouse wheel this close together are one "scroll" step.
const WHEEL_GAP: Duration = Duration::from_millis(400);
const MAX_FILE_BYTES: u64 = 500 * 1024 * 1024;
const MAX_PAYLOAD_CHARS: usize = 4 * 1024 * 1024;
const JPEG_QUALITY: u8 = 85;
// Large buffers, so a reply's contents are still there when we ask for them (the game downloads ~400 MB at login).
const NETWORK_SETTINGS: &str = r#"{"maxTotalBufferSize":1073741824,"maxResourceBufferSize":268435456}"#;
pub const AUTO_ATTACH: &str = r#"{"autoAttach":true,"waitForDebuggerOnStart":false,"flatten":true}"#;

/// Every browser event that's written down.
const EVENTS: &[&str] = &[
    "Target.attachedToTarget",
    "Network.webSocketCreated",
    "Network.webSocketClosed",
    "Network.webSocketFrameReceived",
    "Network.webSocketFrameSent",
    "Network.webSocketFrameError",
    "Network.requestWillBeSent",
    "Network.responseReceived",
    "Network.loadingFinished",
    "Network.loadingFailed",
    "Network.eventSourceMessageReceived",
];

// ---------- who may use it ----------

/// The first of the two site admins (`march::allowed` checks for both). Kept as a fingerprint (SHA-256 of "respawn-recorder:" and the
/// e-mail address in lower case) because Respawn's source code is public.
const OWNER: &str = "0601185bebc9322a42ec743ff1da1714128a6c1fb599a3676b3b27c0c9cb3fe4";

pub fn is_owner(email: Option<&str>) -> bool {
    use sha2::{Digest, Sha256};
    let Some(email) = email else { return false };
    let hash = Sha256::digest(format!("respawn-recorder:{}", email.trim().to_lowercase()).as_bytes());
    hash.iter().map(|b| format!("{b:02x}")).collect::<String>() == OWNER
}

/// Commands from the Recording window, while one of the two site admins is signed in.
fn guard(webview: &Webview) -> Result<(), String> {
    if webview.label() == WINDOW && clancorner::has_recorder() {
        Ok(())
    } else {
        Err("not allowed".into())
    }
}

// ---------- the recording that's on ----------

struct Active {
    tab: u32,
    tab_name: String,
    dir: PathBuf,
    /// "rec007"
    rec: String,
    clicks: bool,
    started: Instant,
    stopping: AtomicBool,
    steps: AtomicU32,
    pictures: AtomicU32,
    bytes: AtomicU64,
    messages: AtomicU64,
    problem: Mutex<Option<String>>,
    net: Sender<Net>,
    input: Sender<Input>,
    /// Watching the mouse and taking the steps.
    watchers: Mutex<Vec<std::thread::JoinHandle<()>>>,
    /// Pictures being saved.
    saving: Mutex<Vec<std::thread::JoinHandle<()>>>,
    /// Writing the network file.
    writer: Mutex<Option<std::thread::JoinHandle<()>>>,
}

static ACTIVE: Mutex<Option<Arc<Active>>> = Mutex::new(None);
/// One start or stop at a time.
static CHANGING: Mutex<()> = Mutex::new(());
/// The last finished recording's folder name, for the window.
static LAST: Mutex<Option<String>> = Mutex::new(None);

fn active() -> Option<Arc<Active>> {
    ACTIVE.lock().unwrap().clone()
}

/// This tab is being recorded.
pub fn recording(tab: u32) -> bool {
    active().is_some_and(|a| a.tab == tab)
}

impl Active {
    fn problem(&self, text: impl Into<String>) {
        *self.problem.lock().unwrap() = Some(text.into());
    }

    /// Seconds since the recording started, as the network file counts them.
    fn t(&self, at: Instant) -> f64 {
        (at.saturating_duration_since(self.started).as_secs_f64() * 1000.0).round() / 1000.0
    }

    fn line(&self, now: Stamp, kind: &str, rest: Value) -> Net {
        Net::Line(line(self.t(now.mono), now.wall, kind, rest))
    }
}

/// The same moment on the stopwatch and on the clock.
#[derive(Clone, Copy)]
struct Stamp {
    mono: Instant,
    wall: DateTime<Local>,
}

impl Stamp {
    fn now() -> Self {
        Stamp { mono: Instant::now(), wall: Local::now() }
    }
}

fn iso(at: DateTime<Local>) -> String {
    at.format("%Y-%m-%dT%H:%M:%S%.6f%:z").to_string()
}

/// One line of the network file: {"t":12.3,"at":"…","kind":"…",…} - the same order as the Chest Collector's.
fn line(t: f64, at: DateTime<Local>, kind: &str, rest: Value) -> String {
    let rest = rest.to_string();
    let rest = rest.strip_prefix('{').unwrap_or("}");
    let comma = if rest == "}" { "" } else { "," };
    format!(r#"{{"t":{t},"at":"{}","kind":"{kind}"{comma}{rest}"#, iso(at))
}

// ---------- the window ----------

/// Tells the left bar's Record button whether the window is open and a recording is on.
fn tell_ui(app: &AppHandle) {
    let open = app.get_webview_window(WINDOW).is_some();
    let _ = app.emit("recorder", json!({ "open": open, "recording": active().is_some() }));
}

/// The Record button (and the account menu's "Recording…"): opens the window, or closes it.
#[tauri::command]
pub async fn toggle_recorder(app: AppHandle, webview: Webview) -> Result<(), String> {
    crate::guard(&webview)?;
    toggle(&app);
    Ok(())
}

pub fn toggle(app: &AppHandle) {
    if !clancorner::has_recorder() {
        return;
    }
    if let Some(w) = app.get_webview_window(WINDOW) {
        let _ = w.close(); // ends the recording too (see Destroyed below)
        return;
    }
    let Some(main) = app.get_window("main") else { return };
    let mut b = WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::App("recorder.html".into()))
        .title("Recording")
        .inner_size(430.0, 262.0)
        .resizable(false)
        .maximizable(false)
        // Same profile as the 'ui' webview, so WebView2 needs the same launch arguments.
        .additional_browser_args(launch_args());
    if let Some(dir) = crate::portable::data_root() {
        b = b.data_directory(dir);
    }
    // Near the top right of Respawn; drag it wherever it's out of the way.
    if let (Ok(pos), Ok(size), Ok(scale)) = (main.outer_position(), main.outer_size(), main.scale_factor()) {
        let (pos, size) = (pos.to_logical::<f64>(scale), size.to_logical::<f64>(scale));
        b = b.position(pos.x + (size.width - 470.0).max(20.0), pos.y + 130.0);
    }
    // Stays above Respawn (not above other programs) and minimizes with it.
    #[cfg(windows)]
    if let Ok(hwnd) = main.hwnd() {
        b = b.owner_raw(hwnd);
    }
    match b.build() {
        Ok(w) => {
            let a = app.clone();
            w.on_window_event(move |e| {
                if matches!(e, WindowEvent::Destroyed) {
                    let a = a.clone();
                    std::thread::spawn(move || {
                        stop(&a);
                        tell_ui(&a);
                    });
                }
            });
            tell_ui(app);
        }
        Err(e) => {
            let _ = app.emit("toast", format!("Couldn't open the Recording window: {e}"));
        }
    }
}

/// Signed out, or another account signed in: the window closes and the recording ends.
pub fn shut(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(WINDOW) {
        let _ = w.close();
    }
}

// ---------- commands from the window ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    recording: bool,
    stopping: bool,
    clicks: bool,
    /// The recording's folder name (the last one's when none is on).
    name: Option<String>,
    /// The tab being recorded, or the one that would be.
    tab: Option<String>,
    /// The recorded tab isn't the one you're looking at.
    away: bool,
    seconds: u64,
    steps: u32,
    pictures: u32,
    messages: u64,
    mb: f64,
    problem: Option<String>,
}

fn status(app: &AppHandle) -> Status {
    let current = current_tab(app);
    match active() {
        Some(a) => Status {
            recording: true,
            stopping: a.stopping.load(Ordering::SeqCst),
            clicks: a.clicks,
            name: a.dir.file_name().map(|n| n.to_string_lossy().into_owned()),
            tab: Some(a.tab_name.clone()),
            away: current.map(|c| c.0) != Some(a.tab),
            seconds: a.started.elapsed().as_secs(),
            steps: a.steps.load(Ordering::Relaxed),
            pictures: a.pictures.load(Ordering::Relaxed),
            messages: a.messages.load(Ordering::Relaxed),
            mb: (a.bytes.load(Ordering::Relaxed) as f64 / 1e5).round() / 10.0,
            problem: a.problem.lock().unwrap().clone(),
        },
        None => Status {
            recording: false,
            stopping: false,
            clicks: false,
            name: LAST.lock().unwrap().clone(),
            tab: current.map(|c| c.1),
            away: false,
            seconds: 0,
            steps: 0,
            pictures: 0,
            messages: 0,
            mb: 0.0,
            problem: None,
        },
    }
}

#[tauri::command]
pub async fn rec_status(app: AppHandle, webview: Webview) -> Result<Status, String> {
    guard(&webview)?;
    Ok(status(&app))
}

#[tauri::command]
pub async fn rec_start(app: AppHandle, webview: Webview, clicks: bool) -> Result<Status, String> {
    guard(&webview)?;
    let a = app.clone();
    tauri::async_runtime::spawn_blocking(move || start(&a, clicks)).await.map_err(|e| e.to_string())??;
    tell_ui(&app);
    Ok(status(&app))
}

#[tauri::command]
pub async fn rec_stop(app: AppHandle, webview: Webview) -> Result<Status, String> {
    guard(&webview)?;
    let a = app.clone();
    tauri::async_runtime::spawn_blocking(move || stop(&a)).await.map_err(|e| e.to_string())?;
    tell_ui(&app);
    Ok(status(&app))
}

/// Reloads the game: while recording, that records its connection from the very start.
#[tauri::command]
pub async fn rec_reload(app: AppHandle, webview: Webview) -> Result<(), String> {
    guard(&webview)?;
    if let Some(a) = active() {
        if a.clicks {
            let _ = a.input.send(Input::Reload(Stamp::now()));
        } else {
            reload(&app, a.tab);
        }
    } else if let Some((id, _)) = current_tab(&app) {
        reload(&app, id);
    }
    Ok(())
}

#[tauri::command]
pub async fn rec_open_folder(app: AppHandle, webview: Webview) -> Result<(), String> {
    guard(&webview)?;
    let dir = root(&app).ok_or("no Documents folder")?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer").arg(&dir).spawn();
    Ok(())
}

#[tauri::command]
pub async fn rec_close(app: AppHandle, webview: Webview) -> Result<(), String> {
    guard(&webview)?;
    shut(&app);
    Ok(())
}

fn reload(app: &AppHandle, tab: u32) {
    if let Some(wv) = app.get_webview(&format!("tab-{tab}")) {
        let _ = wv.eval("location.reload()");
    }
}

/// The tab you're on: (id, name). None on a new-tab page.
fn current_tab(app: &AppHandle) -> Option<(u32, String)> {
    let st = app.state::<Mutex<Browser>>();
    let b = st.lock().unwrap();
    let t = b.active.and_then(|a| b.tabs.iter().find(|t| t.id == a)).filter(|t| !crate::is_newtab(&t.url))?;
    // "[WoS] Walking on Sunshine Main", as the Chest Collector names its recordings, then the account.
    let saved = b.settings.saved_accounts.iter().find(|a| a.slot == t.account);
    let who = t.name.clone().or_else(|| saved.map(|a| a.name.clone())).filter(|n| !n.trim().is_empty());
    let clan = saved.map(|a| a.clan_name.clone()).filter(|n| !n.trim().is_empty());
    let name = match (clan, who) {
        (Some(c), Some(w)) => format!("{c} - {w}"),
        (Some(n), None) | (None, Some(n)) => n,
        (None, None) => t.title.clone(),
    };
    Some((t.id, name))
}

// ---------- starting and stopping ----------

/// Documents\Clan Corner Recordings\Respawn: beside the ones Mini Panel saves, which number their own.
fn root(app: &AppHandle) -> Option<PathBuf> {
    app.path().document_dir().ok().map(|d| d.join("Clan Corner Recordings").join("Respawn"))
}

/// Letters and digits only: the underscores separate the name's parts.
fn plain(name: &str) -> String {
    let mut s = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c);
        } else if !s.is_empty() && !s.ends_with('-') {
            s.push('-');
        }
    }
    s.truncate(60);
    let s = s.trim_end_matches('-');
    if s.is_empty() { "game".into() } else { s.into() }
}

/// The next recording's number. It goes on counting after old recordings are deleted.
fn next_number(root: &Path) -> u32 {
    let counter = root.join("last-number.txt");
    let mut last = std::fs::read_to_string(&counter).ok().and_then(|s| s.trim().parse::<u32>().ok()).unwrap_or(0);
    for d in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let name = d.file_name().to_string_lossy().into_owned();
        if let Some(n) = name.strip_prefix("rec").and_then(|r| r.split('_').next()).and_then(|n| n.parse::<u32>().ok()) {
            last = last.max(n);
        }
    }
    let _ = std::fs::write(&counter, format!("{}\n", last + 1));
    last + 1
}

fn start(app: &AppHandle, clicks: bool) -> Result<(), String> {
    let _one = CHANGING.lock().unwrap();
    if active().is_some() {
        return Ok(());
    }
    let (tab, tab_name) = current_tab(app).ok_or("Go to the game's tab first, then press Record.")?;
    let wv = app.get_webview(&format!("tab-{tab}")).ok_or("The game's tab isn't loaded.")?;
    let root = root(app).ok_or("Windows has no Documents folder to record into.")?;
    let failed = |e: std::io::Error| format!("Couldn't make the recording's folder: {e}");
    std::fs::create_dir_all(&root).map_err(failed)?;
    let rec = format!("rec{:03}", next_number(&root));
    let now = Local::now().format("%Y-%m-%d_%H-%M-%S");
    let dir = root.join(format!("{rec}_{}_{now}", plain(&tab_name)));
    std::fs::create_dir_all(&dir).map_err(failed)?;
    let file = std::fs::File::create(dir.join(format!("{rec}_network_{now}.jsonl"))).map_err(failed)?;

    let (net_tx, net_rx) = channel();
    let (input_tx, input_rx) = channel();
    let a = Arc::new(Active {
        tab,
        tab_name,
        dir,
        rec,
        clicks,
        started: Instant::now(),
        stopping: AtomicBool::new(false),
        steps: AtomicU32::new(0),
        pictures: AtomicU32::new(0),
        bytes: AtomicU64::new(0),
        messages: AtomicU64::new(0),
        problem: Mutex::new(None),
        net: net_tx,
        input: input_tx,
        watchers: Mutex::new(vec![]),
        saving: Mutex::new(vec![]),
        writer: Mutex::new(None),
    });
    *ACTIVE.lock().unwrap() = Some(a.clone());

    let writer = {
        let (a, wv) = (a.clone(), wv.clone());
        std::thread::spawn(move || net_loop(a, wv, file, net_rx))
    };
    let _ = a.net.send(a.line(Stamp::now(), "mark", json!({ "text": "capture started (Respawn: the page, its frames and workers)" })));
    browser::listen(&wv, a.clone());

    // Respawn's own Recording window isn't part of the game: Windows leaves it out of the screenshots.
    if clicks {
        if let Some(w) = app.get_webview_window(WINDOW) {
            let _ = w.set_content_protected(true);
        }
    }
    let steps = {
        let (a, app) = (a.clone(), app.clone());
        std::thread::spawn(move || step_loop(a, app, input_rx))
    };
    let mouse = clicks.then(|| {
        let hwnd = main_hwnd(app);
        let a = a.clone();
        std::thread::spawn(move || hands::watch(a, hwnd))
    });
    a.watchers.lock().unwrap().extend([steps].into_iter().chain(mouse));
    *a.writer.lock().unwrap() = Some(writer);
    Ok(())
}

/// Ends the recording: the last click's second picture, then the network file is finished. Not on the main thread.
fn stop(app: &AppHandle) {
    let _one = CHANGING.lock().unwrap();
    let Some(a) = active() else { return };
    a.stopping.store(true, Ordering::SeqCst);
    // The writer is last, so nothing is lost.
    let watchers = std::mem::take(&mut *a.watchers.lock().unwrap());
    watchers.into_iter().for_each(|t| drop(t.join()));
    let saving = std::mem::take(&mut *a.saving.lock().unwrap());
    saving.into_iter().for_each(|t| drop(t.join()));
    browser::forget(app, a.tab);
    // Replies that were just asked for.
    std::thread::sleep(Duration::from_millis(300));
    let _ = a.net.send(a.line(Stamp::now(), "mark", json!({ "text": "capture stopped" })));
    let _ = a.net.send(Net::End);
    let writer = a.writer.lock().unwrap().take();
    if let Some(w) = writer {
        let _ = w.join();
    }
    if let Some(w) = app.get_webview_window(WINDOW) {
        let _ = w.set_content_protected(false);
    }
    *LAST.lock().unwrap() = a.dir.file_name().map(|n| n.to_string_lossy().into_owned());
    *ACTIVE.lock().unwrap() = None;
    crate::attack::recording_ended(app, a.tab);
}

#[cfg(windows)]
fn main_hwnd(app: &AppHandle) -> isize {
    app.get_window("main").and_then(|w| w.hwnd().ok()).map(|h| h.0 as isize).unwrap_or(0)
}

#[cfg(not(windows))]
fn main_hwnd(_app: &AppHandle) -> isize {
    0
}

// ---------- clicks and screenshots ----------

enum Input {
    /// Screen position; right = the right button.
    Click { x: i32, y: i32, right: bool, at: Stamp },
    /// Windows' wheel amount: 120 per notch, positive = up.
    Wheel { x: i32, y: i32, delta: i32, at: Stamp },
    Key { key: &'static str, at: Stamp },
    Reload(Stamp),
}

struct Steps {
    a: Arc<Active>,
    app: AppHandle,
    file: Option<std::fs::File>,
    step: u32,
    /// The second picture of the last step: when, which step and its name.
    after: Option<(Instant, u32, String)>,
    wheel: Option<(i32, i32, i32, Stamp, Instant)>,
}

fn step_loop(a: Arc<Active>, app: AppHandle, rx: Receiver<Input>) {
    let mut s = Steps { file: None, step: 0, after: None, wheel: None, a: a.clone(), app: app.clone() };
    if a.clicks {
        match std::fs::File::create(a.dir.join(format!("{}_steps.jsonl", a.rec))) {
            Ok(f) => s.file = Some(f),
            Err(e) => a.problem(format!("Couldn't write the steps file: {e}")),
        }
        // A moment for Windows to leave the Recording window out of the pictures.
        std::thread::sleep(Duration::from_millis(150));
        s.picture(0, "start");
    }
    let mut ending = None;
    loop {
        // Ending: wait only for the last click's second picture.
        if a.stopping.load(Ordering::SeqCst) {
            let end = *ending.get_or_insert_with(|| Instant::now() + AFTER_DELAY + Duration::from_millis(500));
            if s.after.is_none() || Instant::now() > end {
                break;
            }
        }
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(_) if ending.is_some() => {} // pressed Stop: nothing new
            Ok(i) => s.input(i),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        s.due();
        // The tab was closed or put to sleep: that's the end of the recording.
        if ending.is_none() && app.get_webview(&format!("tab-{}", a.tab)).is_none() {
            let (a, app) = (a.clone(), app.clone());
            std::thread::spawn(move || {
                // Not a newer recording that was started meanwhile.
                if active().is_some_and(|now| Arc::ptr_eq(&now, &a)) {
                    stop(&app);
                    tell_ui(&app);
                    let _ = app.emit("toast", "Recording ended: its tab was closed or went to sleep");
                }
            });
            break;
        }
    }
    s.flush_wheel();
}

impl Steps {
    /// A spot on the screen as a spot in the game's picture; None outside the recorded tab.
    fn in_page(&self, x: i32, y: i32) -> Option<(i32, i32)> {
        let (l, t, w, h) = crate::page_area(&self.app, self.a.tab)?;
        (x >= l && y >= t && x < l + w && y < t + h).then_some((x - l, y - t))
    }

    fn input(&mut self, i: Input) {
        match i {
            // The auto clicker would make thousands of pictures.
            Input::Click { .. } if autoclick::running() => {}
            Input::Click { x, y, right, at } => {
                let Some((px, py)) = self.in_page(x, y) else { return };
                let name = format!("{}_x{px}-y{py}", if right { "right-click" } else { "click" });
                self.step(&name, json!({ "x": px, "y": py }), true, at);
            }
            Input::Wheel { x, y, delta, at } => {
                let Some((px, py)) = self.in_page(x, y) else { return };
                let now = Instant::now();
                match &mut self.wheel {
                    Some(w) => {
                        w.2 -= delta;
                        w.4 = now;
                    }
                    None => self.wheel = Some((px, py, -delta, at, now)),
                }
            }
            Input::Key { key, at } => {
                if crate::page_area(&self.app, self.a.tab).is_some() {
                    self.step(&format!("key-{key}"), json!({ "key": key }), matches!(key, "Enter" | "Escape"), at);
                }
            }
            Input::Reload(at) => {
                self.step("reload-game", json!({}), true, at);
                reload(&self.app, self.a.tab);
            }
        }
    }

    fn step(&mut self, action: &str, details: Value, pictures: bool, at: Stamp) {
        self.flush_wheel();
        self.step += 1;
        let step = self.step;
        self.a.steps.store(step, Ordering::Relaxed);
        let mut before = None;
        if pictures {
            // The next click came before the last one's second picture: this one's first picture shows the same.
            self.after = None;
            before = self.picture(step, &format!("{action}_1-before"));
            self.after = Some((Instant::now() + AFTER_DELAY, step, format!("{action}_2-after")));
        }
        self.write(step, at.wall, json!({ "action": action, "details": details, "before": before, "error": null }));
        let _ = self.a.net.send(self.a.line(at, "step", json!({ "step": step, "action": action, "screenshotBefore": before })));
    }

    fn flush_wheel(&mut self) {
        if let Some((x, y, delta, at, _)) = self.wheel.take() {
            self.step("scroll", json!({ "x": x, "y": y, "deltaY": delta }), false, at);
        }
    }

    fn due(&mut self) {
        if self.wheel.as_ref().is_some_and(|w| w.4.elapsed() > WHEEL_GAP) {
            self.flush_wheel();
        }
        if self.after.as_ref().is_some_and(|(when, _, _)| Instant::now() >= *when) {
            if let Some((_, step, what)) = self.after.take() {
                self.picture(step, &what);
            }
        }
    }

    /// Saves what's on the screen in the game's tab; its file name, or None when it isn't showing.
    fn picture(&mut self, step: u32, what: &str) -> Option<String> {
        let (x, y, w, h) = crate::page_area(&self.app, self.a.tab)?;
        let asked = Instant::now();
        let rgba = capture::grab(x, y, w, h)?;
        let at = Stamp::now(); // the same moment in the file name, the steps and the network recording
        let took = asked.elapsed().as_millis() as u64;
        let name = format!("{}_{step:04}_{}_{what}.jpg", self.a.rec, at.wall.format("%Y-%m-%d_%H-%M-%S-%3f"));
        let path = self.a.dir.join(&name);
        // Making the JPEG takes longer than taking the picture: not in the way of the next click.
        let a = self.a.clone();
        let saving = std::thread::spawn(move || {
            let saved = jpeg_encoder::Encoder::new_file(&path, JPEG_QUALITY)
                .and_then(|e| e.encode(&rgba, w as u16, h as u16, jpeg_encoder::ColorType::Rgba));
            match saved {
                Ok(()) => {
                    a.pictures.fetch_add(1, Ordering::Relaxed);
                }
                Err(e) => a.problem(format!("Couldn't save a picture: {e}")),
            }
        });
        let mut list = self.a.saving.lock().unwrap(); // `stop` waits for these
        list.retain(|t| !t.is_finished());
        list.push(saving);
        drop(list);
        let which = what.rsplit('_').next().unwrap_or(what);
        self.write(step, at.wall, json!({ "screenshot": name, "which": which, "tookMs": took }));
        let _ = self.a.net.send(self.a.line(at, "screenshot", json!({ "step": step, "file": name, "which": which })));
        Some(name)
    }

    /// A line in the steps file: {"step":12,"at":"…",…}
    fn write(&mut self, step: u32, at: DateTime<Local>, rest: Value) {
        let rest = rest.to_string();
        if let Some(f) = &mut self.file {
            if let Err(e) = writeln!(f, r#"{{"step":{step},"at":"{}",{}"#, iso(at), &rest[1..]) {
                self.a.problem(format!("Couldn't write the steps file: {e}"));
            }
        }
    }
}

/// The mouse over Respawn, and the few keys that do something in the game. It only watches: every click still goes to
/// the game untouched. Letters and digits aren't looked at, so nothing you type can end up in a recording.
#[cfg(windows)]
mod hands {
    use super::{Active, Input, Stamp};
    use std::sync::atomic::{AtomicIsize, Ordering};
    use std::sync::mpsc::Sender;
    use std::sync::{Arc, Mutex};
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_BACK, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_TAB, VK_UP,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GetAncestor, GetForegroundWindow, MsgWaitForMultipleObjects, PeekMessageW, SetWindowsHookExW,
        UnhookWindowsHookEx, WindowFromPoint, GA_ROOT, MSG, MSLLHOOKSTRUCT, PM_REMOVE, QS_ALLINPUT, WH_MOUSE_LL,
        WM_LBUTTONDOWN, WM_MOUSEWHEEL, WM_RBUTTONDOWN,
    };

    const KEYS: &[(u16, &str)] = &[
        (VK_RETURN, "Enter"),
        (VK_ESCAPE, "Escape"),
        (VK_BACK, "Backspace"),
        (VK_TAB, "Tab"),
        (VK_DELETE, "Delete"),
        (VK_UP, "ArrowUp"),
        (VK_DOWN, "ArrowDown"),
        (VK_LEFT, "ArrowLeft"),
        (VK_RIGHT, "ArrowRight"),
    ];

    static SINK: Mutex<Option<Sender<Input>>> = Mutex::new(None);
    static MAIN: AtomicIsize = AtomicIsize::new(0);

    unsafe extern "system" fn on_mouse(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        let msg = wparam as u32;
        if code >= 0 && matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MOUSEWHEEL) {
            let m = &*(lparam as *const MSLLHOOKSTRUCT);
            // Only when the pointer is really on Respawn, not on a window in front of it.
            let over = GetAncestor(WindowFromPoint(m.pt), GA_ROOT) as isize;
            if over != 0 && over == MAIN.load(Ordering::Relaxed) {
                let (x, y, at) = (m.pt.x, m.pt.y, Stamp::now());
                let input = if msg == WM_MOUSEWHEEL {
                    Input::Wheel { x, y, delta: (m.mouseData >> 16) as u16 as i16 as i32, at }
                } else {
                    Input::Click { x, y, right: msg == WM_RBUTTONDOWN, at }
                };
                if let Some(tx) = &*SINK.lock().unwrap() {
                    let _ = tx.send(input);
                }
            }
        }
        CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
    }

    pub fn watch(a: Arc<Active>, main: isize) {
        MAIN.store(main, Ordering::Relaxed);
        *SINK.lock().unwrap() = Some(a.input.clone());
        unsafe {
            let hook = SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), GetModuleHandleW(std::ptr::null()), 0);
            if hook.is_null() {
                a.problem("Windows didn't let Respawn see your clicks: only the network is recorded.");
            }
            let mut down = [true; KEYS.len()]; // held since before the recording: not a new press
            while !a.stopping.load(Ordering::SeqCst) {
                // Wakes up at once for the mouse (never holds it up), else every 15 ms for the keys.
                MsgWaitForMultipleObjects(0, std::ptr::null(), 0, 15, QS_ALLINPUT);
                let mut msg: MSG = std::mem::zeroed();
                while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {}
                let here = GetForegroundWindow() as isize == main;
                for (i, (vk, key)) in KEYS.iter().enumerate() {
                    let now = GetAsyncKeyState(*vk as i32) < 0;
                    if now && !down[i] && here {
                        let _ = a.input.send(Input::Key { key, at: Stamp::now() });
                    }
                    down[i] = now;
                }
            }
            if !hook.is_null() {
                UnhookWindowsHookEx(hook);
            }
        }
        *SINK.lock().unwrap() = None;
    }
}

#[cfg(not(windows))]
mod hands {
    pub fn watch(_a: std::sync::Arc<super::Active>, _main: isize) {}
}

// ---------- the browser's DevTools events ----------

/// A command's answer (JSON), or why there's none.
pub type Answer = Box<dyn FnOnce(Result<String, String>) + Send>;

#[cfg(windows)]
pub mod browser {
    use super::{Active, Answer, Net, Stamp, AUTO_ATTACH, EVENTS, NETWORK_SETTINGS};
    use std::cell::RefCell;
    use std::sync::Arc;
    use tauri::{AppHandle, Manager, Webview};
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2, ICoreWebView2DevToolsProtocolEventReceivedEventArgs2, ICoreWebView2DevToolsProtocolEventReceiver,
        ICoreWebView2_11,
    };
    use webview2_com::{
        take_pwstr, CallDevToolsProtocolMethodCompletedHandler, DevToolsProtocolEventReceivedEventHandler,
    };
    use windows_core::{Interface, HSTRING, PWSTR};

    thread_local! {
        /// What we listen to, so it can be undone (WebView2 lives on the main thread).
        static LISTENING: RefCell<Vec<(ICoreWebView2DevToolsProtocolEventReceiver, i64)>> = const { RefCell::new(vec![]) };
    }

    unsafe fn send(core: &ICoreWebView2, session: Option<&str>, method: &str, params: &str, done: Option<Answer>) {
        // Shared, because WebView2 only takes the handler if the call itself works.
        let done = std::rc::Rc::new(RefCell::new(done));
        let later = done.clone();
        let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, json| {
            if let Some(done) = later.borrow_mut().take() {
                done(result.map(|_| json).map_err(|e| e.message()));
            }
            Ok(())
        }));
        let (m, p) = (HSTRING::from(method), HSTRING::from(params));
        let called = match session {
            None => core.CallDevToolsProtocolMethod(&m, &p, &handler),
            Some(s) => core
                .cast::<ICoreWebView2_11>()
                .and_then(|c| c.CallDevToolsProtocolMethodForSession(&HSTRING::from(s), &m, &p, &handler)),
        };
        if let Err(e) = called {
            if let Some(done) = done.borrow_mut().take() {
                done(Err(e.message()));
            }
        }
    }

    /// A command to the page, or to one of its frames/workers.
    pub fn call(wv: &Webview, session: Option<String>, method: &'static str, params: String, done: Option<Answer>) {
        let _ = wv.with_webview(move |pw| unsafe {
            if let Ok(core) = pw.controller().CoreWebView2() {
                send(&core, session.as_deref(), method, &params, done);
            }
        });
    }

    pub(super) fn listen(wv: &Webview, a: Arc<Active>) {
        let _ = wv.with_webview(move |pw| unsafe {
            let Ok(core) = pw.controller().CoreWebView2() else {
                a.problem("The browser didn't let Respawn record the network.");
                return;
            };
            for name in EVENTS.iter().copied() {
                let Ok(receiver) = core.GetDevToolsProtocolEventReceiver(&HSTRING::from(name)) else { continue };
                let net = a.net.clone();
                let handler = DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let mut text = PWSTR::null();
                    args.ParameterObjectAsJson(&mut text)?;
                    let json = take_pwstr(text);
                    // Events from a frame or worker of the page carry its session id.
                    let session = args.cast::<ICoreWebView2DevToolsProtocolEventReceivedEventArgs2>().ok().and_then(|a2| {
                        let mut sid = PWSTR::null();
                        a2.SessionId(&mut sid).ok()?;
                        Some(take_pwstr(sid)).filter(|s| !s.is_empty())
                    });
                    let _ = net.send(Net::Event { name, json, session, at: Stamp::now() });
                    Ok(())
                }));
                let mut token = 0i64;
                if receiver.add_DevToolsProtocolEventReceived(&handler, &mut token).is_ok() {
                    LISTENING.with(|l| l.borrow_mut().push((receiver, token)));
                }
            }
            let a2 = a.clone();
            send(&core, None, "Network.enable", NETWORK_SETTINGS, Some(Box::new(move |r| {
                if let Err(e) = r {
                    a2.problem(format!("The browser didn't let Respawn record the network: {e}"));
                }
            })));
            // The new interface (Nov 2026) talks to the game server from a frame or worker of the page: those too.
            // Off first: frames and workers the chat notifications or Attack Alert already listen to are announced again,
            // so they get this much room for replies too.
            send(&core, None, "Target.setAutoAttach", &AUTO_ATTACH.replacen("true", "false", 1), None);
            send(&core, None, "Target.setAutoAttach", AUTO_ATTACH, None);
        });
    }

    /// Stops listening and lets the browser free its buffers.
    pub fn forget(app: &AppHandle, tab: u32) {
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = app.run_on_main_thread(move || {
            LISTENING.with(|l| {
                for (receiver, token) in l.borrow_mut().drain(..) {
                    let _ = unsafe { receiver.remove_DevToolsProtocolEventReceived(token) };
                }
            });
            let _ = tx.send(());
        });
        let _ = rx.recv_timeout(std::time::Duration::from_secs(3));
        if let Some(wv) = app.get_webview(&format!("tab-{tab}")) {
            let off = r#"{"autoAttach":false,"waitForDebuggerOnStart":false,"flatten":true}"#;
            call(&wv, None, "Target.setAutoAttach", off.into(), None);
            call(&wv, None, "Network.disable", "{}".into(), None);
        }
    }
}

#[cfg(not(windows))]
pub mod browser {
    use super::{Active, Answer};
    use std::sync::Arc;
    use tauri::{AppHandle, Webview};
    pub fn call(_wv: &Webview, _s: Option<String>, _m: &'static str, _p: String, _done: Option<Answer>) {}
    pub(super) fn listen(_wv: &Webview, _a: Arc<Active>) {}
    pub fn forget(_app: &AppHandle, _tab: u32) {}
}

// ---------- the network file ----------

enum Net {
    /// A browser event, as it came.
    Event { name: &'static str, json: String, session: Option<String>, at: Stamp },
    /// A reply's contents that we asked for.
    Body { id: String, request: Request, answer: Result<String, String>, at: Stamp },
    /// What the game asked its server for.
    Sent { id: String, as_text: bool, answer: Result<String, String>, at: Stamp },
    /// A finished line (steps, screenshots, marks).
    Line(String),
    End,
}

#[derive(Clone)]
struct Request {
    url: String,
    method: String,
    kind: String,
}

struct Rules {
    secret: Regex,
    jwt: Regex,
    chat_key: Regex,
    game: Regex,
    chat: Regex,
    stat: Regex,
}

/// The Chest Collector's own rules (NetworkCapture.cs).
fn rules() -> &'static Rules {
    static R: OnceLock<Rules> = OnceLock::new();
    let re = |s: &str| Regex::new(s).expect("a fixed pattern");
    R.get_or_init(|| Rules {
        // Any key that contains one of these words ("token", "new_token", "accessToken", "session_id" …).
        secret: re(
            r#"(?i)("?[\w-]*(?:password|passwd|pwd|token|session|sid|auth|secret|api_?key|signature|cookie|jwt)[\w-]*"?\s*[:=]\s*"?)([^"&,;\s}\]]{3,})"#,
        ),
        // JSON Web Tokens anywhere in text ("eyJ….eyJ….sig").
        jwt: re(r"eyJ[\w-]{8,}\.[\w-]{8,}\.[\w-]{8,}"),
        // The chat service's session key in its sign-in reply, and anything named key/ekey.
        chat_key: re(r#"("e?key"\s*:\s*")([^"]{3,})"#),
        // The game's own data comes from these; everything else is listed by address only.
        game: re(r"(?i)^https://(game-[\w-]+|rating-proxy|reg-server[\w.-]*)\.totalbattle\.com/"),
        chat: re(r"(?i)^https://api-[\w-]+\.sendbird\.com/"),
        stat: re(r"(?i)^https://stat-collector\.totalbattle\.com/"),
    })
}

/// Hides passwords, tokens and session ids in text ("token":"abc…" → "token":"***").
fn redact(s: &str) -> String {
    let r = rules();
    let s = r.secret.replace_all(s, "${1}***");
    let s = r.jwt.replace_all(&s, "***");
    r.chat_key.replace_all(&s, "${1}***").into_owned()
}

fn cut(s: &str) -> &str {
    if s.len() <= MAX_PAYLOAD_CHARS {
        return s;
    }
    let mut end = MAX_PAYLOAD_CHARS;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

struct NetFile {
    a: Arc<Active>,
    wv: Webview,
    out: std::io::BufWriter<std::fs::File>,
    requests: HashMap<String, Request>,
    full: bool,
}

fn net_loop(a: Arc<Active>, wv: Webview, file: std::fs::File, rx: Receiver<Net>) {
    let mut n = NetFile { a, wv, out: std::io::BufWriter::new(file), requests: HashMap::new(), full: false };
    let mut next = rx.recv().ok();
    while let Some(msg) = next.take() {
        match msg {
            Net::End => break,
            Net::Line(l) => n.put(&l),
            Net::Event { name, json, session, at } => {
                if let Ok(e) = serde_json::from_str::<Value>(&json) {
                    n.event(name, &e, session, at);
                }
            }
            Net::Body { id, request, answer, at } => n.body(&id, &request, answer, at),
            Net::Sent { id, as_text, answer, at } => n.sent(&id, as_text, answer, at),
        }
        next = match rx.try_recv() {
            Ok(m) => Some(m),
            Err(_) => {
                let _ = n.out.flush(); // on the disk as it goes: a crash doesn't lose the recording
                rx.recv().ok()
            }
        };
    }
    let _ = n.out.flush();
}

impl NetFile {
    fn put(&mut self, l: &str) {
        if self.full {
            return;
        }
        if let Err(e) = writeln!(self.out, "{l}") {
            self.a.problem(format!("Couldn't write the network file: {e}"));
        }
        let size = self.a.bytes.fetch_add(l.len() as u64 + 1, Ordering::Relaxed) + l.len() as u64 + 1;
        if size > MAX_FILE_BYTES {
            self.full = true;
            let now = Stamp::now();
            let end = line(self.a.t(now.mono), now.wall, "mark", json!({ "text": "capture file full - stopped writing" }));
            let _ = writeln!(self.out, "{end}");
            self.a.problem("The network file reached 500 MB: nothing more is added to it. Stop and record again.");
        }
    }

    fn write(&mut self, at: Stamp, kind: &str, rest: Value) {
        let l = line(self.a.t(at.mono), at.wall, kind, rest);
        self.put(&l);
    }

    fn event(&mut self, name: &str, e: &Value, session: Option<String>, at: Stamp) {
        let r = rules();
        let raw = text(e, "requestId").to_string();
        let tag = |s: &str| s.chars().take(8).collect::<String>();
        // From a frame/worker it's "frame-or-worker-tag|id" (ids are per frame/worker).
        let id = match &session {
            Some(s) => format!("{}|{raw}", tag(s)),
            None => raw.clone(),
        };
        match name {
            "Target.attachedToTarget" => {
                let sid = text(e, "sessionId").to_string();
                if sid.is_empty() {
                    return;
                }
                let info = &e["targetInfo"];
                self.write(at, "target", json!({ "session": tag(&sid), "type": text(info, "type"), "url": redact(text(info, "url")) }));
                browser::call(&self.wv, Some(sid.clone()), "Network.enable", NETWORK_SETTINGS.into(), None);
                // Its own frames and workers too.
                browser::call(&self.wv, Some(sid.clone()), "Target.setAutoAttach", AUTO_ATTACH.into(), None);
                if e["waitingForDebugger"] == json!(true) {
                    browser::call(&self.wv, Some(sid), "Runtime.runIfWaitingForDebugger", "{}".into(), None);
                }
            }
            "Network.webSocketCreated" => self.write(at, "ws-open", json!({ "id": id, "url": redact(text(e, "url")) })),
            "Network.webSocketClosed" => self.write(at, "ws-close", json!({ "id": id })),
            "Network.webSocketFrameError" => self.write(at, "ws-error", json!({ "id": id, "error": text(e, "errorMessage") })),
            "Network.webSocketFrameReceived" | "Network.webSocketFrameSent" => {
                let res = &e["response"];
                let data = text(res, "payloadData");
                let binary = res["opcode"].as_f64() == Some(2.0); // binary frames come base64-encoded
                self.a.messages.fetch_add(1, Ordering::Relaxed);
                let kind = if name.ends_with("Received") { "ws-in" } else { "ws-out" };
                self.write(at, kind, json!({
                    "id": id,
                    "opcode": res["opcode"],
                    "length": if binary { data.len() * 3 / 4 } else { data.chars().count() },
                    "text": if binary { None } else { Some(redact(cut(data))) },
                    "base64": if binary { Some(cut(data)) } else { None },
                }));
            }
            "Network.requestWillBeSent" => {
                let req = &e["request"];
                let (url, method, kind) = (text(req, "url"), text(req, "method"), text(e, "type"));
                if url.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")) {
                    return;
                }
                self.requests.insert(id.clone(), Request { url: url.into(), method: method.into(), kind: kind.into() });
                self.a.messages.fetch_add(1, Ordering::Relaxed);
                self.write(at, "request", json!({ "id": id, "method": method, "type": kind, "url": redact(url), "postBase64": null }));
                // What the game asked its server for: its bytes are read separately ("request-body"). Only the game's
                // own servers, its telemetry and its chat service - never the website's sign-in.
                let game = r.game.is_match(url);
                let chat = r.chat.is_match(url) && matches!(method, "POST" | "PUT" | "DELETE");
                let wanted = chat || method == "POST" && (game || r.stat.is_match(url));
                if wanted && req["hasPostData"] == json!(true) {
                    let net = self.a.net.clone();
                    let done: Answer = Box::new(move |answer| {
                        let _ = net.send(Net::Sent { id, as_text: !game, answer, at: Stamp::now() });
                    });
                    browser::call(&self.wv, session, "Network.getRequestPostData", json!({ "requestId": raw }).to_string(), Some(done));
                }
            }
            "Network.responseReceived" => {
                let res = &e["response"];
                let kind = text(e, "type");
                if let Some(q) = self.requests.get_mut(&id) {
                    q.kind = kind.into();
                }
                self.write(at, "response", json!({
                    "id": id, "type": kind, "status": res["status"], "mime": text(res, "mimeType"), "url": redact(text(res, "url")),
                }));
            }
            "Network.loadingFinished" => {
                let Some(q) = self.requests.remove(&id) else { return };
                // Contents worth keeping: data, not pictures/sounds/fonts/styles.
                let data = ["XHR", "Fetch", "Document", "Other", "EventSource"].iter().any(|t| q.kind.eq_ignore_ascii_case(t));
                if !data || !(r.game.is_match(&q.url) || r.chat.is_match(&q.url) && q.method != "OPTIONS") {
                    return;
                }
                if e["encodedDataLength"].is_number() {
                    self.write(at, "finished", json!({ "id": id, "bytes": e["encodedDataLength"] }));
                }
                let net = self.a.net.clone();
                let done: Answer = Box::new(move |answer| {
                    let _ = net.send(Net::Body { id, request: q, answer, at: Stamp::now() });
                });
                browser::call(&self.wv, session, "Network.getResponseBody", json!({ "requestId": raw }).to_string(), Some(done));
            }
            "Network.loadingFailed" => {
                self.requests.remove(&id);
            }
            "Network.eventSourceMessageReceived" => {
                self.write(at, "sse", json!({ "id": id, "eventName": text(e, "eventName"), "data": redact(cut(text(e, "data"))) }));
            }
            _ => {}
        }
    }

    fn body(&mut self, id: &str, q: &Request, answer: Result<String, String>, at: Stamp) {
        let url = redact(&q.url);
        let res = answer.and_then(|j| serde_json::from_str::<Value>(&j).map_err(|e| e.to_string()));
        match res {
            Ok(v) => {
                let body = text(&v, "body");
                let base64 = v["base64Encoded"] == json!(true);
                self.write(at, "body", json!({
                    "id": id,
                    "Type": q.kind,
                    "url": url,
                    "length": body.chars().count(),
                    "text": if base64 { None } else { Some(redact(cut(body))) },
                    "base64": if base64 { Some(cut(body)) } else { None },
                }));
            }
            Err(e) => self.write(at, "body-missing", json!({ "id": id, "url": url, "error": e })),
        }
    }

    fn sent(&mut self, id: &str, as_text: bool, answer: Result<String, String>, at: Stamp) {
        use base64::{engine::general_purpose::STANDARD, Engine};
        let v = match answer.and_then(|j| serde_json::from_str::<Value>(&j).map_err(|e| e.to_string())) {
            Ok(v) => v,
            Err(e) => return self.write(at, "request-body-missing", json!({ "id": id, "error": e })),
        };
        let data = text(&v, "postData");
        if data.is_empty() {
            return;
        }
        let base64 = v["base64Encoded"] == json!(true);
        if as_text {
            let plain = match base64 {
                true => String::from_utf8_lossy(&STANDARD.decode(data).unwrap_or_default()).into_owned(),
                false => data.to_string(),
            };
            return self.write(at, "request-body", json!({ "id": id, "text": redact(cut(&plain)) }));
        }
        let post = if base64 {
            Some(data.to_string())
        } else {
            // One character per byte; anything else was turned into text by the browser and bytes were lost.
            data.chars().map(|c| u8::try_from(c as u32).ok()).collect::<Option<Vec<u8>>>().map(|b| STANDARD.encode(b))
        };
        let lossy = post.is_none();
        self.write(at, "request-body", json!({ "id": id, "postBase64": post.as_deref().map(cut), "lossy": lossy }));
    }
}
