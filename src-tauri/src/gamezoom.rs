//! Total Battle (classic view) resets its map zoom to 100% whenever the page is
//! resized (opening or closing a sidebar panel, resizing the window). When
//! "Keep my game zoom" is set, Respawn clicks the game's own zoom buttons
//! afterwards to put your zoom back.
//!
//! Classic view has five zoom levels (25, 50, 75, 100, 125%). Respawn first
//! clicks zoom-out 4 times, which always lands on 25% whatever the game reset
//! to, then clicks zoom-in to climb to the level you picked.
//!
//! The clicks are sent straight into the page (DevTools input events), so your
//! real mouse pointer doesn't move.

use crate::{wv2, Browser};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

/// Zoom buttons, measured from the game view's bottom-right corner (page pixels).
/// From screenshots of classic view: zoom-out (−) and zoom-in (+) magnifiers.
const MINUS_FROM_RIGHT: f64 = 101.0;
const PLUS_FROM_RIGHT: f64 = 26.0;
const BUTTONS_FROM_BOTTOM: f64 = 56.0;

/// Wait after the last resize before clicking (the game redraws first).
const SETTLE_MS: u64 = 900;
/// Pause between clicks so the game registers each one.
const CLICK_GAP_MS: u64 = 180;

/// Last laid-out size of each tab, so only real size changes trigger a restore.
static SIZES: Mutex<Option<HashMap<u32, (i64, i64)>>> = Mutex::new(None);
/// Bumped on every resize: a pending restore that's been overtaken gives up.
static GEN: AtomicU64 = AtomicU64::new(0);

/// Only Total Battle pages.
fn is_total_battle(url: &str) -> bool {
    tauri::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h == "totalbattle.com" || h.ends_with(".totalbattle.com")))
        .unwrap_or(false)
}

/// Called by `relayout` with the active tab's new size (logical pixels).
pub fn on_layout(app: &AppHandle, tab: u32, url: &str, w: f64, h: f64) {
    let size = (w.round() as i64, h.round() as i64);
    let prev = {
        let mut guard = SIZES.lock().unwrap();
        guard.get_or_insert_with(HashMap::new).insert(tab, size)
    };
    // First layout of a tab (page still loading) or no change: nothing to fix.
    let Some(prev) = prev else { return };
    if prev == size {
        return;
    }
    let target = app.state::<Mutex<Browser>>().lock().unwrap().settings.game_zoom;
    if target == 0 || !is_total_battle(url) {
        return;
    }
    let gen = GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(SETTLE_MS));
        if GEN.load(Ordering::SeqCst) != gen {
            return; // another resize came in; that one will restore
        }
        restore(&app, tab, w, h, target, gen);
    });
}

fn restore(app: &AppHandle, tab: u32, w: f64, h: f64, target: u32, gen: u64) {
    let Some(wv) = app.get_webview(&format!("tab-{tab}")) else { return };
    // 25% -> 0 clicks up, 50% -> 1, ... 125% -> 4.
    let ups = (target.clamp(25, 125) / 25).saturating_sub(1);
    let y = h - BUTTONS_FROM_BOTTOM;
    let minus = (w - MINUS_FROM_RIGHT, y);
    let plus = (w - PLUS_FROM_RIGHT, y);

    let _ = app.emit("toast", format!("Restoring game zoom to {target}%"));
    let clicks = std::iter::repeat(minus).take(4).chain(std::iter::repeat(plus).take(ups as usize));
    for (x, y) in clicks {
        if GEN.load(Ordering::SeqCst) != gen {
            return; // resized again mid-way; the newer restore takes over
        }
        click(&wv, x, y);
        std::thread::sleep(Duration::from_millis(CLICK_GAP_MS));
    }
}

fn click(wv: &tauri::Webview, x: f64, y: f64) {
    let ev = |kind: &str, extra: &str| {
        format!(r#"{{"type":"{kind}","x":{x:.0},"y":{y:.0}{extra}}}"#)
    };
    wv2::cdp(wv, "Input.dispatchMouseEvent", &ev("mouseMoved", ""));
    wv2::cdp(wv, "Input.dispatchMouseEvent", &ev("mousePressed", r#","button":"left","buttons":1,"clickCount":1"#));
    wv2::cdp(wv, "Input.dispatchMouseEvent", &ev("mouseReleased", r#","button":"left","buttons":0,"clickCount":1"#));
}
