//! Windows' own dialogs for choosing a folder, and where to save a file.
//!
//! They wait for the user, so they run on threads of their own.

use std::ffi::OsStr;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_OVERWRITEPROMPT, FOS_PICKFOLDERS, FileOpenDialog,
    FileSaveDialog, IFileDialog, IFileOpenDialog, IFileSaveDialog, SIGDN_FILESYSPATH, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SW_SHOWNORMAL};
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY,
    OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::core::{HSTRING, Interface, PCWSTR, PWSTR, Result, w};

fn start_com() {
    // SAFETY: called on a thread of our own that does nothing else.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
}

/// Shows the dialog. An error also means that the user cancelled it.
fn show(dialog: &IFileDialog, owner: usize) -> Result<PathBuf> {
    // SAFETY: `owner` is a window or null, and the text is freed after it was copied.
    unsafe {
        dialog.Show(Some(HWND(owner as *mut _)))?;
        let text = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = std::ffi::OsString::from_wide(text.as_wide());
        CoTaskMemFree(Some(text.0 as *const _));
        Ok(path.into())
    }
}

fn folder(owner: usize) -> Option<PathBuf> {
    start_com();
    let ask = || -> Result<PathBuf> {
        // SAFETY: plain calls of an object that lives until the end.
        let dialog: IFileOpenDialog = unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)? };
        unsafe { dialog.SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR)? };
        show(&dialog.cast()?, owner)
    };
    ask().ok()
}

/// A file to read. `endings` such as "*.zip;*.md".
fn open(owner: usize, label: &str, endings: &str) -> Option<PathBuf> {
    start_com();
    let (label, endings) = (HSTRING::from(label), HSTRING::from(endings));
    let ask = || -> Result<PathBuf> {
        let kinds = [
            COMDLG_FILTERSPEC { pszName: PCWSTR(label.as_ptr()), pszSpec: PCWSTR(endings.as_ptr()) },
            COMDLG_FILTERSPEC { pszName: windows::core::w!("All files"), pszSpec: windows::core::w!("*.*") },
        ];
        // SAFETY: the texts live until the end.
        let dialog: IFileOpenDialog = unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)? };
        unsafe {
            dialog.SetOptions(FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR)?;
            dialog.SetFileTypes(&kinds)?;
        }
        show(&dialog.cast()?, owner)
    };
    ask().ok()
}

/// Where to write a file. Windows asks before a file that is there is replaced.
pub fn save(owner: usize, name: &str, label: &str, ending: &str) -> Option<PathBuf> {
    start_com();
    let clean: String = name.chars().map(|c| if c.is_control() || "\\/:*?\"<>|".contains(c) { ' ' } else { c }).collect();
    let clean = clean.trim().trim_end_matches('.').chars().take(120).collect::<String>();
    let name = HSTRING::from(if clean.is_empty() { "Untitled" } else { clean.as_str() });
    let (label, pattern, ending) =
        (HSTRING::from(label), HSTRING::from(format!("*.{ending}")), HSTRING::from(ending));
    let ask = || -> Result<PathBuf> {
        let kinds =
            [COMDLG_FILTERSPEC { pszName: PCWSTR(label.as_ptr()), pszSpec: PCWSTR(pattern.as_ptr()) }];
        // SAFETY: the texts live until the end.
        let dialog: IFileSaveDialog = unsafe { CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)? };
        unsafe {
            dialog.SetOptions(FOS_OVERWRITEPROMPT | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR)?;
            dialog.SetFileTypes(&kinds)?;
            dialog.SetDefaultExtension(&ending)?;
            dialog.SetFileName(&name)?;
        }
        show(&dialog.cast()?, owner)
    };
    ask().ok()
}

/// Windows' dialog for a new file. The ending says what kind it is. `None` if it was cancelled.
pub fn save_drawing(owner: usize, name: &str) -> Option<PathBuf> {
    let mut path = vec![0u16; 32_768];
    // Signs that Windows does not allow in names, and a length it can take.
    let clean: String = name
        .chars()
        .map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { ' ' } else { c })
        .take(80)
        .collect();
    let clean = clean.trim().trim_end_matches('.');
    let clean = if clean.is_empty() { "Whiteboard" } else { clean };
    for (place, unit) in path.iter_mut().zip(clean.encode_utf16()) {
        *place = unit;
    }
    let mut ask = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: HWND(owner as *mut _),
        lpstrFilter: w!("PNG picture (*.png)\0*.png\0SVG drawing (*.svg)\0*.svg\0"),
        nFilterIndex: 1,
        lpstrFile: PWSTR(path.as_mut_ptr()),
        nMaxFile: path.len() as u32,
        lpstrDefExt: w!("png"),
        lpstrTitle: PCWSTR::null(),
        Flags: OFN_EXPLORER
            | OFN_OVERWRITEPROMPT
            | OFN_PATHMUSTEXIST
            | OFN_HIDEREADONLY
            | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    // SAFETY: every pointer in `ask` stays valid until the call returns, and `w!` adds the
    // second zero that ends the filter.
    if !unsafe { GetSaveFileNameW(&mut ask) }.as_bool() {
        return None;
    }
    let end = path.iter().position(|unit| *unit == 0).unwrap_or(path.len());
    let path = PathBuf::from(std::ffi::OsString::from_wide(&path[..end]));
    // The dialog puts ".png" on a name without an ending, whatever kind was picked.
    let svg = ask.nFilterIndex == 2;
    let right = path.extension().is_some_and(|ending| {
        ending.eq_ignore_ascii_case("svg") || ending.eq_ignore_ascii_case("png")
    });
    match (right, svg) {
        (true, true) if path.extension().is_some_and(|ending| ending.eq_ignore_ascii_case("png")) => {
            Some(path.with_extension("svg"))
        }
        (true, _) => Some(path),
        (false, true) => Some(path.with_extension("svg")),
        (false, false) => Some(path.with_extension("png")),
    }
}

/// The window that a dialog belongs to, as a number, because a handle cannot change threads.
pub fn front_window() -> usize {
    // SAFETY: no arguments. The answer can be null, which the dialog accepts.
    unsafe { GetForegroundWindow() }.0 as usize
}

/// Windows' own dialog. `None` if it was cancelled.
fn choose(owner: usize, picture: bool) -> Option<PathBuf> {
    let filter = if picture {
        w!("Pictures\0*.png;*.jpg;*.jpeg;*.gif;*.webp;*.bmp\0")
    } else {
        w!("All files\0*.*\0")
    };
    let mut path = vec![0u16; 32_768];
    let mut ask = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: HWND(owner as *mut _),
        lpstrFilter: filter,
        lpstrFile: PWSTR(path.as_mut_ptr()),
        nMaxFile: path.len() as u32,
        Flags: OFN_EXPLORER
            | OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_HIDEREADONLY
            | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    start_com();
    // SAFETY: every pointer in `ask` stays valid until the call returns, and `w!` adds the
    // second zero that ends the filter.
    if !unsafe { GetOpenFileNameW(&mut ask) }.as_bool() {
        return None;
    }
    let end = path.iter().position(|unit| *unit == 0).unwrap_or(path.len());
    Some(std::ffi::OsString::from_wide(&path[..end]).into())
}

/// A file, or a web or mail address.
pub fn open_with_its_program(what: &OsStr) {
    shell_open(what.encode_wide().chain([0]).collect());
}

pub fn show_in_folder(path: &Path) {
    let mut place = std::ffi::OsString::from("/select,\"");
    place.push(path);
    place.push("\"");
    let _ = Command::new("explorer.exe").raw_arg(place).spawn();
}

fn shell_open(what: Vec<u16>) {
    start_com();
    // SAFETY: `what` ends in a zero and outlives the call.
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(what.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

// ---- asks, and goes on with what was chosen ----
// On a thread of its own. Nothing happens if the user changed their mind.

fn then(ask: impl FnOnce(usize) -> Option<PathBuf> + Send + 'static, then: impl FnOnce(PathBuf) + Send + 'static) {
    let owner = front_window();
    std::thread::spawn(move || {
        if let Some(path) = ask(owner) {
            then(path);
        }
    });
}

pub fn chosen(picture: bool, work: impl FnOnce(PathBuf) + Send + 'static) {
    then(move |owner| choose(owner, picture), work);
}

pub fn folder_chosen(work: impl FnOnce(PathBuf) + Send + 'static) {
    then(folder, work);
}

pub fn file_chosen(label: &str, endings: &'static str, work: impl FnOnce(PathBuf) + Send + 'static) {
    let label = label.to_string();
    then(move |owner| open(owner, &label, endings), work);
}
