//! The few things only Windows can tell us.

use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW, RegSetKeyValueW};
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime, GetSystemTimePreciseAsFileTime};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetProcessTimes, OpenProcess,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_VM_READ, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::{PCWSTR, w};

use slint::winit_030::winit;

use crate::ui::App;
use winit::platform::windows::{CornerPreference, WindowAttributesExtWindows};
use winit::window::WindowAttributes;

/// Nothing to get ready on Windows: see web/win.rs.
pub fn begin() {}

pub const fn in_browser() -> bool {
    false
}

/// Shows the report of the bench in the browser.
pub fn report(_: &str) {}

/// Whether the address of the page has this word.
pub fn asked_for(_: &str) -> bool {
    false
}

/// What the window before this one wrote. It comes through a pipe, which no other program can read.
pub fn handed() -> String {
    let mut line = String::new();
    let _ = std::io::BufRead::read_line(&mut std::io::stdin().lock(), &mut line);
    line
}

/// Only in a browser: the workspace that the page was loaded again for.
pub fn asked_space() -> Option<String> {
    None
}

/// Only in a browser: the server that the page came from.
pub fn own_server() -> String {
    String::new()
}

/// Only in a browser.
pub fn open_space(_: &str, _: &str) {}

/// Windows gives the window its size.
pub fn fit(_: &App) {}

/// What only Windows can do for the window.
pub fn dress(window: WindowAttributes) -> WindowAttributes {
    window.with_undecorated_shadow(true).with_corner_preference(CornerPreference::Round)
}

/// Another process may put its window before ours. If it fails, that one opens behind this one.
pub fn let_to_front(process: u32) {
    // SAFETY: a plain call with a number.
    let _ = unsafe { AllowSetForegroundWindow(process) };
}

/// How many minutes the clock of this PC is ahead of UTC now.
pub fn minutes_ahead() -> i64 {
    // SAFETY: neither has arguments or can fail.
    let (local, world) = unsafe { (GetLocalTime(), GetSystemTime()) };
    let minutes = |hour: u16, minute: u16| i64::from(hour) * 60 + i64::from(minute);
    let mut apart = minutes(local.wHour, local.wMinute) - minutes(world.wHour, world.wMinute);
    if local.wDay != world.wDay {
        // One of them is a day ahead. It is the later one, and at a month's end day 1.
        let ahead = local.wDay == world.wDay + 1 || (local.wDay == 1 && world.wDay > 27);
        apart += if ahead { 1440 } else { -1440 };
    }
    // Zones differ by quarters of an hour; the two calls may lie on both sides of a minute.
    (apart as f64 / 15.0).round() as i64 * 15
}

fn ticks(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

/// Milliseconds since Windows created this process.
pub fn process_age_ms() -> Option<f64> {
    let mut created = FILETIME::default();
    let (mut exit, mut kernel, mut user) = (created, created, created);
    // SAFETY: all four pointers are valid for the length of the call.
    let now = unsafe {
        GetProcessTimes(GetCurrentProcess(), &mut created, &mut exit, &mut kernel, &mut user)
            .ok()?;
        GetSystemTimePreciseAsFileTime()
    };
    // FILETIME counts in steps of 100 ns.
    Some(ticks(now).saturating_sub(ticks(created)) as f64 / 10_000.0)
}

/// Private memory (commit charge) of one process, in bytes.
fn private_bytes(process: HANDLE) -> Option<usize> {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    let pointer = (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>();
    // SAFETY: Windows accepts the longer structure when `size` says so.
    unsafe { GetProcessMemoryInfo(process, pointer, size) }.ok()?;
    Some(counters.PrivateUsage)
}

/// Every process that descends from this one, itself included.
fn process_tree() -> Vec<u32> {
    let mut all = Vec::new();
    // SAFETY: the snapshot handle is closed below and `entry` carries its own size.
    unsafe {
        if let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            let mut entry = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
            while more {
                all.push((entry.th32ProcessID, entry.th32ParentProcessID));
                more = Process32NextW(snapshot, &mut entry).is_ok();
            }
            let _ = CloseHandle(snapshot);
        }
    }
    // SAFETY: no arguments, cannot fail.
    let mut tree = vec![unsafe { GetCurrentProcessId() }];
    let mut next = 0;
    while next < tree.len() {
        let parent = tree[next];
        for (id, of) in &all {
            if *of == parent && !tree.contains(id) {
                tree.push(*id);
            }
        }
        next += 1;
    }
    tree
}

/// Private memory of the whole process tree in MB, and how many processes that was.
pub fn tree_memory_mb() -> Option<(f64, usize)> {
    let tree = process_tree();
    // SAFETY: the current process handle is always valid and needs no closing.
    let mut bytes = private_bytes(unsafe { GetCurrentProcess() })?;
    for id in &tree[1..] {
        // SAFETY: the handle is closed right after use.
        unsafe {
            let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ;
            if let Ok(process) = OpenProcess(access, false, *id) {
                bytes += private_bytes(process).unwrap_or(0);
                let _ = CloseHandle(process);
            }
        }
    }
    Some((bytes as f64 / (1024.0 * 1024.0), tree.len()))
}

/// Waits until a process is gone, but not for ever.
pub fn wait_for_end(id: u32) {
    // SAFETY: the handle is used here only, and closed.
    unsafe {
        if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, id) {
            let _ = WaitForSingleObject(process, 20_000);
            let _ = CloseHandle(process);
        }
    }
}

/// Windows' list of programs says which version is there, if the installer put this one there.
pub fn set_installed_version(exe: &std::path::Path, version: &str) {
    let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Squiggle");
    let mut place = [0u16; 1024];
    let mut size = size_of_val(&place) as u32;
    // SAFETY: Windows writes at most `size` bytes to `place`, and both texts end in a zero.
    let asked = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            w!("InstallLocation"),
            RRF_RT_REG_SZ,
            None,
            Some(place.as_mut_ptr().cast()),
            Some(&raw mut size),
        )
    };
    let place = String::from_utf16_lossy(&place[..(size as usize / 2).min(place.len())]);
    let here = exe.parent().map(|folder| folder.to_string_lossy().to_lowercase());
    if asked.is_err() || here != Some(place.trim_end_matches(['\0', '\\']).to_lowercase()) {
        return;
    }
    let text: Vec<u16> = version.encode_utf16().chain([0]).collect();
    // SAFETY: the size is that of `text`, which ends in a zero.
    let _ = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key,
            w!("DisplayVersion"),
            REG_SZ.0,
            Some(text.as_ptr().cast()),
            size_of_val(text.as_slice()) as u32,
        )
    };
}

/// Windows' "Animation effects" switch, turned off.
pub fn reduced_motion() -> bool {
    let mut animations: i32 = 1; // A Win32 BOOL.
    // SAFETY: this query writes one BOOL to the pointer.
    let asked = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut animations).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    asked.is_ok() && animations == 0
}

/// Whether Windows' setting for apps is "Dark".
pub fn dark_mode() -> bool {
    let mut light: u32 = 0;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: Windows writes at most `size` bytes to `light`, and both texts end in a zero.
    let asked = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut light).cast()),
            Some(&raw mut size),
        )
    };
    asked.is_ok() && light == 0
}

/// Whether a DLL is loaded in this process. Tells us which graphics path is really in use.
pub fn module_loaded(name: &str) -> bool {
    let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
    // SAFETY: `wide` ends in a zero and outlives the call.
    unsafe { GetModuleHandleW(PCWSTR(wide.as_ptr())) }.is_ok()
}
