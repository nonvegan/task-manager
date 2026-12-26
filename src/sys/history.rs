//! What apps used in the last weeks.
//!
//! Windows tells everybody how much network each app used. The processor time is only in a database that belongs to
//! the system. Administrators can have it read: Windows' own tool `esentutl` copies it, and the copy is read here.

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows::Foundation::DateTime;
use windows::Networking::Connectivity::{NetworkInformation, NetworkUsageStates, TriStates};
use windows::Win32::Storage::Jet::*;
use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;

use super::late;
use super::registry::Key;
use crate::model::{Text, Usage};

/// As long as Windows keeps the numbers: 30 days, in units of 100 ns.
const SPAN: i64 = 30 * 24 * 3600 * 10_000_000;

/// Received and sent bytes of every app. Windows adds them up about once an hour.
pub fn network() -> windows::core::Result<Vec<Usage>> {
    let now = super::file_time() as i64;
    let (from, to) = (DateTime { UniversalTime: now - SPAN }, DateTime { UniversalTime: now });
    let states = NetworkUsageStates { Roaming: TriStates::DoNotCare, Shared: TriStates::DoNotCare };
    let mut apps: HashMap<String, Usage> = HashMap::new();
    let mut failure = None;
    let mut answered = false;
    for profile in NetworkInformation::GetConnectionProfiles()? {
        let usages = profile.GetAttributedNetworkUsageAsync(from, to, states).and_then(|usages| usages.join());
        let usages = match usages {
            Ok(usages) => usages,
            Err(error) => {
                failure = Some(error);
                continue;
            }
        };
        answered = true;
        for usage in usages {
            let id = usage.AttributionId()?.to_string();
            let entry = apps.entry(id.clone()).or_insert_with(|| {
                let name = usage.AttributionName().map(|name| name.to_string()).unwrap_or_default();
                let name = if name.is_empty() { file_name(&id) } else { name };
                Usage {
                    name: name.into(),
                    source: id.as_str().into(),
                    package: !id.contains('\\'),
                    ..Default::default()
                }
            });
            entry.received += usage.BytesReceived()?;
            entry.sent += usage.BytesSent()?;
        }
    }
    match failure {
        Some(error) if !answered => Err(error),
        _ => Ok(apps.into_values().collect()),
    }
}

fn file_name(path: &str) -> String {
    path.rsplit('\\').next().unwrap_or(path).to_string()
}

late! { "esent.dll":
    fn JetSetSystemParameterW(instance: *mut JET_INSTANCE, session: JET_SESID, parameter: u32, value: usize, text: *const u16) -> i32;
    fn JetGetDatabaseFileInfoW(file: *const u16, result: *mut c_void, size: u32, level: u32) -> i32;
    fn JetCreateInstanceW(instance: *mut JET_INSTANCE, name: *const u16) -> i32;
    fn JetInit(instance: *mut JET_INSTANCE) -> i32;
    fn JetTerm(instance: JET_INSTANCE) -> i32;
    fn JetBeginSessionW(instance: JET_INSTANCE, session: *mut JET_SESID, user: *const u16, password: *const u16) -> i32;
    fn JetAttachDatabaseW(session: JET_SESID, file: *const u16, options: u32) -> i32;
    fn JetOpenDatabaseW(session: JET_SESID, file: *const u16, connect: *const u16, database: *mut u32, options: u32) -> i32;
    fn JetOpenTableW(session: JET_SESID, database: u32, name: *const u16, parameters: *const c_void, size: u32, options: u32, table: *mut usize) -> i32;
    fn JetGetTableColumnInfoW(session: JET_SESID, table: usize, column: *const u16, result: *mut c_void, size: u32, level: u32) -> i32;
    fn JetMove(session: JET_SESID, table: usize, rows: i32, options: u32) -> i32;
    fn JetRetrieveColumn(session: JET_SESID, table: usize, column: u32, data: *mut c_void, size: u32, used: *mut u32, options: u32, extra: *mut c_void) -> i32;
}

/// Text for the functions above.
fn w(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn check(answer: Option<i32>) -> Result<i32, String> {
    match answer {
        None => Err("This Windows has no reader for the database.".into()),
        Some(code) if code < 0 => Err(format!("The database of Windows could not be read (error {code}).")),
        Some(code) => Ok(code),
    }
}

/// Processor time and network of every program and app, for administrators. Takes a few seconds.
pub fn everything() -> Result<Vec<Usage>, String> {
    let folder = std::env::temp_dir().join(format!("task-manager-{}", std::process::id()));
    std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    let result = copy(&folder).and_then(|file| read(&file));
    let _ = std::fs::remove_dir_all(&folder);
    result
}

/// The service that writes the database keeps it open. So it is copied from a snapshot of the disk, and what is still
/// in the logs is added.
fn copy(folder: &Path) -> Result<PathBuf, String> {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    let system = Path::new(super::windows_folder()).join("System32");
    let logs = system.join("sru");
    let to = folder.join("SRUDB.dat");
    let output = Command::new(system.join("esentutl.exe"))
        .arg("/y")
        .arg(logs.join("SRUDB.dat"))
        .args(["/vssrec", "sru"])
        .arg(&logs)
        .arg("/d")
        .arg(&to)
        .current_dir(folder)
        .creation_flags(NO_WINDOW)
        .output()
        .map_err(|error| error.to_string())?;
    if output.status.success() && to.is_file() {
        return Ok(to);
    }
    let code = output.status.code().unwrap_or(-1);
    Err(format!("Windows could not copy its usage database (esentutl ended with {code})."))
}

struct Database {
    instance: JET_INSTANCE,
    session: JET_SESID,
    id: u32,
}

impl Drop for Database {
    fn drop(&mut self) {
        unsafe { JetTerm(self.instance) };
    }
}

/// Numbers of the reader's settings, from esent.h.
mod setting {
    pub const RECOVERY: u32 = 34;
    pub const PAGE_SIZE: u32 = 64;
    pub const TEMP_TABLES: u32 = 10;
    pub const EVENTS: u32 = 51;
}

impl Database {
    fn open(file: &Path) -> Result<Self, String> {
        const PAGE_SIZE: u32 = 17;
        const READ_ONLY: u32 = 1;
        let path = w(&file.to_string_lossy());
        let mut page = 0u32;
        let none = JET_SESID::default();
        unsafe {
            check(JetGetDatabaseFileInfoW(path.as_ptr(), (&raw mut page).cast(), 4, PAGE_SIZE))?;
            let set = |instance: *mut JET_INSTANCE, parameter, value: usize, text: &str| {
                let text = w(text);
                let value = value;
                check(JetSetSystemParameterW(instance, none, parameter, value, text.as_ptr()))
            };
            set(std::ptr::null_mut(), setting::PAGE_SIZE, page as usize, "")?;
            let mut instance = JET_INSTANCE::default();
            check(JetCreateInstanceW(&mut instance, w("task-manager").as_ptr()))?;
            let mut database = Self { instance, session: none, id: 0 };
            set(&mut database.instance, setting::RECOVERY, 0, "Off")?;
            set(&mut database.instance, setting::TEMP_TABLES, 0, "")?;
            set(&mut database.instance, setting::EVENTS, 1, "")?;
            check(JetInit(&mut database.instance))?;
            let nobody = std::ptr::null();
            check(JetBeginSessionW(database.instance, &mut database.session, nobody, nobody))?;
            check(JetAttachDatabaseW(database.session, path.as_ptr(), READ_ONLY))?;
            check(JetOpenDatabaseW(database.session, path.as_ptr(), nobody, &mut database.id, READ_ONLY))?;
            Ok(database)
        }
    }

    /// Calls `each` for every row, with the bytes of `columns`.
    fn rows(&self, table: &str, columns: &[&str], mut each: impl FnMut(&[Vec<u8>])) -> Result<(), String> {
        const READ_ONLY: u32 = 4;
        const FIRST: i32 = i32::MIN;
        const NEXT: i32 = 1;
        const NO_CURRENT_ROW: i32 = -1603;
        const BY_NAME: u32 = 0;
        let mut open = 0usize;
        unsafe {
            let name = w(table);
            check(JetOpenTableW(self.session, self.id, name.as_ptr(), std::ptr::null(), 0, READ_ONLY, &mut open))?;
            let mut ids = Vec::new();
            for column in columns {
                let mut info = JET_COLUMNDEF { cbStruct: size_of::<JET_COLUMNDEF>() as u32, ..Default::default() };
                let size = info.cbStruct;
                let into = (&raw mut info).cast();
                check(JetGetTableColumnInfoW(self.session, open, w(column).as_ptr(), into, size, BY_NAME))?;
                ids.push(info.columnid);
            }
            let mut row = vec![Vec::new(); columns.len()];
            let mut step = JetMove(self.session, open, FIRST, 0);
            while step != Some(NO_CURRENT_ROW) {
                check(step)?;
                for (value, &id) in row.iter_mut().zip(&ids) {
                    value.resize(2048, 0);
                    let mut used = 0;
                    let into = value.as_mut_ptr().cast();
                    let none = std::ptr::null_mut();
                    check(JetRetrieveColumn(self.session, open, id, into, 2048, &mut used, 0, none))?;
                    value.truncate(used as usize);
                }
                each(&row);
                step = JetMove(self.session, open, NEXT, 0);
            }
        }
        Ok(())
    }
}

fn read(file: &Path) -> Result<Vec<Usage>, String> {
    const PROCESSOR: &str = "{D10CA2FE-6FCF-4F6D-848E-B2E99266FA89}";
    const NETWORK: &str = "{973F5D5C-1D90-4944-BE8E-24B94231A174}";
    const NAMES: &str = "SruDbIdMapTable";
    let database = Database::open(file)?;
    let number = |bytes: &[u8]| {
        let mut wide = [0; 8];
        let length = bytes.len().min(8);
        wide[..length].copy_from_slice(&bytes[..length]);
        i64::from_le_bytes(wide).max(0) as u64
    };
    // Processor cycles, received, sent.
    let mut sums: HashMap<u64, [u64; 3]> = HashMap::new();
    database.rows(PROCESSOR, &["AppId", "ForegroundCycleTime", "BackgroundCycleTime"], |row| {
        sums.entry(number(&row[0])).or_default()[0] += number(&row[1]) + number(&row[2]);
    })?;
    database.rows(NETWORK, &["AppId", "BytesRecvd", "BytesSent"], |row| {
        let sum = sums.entry(number(&row[0])).or_default();
        sum[1] += number(&row[1]);
        sum[2] += number(&row[2]);
    })?;
    let mhz = Key::open(HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0")
        .and_then(|key| key.number("~MHz"))
        .filter(|&mhz| mhz > 0);
    let mut list = Vec::new();
    database.rows(NAMES, &["IdType", "IdIndex", "IdBlob"], |row| {
        // 0 and 1 are programs, 2 are Store apps, 3 are users.
        let kind = number(&row[0]);
        let Some(&[cycles, received, sent]) = sums.get(&number(&row[1])).filter(|_| kind < 3) else { return };
        let source = super::registry::text(&row[2]);
        if source.is_empty() || cycles + received + sent == 0 {
            return;
        }
        let name: Text = name_of(&source, kind == 2).into();
        // The counter for cycles runs at the base speed, whatever the processor does. So this is time, not a guess.
        let cpu = mhz.map(|mhz| (cycles as f64 * 10.0 / f64::from(mhz)) as u64);
        let source = if kind == 2 { source } else { real_path(&source) };
        list.push(Usage { name, source: source.into(), package: kind == 2, cpu, received, sent, ..Default::default() });
    })?;
    Ok(list)
}

/// `\Device\HarddiskVolume3\Windows\x.exe` or `!!svchost.exe!2020/01/01:00:00:00!1d3c![netsvcs]`
fn name_of(source: &str, package: bool) -> String {
    if package {
        return super::apps::Package::of_family(&super::procs::family(source).unwrap_or_default())
            .and_then(|package| package.name)
            .unwrap_or_else(|| source.split('_').next().unwrap_or(source).to_string());
    }
    if let Some(rest) = source.strip_prefix("!!") {
        let mut parts = rest.split('!');
        let program = parts.next().unwrap_or(rest);
        return match parts.next_back().filter(|last| last.starts_with('[')) {
            Some(service) => format!("{program} {service}"),
            None => program.to_string(),
        };
    }
    file_name(source)
}

/// Windows writes the volume by its number here. Its letter is what everything else uses.
fn real_path(source: &str) -> String {
    use windows::Win32::Storage::FileSystem::QueryDosDeviceW;
    use windows::core::HSTRING;
    if !source.starts_with(r"\Device\") && !source.starts_with(r"\device\") {
        return source.to_string();
    }
    for letter in 'A'..='Z' {
        let mut device = [0u16; 512];
        let drive = format!("{letter}:");
        if unsafe { QueryDosDeviceW(&HSTRING::from(&*drive), Some(&mut device)) } == 0 {
            continue;
        }
        let device = super::wide(&device);
        let start = source.get(..device.len()).filter(|start| start.eq_ignore_ascii_case(&device));
        if let Some(rest) = start.map(|_| &source[device.len()..]).filter(|rest| rest.starts_with('\\')) {
            return drive + rest;
        }
    }
    source.to_string()
}
