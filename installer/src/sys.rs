//! Small Windows helpers: special folders, running programs, the old installer's
//! registry entry, shortcuts and hidden helper commands.

use crate::ui::wide;
use std::path::{Path, PathBuf};
use std::process::Command;
use windows_sys::Win32::Foundation::{CloseHandle, BOOL, HWND, INVALID_HANDLE_VALUE, LPARAM, WAIT_OBJECT_0};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Registry::{RegDeleteTreeW, RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
};
use windows_sys::Win32::UI::Shell::{SHGetKnownFolderPath, ShellExecuteW, FOLDERID_Desktop, FOLDERID_Programs};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, SW_SHOWNORMAL, WM_CLOSE,
};

const SYNCHRONIZE: u32 = 0x0010_0000;

fn from_wide(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

fn known_folder(id: &windows_sys::core::GUID) -> Option<PathBuf> {
    unsafe {
        let mut p: *mut u16 = std::ptr::null_mut();
        let hr = SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut p);
        if hr < 0 || p.is_null() {
            return None;
        }
        let mut len = 0;
        while *p.add(len) != 0 {
            len += 1;
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
        CoTaskMemFree(p as *const _);
        Some(PathBuf::from(s))
    }
}

pub fn desktop_shortcut() -> Option<PathBuf> {
    known_folder(&FOLDERID_Desktop).map(|d| d.join("Respawn.lnk"))
}

/// Start menu > Respawn folder (holds "Respawn" and "Uninstall Respawn").
pub fn start_menu_folder() -> Option<PathBuf> {
    known_folder(&FOLDERID_Programs).map(|d| d.join("Respawn"))
}

pub fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_dir())
}

fn reg_string(root: HKEY, key: &str, value: &str) -> Option<String> {
    let (k, v) = (wide(key), wide(value));
    let mut buf = vec![0u16; 2048];
    let mut size = (buf.len() * 2) as u32;
    let err = unsafe {
        RegGetValueW(root, k.as_ptr(), v.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr() as *mut _, &mut size)
    };
    (err == 0).then(|| from_wide(&buf)).filter(|s| !s.is_empty())
}

/// Microsoft Edge WebView2 Runtime (built into Windows 11 and up-to-date Windows 10).
pub fn webview2_installed() -> bool {
    const ID: &str = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
    let keys = [
        (HKEY_LOCAL_MACHINE, format!("SOFTWARE\\WOW6432Node\\Microsoft\\EdgeUpdate\\Clients\\{ID}")),
        (HKEY_LOCAL_MACHINE, format!("SOFTWARE\\Microsoft\\EdgeUpdate\\Clients\\{ID}")),
        (HKEY_CURRENT_USER, format!("Software\\Microsoft\\EdgeUpdate\\Clients\\{ID}")),
    ];
    keys.iter()
        .any(|(root, key)| reg_string(*root, key, "pv").map(|v| v != "0.0.0.0").unwrap_or(false))
}

/// A copy of Respawn installed by the old Windows installer (NSIS, "per user").
pub struct OldInstall {
    pub dir: PathBuf,
    pub uninstaller: PathBuf,
}

pub fn old_install() -> Option<OldInstall> {
    const KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Respawn";
    let cmd = reg_string(HKEY_CURRENT_USER, KEY, "UninstallString")?;
    let uninstaller = PathBuf::from(cmd.trim().trim_matches('"'));
    if !uninstaller.is_file() {
        return None;
    }
    let dir = reg_string(HKEY_CURRENT_USER, KEY, "InstallLocation")
        .map(|s| PathBuf::from(s.trim().trim_matches('"')))
        .filter(|p| p.is_dir())
        .or_else(|| uninstaller.parent().map(Path::to_path_buf))?;
    Some(OldInstall { dir, uninstaller })
}

/// Takes over from the old Windows installer without moving anything: removes its
/// uninstaller, its "Apps & features" entry and its Start menu shortcut. Respawn.exe is then
/// replaced by ours, and settings and logins in AppData are left exactly as they are.
pub fn retire_old_install(old: &OldInstall, new_dir: &Path) {
    let _ = std::fs::remove_file(&old.uninstaller);
    let key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Respawn");
    unsafe {
        RegDeleteTreeW(HKEY_CURRENT_USER, key.as_ptr());
    }
    // Its own shortcut sat straight in the Start menu (ours goes in a Respawn folder).
    if let Some(p) = known_folder(&FOLDERID_Programs).map(|d| d.join("Respawn.lnk")) {
        let _ = std::fs::remove_file(p);
    }
    // Moved to a different folder: the old program goes too (only Respawn's own files).
    if !same_dir(&old.dir, new_dir) {
        remove_shortcuts(&old.dir);
        let _ = std::fs::remove_file(old.dir.join(crate::APP_EXE));
        let _ = std::fs::remove_dir(&old.dir);
    }
}

fn same_dir(a: &Path, b: &Path) -> bool {
    let n = |p: &Path| p.display().to_string().trim_end_matches('\\').to_lowercase();
    n(a) == n(b)
}

/// Process ids of every running `exe_name` whose file lives in `dir`
/// (`dir` = None: wherever it lives).
pub fn running(exe_name: &str, dir: Option<&Path>) -> Vec<u32> {
    let mut found = vec![];
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return found;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e);
        while ok != 0 {
            if from_wide(&e.szExeFile).eq_ignore_ascii_case(exe_name) {
                let matches = match dir {
                    None => true,
                    Some(d) => process_path(e.th32ProcessID)
                        .and_then(|p| p.parent().map(|x| same_dir(x, d)))
                        .unwrap_or(false),
                };
                if matches {
                    found.push(e.th32ProcessID);
                }
            }
            ok = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
    }
    found
}

fn process_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut size);
        CloseHandle(h);
        (ok != 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..size as usize])))
    }
}

/// Waits up to `ms` for a process to end. True if it's gone.
pub fn wait_exit(pid: u32, ms: u32) -> bool {
    unsafe {
        let h = OpenProcess(SYNCHRONIZE, 0, pid);
        if h.is_null() {
            return true; // already gone
        }
        let r = WaitForSingleObject(h, ms);
        CloseHandle(h);
        r == WAIT_OBJECT_0
    }
}

/// Ends a program right away (used only when Respawn won't close by itself).
pub fn terminate(pid: u32) {
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !h.is_null() {
            TerminateProcess(h, 1);
            CloseHandle(h);
        }
    }
}

/// Asks the programs to close their windows, the same as clicking X
/// (Respawn saves its open tabs when it closes this way).
pub fn close_windows(pids: &[u32]) {
    unsafe extern "system" fn each(hwnd: HWND, l: LPARAM) -> BOOL {
        let pids = &*(l as *const Vec<u32>);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pids.contains(&pid) && IsWindowVisible(hwnd) != 0 {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
        1
    }
    let list: Vec<u32> = pids.to_vec();
    unsafe {
        EnumWindows(Some(each), &list as *const Vec<u32> as LPARAM);
    }
}

pub fn open_url(url: &str) {
    let (op, u) = (wide("open"), wide(url));
    unsafe {
        ShellExecuteW(std::ptr::null_mut(), op.as_ptr(), u.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL);
    }
}

pub fn start(exe: &Path) -> bool {
    let mut cmd = Command::new(exe);
    if let Some(d) = exe.parent() {
        cmd.current_dir(d);
    }
    cmd.spawn().is_ok()
}

fn powershell(script: &str, env: &[(&str, String)]) -> bool {
    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script]);
    for (k, v) in env {
        cmd.env(k, v);
    }
    hide(&mut cmd);
    cmd.status().map(|s| s.success()).unwrap_or(false)
}

fn shortcut_env(dir: &Path) -> Vec<(&'static str, String)> {
    let s = |p: Option<PathBuf>| p.map(|p| p.display().to_string()).unwrap_or_default();
    vec![
        ("RS_DESKTOP", s(desktop_shortcut())),
        ("RS_MENU", s(start_menu_folder())),
        ("RS_TARGET", dir.join(crate::APP_EXE).display().to_string()),
        ("RS_UNINSTALL", dir.join(crate::UNINSTALL_EXE).display().to_string()),
        ("RS_DIR", format!("{}\\", dir.display().to_string().trim_end_matches('\\'))),
    ]
}

/// A desktop icon, and a Respawn folder in the Start menu with "Respawn" and "Uninstall Respawn".
pub fn add_shortcuts(dir: &Path) -> bool {
    const PS: &str = r#"
$w = New-Object -ComObject WScript.Shell
$dir = $env:RS_DIR.TrimEnd('\')
function Link($path, $target, $desc) {
  if (-not $path) { return }
  $s = $w.CreateShortcut($path)
  $s.TargetPath = $target
  $s.WorkingDirectory = $dir
  $s.IconLocation = "$target,0"
  $s.Description = $desc
  $s.Save()
}
Link $env:RS_DESKTOP $env:RS_TARGET 'Respawn - The Gamers Browser'
if ($env:RS_MENU) {
  New-Item -ItemType Directory -Force -Path $env:RS_MENU | Out-Null
  Link (Join-Path $env:RS_MENU 'Respawn.lnk') $env:RS_TARGET 'Respawn - The Gamers Browser'
  Link (Join-Path $env:RS_MENU 'Uninstall Respawn.lnk') $env:RS_UNINSTALL 'Uninstall Respawn'
}"#;
    powershell(PS, &shortcut_env(dir))
}

/// Removes the desktop icon and the Start menu folder's shortcuts, but only ones that point
/// into `dir` (another Respawn install elsewhere keeps its own), then the folder if it's empty.
pub fn remove_shortcuts(dir: &Path) {
    const PS: &str = r#"
$w = New-Object -ComObject WScript.Shell
$links = @($env:RS_DESKTOP)
if ($env:RS_MENU) { $links += (Join-Path $env:RS_MENU 'Respawn.lnk'), (Join-Path $env:RS_MENU 'Uninstall Respawn.lnk') }
foreach ($p in $links) {
  if (-not $p -or -not (Test-Path -LiteralPath $p)) { continue }
  $t = $w.CreateShortcut($p).TargetPath
  if ($t -and $t.StartsWith($env:RS_DIR, [StringComparison]::OrdinalIgnoreCase)) { Remove-Item -LiteralPath $p -Force }
}
if ($env:RS_MENU -and (Test-Path -LiteralPath $env:RS_MENU) -and -not (Get-ChildItem -LiteralPath $env:RS_MENU -Force)) {
  Remove-Item -LiteralPath $env:RS_MENU -Force
}"#;
    powershell(PS, &shortcut_env(dir));
}

/// Respawn's name and icon for Windows notifications (src-tauri\src\chat.rs puts them there).
pub fn forget_notifications() {
    let key = wide(r"Software\Classes\AppUserModelId\gg.respawn.browser");
    unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, key.as_ptr()) };
}

/// After this program ends, deletes `file` and then `dir` if it's empty.
/// (A running program can't delete its own file, so a hidden command does it a moment later.)
pub fn delete_after_exit(file: &Path, dir: &Path) {
    let script = format!(
        "/d /c ping 127.0.0.1 -n 3 >nul & del /f /q \"{}\" & rmdir \"{}\"",
        file.display(),
        dir.display()
    );
    let mut cmd = Command::new("cmd.exe");
    raw_arg(&mut cmd, &script);
    hide(&mut cmd);
    let _ = cmd.spawn();
}

#[cfg(windows)]
fn hide(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(windows)]
fn raw_arg(cmd: &mut Command, arg: &str) {
    use std::os::windows::process::CommandExt;
    cmd.raw_arg(arg);
}

// (Lets the code be checked on Linux; the installer itself only runs on Windows.)
#[cfg(not(windows))]
fn hide(_: &mut Command) {}
#[cfg(not(windows))]
fn raw_arg(cmd: &mut Command, arg: &str) {
    cmd.arg(arg);
}
