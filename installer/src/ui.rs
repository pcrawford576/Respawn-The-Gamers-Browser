//! Windows' own dialogs (TaskDialog and the folder picker), so the installer needs no
//! window code of its own and looks like part of Windows.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, WPARAM};
use windows_sys::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_APARTMENTTHREADED};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::Shell::{
    SHBrowseForFolderW, SHGetPathFromIDListW, BFFM_INITIALIZED, BFFM_SETSELECTIONW, BIF_NEWDIALOGSTYLE,
    BIF_RETURNONLYFSDIRS, BROWSEINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{LoadIconW, SendMessageW, IDCANCEL};

pub const TITLE: &str = "Respawn Setup";

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Optional text: an empty string means "not shown".
fn wide_opt(s: &str) -> Option<Vec<u16>> {
    (!s.is_empty()).then(|| wide(s))
}

fn ptr(v: &Option<Vec<u16>>) -> *const u16 {
    v.as_ref().map(|w| w.as_ptr()).unwrap_or(std::ptr::null())
}

#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    App,
    Warning,
    Error,
}

/// One dialog. Buttons are (id, text); ids 100+ are ours, IDCANCEL (2) means closed/cancelled.
pub struct Dialog<'a> {
    pub heading: &'a str,
    pub text: &'a str,
    pub buttons: &'a [(i32, &'a str)],
    /// Adds a Cancel button (Esc and the X also cancel).
    pub cancel: bool,
    /// A tick box under the buttons: (label, ticked to start with).
    pub check: Option<(&'a str, bool)>,
    /// Shown behind a "Details" toggle.
    pub details: &'a str,
    pub icon: Icon,
    /// Big buttons with a second line (text after a newline) instead of plain buttons.
    pub big_buttons: bool,
}

impl Default for Dialog<'_> {
    fn default() -> Self {
        Dialog { heading: "", text: "", buttons: &[], cancel: false, check: None, details: "", icon: Icon::App, big_buttons: false }
    }
}

#[allow(dead_code)]
pub const CANCELLED: i32 = IDCANCEL as i32;

/// Shows the dialog; returns (button pressed, whether the tick box is ticked).
pub fn ask(d: &Dialog) -> (i32, bool) {
    show(d, None)
}

pub fn info(heading: &str, text: &str) {
    ask(&Dialog { heading, text, buttons: &[(100, "OK")], ..Default::default() });
}

pub fn error(heading: &str, text: &str) {
    ask(&Dialog { heading, text, buttons: &[(100, "OK")], icon: Icon::Error, ..Default::default() });
}

/// Runs `work` on a second thread while a "please wait" dialog with a moving bar is shown.
/// The dialog closes by itself when the work is done; it can't be cancelled half way.
pub fn busy<T: Send + 'static>(heading: &str, text: &str, work: impl FnOnce() -> T + Send + 'static) -> T {
    let done = Arc::new(AtomicBool::new(false));
    let flag = done.clone();
    let worker = std::thread::spawn(move || {
        let r = work();
        flag.store(true, Ordering::SeqCst);
        r
    });
    show(&Dialog { heading, text, cancel: true, ..Default::default() }, Some(&done));
    worker.join().expect("setup work stopped unexpectedly")
}

fn show(d: &Dialog, busy: Option<&AtomicBool>) -> (i32, bool) {
    let title = wide(TITLE);
    let heading = wide_opt(d.heading);
    let text = wide_opt(d.text);
    let details = wide_opt(d.details);
    let check = d.check.map(|(t, _)| wide(t));
    let labels: Vec<Vec<u16>> = d.buttons.iter().map(|(_, t)| wide(t)).collect();
    let buttons: Vec<TASKDIALOG_BUTTON> = d
        .buttons
        .iter()
        .zip(&labels)
        .map(|((id, _), w)| TASKDIALOG_BUTTON { nButtonID: *id, pszButtonText: w.as_ptr() })
        .collect();

    unsafe {
        let mut c: TASKDIALOGCONFIG = std::mem::zeroed();
        c.cbSize = std::mem::size_of::<TASKDIALOGCONFIG>() as u32;
        let hinst = GetModuleHandleW(std::ptr::null());
        c.hInstance = hinst;
        c.pszWindowTitle = title.as_ptr();
        c.pszMainInstruction = ptr(&heading);
        c.pszContent = ptr(&text);
        c.pszExpandedInformation = ptr(&details);
        let mut flags = TDF_SIZE_TO_CONTENT;
        if d.cancel {
            flags |= TDF_ALLOW_DIALOG_CANCELLATION;
            c.dwCommonButtons = TDCBF_CANCEL_BUTTON;
        }
        if d.big_buttons {
            flags |= TDF_USE_COMMAND_LINKS;
        }
        match d.icon {
            Icon::App => {
                // Respawn's icon (resource 1 in this exe).
                let icon = LoadIconW(hinst, 1 as _);
                if !icon.is_null() {
                    flags |= TDF_USE_HICON_MAIN;
                    c.Anonymous1.hMainIcon = icon;
                }
            }
            Icon::Warning => c.Anonymous1.pszMainIcon = TD_WARNING_ICON,
            Icon::Error => c.Anonymous1.pszMainIcon = TD_ERROR_ICON,
        }
        if !buttons.is_empty() {
            c.cButtons = buttons.len() as u32;
            c.pButtons = buttons.as_ptr();
            c.nDefaultButton = buttons[0].nButtonID;
        }
        if let Some(w) = &check {
            c.pszVerificationText = w.as_ptr();
            if d.check.map(|(_, on)| on).unwrap_or(false) {
                flags |= TDF_VERIFICATION_FLAG_CHECKED;
            }
        }
        if let Some(done) = busy {
            flags |= TDF_SHOW_MARQUEE_PROGRESS_BAR | TDF_CALLBACK_TIMER;
            c.pfCallback = Some(busy_callback);
            c.lpCallbackData = done as *const AtomicBool as isize;
        }
        c.dwFlags = flags;

        let mut pressed = 0i32;
        let mut ticked: BOOL = 0;
        let hr = TaskDialogIndirect(&c, &mut pressed, std::ptr::null_mut(), &mut ticked);
        if hr < 0 {
            return (CANCELLED, false);
        }
        (pressed, ticked != 0)
    }
}

/// Keeps the "please wait" dialog open until the work is done, then closes it.
unsafe extern "system" fn busy_callback(hwnd: HWND, msg: i32, _w: WPARAM, _l: LPARAM, data: isize) -> i32 {
    let done = &*(data as *const AtomicBool);
    match msg {
        TDN_CREATED => {
            SendMessageW(hwnd, TDM_SET_PROGRESS_BAR_MARQUEE as u32, 1, 0);
            SendMessageW(hwnd, TDM_ENABLE_BUTTON as u32, IDCANCEL as usize, 0);
            0
        }
        TDN_TIMER if done.load(Ordering::SeqCst) => {
            SendMessageW(hwnd, TDM_ENABLE_BUTTON as u32, IDCANCEL as usize, 1);
            SendMessageW(hwnd, TDM_CLICK_BUTTON as u32, IDCANCEL as usize, 0);
            0
        }
        // S_FALSE keeps the dialog open (Esc / the X while still working).
        TDN_BUTTON_CLICKED if !done.load(Ordering::SeqCst) => 1,
        _ => 0,
    }
}

/// Windows' "Browse for folder" dialog. Starts at `start`; None if cancelled.
pub fn pick_folder(heading: &str, start: &std::path::Path) -> Option<std::path::PathBuf> {
    let heading = wide(heading);
    // Start at the nearest folder that exists.
    let mut s = start.to_path_buf();
    while !s.is_dir() {
        if !s.pop() {
            break;
        }
    }
    let start_w = wide(&s.display().to_string());
    unsafe {
        CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let mut name = [0u16; 260];
        let mut bi: BROWSEINFOW = std::mem::zeroed();
        bi.pszDisplayName = name.as_mut_ptr();
        bi.lpszTitle = heading.as_ptr();
        bi.ulFlags = BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE;
        bi.lpfn = Some(browse_callback);
        bi.lParam = start_w.as_ptr() as LPARAM;
        let pidl = SHBrowseForFolderW(&bi);
        if pidl.is_null() {
            return None;
        }
        let mut path = [0u16; 1024];
        let ok = SHGetPathFromIDListW(pidl, path.as_mut_ptr());
        CoTaskMemFree(pidl as *const _);
        if ok == 0 {
            return None;
        }
        let len = path.iter().position(|&c| c == 0).unwrap_or(path.len());
        Some(String::from_utf16_lossy(&path[..len]).into())
    }
}

unsafe extern "system" fn browse_callback(hwnd: HWND, msg: u32, _l: LPARAM, data: LPARAM) -> i32 {
    if msg == BFFM_INITIALIZED {
        SendMessageW(hwnd, BFFM_SETSELECTIONW, 1, data);
    }
    0
}
