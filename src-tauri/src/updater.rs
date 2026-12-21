//! Help > Check for updates: looks at the latest release on GitHub and, for one-folder
//! installs, downloads its installer, closes Respawn and lets the installer swap in the
//! new version and start Respawn again (see installer\src\main.rs, --update).

use crate::{guard, history, portable, session};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Webview};

const REPO: &str = "pcrawford576/Respawn-The-Gamers-Browser";

#[derive(Deserialize, Clone)]
struct Release {
    tag_name: String,
    #[serde(default)]
    body: String,
    html_url: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize, Clone)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    /// "sha256:<hex>" (GitHub adds this to every uploaded file).
    #[serde(default)]
    digest: Option<String>,
}

impl Release {
    fn installer(&self) -> Option<&Asset> {
        self.assets.iter().find(|a| a.name.to_lowercase().ends_with("-setup.exe"))
    }
}

/// What the update window shows.
#[derive(Serialize)]
pub struct UpdateInfo {
    current: String,
    latest: String,
    newer: bool,
    /// Release notes (Markdown, from ui\changelog.md).
    notes: String,
    /// Download size in bytes (0 = no installer attached to the release yet).
    size: u64,
    /// Respawn can update itself (one-folder install made by Respawn Setup).
    can_install: bool,
    /// Why it can't, shown instead of the Update button.
    reason: Option<String>,
    page: String,
}

/// The release found by the last check, so Update installs exactly what was shown.
static FOUND: Mutex<Option<Release>> = Mutex::new(None);

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(concat!("Respawn/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())
}

/// "v0.1.7" / "0.1.7" -> (0, 1, 7)
fn parse_version(v: &str) -> (u64, u64, u64) {
    let mut n = v.trim().trim_start_matches(['v', 'V']).split(['.', '-', '+']).map(|x| x.parse().unwrap_or(0));
    (n.next().unwrap_or(0), n.next().unwrap_or(0), n.next().unwrap_or(0))
}

#[tauri::command]
pub async fn check_update(app: AppHandle, webview: Webview) -> Result<UpdateInfo, String> {
    guard(&webview)?;
    let current = app.package_info().version.to_string();
    let res = client()?
        .get(format!("https://api.github.com/repos/{REPO}/releases/latest"))
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|_| "Couldn't reach GitHub. Check your internet connection and try again.".to_string())?;
    if res.status() == reqwest::StatusCode::NOT_FOUND {
        return Err("No releases have been published on GitHub yet.".into());
    }
    if !res.status().is_success() {
        return Err(format!("GitHub didn't answer (error {}). Try again in a few minutes.", res.status().as_u16()));
    }
    let rel: Release = res.json().await.map_err(|e| format!("GitHub sent something unexpected: {e}"))?;

    let latest = rel.tag_name.trim_start_matches(['v', 'V']).to_string();
    let newer = parse_version(&latest) > parse_version(&current);
    let size = rel.installer().map(|a| a.size).unwrap_or(0);
    let reason = if portable::is_store() {
        Some("This copy of Respawn came from the Microsoft Store, which updates it for you.".to_string())
    } else if portable::install_dir().is_none() {
        Some("This copy wasn't installed with Respawn Setup, so it can't update itself. Download the installer from the release page and run it once; your settings and accounts stay where they are, and after that Respawn can update itself.".to_string())
    } else if newer && size == 0 {
        Some("The new version is still being built on GitHub. Try again in a few minutes.".to_string())
    } else {
        None
    };
    let info = UpdateInfo {
        current,
        latest,
        newer,
        notes: rel.body.trim().to_string(),
        size,
        can_install: newer && reason.is_none(),
        reason,
        page: rel.html_url.clone(),
    };
    *FOUND.lock().unwrap() = Some(rel);
    Ok(info)
}

/// Downloads the installer found by check_update, checks it, starts it in update mode
/// and closes Respawn. The installer reopens Respawn when it's done.
#[tauri::command]
pub async fn install_update(app: AppHandle, webview: Webview) -> Result<(), String> {
    guard(&webview)?;
    let dir = portable::install_dir().ok_or("This copy of Respawn can't update itself.")?.clone();
    let rel = FOUND.lock().unwrap().clone().ok_or("Check for updates first.")?;
    let asset = rel.installer().ok_or("This release has no installer yet.")?.clone();

    let folder = portable::updates_dir().ok_or("This copy of Respawn can't update itself.")?;
    std::fs::create_dir_all(&folder).map_err(|e| format!("Couldn't make the download folder: {e}"))?;
    // Only keep the plain file name from GitHub.
    let name: String = asset.name.chars().filter(|c| c.is_ascii_alphanumeric() || "._-".contains(*c)).collect();
    let file = folder.join(if name.to_lowercase().ends_with(".exe") { name } else { "respawn-setup.exe".into() });

    // Download, reporting progress to the update window.
    let mut res = client()?
        .get(&asset.browser_download_url)
        .send()
        .await
        .map_err(|_| "The download didn't start. Check your internet connection.".to_string())?;
    if !res.status().is_success() {
        return Err(format!("The download failed (error {}).", res.status().as_u16()));
    }
    let total = res.content_length().unwrap_or(asset.size);
    let mut bytes: Vec<u8> = Vec::with_capacity(total as usize);
    let mut last = 0u64;
    while let Some(chunk) = res.chunk().await.map_err(|_| "The download stopped part way. Try again.".to_string())? {
        bytes.extend_from_slice(&chunk);
        let done = bytes.len() as u64;
        if done - last > 256 * 1024 || done == total {
            last = done;
            let _ = app.emit("update-progress", (done, total));
        }
    }

    // Make sure it's exactly the file GitHub has on the release.
    if bytes.len() as u64 != asset.size {
        return Err("The download was incomplete. Try again.".into());
    }
    if let Some(want) = asset.digest.as_deref().and_then(|d| d.strip_prefix("sha256:")) {
        let got: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
        if !got.eq_ignore_ascii_case(want) {
            return Err("The download didn't match the release on GitHub, so it wasn't installed. Try again.".into());
        }
    }
    std::fs::write(&file, &bytes).map_err(|e| format!("Couldn't save the download: {e}"))?;

    // Start the installer in update mode, then close so it can replace Respawn.exe.
    std::process::Command::new(&file)
        .arg("--update")
        .arg("--dir")
        .arg(&dir)
        .arg("--pid")
        .arg(std::process::id().to_string())
        .spawn()
        .map_err(|e| format!("Couldn't start the installer: {e}"))?;

    let _ = app.emit("toast", "Restarting to finish the update…");
    history::flush(&app);
    session::save(&app);
    let a = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio_sleep(Duration::from_millis(600)).await;
        // Same safety net as closing the window: never linger, or the update can't finish.
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(5));
            std::process::exit(0);
        });
        a.exit(0);
    });
    Ok(())
}

async fn tokio_sleep(d: Duration) {
    // Tauri's async runtime is tokio, but without the "time" feature here; a plain thread sleep
    // on the blocking pool does the job.
    let _ = tauri::async_runtime::spawn_blocking(move || std::thread::sleep(d)).await;
}
