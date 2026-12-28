//! The few things only Windows can tell us.

use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetProcessTimes, OpenProcess,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::{PCWSTR, w};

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
