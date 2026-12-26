//! What people can do to processes, windows and files.

use std::path::{Path, PathBuf};
use std::time::Duration;

use windows::Win32::Foundation::*;
use windows::Win32::Security::{SetTokenInformation, TOKEN_ADJUST_DEFAULT, TOKEN_QUERY, TokenVirtualizationEnabled};
use windows::Win32::System::Diagnostics::Debug::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Error, HSTRING, PCWSTR, Result, w};

use super::procs::{critical, open};
use super::registry::Key;
use super::{Handle, late, wide};

late! { "dbghelp.dll":
    fn MiniDumpWriteDump(process: HANDLE, pid: u32, file: HANDLE, kind: i32, exception: usize, user: usize, callback: usize) -> BOOL;
}

fn process(pid: u32, access: PROCESS_ACCESS_RIGHTS) -> Result<Handle> {
    unsafe { OpenProcess(access, false, pid) }.map(Handle)
}

/// Whether Windows stops when this process ends. `None` if Windows does not tell without administrator rights.
pub fn is_critical(pid: u32) -> Option<bool> {
    critical(&open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?)
}

/// When a process started and ended, 0 if it still runs.
fn times(process: &Handle) -> Option<(u64, u64)> {
    let mut times = [FILETIME::default(); 4];
    let [start, end, kernel, user] = &mut times;
    unsafe { GetProcessTimes(process.0, start, end, kernel, user) }.ok()?;
    let number = |time: &FILETIME| u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
    Some((number(start), number(end)))
}

/// Windows keeps a process that has ended for as long as another one holds on to it.
fn over(process: &Handle) -> bool {
    times(process).is_some_and(|(_, end)| end != 0)
}

/// Ends a process at once. If the number belongs to another process by now, there is nothing to end.
pub fn end(pid: u32, created: u64) -> Result<()> {
    let target = match process(pid, PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION) {
        Ok(target) => target,
        // It is gone already.
        Err(error) if error.code() == ERROR_INVALID_PARAMETER.to_hresult() => return Ok(()),
        Err(error) => return Err(error),
    };
    let other = times(&target).is_some_and(|(start, _)| created != 0 && start != created);
    if other || over(&target) {
        return Ok(());
    }
    let answer = unsafe { TerminateProcess(target.0, 1) };
    // Access is also denied to a process that is about to end by itself.
    for _ in 0..5 {
        if answer.is_ok() || over(&target) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    answer
}

/// Asks windows to close, waits a moment, and answers whether the process is gone. An app that wants to ask something
/// first, about work that is not saved, shows its question and is ended after that moment, as in the original.
pub fn close_windows(windows: &[isize], pid: u32) -> bool {
    let target = process(pid, PROCESS_SYNCHRONIZE);
    for &window in windows {
        let _ = unsafe { PostMessageW(Some(HWND(window as _)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
    let Ok(target) = target else { return false };
    let wait = Duration::from_secs(2).as_millis() as u32;
    unsafe { WaitForSingleObject(target.0, wait) == WAIT_OBJECT_0 }
}

pub fn is_explorer(path: &str) -> bool {
    path.eq_ignore_ascii_case(&format!(r"{}\explorer.exe", super::windows_folder()))
}

/// Ends the desktop and the taskbar. Windows starts them again by itself, except if it is told that this was wanted.
pub fn restart_explorer(pid: u32, created: u64) -> Result<()> {
    end(pid, created)?;
    std::thread::sleep(Duration::from_millis(1500));
    let shell = unsafe { GetShellWindow() };
    if shell.is_invalid() {
        run(&format!(r"{}\explorer.exe", super::windows_folder()), "", false)?;
    }
    Ok(())
}

pub const PRIORITIES: [(&str, PROCESS_CREATION_FLAGS); 6] = [
    ("Realtime", REALTIME_PRIORITY_CLASS),
    ("High", HIGH_PRIORITY_CLASS),
    ("Above normal", ABOVE_NORMAL_PRIORITY_CLASS),
    ("Normal", NORMAL_PRIORITY_CLASS),
    ("Below normal", BELOW_NORMAL_PRIORITY_CLASS),
    ("Low", IDLE_PRIORITY_CLASS),
];

/// The place in `PRIORITIES`.
pub fn priority(pid: u32) -> Option<usize> {
    let target = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let class = unsafe { GetPriorityClass(target.0) };
    PRIORITIES.iter().position(|(_, flag)| flag.0 == class)
}

pub fn set_priority(pid: u32, index: usize) -> Result<()> {
    let target = process(pid, PROCESS_SET_INFORMATION)?;
    unsafe { SetPriorityClass(target.0, PRIORITIES[index].1) }
}

/// The processors that a process may use, and all there are, as bits.
pub fn affinity(pid: u32) -> Result<(usize, usize)> {
    let target = process(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let (mut own, mut all) = (0, 0);
    unsafe { GetProcessAffinityMask(target.0, &mut own, &mut all) }?;
    Ok((own, all))
}

pub fn set_affinity(pid: u32, mask: usize) -> Result<()> {
    let target = process(pid, PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION)?;
    unsafe { SetProcessAffinityMask(target.0, mask) }
}

/// Efficiency mode: Windows saves energy when it runs the process, and lets everything else go first.
pub fn set_efficiency(pid: u32, on: bool) -> Result<()> {
    let target = process(pid, PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION)?;
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        // Without this bit, Windows decides by itself again.
        ControlMask: if on { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
        StateMask: if on { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
    };
    let size = size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32;
    unsafe {
        SetProcessInformation(target.0, ProcessPowerThrottling, (&raw const state).cast(), size)?;
        SetPriorityClass(target.0, if on { IDLE_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS })
    }
}

pub fn set_virtualization(pid: u32, on: bool) -> Result<()> {
    let target = process(pid, PROCESS_QUERY_INFORMATION)?;
    let mut token = HANDLE::default();
    unsafe { OpenProcessToken(target.0, TOKEN_QUERY | TOKEN_ADJUST_DEFAULT, &mut token) }?;
    let token = Handle(token);
    let value = u32::from(on);
    unsafe { SetTokenInformation(token.0, TokenVirtualizationEnabled, (&raw const value).cast(), 4) }
}

/// Writes the memory of a process to the folder for temporary files, as the original does. Can take long.
pub fn dump(pid: u32, name: &str) -> Result<PathBuf> {
    use std::io::Seek;
    use std::os::windows::io::AsRawHandle;
    let target = process(pid, PROCESS_QUERY_INFORMATION | PROCESS_VM_READ | PROCESS_DUP_HANDLE)?;
    let stem = Path::new(name).file_stem().map_or("process".into(), |stem| stem.to_string_lossy());
    let folder = std::env::temp_dir();
    // Never writes over an older one.
    let (path, file) = (0..1000)
        .find_map(|number| {
            let end = if number == 0 { String::new() } else { format!(" ({number})") };
            let path = folder.join(format!("{stem}{end}.DMP"));
            match std::fs::File::create_new(&path) {
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => None,
                file => Some((path, file)),
            }
        })
        .ok_or_else(|| Error::from(ERROR_FILE_EXISTS))?;
    let mut file = file.map_err(Error::from)?;
    let kind = MiniDumpWithFullMemory.0
        | MiniDumpWithHandleData.0
        | MiniDumpWithUnloadedModules.0
        | MiniDumpWithFullMemoryInfo.0
        | MiniDumpWithThreadInfo.0;
    let into = HANDLE(file.as_raw_handle());
    let mut write = || {
        file.set_len(0)?;
        file.rewind()?;
        match unsafe { MiniDumpWriteDump(target.0, pid, into, kind, 0, 0, 0) } {
            Some(answer) if answer.as_bool() => Ok(()),
            _ => Err(Error::from_thread()),
        }
    };
    let mut answer = write();
    // The memory changed while it was read, as it does in a process that has only just started.
    for _ in 0..4 {
        if !matches!(&answer, Err(error) if error.code() == ERROR_PARTIAL_COPY.to_hresult()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
        answer = write();
    }
    if let Err(error) = answer {
        drop(file);
        let _ = std::fs::remove_file(&path);
        return Err(error);
    }
    Ok(path)
}

/// Shows a file in the Explorer. Needs COM on this thread.
pub fn show_file(path: &str) -> Result<()> {
    let mut item = std::ptr::null_mut();
    unsafe {
        SHParseDisplayName(&HSTRING::from(path), None, &mut item, 0, None)?;
        let answer = SHOpenFolderAndSelectItems(item, None, 0);
        ILFree(Some(item));
        answer
    }
}

fn execute(verb: PCWSTR, file: &str, arguments: &str, folder: Option<&str>) -> Result<()> {
    let (file, arguments) = (HSTRING::from(file), HSTRING::from(arguments));
    let folder = folder.map(HSTRING::from);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI | if verb == VERB_PROPERTIES { SEE_MASK_INVOKEIDLIST } else { 0 },
        lpVerb: verb,
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: if arguments.is_empty() { PCWSTR::null() } else { PCWSTR(arguments.as_ptr()) },
        lpDirectory: folder.as_ref().map_or(PCWSTR::null(), |folder| PCWSTR(folder.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut info) }
}

const VERB_PROPERTIES: PCWSTR = w!("properties");

/// The window with the tabs General, Compatibility and so on. It lives as long as the calling thread.
pub fn properties(path: &str) -> Result<()> {
    execute(VERB_PROPERTIES, path, "", None)
}

pub fn run(file: &str, arguments: &str, admin: bool) -> Result<()> {
    execute(if admin { w!("runas") } else { PCWSTR::null() }, file, arguments, None)
}

/// Runs what somebody typed, the way the original does: a program with arguments, a file, a folder or an address.
pub fn run_typed(text: &str, admin: bool) -> Result<()> {
    let text = super::startup::expand(text.trim());
    let home = std::env::var("USERPROFILE").ok();
    let verb = if admin { w!("runas") } else { PCWSTR::null() };
    let whole = text.trim_matches('"');
    if whole.contains("://") || Path::new(whole).exists() {
        return execute(verb, whole, "", home.as_deref());
    }
    let (file, arguments) = split(&text);
    execute(verb, file, arguments, home.as_deref())
}

/// `"C:\a b\c.exe" /x` -> `C:\a b\c.exe` and `/x`
fn split(text: &str) -> (&str, &str) {
    let program = crate::startup::program(text);
    let rest = match text.strip_prefix('"') {
        Some(rest) => rest[program.len()..].strip_prefix('"').unwrap_or(""),
        None => &text[program.len()..],
    };
    (program, rest.trim())
}

pub fn search_online(words: &str) -> Result<()> {
    let mut address = String::from("https://www.bing.com/search?q=");
    for byte in words.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' => address.push(byte.into()),
            byte => address.push_str(&format!("%{byte:02X}")),
        }
    }
    execute(w!("open"), &address, "", None)
}

/// Starts this program again with administrator rights. Windows asks first; `Err` if the answer was no.
pub fn restart_as_admin(arguments: &str) -> Result<()> {
    let program = std::env::current_exe().map_err(Error::from)?;
    run(&program.to_string_lossy(), arguments, true)
}

pub fn switch_to(window: isize) {
    let window = HWND(window as _);
    unsafe {
        if IsIconic(window).as_bool() {
            let _ = ShowWindowAsync(window, SW_RESTORE);
        }
        // This also works for windows of programs with more rights.
        SwitchToThisWindow(window, true);
    }
}

pub fn show_window(window: isize, how: SHOW_WINDOW_CMD) {
    let _ = unsafe { ShowWindowAsync(HWND(window as _), how) };
}

/// Where Windows looks before it starts a program. With an entry here, it starts ours instead of the original.
const REPLACE: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe";

/// What starts when somebody opens the Task Manager of Windows.
pub enum Replacement {
    Nobody,
    Own,
    /// Another copy of this program, or a file that is gone. Nobody minds if this one takes over.
    Old(String),
    Other(String),
}

fn replacement() -> Option<String> {
    Key::open(HKEY_LOCAL_MACHINE, REPLACE)?.text("Debugger").filter(|text| !text.trim().is_empty())
}

pub fn replaced() -> Replacement {
    let Some(text) = replacement() else { return Replacement::Nobody };
    let file = crate::startup::program(&text).to_string();
    let own = std::env::current_exe().unwrap_or_default();
    if own.to_string_lossy().eq_ignore_ascii_case(&file) {
        return Replacement::Own;
    }
    let path = std::path::Path::new(&file);
    let same_name = path.file_name().zip(own.file_name()).is_some_and(|(a, b)| a.eq_ignore_ascii_case(b));
    // Without a folder, Windows would look for it in several places.
    let gone = path.is_absolute() && matches!(path.try_exists(), Ok(false));
    if same_name || gone { Replacement::Old(file) } else { Replacement::Other(file) }
}

pub fn set_replacement(on: bool) -> Result<()> {
    if on {
        let own = std::env::current_exe().map_err(Error::from)?;
        return Key::create(HKEY_LOCAL_MACHINE, REPLACE)?.set_text("Debugger", &format!("\"{}\"", own.display()));
    }
    match Key::open_with(HKEY_LOCAL_MACHINE, REPLACE, KEY_READ | KEY_WRITE) {
        Some(key) if key.raw("Debugger").is_some() => key.remove("Debugger"),
        Some(_) => Ok(()),
        None if replacement().is_some() => Err(Error::from(ERROR_ACCESS_DENIED)),
        None => Ok(()),
    }
}

/// What the threads of a process wait for, as lines of text. Each inner list is one chain.
pub fn wait_chains(pid: u32) -> Result<Vec<Vec<String>>> {
    let snapshot = Handle(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }?);
    let mut entry = THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
    let mut threads = Vec::new();
    let mut more = unsafe { Thread32First(snapshot.0, &mut entry) }.is_ok();
    while more {
        if entry.th32OwnerProcessID == pid {
            threads.push(entry.th32ThreadID);
        }
        more = unsafe { Thread32Next(snapshot.0, &mut entry) }.is_ok();
    }
    let session = unsafe { OpenThreadWaitChainSession(Default::default(), None) };
    if session.is_null() {
        return Err(Error::from_thread());
    }
    let mut chains = Vec::new();
    let mut failure = None;
    for &thread in &threads {
        let mut nodes = [WAITCHAIN_NODE_INFO::default(); WCT_MAX_NODE_COUNT as usize];
        let mut count = nodes.len() as u32;
        let mut circle = BOOL::default();
        // Also looks into other processes: COM, critical sections and network files.
        let flags = WAIT_CHAIN_THREAD_OPTIONS(7);
        let first = nodes.as_mut_ptr();
        let answer = unsafe { GetThreadWaitChain(session, None, flags, thread, &mut count, first, &mut circle) };
        if let Err(error) = answer {
            failure = Some(error);
            continue;
        }
        let nodes = &nodes[..(count as usize).min(nodes.len())];
        // Only threads that wait for another one are worth showing.
        let others = nodes.iter().filter(|node| node.ObjectType == WctThreadType).count();
        if others < 2 {
            continue;
        }
        let mut lines: Vec<String> = nodes.iter().filter_map(node).collect();
        if circle.as_bool() {
            lines.push("These wait for each other and will never go on.".into());
        }
        chains.push(lines);
    }
    unsafe { CloseThreadWaitChainSession(session) };
    match failure {
        Some(error) if chains.is_empty() && !threads.is_empty() => Err(error),
        _ => Ok(chains),
    }
}

fn node(node: &WAITCHAIN_NODE_INFO) -> Option<String> {
    if node.ObjectType == WctThreadType {
        let thread = unsafe { node.Anonymous.ThreadObject };
        let name = open(thread.ProcessId, PROCESS_QUERY_LIMITED_INFORMATION)
            .and_then(|process| super::procs::path(&process))
            .and_then(|path| Path::new(&path).file_name().map(|name| name.to_string_lossy().into_owned()));
        let name = name.unwrap_or_else(|| "Process".into());
        return Some(format!("{name} (PID {}), thread {}", thread.ProcessId, thread.ThreadId));
    }
    let what = match node.ObjectType {
        WctCriticalSectionType => "a critical section",
        WctSendMessageType => "an answer to a message",
        WctMutexType => "a mutex",
        WctAlpcType => "a call to another process",
        WctComType | WctComActivationType => "a COM call",
        WctThreadWaitType => "a thread to end",
        WctProcessWaitType => "a process to end",
        WctSocketIoType | WctSmbIoType => "the network",
        _ => "something else",
    };
    let name = wide(&unsafe { node.Anonymous.LockObject }.ObjectName);
    Some(if name.is_empty() { format!("waits for {what}") } else { format!("waits for {what}: {name}") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_split() {
        assert_eq!(split(r#""C:\a b\c.exe" /x "y z""#), (r"C:\a b\c.exe", r#"/x "y z""#));
        assert_eq!(split("notepad"), ("notepad", ""));
        assert_eq!(split("notepad a.txt"), ("notepad", "a.txt"));
        assert_eq!(split(r"C:\a b\c.exe /x"), (r"C:\a b\c.exe", "/x"));
        assert_eq!(split(r#""C:\unfinished"#), (r"C:\unfinished", ""));
    }
}
