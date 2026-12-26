//! Asks Windows for everything the program shows, and does what it is told to do. Nothing here needs a window.

#![allow(non_upper_case_globals)] // The names that Windows gives to its constants.

pub mod actions;
pub mod apps;
pub mod collector;
pub mod costs;
pub mod counters;
pub mod cpu;
pub mod disks;
pub mod files;
pub mod gpu;
pub mod history;
pub mod net;
pub mod procs;
pub mod registry;
pub mod services;
pub mod startup;
pub mod trace;
pub mod users;

use std::sync::OnceLock;

use windows::Win32::Foundation::{CloseHandle, HANDLE, LUID};
use windows::Win32::Security::{
    AdjustTokenPrivileges, GetTokenInformation, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_ELEVATION, TOKEN_PRIVILEGES, TOKEN_QUERY, TokenElevation,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::System::SystemInformation::{GetSystemTimeAsFileTime, GetTickCount64, GetWindowsDirectoryW};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{HSTRING, PCSTR, PCWSTR};

/// Closes itself.
#[derive(Debug)]
pub struct Handle(pub HANDLE);

// A handle is a number that any thread may use.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}

/// Finds a function when it is first needed. So a library that only one page uses costs nothing at the start, and a
/// function that this Windows does not have is a missing answer instead of a program that does not start.
pub fn find(library: &str, function: &str) -> usize {
    unsafe {
        let Ok(library) = LoadLibraryExW(&HSTRING::from(library), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else { return 0 };
        let name = format!("{function}\0");
        GetProcAddress(library, PCSTR(name.as_ptr())).map_or(0, |function| function as usize)
    }
}

/// Declares functions that `find` looks up. Calling one answers `None` if it is not there.
macro_rules! late {
    ($library:literal: $(fn $name:ident($($argument:ident: $kind:ty),* $(,)?) -> $answer:ty;)*) => {$(
        #[allow(non_snake_case, clippy::too_many_arguments)]
        unsafe fn $name($($argument: $kind),*) -> Option<$answer> {
            static AT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
            let at = *AT.get_or_init(|| $crate::sys::find($library, stringify!($name)));
            if at == 0 {
                return None;
            }
            let function: unsafe extern "system" fn($($kind),*) -> $answer = unsafe { std::mem::transmute(at) };
            Some(unsafe { function($($argument),*) })
        }
    )*};
}
pub(crate) use late;

/// Text up to the first zero.
pub fn wide(units: &[u16]) -> String {
    let end = units.iter().position(|&unit| unit == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

/// # Safety
/// `text` is null or points at text that ends with a zero.
pub unsafe fn wide_at(text: *const u16) -> String {
    let text = PCWSTR(text);
    if text.is_null() { String::new() } else { String::from_utf16_lossy(unsafe { text.as_wide() }) }
}

/// A buffer for structures of Windows, which want to start at a multiple of 8.
pub fn buffer(bytes: usize) -> Vec<u64> {
    vec![0; bytes.div_ceil(8)]
}

/// Milliseconds since Windows started.
pub fn now() -> u64 {
    unsafe { GetTickCount64() }
}

/// Units of 100 ns since 1601.
pub fn file_time() -> u64 {
    let time = unsafe { GetSystemTimeAsFileTime() };
    u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
}

/// "C:\Windows"
pub fn windows_folder() -> &'static str {
    static FOLDER: OnceLock<String> = OnceLock::new();
    FOLDER.get_or_init(|| {
        let mut path = [0; 260];
        let length = unsafe { GetWindowsDirectoryW(Some(&mut path)) } as usize;
        if length == 0 { r"C:\Windows".into() } else { wide(&path) }
    })
}

/// Whether this program runs as administrator.
pub fn elevated() -> bool {
    static ELEVATED: OnceLock<bool> = OnceLock::new();
    *ELEVATED.get_or_init(|| unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let token = Handle(token);
        let mut elevation = TOKEN_ELEVATION::default();
        let size = size_of::<TOKEN_ELEVATION>() as u32;
        let answer = GetTokenInformation(token.0, TokenElevation, Some((&raw mut elevation).cast()), size, &mut 0);
        answer.is_ok() && elevation.TokenIsElevated != 0
    })
}

/// Switches on a right that administrators have but that is off until asked for, such as `SeDebugPrivilege`.
pub fn use_right(name: PCWSTR) -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let token = Handle(token);
        let mut luid = LUID::default();
        if LookupPrivilegeValueW(None, name, &mut luid).is_err() {
            return false;
        }
        let rights = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES { Luid: luid, Attributes: SE_PRIVILEGE_ENABLED }],
        };
        AdjustTokenPrivileges(token.0, false, Some(&rights), 0, None, None).is_ok()
    }
}
