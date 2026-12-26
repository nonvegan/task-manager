//! The list of processes, and what is known about each.

use std::collections::HashMap;
use std::sync::Arc;

use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, HANDLE, HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Security::*;
use windows::Win32::Storage::Packaging::Appx::{GetApplicationUserModelId, GetPackageFullName};
use windows::Win32::System::RemoteDesktop::WTS_PROCESS_INFOW;
use windows::Win32::System::SystemInformation::{
    IMAGE_FILE_MACHINE, IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_ARM64, IMAGE_FILE_MACHINE_I386,
    IMAGE_FILE_MACHINE_UNKNOWN,
};
use windows::Win32::System::SystemServices::PROCESS_MITIGATION_DEP_POLICY;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PWSTR, w};

use super::{Handle, late, wide};
use crate::model::{APP, AppWindow, Info, Proc, ProcId, Text, Virtualization};
use crate::ntproc::{self, RawProc};

late! { "ntdll.dll":
    fn NtQuerySystemInformation(class: i32, buffer: *mut u8, size: u32, needed: *mut u32) -> i32;
    fn NtQueryInformationProcess(process: HANDLE, class: i32, buffer: *mut u8, size: u32, needed: *mut u32) -> i32;
}
late! { "wtsapi32.dll":
    fn WTSEnumerateProcessesW(server: HANDLE, zero: u32, version: u32, list: *mut *mut WTS_PROCESS_INFOW, count: *mut u32) -> BOOL;
    fn WTSFreeMemory(memory: *mut core::ffi::c_void) -> ();
}
late! { "user32.dll":
    fn GetDpiAwarenessContextForProcess(process: HANDLE) -> isize;
    fn GetAwarenessFromDpiAwarenessContext(context: isize) -> i32;
    fn AreDpiAwarenessContextsEqual(a: isize, b: isize) -> BOOL;
}

const PROCESSES: i32 = 5;
const TOO_SMALL: i32 = 0xc000_0004_u32 as i32;
const COMMAND_LINE: i32 = 60;
const BREAK_ON_TERMINATION: i32 = 29;

/// How much to find out about each process.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Depth {
    /// Where the program is and which app it belongs to. Enough for names, icons and groups.
    #[default]
    Path,
    /// Everything that is asked once.
    Facts,
}

/// What to ask again every time, because it changes. Each costs a call per process.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Extra {
    pub objects: bool,
    pub efficiency: bool,
}

struct Known {
    name: Text,
    process: Option<Handle>,
    info: Arc<Info>,
    depth: Depth,
}

#[derive(Default)]
pub struct Procs {
    buffer: Vec<u64>,
    known: HashMap<ProcId, Known>,
    /// Names of accounts, by the bytes of their SID.
    accounts: HashMap<Vec<u8>, Text>,
}

/// The processes, and beside them the bytes that each has read from and written to disks.
pub type Answer = (Vec<Proc>, Vec<Option<u64>>);

impl Procs {
    pub fn raw(&mut self) -> Vec<RawProc> {
        if self.buffer.is_empty() {
            self.buffer = super::buffer(512 << 10);
        }
        for _ in 0..8 {
            let size = self.buffer.len() * 8;
            let mut needed = 0;
            let start = self.buffer.as_mut_ptr().cast::<u8>();
            let Some(status) = (unsafe { NtQuerySystemInformation(PROCESSES, start, size as u32, &mut needed) }) else {
                return Vec::new();
            };
            if status == TOO_SMALL {
                // More processes may start before the next try.
                self.buffer = super::buffer((needed as usize).max(size) + (64 << 10));
                continue;
            }
            if status < 0 {
                return Vec::new();
            }
            let used = if needed == 0 { size } else { size.min(needed as usize) };
            let bytes = unsafe { std::slice::from_raw_parts(start, used) };
            return ntproc::parse(bytes, start as u64);
        }
        Vec::new()
    }

    pub fn list(&mut self, depth: Depth, extra: Extra) -> Answer {
        let raw = self.raw();
        let mut fallback = None;
        let mut procs = Vec::with_capacity(raw.len() + 1);
        let mut disk = Vec::with_capacity(raw.len() + 1);
        let mut still = HashMap::with_capacity(raw.len());
        for raw in raw {
            let id = ProcId { pid: raw.pid, created: raw.created };
            let mut known = self.known.remove(&id).unwrap_or_else(|| Known {
                name: if raw.pid == 0 { "System Idle Process".into() } else { raw.name.as_str().into() },
                process: open(raw.pid, PROCESS_QUERY_LIMITED_INFORMATION),
                info: Arc::default(),
                depth: Depth::Path,
            });
            let new = !known.info.open && known.depth == Depth::Path && known.info.path.is_none();
            if new {
                known.info = Arc::new(where_from(known.process.as_ref()));
            }
            if depth > known.depth {
                let mut info = (*known.info).clone();
                self.facts(known.process.as_ref(), &mut info);
                if info.user.is_none() {
                    // Windows tells whose a process is even if it does not let us open it.
                    let users = fallback.get_or_insert_with(|| self.users());
                    info.user = users.get(&raw.pid).cloned();
                }
                known.info = Arc::new(info);
                known.depth = depth;
            }
            let process = known.process.as_ref();
            let objects = if extra.objects { objects(raw.pid, process) } else { [None; 2] };
            let efficiency = if extra.efficiency { process.and_then(efficiency) } else { None };
            disk.push(raw.disk.map(|(read, written)| read.saturating_add(written)));
            procs.push(Proc {
                id,
                parent: raw.parent,
                name: known.name.clone(),
                session: raw.session,
                threads: raw.threads,
                handles: raw.handles,
                priority: raw.priority,
                suspended: raw.suspended,
                cpu_time: raw.cpu_time,
                cycles: raw.cycles,
                set: raw.set,
                private_set: raw.private_set,
                peak_set: raw.peak_set,
                commit: raw.commit,
                paged: raw.paged,
                nonpaged: raw.nonpaged,
                faults: raw.faults,
                io: raw.io,
                job: raw.job,
                user_objects: objects[0],
                gdi_objects: objects[1],
                efficiency,
                info: known.info.clone(),
                ..Default::default()
            });
            still.insert(id, known);
        }
        // What is left has ended. Letting go of its handle lets Windows forget it too.
        self.known = still;
        (procs, disk)
    }

    fn facts(&mut self, process: Option<&Handle>, info: &mut Info) {
        let Some(process) = process else { return };
        info.command = command_line(process).map(Into::into);
        info.platform = platform(process);
        info.critical = critical(process);
        info.dpi = dpi(process);
        let mut dep = PROCESS_MITIGATION_DEP_POLICY::default();
        if mitigation(process, ProcessDEPPolicy, &mut dep) {
            info.dep = Some(unsafe { dep.Anonymous.Flags } & 1 != 0);
        } else if info.platform.is_some_and(|platform| platform != "x86") {
            // 64-bit programs always have it, and Windows does not answer for them.
            info.dep = Some(true);
        }
        // Not known to Windows before version 2004.
        const SHADOW_STACK: PROCESS_MITIGATION_POLICY = PROCESS_MITIGATION_POLICY(15);
        let mut stack = 0u32;
        if mitigation(process, SHADOW_STACK, &mut stack) {
            info.shadow_stack = Some(stack & 1 != 0);
        }
        let mut token = HANDLE::default();
        if unsafe { OpenProcessToken(process.0, TOKEN_QUERY, &mut token) }.is_err() {
            return;
        }
        let token = Handle(token);
        info.elevated = token_number(&token, TokenElevation).map(|value| value != 0);
        info.virtualization = match token_number(&token, TokenVirtualizationAllowed) {
            None => Virtualization::Unknown,
            Some(0) => Virtualization::NotAllowed,
            Some(_) => match token_number(&token, TokenVirtualizationEnabled) {
                Some(0) => Virtualization::Off,
                Some(_) => Virtualization::On,
                None => Virtualization::Unknown,
            },
        };
        info.user = self.token_user(&token);
    }

    fn token_user(&mut self, token: &Handle) -> Option<Text> {
        let mut buffer = super::buffer(256);
        let start = buffer.as_mut_ptr().cast::<core::ffi::c_void>();
        let size = (buffer.len() * 8) as u32;
        unsafe { GetTokenInformation(token.0, TokenUser, Some(start), size, &mut 0) }.ok()?;
        let user = unsafe { &*start.cast::<TOKEN_USER>() };
        self.account(user.User.Sid)
    }

    /// "PC\name"
    pub fn account(&mut self, sid: PSID) -> Option<Text> {
        if sid.is_invalid() {
            return None;
        }
        let length = unsafe { GetLengthSid(sid) } as usize;
        let bytes = unsafe { std::slice::from_raw_parts(sid.0.cast::<u8>(), length) }.to_vec();
        if let Some(name) = self.accounts.get(&bytes) {
            return Some(name.clone());
        }
        let (mut name, mut domain) = ([0u16; 257], [0u16; 257]);
        let (mut a, mut b) = (name.len() as u32, domain.len() as u32);
        let mut kind = SID_NAME_USE::default();
        let (into, place) = (Some(PWSTR(name.as_mut_ptr())), Some(PWSTR(domain.as_mut_ptr())));
        unsafe { LookupAccountSidW(None, sid, into, &mut a, place, &mut b, &mut kind) }.ok()?;
        let (name, domain) = (wide(&name), wide(&domain));
        let name: Text = if domain.is_empty() { name } else { format!("{domain}\\{name}") }.into();
        self.accounts.insert(bytes, name.clone());
        Some(name)
    }

    fn users(&mut self) -> HashMap<u32, Text> {
        let mut list = std::ptr::null_mut();
        let mut count = 0;
        let mut users = HashMap::new();
        unsafe {
            if !WTSEnumerateProcessesW(HANDLE::default(), 0, 1, &mut list, &mut count).is_some_and(BOOL::as_bool) {
                return users;
            }
            for process in std::slice::from_raw_parts(list, count as usize) {
                if let Some(name) = self.account(process.pUserSid) {
                    users.insert(process.ProcessId, name);
                }
            }
            WTSFreeMemory(list.cast());
        }
        users
    }

    /// After changing something that was only asked once.
    pub fn forget(&mut self, pid: u32) {
        for (id, known) in &mut self.known {
            if id.pid == pid {
                known.depth = Depth::Path;
            }
        }
    }
}

pub fn open(pid: u32, access: PROCESS_ACCESS_RIGHTS) -> Option<Handle> {
    if pid == 0 {
        return None;
    }
    unsafe { OpenProcess(access, false, pid) }.ok().map(Handle)
}

fn where_from(process: Option<&Handle>) -> Info {
    let Some(process) = process else { return Info::default() };
    let mut info = Info { open: true, path: path(process).map(Into::into), ..Default::default() };
    let mut name = [0u16; 512];
    let mut length = name.len() as u32;
    let into = Some(PWSTR(name.as_mut_ptr()));
    if unsafe { GetPackageFullName(process.0, &mut length, into) }.is_ok() {
        info.package = Some(wide(&name).into());
        length = name.len() as u32;
        let into = Some(PWSTR(name.as_mut_ptr()));
        if unsafe { GetApplicationUserModelId(process.0, &mut length, into) }.is_ok() {
            info.app = Some(wide(&name).into());
        }
    }
    info.file = info.app.as_ref().map(|app| format!("{APP}{app}").into()).or_else(|| info.path.clone());
    info
}

pub fn path(process: &Handle) -> Option<String> {
    let mut path = vec![0u16; 520];
    loop {
        let mut length = path.len() as u32;
        let into = PWSTR(path.as_mut_ptr());
        match unsafe { QueryFullProcessImageNameW(process.0, PROCESS_NAME_WIN32, into, &mut length) } {
            Ok(()) => return Some(String::from_utf16_lossy(&path[..length as usize])),
            Err(error) if error.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult() && path.len() < 32768 => {
                path = vec![0; 32768];
            }
            Err(_) => return None,
        }
    }
}

fn command_line(process: &Handle) -> Option<String> {
    const LARGEST: usize = 72 << 10;
    let mut buffer = super::buffer(2048);
    let (start, size) = loop {
        let size = buffer.len() * 8;
        let start = buffer.as_mut_ptr().cast::<u8>();
        let mut needed = 0;
        if unsafe { NtQueryInformationProcess(process.0, COMMAND_LINE, start, size as u32, &mut needed) }? >= 0 {
            break (start, size);
        }
        // Most are short. The longest that Windows allows has 32767 letters.
        if size >= LARGEST || needed == 0 {
            return None;
        }
        buffer = super::buffer(LARGEST);
    };
    // A length in bytes, a pointer to the text, and the text.
    let length = (buffer[0] & 0xffff) as usize / 2;
    let text = buffer[1] as *const u16;
    let inside = (start as usize..start as usize + size).contains(&(text as usize));
    if !inside || text as usize + length * 2 > start as usize + size {
        return None;
    }
    Some(String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, length) }))
}

/// Windows stops with a blue screen when one of these ends.
pub fn critical(process: &Handle) -> Option<bool> {
    let mut value = 0u32;
    let into = (&raw mut value).cast();
    let status = unsafe { NtQueryInformationProcess(process.0, BREAK_ON_TERMINATION, into, 4, &mut 0) }?;
    (status >= 0).then_some(value != 0)
}

fn platform(process: &Handle) -> Option<&'static str> {
    let mut program = IMAGE_FILE_MACHINE::default();
    let mut system = IMAGE_FILE_MACHINE::default();
    unsafe { IsWow64Process2(process.0, &mut program, Some(&mut system)) }.ok()?;
    match if program == IMAGE_FILE_MACHINE_UNKNOWN { system } else { program } {
        IMAGE_FILE_MACHINE_AMD64 => Some("x64"),
        IMAGE_FILE_MACHINE_I386 => Some("x86"),
        IMAGE_FILE_MACHINE_ARM64 => Some("ARM64"),
        _ => None,
    }
}

fn dpi(process: &Handle) -> Option<&'static str> {
    const PER_MONITOR_2: isize = -4;
    unsafe {
        let context = GetDpiAwarenessContextForProcess(process.0).filter(|&context| context != 0)?;
        if AreDpiAwarenessContextsEqual(context, PER_MONITOR_2)?.as_bool() {
            return Some("Per-Monitor (v2)");
        }
        match GetAwarenessFromDpiAwarenessContext(context)? {
            0 => Some("Unaware"),
            1 => Some("System"),
            2 => Some("Per-Monitor"),
            _ => None,
        }
    }
}

fn mitigation<T>(process: &Handle, policy: PROCESS_MITIGATION_POLICY, value: &mut T) -> bool {
    let into = (&raw mut *value).cast();
    unsafe { GetProcessMitigationPolicy(process.0, policy, into, size_of::<T>()) }.is_ok()
}

fn token_number(token: &Handle, class: TOKEN_INFORMATION_CLASS) -> Option<u32> {
    let mut value = 0u32;
    unsafe { GetTokenInformation(token.0, class, Some((&raw mut value).cast()), 4, &mut 0) }.ok()?;
    Some(value)
}

/// User objects and GDI objects.
fn objects(pid: u32, process: Option<&Handle>) -> [Option<u32>; 2] {
    // Some versions of Windows only answer to a handle with more rights.
    let count = |process: &Handle| unsafe {
        [GetGuiResources(process.0, GR_USEROBJECTS), GetGuiResources(process.0, GR_GDIOBJECTS)]
    };
    match process.map(count) {
        Some([user, gdi]) if user > 0 || gdi > 0 => [Some(user), Some(gdi)],
        // Zero is also what comes back when Windows refuses. So it only counts if we may ask.
        _ => match open(pid, PROCESS_QUERY_INFORMATION) {
            Some(process) => count(&process).map(Some),
            None => [None; 2],
        },
    }
}

fn efficiency(process: &Handle) -> Option<bool> {
    let mut state =
        PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ..Default::default() };
    let size = size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32;
    let into = (&raw mut state).cast();
    unsafe { GetProcessInformation(process.0, ProcessPowerThrottling, into, size) }.ok()?;
    Some(state.StateMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED != 0)
}

/// The windows that have a button on the taskbar.
pub fn windows() -> Vec<AppWindow> {
    extern "system" fn add(window: HWND, list: LPARAM) -> BOOL {
        let list = unsafe { &mut *(list.0 as *mut Vec<AppWindow>) };
        list.extend(app_window(window));
        true.into()
    }
    let mut list: Vec<AppWindow> = Vec::new();
    let _ = unsafe { EnumWindows(Some(add), LPARAM(&raw mut list as isize)) };
    list
}

fn app_window(window: HWND) -> Option<AppWindow> {
    unsafe {
        if !IsWindowVisible(window).as_bool() {
            return None;
        }
        let style = WINDOW_EX_STYLE(GetWindowLongPtrW(window, GWL_EXSTYLE) as u32);
        let owned = GetWindow(window, GW_OWNER).is_ok_and(|owner| !owner.is_invalid());
        let button = style.contains(WS_EX_APPWINDOW)
            || !owned && !style.contains(WS_EX_TOOLWINDOW) && !style.contains(WS_EX_NOACTIVATE);
        if !button {
            return None;
        }
        // Windows of sleeping Store apps are there, but nobody sees them. Windows on other desktops count (2).
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(window, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
        if cloaked != 0 && cloaked != 2 {
            return None;
        }
        // This does not ask the program, which may hang.
        let mut title = [0u16; 512];
        let length = InternalGetWindowText(window, &mut title);
        if length <= 0 {
            return None;
        }
        let mut class = [0u16; 64];
        let class_length = GetClassNameW(window, &mut class);
        let class = String::from_utf16_lossy(&class[..class_length.max(0) as usize]);
        if class == "Progman" {
            return None;
        }
        // The frame of a Store app belongs to Windows. The app is inside.
        let mut owner = window;
        if class == "ApplicationFrameWindow" {
            owner = FindWindowExW(Some(window), None, w!("Windows.UI.Core.CoreWindow"), None).ok()?;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(owner, Some(&mut pid));
        (pid != 0).then(|| AppWindow {
            handle: window.0 as isize,
            pid,
            title: wide(&title).into(),
            hung: IsHungAppWindow(window).as_bool(),
        })
    }
}

/// The name of the package's family: the full name without version, platform and language.
pub fn family(package: &str) -> Option<String> {
    let (name, _) = package.split_once('_')?;
    let (_, publisher) = package.rsplit_once('_')?;
    Some(format!("{name}_{publisher}"))
}
