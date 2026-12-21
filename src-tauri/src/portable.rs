//! Installs made by Respawn Setup (installer\).
//!
//! Setup puts a file named `respawn.installed` next to Respawn.exe. It tells Respawn it can
//! update itself (Help > Check for updates) and where it lives. Settings and logins stay in
//! AppData as always, so nothing moved when Setup replaced the old Windows installer.
//!
//! If a `data` folder sits next to Respawn.exe, Respawn keeps everything there instead
//! (a fully portable copy, e.g. on a USB stick: make the folder and Respawn uses it).

use std::path::PathBuf;
use std::sync::OnceLock;
use tauri::{AppHandle, Manager};

const MARKER: &str = "respawn.installed";

/// The folder Respawn.exe is in.
fn exe_dir() -> Option<&'static PathBuf> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| std::env::current_exe().ok()?.parent().map(|p| p.to_path_buf())).as_ref()
}

/// The install folder, if Respawn Setup installed this copy.
pub fn install_dir() -> Option<&'static PathBuf> {
    exe_dir().filter(|d| d.join(MARKER).is_file())
}

/// `<Respawn folder>\data`, only if that folder exists (portable copy).
pub fn data_root() -> Option<PathBuf> {
    static ROOT: OnceLock<Option<PathBuf>> = OnceLock::new();
    ROOT.get_or_init(|| exe_dir().map(|d| d.join("data")).filter(|d| d.is_dir())).clone()
}

/// Where settings, history, the open-tabs list and the Clan Corner sign-in are saved.
pub fn config_dir(app: &AppHandle) -> Option<PathBuf> {
    data_root().or_else(|| app.path().app_config_dir().ok())
}

/// Where saved accounts' logins (extra WebView2 profiles) are kept.
pub fn local_dir(app: &AppHandle) -> Option<PathBuf> {
    data_root().or_else(|| app.path().app_local_data_dir().ok())
}

/// Where Help > Check for updates saves the downloaded installer.
pub fn updates_dir() -> Option<PathBuf> {
    install_dir().map(|d| d.join("updates"))
}

/// True when running from the Microsoft Store package (the Store handles updates there).
pub fn is_store() -> bool {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().to_lowercase().contains("\\windowsapps\\"))
        .unwrap_or(false)
}

/// After an update: the previous Respawn.exe and the downloaded installer are no longer needed.
pub fn clean_up_after_update() {
    let Some(dir) = install_dir() else { return };
    let _ = std::fs::remove_file(dir.join("Respawn.exe.old"));
    if let Some(updates) = updates_dir() {
        let _ = std::fs::remove_dir_all(updates);
    }
}
