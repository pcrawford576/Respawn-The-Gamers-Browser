//! Respawn Setup: installs, updates and uninstalls Respawn without the Windows installer.
//!
//! Respawn goes in the same folder the old Windows installer used (%LOCALAPPDATA%\Respawn,
//! or another folder you pick), and your data stays where it always was, so nothing moves:
//!
//!   %LOCALAPPDATA%\Respawn\
//!     Respawn.exe              the browser
//!     Uninstall Respawn.exe    this program (run it to uninstall)
//!     respawn.installed        tells Respawn it was installed by Setup and can update itself
//!   %APPDATA%\gg.respawn.browser\        settings, saved accounts, history, open tabs
//!   %LOCALAPPDATA%\gg.respawn.browser\   logins (WebView2 profiles)
//!
//! No registry entries, no admin rights. Shortcuts: desktop + Start menu > Respawn.
//!
//!   respawn-setup.exe                                  install (or reinstall / upgrade)
//!   Uninstall Respawn.exe  (or --uninstall)            uninstall, optionally keeping your data
//!   respawn-setup.exe --update --dir <folder> --pid <n>
//!       used by Help > Check for updates: waits for Respawn (process n) to close,
//!       swaps in the new version and starts it again.
#![windows_subsystem = "windows"]

mod sys;
mod ui;

use std::path::{Path, PathBuf};
use ui::{Dialog, Icon};

pub const APP_EXE: &str = "Respawn.exe";
pub const UNINSTALL_EXE: &str = "Uninstall Respawn.exe";
const MARKER: &str = "respawn.installed";
const VERSION: &str = env!("RESPAWN_VERSION");
const WEBVIEW2_URL: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";

/// The browser itself, built into this installer.
static PAYLOAD: &[u8] = include_bytes!(env!("RESPAWN_EXE_PATH"));

/// Respawn's AppData folder name (settings in Roaming, logins in Local).
const APP_ID: &str = "gg.respawn.browser";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |name: &str| args.iter().position(|a| a.eq_ignore_ascii_case(name)).and_then(|i| args.get(i + 1)).cloned();
    let flag = |name: &str| args.iter().any(|a| a.eq_ignore_ascii_case(name));
    let me = std::env::current_exe().unwrap_or_default();
    let my_name = me.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();

    let result = if flag("--update") {
        match (arg("--dir"), arg("--pid").and_then(|p| p.parse().ok())) {
            (Some(dir), Some(pid)) => update(PathBuf::from(dir), pid),
            _ => Err("--update needs --dir and --pid".into()),
        }
    } else if flag("--uninstall") || my_name.starts_with("uninstall") {
        uninstall(arg("--dir").map(PathBuf::from).or_else(|| me.parent().map(Path::to_path_buf)))
    } else {
        install()
    };
    if let Err(e) = result {
        ui::error("Something went wrong", &e);
    }
}

// ---------------------------------------------------------------- install

fn default_dir() -> PathBuf {
    // Run from an existing install's folder: reinstall/upgrade that one.
    if let Some(here) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
        if here.join(MARKER).exists() {
            return here;
        }
    }
    sys::env_dir("LOCALAPPDATA").unwrap_or_else(|| PathBuf::from("C:\\")).join("Respawn")
}

/// A folder picked in the browser: use it as is if it's empty or already holds Respawn,
/// otherwise make a Respawn folder inside it (so we never mix our files into, say, Documents).
fn install_dir_from(picked: PathBuf) -> PathBuf {
    let empty = std::fs::read_dir(&picked).map(|mut d| d.next().is_none()).unwrap_or(true);
    let ours = picked.join(MARKER).exists() || picked.join(APP_EXE).exists();
    let named = picked.file_name().map(|n| n.to_string_lossy().eq_ignore_ascii_case("Respawn")).unwrap_or(false);
    if empty || ours || named {
        picked
    } else {
        picked.join("Respawn")
    }
}

fn install() -> Result<(), String> {
    const INSTALL: i32 = 100;
    const CHANGE: i32 = 101;

    if !sys::webview2_installed() {
        const GET: i32 = 100;
        const ANYWAY: i32 = 101;
        let (b, _) = ui::ask(&Dialog {
            heading: "Respawn needs Microsoft Edge WebView2",
            text: "WebView2 is the free part of Windows that Respawn shows web pages with. It's built into \
                   Windows 11 but missing on this PC.\n\nGet it from Microsoft, install it, then run Respawn Setup again.",
            buttons: &[(GET, "Get WebView2"), (ANYWAY, "Install Respawn anyway")],
            cancel: true,
            icon: Icon::Warning,
            ..Default::default()
        });
        match b {
            GET => {
                sys::open_url(WEBVIEW2_URL);
                return Ok(());
            }
            ANYWAY => {}
            _ => return Ok(()),
        }
    }

    // Installed with the old Windows installer? Use the same folder, so nothing moves.
    let old = sys::old_install();
    let mut dir = old.as_ref().map(|o| o.dir.clone()).unwrap_or_else(default_dir);
    let mut shortcuts = true;
    loop {
        let existing = dir.join(MARKER).exists() || dir.join(APP_EXE).exists();
        let heading = if existing { format!("Update Respawn to {VERSION}") } else { format!("Install Respawn {VERSION}") };
        let text = format!(
            "Folder:\n{}\n\nNo admin rights needed.{}",
            dir.display(),
            if existing {
                "\n\nRespawn is already here. It's replaced in place: your settings, saved accounts, logins and tabs stay exactly where they are."
            } else {
                ""
            }
        );
        let (b, ticked) = ui::ask(&Dialog {
            heading: &heading,
            text: &text,
            buttons: &[(INSTALL, if existing { "Update" } else { "Install" }), (CHANGE, "Change folder…")],
            cancel: true,
            check: Some(("Add a desktop icon and a Respawn folder to the Start menu", shortcuts)),
            ..Default::default()
        });
        shortcuts = ticked;
        match b {
            INSTALL => break,
            CHANGE => {
                if let Some(p) = ui::pick_folder("Where should Respawn go? (A Respawn folder is made inside the one you pick.)", &dir) {
                    dir = install_dir_from(p);
                }
            }
            _ => return Ok(()),
        }
    }

    if !close_respawn(&dir)? {
        return Ok(());
    }
    // The old copy lives somewhere else: it has to close too, then it's tidied away.
    if let Some(o) = old.as_ref().filter(|o| !same_file(&o.dir, &dir)) {
        if !close_respawn(&o.dir)? {
            return Ok(());
        }
    }

    let target = dir.clone();
    let moved_back = ui::busy("Installing Respawn…", "", move || -> Result<bool, String> {
        // Take over from the old Windows installer: its program and uninstall entry go,
        // your settings and logins (in AppData) are not touched.
        if let Some(o) = &old {
            sys::retire_old_install(o, &target);
        }
        let moved_back = move_data_back(&target)?;
        write_app(&target)?;
        if shortcuts {
            sys::add_shortcuts(&target);
        }
        Ok(moved_back)
    })?;

    const RUN: i32 = 100;
    const CLOSE: i32 = 101;
    let mut text = format!(
        "Respawn {VERSION} is in:\n{}\n\nTo uninstall it later, use Start menu > Respawn > Uninstall Respawn, \
         or run \"{UNINSTALL_EXE}\" in that folder.",
        dir.display()
    );
    if moved_back {
        text += "\n\nYour settings, saved accounts and logins were moved back to where Respawn always kept them (AppData).";
    }
    let (b, _) = ui::ask(&Dialog {
        heading: "Respawn is installed",
        text: &text,
        buttons: &[(RUN, "Start Respawn"), (CLOSE, "Close")],
        ..Default::default()
    });
    if b == RUN {
        sys::start(&dir.join(APP_EXE));
    }
    Ok(())
}

/// Puts this version's Respawn.exe, the uninstaller and the portable marker into `dir`.
/// The old Respawn.exe is kept as Respawn.exe.old until the new one has started once.
fn write_app(dir: &Path) -> Result<(), String> {
    let fail = |what: &str, e: std::io::Error| format!("Couldn't {what} in\n{}\n\n{e}", dir.display());
    std::fs::create_dir_all(dir).map_err(|e| fail("create the folder", e))?;

    let exe = dir.join(APP_EXE);
    let new = dir.join("Respawn.exe.new");
    let old = dir.join("Respawn.exe.old");
    std::fs::write(&new, PAYLOAD).map_err(|e| fail("write Respawn.exe", e))?;
    let _ = std::fs::remove_file(&old);
    let had_old = exe.exists();
    if had_old {
        std::fs::rename(&exe, &old).map_err(|e| {
            let _ = std::fs::remove_file(&new);
            fail("replace Respawn.exe (is Respawn still open?)", e)
        })?;
    }
    if let Err(e) = std::fs::rename(&new, &exe) {
        if had_old {
            let _ = std::fs::rename(&old, &exe);
        }
        return Err(fail("put the new Respawn.exe in place", e));
    }

    // This program doubles as the uninstaller.
    let me = std::env::current_exe().map_err(|e| fail("find the setup program", e))?;
    let uninstaller = dir.join(UNINSTALL_EXE);
    if !same_file(&me, &uninstaller) {
        std::fs::copy(&me, &uninstaller).map_err(|e| fail("write the uninstaller", e))?;
    }
    let _ = std::fs::remove_file(dir.join("respawn.portable")); // from an earlier test build
    std::fs::write(
        dir.join(MARKER),
        "Respawn Setup installed Respawn here. Respawn uses this file to know it can update itself\r\n\
         (Help > Check for updates). Your settings and logins are in AppData, as always.\r\n",
    )
    .map_err(|e| fail("write respawn.installed", e))?;
    Ok(())
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// Files Respawn keeps in Roaming AppData; everything else (logins, saved accounts) is Local.
const ROAMING_FILES: &[&str] = &["settings.json", "history.json", "session.json", "clancorner-session.bin"];

/// An earlier test build of Setup moved everything into `<dir>\data` (marked by
/// respawn.portable). Puts it back in AppData where Respawn normally keeps it. Folders on the
/// same drive are moved, not copied, so this takes a moment however big the logins are.
/// The stale copies that build left behind in AppData are renamed to gg.respawn.browser.old.
/// Returns true if anything was moved.
fn move_data_back(dir: &Path) -> Result<bool, String> {
    let data = dir.join("data");
    if !dir.join("respawn.portable").exists() || !data.is_dir() {
        return Ok(false);
    }
    let (Some(roaming), Some(local)) = (sys::env_dir("APPDATA"), sys::env_dir("LOCALAPPDATA")) else {
        return Err("Couldn't find your AppData folder.".into());
    };
    let (roaming, local) = (roaming.join(APP_ID), local.join(APP_ID));
    for d in [&roaming, &local] {
        if d.exists() {
            let backup = free_name(d, "old");
            move_path(d, &backup).map_err(|e| format!("Couldn't set aside the old copy in\n{}\n\n{e}", d.display()))?;
        }
    }
    let fail = |e: std::io::Error| format!("Couldn't move your Respawn data back to AppData.\n\n{e}\n\nIt's all still in\n{}", data.display());
    std::fs::create_dir_all(&roaming).map_err(fail)?;
    std::fs::create_dir_all(&local).map_err(fail)?;
    for e in std::fs::read_dir(&data).map_err(fail)?.flatten() {
        let name = e.file_name();
        let n = name.to_string_lossy().to_lowercase();
        if n == "updates" {
            let _ = std::fs::remove_dir_all(e.path());
            continue;
        }
        let to = if ROAMING_FILES.contains(&n.as_str()) { roaming.join(&name) } else { local.join(&name) };
        move_path(&e.path(), &to).map_err(fail)?;
    }
    let _ = std::fs::remove_dir(&data);
    Ok(true)
}

/// `path` with ".<tag>" added, or ".<tag>2", ".<tag>3"… if that's taken.
fn free_name(path: &Path, tag: &str) -> PathBuf {
    let base = path.display().to_string();
    let mut i = 1;
    loop {
        let p = PathBuf::from(if i == 1 { format!("{base}.{tag}") } else { format!("{base}.{tag}{i}") });
        if !p.exists() {
            return p;
        }
        i += 1;
    }
}

/// Moves a file or folder. Retries for a few seconds (WebView2's helper programs can hold
/// files briefly after Respawn closes), and copies + deletes if it's on another drive.
fn move_path(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut last = None;
    for _ in 0..20 {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => last = Some(e),
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    // Different drive (rename can't do that): copy, then remove the original.
    if copy_tree(from, to).is_ok() {
        let _ = if from.is_dir() { std::fs::remove_dir_all(from) } else { std::fs::remove_file(from) };
        return Ok(());
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("move failed")))
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            copy_tree(&e.path(), &to.join(e.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(from, to).map(|_| ())
    }
}

/// Makes sure no Respawn is running from `dir`. False if the person gave up.
fn close_respawn(dir: &Path) -> Result<bool, String> {
    const CLOSE: i32 = 100;
    const RETRY: i32 = 101;
    loop {
        let pids = sys::running(APP_EXE, Some(dir));
        if pids.is_empty() {
            return Ok(true);
        }
        let (b, _) = ui::ask(&Dialog {
            heading: "Respawn is open",
            text: "Respawn needs to close first. Your open tabs are saved and come back next time. \
                   If it doesn't respond (or is stuck running in the background), Setup closes it for you.",
            buttons: &[(CLOSE, "Close Respawn"), (RETRY, "I closed it, try again")],
            cancel: true,
            icon: Icon::Warning,
            ..Default::default()
        });
        match b {
            CLOSE => {
                let gone = ui::busy("Closing Respawn…", "", move || stop_respawn(&pids));
                if !gone {
                    ui::info("Respawn didn't close", "Close it in Task Manager (Details tab, Respawn.exe), then try again.");
                }
            }
            RETRY => {}
            _ => return Ok(false),
        }
    }
}

/// Asks Respawn to close (it saves its tabs), and if it hasn't gone after a few seconds -
/// or it's stuck in the background with no window - ends it. True when all are gone.
fn stop_respawn(pids: &[u32]) -> bool {
    sys::close_windows(pids);
    for p in pids {
        if !sys::wait_exit(*p, 8_000) {
            sys::terminate(*p);
            sys::wait_exit(*p, 5_000);
        }
    }
    // Its WebView2 helper programs end on their own once Respawn has; give them a moment
    // so they let go of their files.
    std::thread::sleep(std::time::Duration::from_millis(1500));
    pids.iter().all(|p| sys::wait_exit(*p, 0))
}

// ---------------------------------------------------------------- update

fn update(dir: PathBuf, pid: u32) -> Result<(), String> {
    let target = dir.clone();
    let result = ui::busy(&format!("Updating Respawn to {VERSION}…"), "Respawn will open again in a moment.", move || {
        // Respawn closes itself right after starting us; give it time to save tabs and exit.
        if !sys::wait_exit(pid, 20_000) {
            stop_respawn(&[pid]);
        }
        let others = sys::running(APP_EXE, Some(&target));
        if !others.is_empty() {
            stop_respawn(&others);
        }
        if !sys::running(APP_EXE, Some(&target)).is_empty() {
            return Err("Respawn is still open, so it couldn't be updated. Close it and try Help > Check for updates again.".to_string());
        }
        write_app(&target)
    });
    let started = sys::start(&dir.join(APP_EXE));
    match result {
        Ok(()) if started => Ok(()),
        Ok(()) => Err(format!("Respawn was updated to {VERSION} but didn't start. Open it from\n{}", dir.display())),
        Err(e) => Err(e),
    }
}

// ---------------------------------------------------------------- uninstall

fn uninstall(dir: Option<PathBuf>) -> Result<(), String> {
    let dir = dir.ok_or("Couldn't tell which folder to uninstall.")?;
    if !dir.join(APP_EXE).exists() && !dir.join(MARKER).exists() {
        return Err(format!("There's no Respawn in\n{}", dir.display()));
    }
    const REMOVE: i32 = 100;
    let data = data_folders(&dir);
    let list: Vec<String> = data.iter().map(|p| p.display().to_string()).collect();
    let details = format!(
        "Your settings, saved accounts, Clan Corner sign-in, logins, history and open tabs are in:\n{}\n\n\
         Keep them and they're all back when you install Respawn again.",
        list.join("\n")
    );
    let (b, keep) = ui::ask(&Dialog {
        heading: "Uninstall Respawn?",
        text: &format!("Respawn will be removed from:\n{}", dir.display()),
        buttons: &[(REMOVE, "Uninstall")],
        cancel: true,
        check: Some(("Keep my saved accounts, logins and settings", true)),
        details: &details,
        ..Default::default()
    });
    if b != REMOVE {
        return Ok(());
    }
    if !close_respawn(&dir)? {
        return Ok(());
    }

    let target = dir.clone();
    let left = ui::busy("Uninstalling Respawn…", "", move || {
        sys::remove_shortcuts(&target);
        sys::forget_notifications();
        let mut left = vec![];
        for f in [APP_EXE, "Respawn.exe.old", "Respawn.exe.new", MARKER] {
            let p = target.join(f);
            if p.exists() && std::fs::remove_file(&p).is_err() {
                left.push(p);
            }
        }
        let _ = std::fs::remove_dir_all(target.join("updates"));
        if !keep {
            for d in data_folders(&target) {
                if std::fs::remove_dir_all(&d).is_err() {
                    left.push(d);
                }
            }
        }
        left
    });

    let mut text = String::new();
    if keep {
        text += "Your accounts, logins and settings were kept. Install Respawn again and they're all back.";
    }
    if !left.is_empty() {
        let list: Vec<String> = left.iter().map(|p| p.display().to_string()).collect();
        text += &format!("\n\nThese couldn't be removed (something is using them). Delete them by hand:\n{}", list.join("\n"));
    }
    ui::info("Respawn has been uninstalled", text.trim());

    // Remove this uninstaller (and the folder, if it's now empty) once we've exited.
    if let Ok(me) = std::env::current_exe() {
        if me.parent().map(|p| same_file(p, &dir)).unwrap_or(false) {
            sys::delete_after_exit(&me, &dir);
        }
    }
    Ok(())
}

/// Where Respawn keeps settings (Roaming AppData) and logins (Local AppData), plus a
/// data\ folder next to Respawn.exe if one exists (older "everything in one folder" builds).
fn data_folders(dir: &Path) -> Vec<PathBuf> {
    [sys::env_dir("APPDATA"), sys::env_dir("LOCALAPPDATA")]
        .into_iter()
        .flatten()
        .map(|d| d.join(APP_ID))
        .chain(std::iter::once(dir.join("data")))
        .filter(|d| d.is_dir())
        .collect()
}
