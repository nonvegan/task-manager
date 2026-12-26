//! What starts when somebody signs in.

use std::fs;
use std::path::Path;

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistFile, STGM_READ};
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::{
    FOLDERID_CommonStartup, FOLDERID_Startup, IShellLinkW, KF_FLAG_DEFAULT, SHGetKnownFolderPath, ShellLink,
};
use windows::core::{Error, GUID, HSTRING, Interface, Result};

use super::apps::Package;
use super::registry::{self, Key};
use super::{wide, wide_at, windows_folder};
use crate::model::{APP, StartupItem, StartupPlace};
use crate::startup::{Started, approval, approved, decode, program, read};

const RUN: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
const RUN_32: &str = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";
const PACKAGES: &str =
    r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData";

fn root(everyone: bool) -> HKEY {
    if everyone { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER }
}

/// Where Windows notes whether an entry is switched off.
fn approval_key(place: StartupPlace) -> Option<(HKEY, String)> {
    let (everyone, name) = match place {
        StartupPlace::Registry { everyone, wow } => (everyone, if wow { "Run32" } else { "Run" }),
        StartupPlace::Folder { everyone } => (everyone, "StartupFolder"),
        StartupPlace::Package => return None,
    };
    Some((root(everyone), format!("{APPROVED}\\{name}")))
}

/// Everything that starts. Needs COM on this thread, for the shortcuts.
pub fn list() -> Vec<StartupItem> {
    let mut items = Vec::new();
    for (everyone, wow) in [(false, false), (true, false), (true, true)] {
        let place = StartupPlace::Registry { everyone, wow };
        let Some(run) = Key::open(root(everyone), if wow { RUN_32 } else { RUN }) else { continue };
        for (name, kind, data) in run.values() {
            if kind != REG_SZ && kind != REG_EXPAND_SZ || name.is_empty() {
                continue;
            }
            let command = expand(&registry::text(&data));
            let path = find(program(&command));
            items.push(item(name, place, command, path));
        }
    }
    for (everyone, id) in [(false, &FOLDERID_Startup), (true, &FOLDERID_CommonStartup)] {
        let Some(files) = folder(id).and_then(|folder| fs::read_dir(folder).ok()) else { continue };
        for file in files.flatten() {
            let name = file.file_name().to_string_lossy().into_owned();
            if name.eq_ignore_ascii_case("desktop.ini") || !file.path().is_file() {
                continue;
            }
            let full = file.path().to_string_lossy().into_owned();
            let target = if name.to_lowercase().ends_with(".lnk") { shortcut(&full) } else { None };
            let (path, arguments) = target.unwrap_or((full, String::new()));
            let command = format!("\"{path}\" {arguments}").trim().to_string();
            items.push(item(name, StartupPlace::Folder { everyone }, command, Some(path)));
        }
    }
    items.extend(packages());

    let mut costs = costs();
    // The newest file counts, and comes first.
    for item in &mut items {
        let path = item.path.as_deref().unwrap_or("").to_lowercase();
        let command = item.command.to_lowercase();
        let found = costs.iter().position(|started| started.command == command);
        let found = found.or_else(|| costs.iter().position(|started| !path.is_empty() && started.program == path));
        item.cost = found.map(|index| costs.swap_remove(index).cost);
    }
    items
}

fn item(key: String, place: StartupPlace, command: String, path: Option<String>) -> StartupItem {
    let value = approval_key(place)
        .and_then(|(root, path)| Key::open(root, &path))
        .and_then(|approvals| approvals.raw(&key))
        .map(|(_, data)| data);
    let (enabled, disabled_at) = approved(value.as_deref());
    let name = key.strip_suffix(".lnk").unwrap_or(&key).into();
    StartupItem {
        name,
        key: key.into(),
        place,
        command: command.into(),
        path: path.map(Into::into),
        app: None,
        enabled,
        disabled_at,
        cost: None,
    }
}

/// Store apps name their tasks below `family\task`.
fn packages() -> Vec<StartupItem> {
    let mut items = Vec::new();
    let Some(all) = Key::open(HKEY_CURRENT_USER, PACKAGES) else { return items };
    for family in all.keys() {
        let Some(tasks) = all.key(&family) else { continue };
        for task in tasks.keys() {
            // 0 off, 1 off by the user, 2 on, 3 off by the administrator, 4 on by the administrator.
            let Some(key) = tasks.key(&task) else { continue };
            let Some(state) = key.number("State").filter(|_| key.raw("LastDisabledTime").is_some()) else { continue };
            let Some(package) = Package::of_family(&family) else { continue };
            let disabled_at = key.number("LastDisabledTime").filter(|&time| state != 2 && time != 0);
            items.push(StartupItem {
                name: package.name.unwrap_or_else(|| family.clone()).into(),
                key: format!("{family}\\{task}").into(),
                place: StartupPlace::Package,
                command: task.into(),
                path: package.folder.map(Into::into),
                app: package.app.map(|app| format!("{APP}{app}").into()),
                enabled: matches!(state, 2 | 4),
                // Seconds since 1970 there, unlike everywhere else.
                disabled_at: disabled_at.map(|time| (u64::from(time) + 11_644_473_600) * 10_000_000),
                cost: None,
            });
        }
    }
    items
}

pub fn enable(item: &StartupItem, on: bool) -> Result<()> {
    if let Some((root, path)) = approval_key(item.place) {
        return Key::create(root, &path)?.set(&item.key, REG_BINARY, &approval(on, super::file_time()));
    }
    let key = Key::create(HKEY_CURRENT_USER, &format!("{PACKAGES}\\{}", item.key))?;
    if !on {
        let now = (super::file_time() / 10_000_000).saturating_sub(11_644_473_600) as u32;
        key.set("LastDisabledTime", REG_DWORD, &now.to_le_bytes())?;
    }
    key.set("State", REG_DWORD, &(if on { 2u32 } else { 1 }).to_le_bytes())
}

/// How long the firmware took at the last start, in milliseconds.
pub fn firmware_time() -> Option<u32> {
    let path = r"SYSTEM\CurrentControlSet\Control\Session Manager\Power";
    Key::open(HKEY_LOCAL_MACHINE, path)?.number("FwPOSTTime").filter(|&time| time != 0)
}

/// Windows notes for every sign-in what each program used. Only administrators may read it.
fn costs() -> Vec<Started> {
    let folder = Path::new(windows_folder()).join(r"System32\wdi\LogFiles\StartupInfo");
    let Ok(files) = fs::read_dir(folder) else { return Vec::new() };
    let user = own_sid().unwrap_or_default();
    let mut files: Vec<_> = files
        .flatten()
        .filter(|file| file.file_name().to_string_lossy().starts_with(&user))
        .filter_map(|file| Some((file.metadata().ok()?.modified().ok()?, file.path())))
        .collect();
    files.sort_by_key(|file| std::cmp::Reverse(file.0));
    files.first().and_then(|(_, path)| fs::read(path).ok()).map(|data| read(&decode(&data))).unwrap_or_default()
}

fn own_sid() -> Option<String> {
    use windows::Win32::Foundation::{HANDLE, HLOCAL, LocalFree};
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    let mut token = HANDLE::default();
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.ok()?;
    let token = super::Handle(token);
    let mut buffer = super::buffer(256);
    let start = buffer.as_mut_ptr().cast::<core::ffi::c_void>();
    unsafe { GetTokenInformation(token.0, TokenUser, Some(start), 256, &mut 0) }.ok()?;
    let mut text = windows::core::PWSTR::null();
    unsafe { ConvertSidToStringSidW((*start.cast::<TOKEN_USER>()).User.Sid, &mut text) }.ok()?;
    let sid = unsafe { wide_at(text.0) };
    unsafe { LocalFree(Some(HLOCAL(text.0.cast()))) };
    Some(sid)
}

fn folder(id: &GUID) -> Option<String> {
    let path = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }.ok()?;
    let text = unsafe { wide_at(path.0) };
    unsafe { CoTaskMemFree(Some(path.0.cast())) };
    Some(text)
}

pub fn expand(text: &str) -> String {
    if !text.contains('%') {
        return text.to_string();
    }
    let mut buffer = vec![0u16; 32768];
    let length = unsafe { ExpandEnvironmentStringsW(&HSTRING::from(text), Some(&mut buffer)) };
    if length == 0 { text.to_string() } else { wide(&buffer) }
}

/// The full path of a program that may be written without a folder.
fn find(program: &str) -> Option<String> {
    if program.is_empty() {
        return None;
    }
    if program.contains(['\\', '/']) {
        return Some(program.to_string());
    }
    let mut path = [0u16; 1024];
    let extension = windows::core::w!(".exe");
    let name = HSTRING::from(program);
    use windows::Win32::Storage::FileSystem::SearchPathW;
    let length = unsafe { SearchPathW(None, &name, extension, Some(&mut path), None) } as usize;
    (length > 0 && length < path.len()).then(|| wide(&path))
}

/// Where a shortcut leads, and what it adds.
fn shortcut(file: &str) -> Option<(String, String)> {
    let link: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.ok()?;
    let stored: IPersistFile = link.cast().ok()?;
    unsafe { stored.Load(&HSTRING::from(file), STGM_READ) }.ok()?;
    let mut path = [0u16; 1024];
    unsafe { link.GetPath(&mut path, std::ptr::null_mut(), 0) }.ok()?;
    let mut arguments = [0u16; 1024];
    let _ = unsafe { link.GetArguments(&mut arguments) };
    let path = wide(&path);
    (!path.is_empty()).then(|| (path, wide(&arguments)))
}

/// Whether an error only means that administrator rights are missing.
pub fn denied(error: &Error) -> bool {
    use windows::Win32::Foundation::{E_ACCESSDENIED, ERROR_ACCESS_DENIED, ERROR_PRIVILEGE_NOT_HELD};
    [E_ACCESSDENIED, ERROR_ACCESS_DENIED.to_hresult(), ERROR_PRIVILEGE_NOT_HELD.to_hresult()].contains(&error.code())
}
