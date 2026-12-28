//! Windows' own dialogs for choosing a folder, and where to save a file.
//!
//! They wait for the user, so they run on threads of their own.

use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_OVERWRITEPROMPT, FOS_PICKFOLDERS, FileOpenDialog,
    FileSaveDialog, IFileDialog, IFileOpenDialog, IFileSaveDialog, SIGDN_FILESYSPATH,
};
use windows::core::{HSTRING, Interface, PCWSTR, Result};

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

pub fn folder(owner: usize) -> Option<PathBuf> {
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
pub fn open(owner: usize, label: &str, endings: &str) -> Option<PathBuf> {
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
