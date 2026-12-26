//! Disks: how busy they are and what they are.

use std::collections::HashMap;
use std::sync::Arc;

use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::*;
use windows::core::HSTRING;

use super::Handle;
use super::registry::Key;
use crate::model::{Disk, DiskFacts};

/// Windows gives disks the numbers from 0; a removed one can leave a gap.
const MOST: u32 = 32;

struct Known {
    device: Handle,
    facts: Arc<DiskFacts>,
    last: Option<DISK_PERFORMANCE>,
    shown: Disk,
}

#[derive(Default)]
pub struct Disks {
    known: Vec<Known>,
    /// Milliseconds.
    searched: Option<u64>,
}

fn ask<T: Default>(device: &Handle, code: u32, input: &[u8]) -> Option<T> {
    let mut answer = T::default();
    let into = Some((&raw mut answer).cast());
    let given = (!input.is_empty()).then_some(input.as_ptr().cast());
    let size = size_of::<T>() as u32;
    let mut used = 0;
    unsafe { DeviceIoControl(device.0, code, given, input.len() as u32, into, size, Some(&mut used), None) }.ok()?;
    Some(answer)
}

/// Without asking for any rights to the contents, everybody may open a disk.
fn open(path: &str) -> Option<Handle> {
    let share = FILE_SHARE_READ | FILE_SHARE_WRITE;
    let path = HSTRING::from(path);
    let device = unsafe { CreateFileW(&path, 0, share, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) };
    device.ok().map(Handle)
}

impl Disks {
    /// `now` in milliseconds. `search`: also look for new disks.
    pub fn look(&mut self, now: u64, soon: bool, search: bool) -> Vec<Disk> {
        // New disks and letters are looked for now and then.
        if self.searched.is_none_or(|at| search && now.saturating_sub(at) > 15_000) {
            self.searched = Some(now);
            self.search();
        }
        if !soon {
            self.known.retain_mut(|disk| {
                let Some(new) = ask::<DISK_PERFORMANCE>(&disk.device, IOCTL_DISK_PERFORMANCE, &[]) else {
                    return false;
                };
                let old = disk.last.replace(new);
                disk.shown = Disk { facts: disk.facts.clone(), ..Default::default() };
                let Some(old) = old else { return true };
                let passed = (new.QueryTime - old.QueryTime) as f64;
                if passed > 0.0 {
                    let grown = |new: i64, old: i64| (new - old).max(0) as f64;
                    let seconds = passed / 1e7;
                    let idle = grown(new.IdleTime, old.IdleTime);
                    disk.shown.active = Some((100.0 * (1.0 - idle / passed)).clamp(0.0, 100.0) as f32);
                    disk.shown.read = Some(grown(new.BytesRead, old.BytesRead) / seconds);
                    disk.shown.write = Some(grown(new.BytesWritten, old.BytesWritten) / seconds);
                    let count = f64::from(new.ReadCount.wrapping_sub(old.ReadCount))
                        + f64::from(new.WriteCount.wrapping_sub(old.WriteCount));
                    let busy = grown(new.ReadTime, old.ReadTime) + grown(new.WriteTime, old.WriteTime);
                    disk.shown.response = Some(if count > 0.0 { busy / count / 1e4 } else { 0.0 });
                }
                true
            });
        }
        self.known.iter().map(|disk| disk.shown.clone()).collect()
    }

    fn search(&mut self) {
        let letters = letters();
        let system = super::windows_folder().chars().next().unwrap_or('C');
        let paging = page_files();
        let mut old: HashMap<u32, Known> =
            std::mem::take(&mut self.known).into_iter().map(|disk| (disk.facts.number, disk)).collect();
        for number in 0..MOST {
            let known = old.remove(&number);
            let device = known.as_ref().map(|_| None).unwrap_or_else(|| open(&format!(r"\\.\PhysicalDrive{number}")));
            let here = letters.get(&number).cloned().unwrap_or_default();
            let mut facts = match (&known, &device) {
                (Some(known), _) => (*known.facts).clone(),
                (None, Some(device)) => facts(device, number),
                (None, None) => continue,
            };
            facts.letters = here.iter().map(|letter| format!("{letter}:")).collect::<Vec<_>>().join(" ");
            facts.formatted = here.iter().filter_map(|&letter| size(letter)).sum();
            facts.system = here.contains(&system);
            facts.page_file = here.iter().any(|letter| paging.contains(letter));
            let facts = Arc::new(facts);
            let mut disk = match (known, device) {
                (Some(known), _) => known,
                (None, Some(device)) => Known { device, facts: facts.clone(), last: None, shown: Disk::default() },
                (None, None) => continue,
            };
            disk.shown.facts = facts.clone();
            disk.facts = facts;
            self.known.push(disk);
        }
    }
}

fn facts(device: &Handle, number: u32) -> DiskFacts {
    let mut facts = DiskFacts { number, ..Default::default() };
    if let Some(shape) = ask::<DISK_GEOMETRY_EX>(device, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[]) {
        facts.capacity = shape.DiskSize as u64;
    }
    let property = |id: STORAGE_PROPERTY_ID| {
        let query =
            STORAGE_PROPERTY_QUERY { PropertyId: id, QueryType: PropertyStandardQuery, AdditionalParameters: [0] };
        let start = (&raw const query).cast::<u8>();
        unsafe { std::slice::from_raw_parts(start, size_of::<STORAGE_PROPERTY_QUERY>()) }.to_vec()
    };
    // The texts follow the structure.
    let mut buffer = super::buffer(4096);
    let size = (buffer.len() * 8) as u32;
    let start = buffer.as_mut_ptr().cast::<u8>();
    let query = property(StorageDeviceProperty);
    let given = Some(query.as_ptr().cast());
    let code = IOCTL_STORAGE_QUERY_PROPERTY;
    let mut used = 0;
    let answer = unsafe {
        DeviceIoControl(device.0, code, given, query.len() as u32, Some(start.cast()), size, Some(&mut used), None)
    };
    let mut bus = BusTypeUnknown;
    let mut removable = false;
    if answer.is_ok() {
        let description = unsafe { &*start.cast::<STORAGE_DEVICE_DESCRIPTOR>() };
        let bytes = unsafe { std::slice::from_raw_parts(start, used.min(size) as usize) };
        let text = |offset: u32| {
            let rest = bytes.get(offset as usize..).filter(|_| offset != 0).unwrap_or(&[]);
            let end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
            String::from_utf8_lossy(&rest[..end]).trim().to_string()
        };
        let (maker, model) = (text(description.VendorIdOffset), text(description.ProductIdOffset));
        // Some give the bus as the maker.
        let maker = if ["ATA", "NVMe", "(Standard"].contains(&maker.as_str()) { String::new() } else { maker };
        facts.model = format!("{maker} {model}").trim().to_string();
        bus = description.BusType;
        removable = description.RemovableMedia;
    }
    let seek: Option<DEVICE_SEEK_PENALTY_DESCRIPTOR> =
        ask(device, IOCTL_STORAGE_QUERY_PROPERTY, &property(StorageDeviceSeekPenaltyProperty));
    facts.kind = match (bus, removable, seek) {
        (BusTypeNvme, ..) => Some("SSD (NVMe)"),
        (BusTypeSd | BusTypeMmc, ..) => Some("Memory card"),
        (_, true, _) => Some("Removable"),
        (BusTypeUsb, ..) => Some("USB"),
        (_, _, Some(seek)) => Some(if seek.IncursSeekPenalty { "HDD" } else { "SSD" }),
        _ => None,
    };
    facts
}

/// The drive letters of each disk.
fn letters() -> HashMap<u32, Vec<char>> {
    let mut found: HashMap<u32, Vec<char>> = HashMap::new();
    let mask = unsafe { GetLogicalDrives() };
    for letter in ('A'..='Z').enumerate().filter(|(bit, _)| mask >> bit & 1 != 0).map(|(_, letter)| letter) {
        const FIXED: u32 = 3;
        const REMOVABLE: u32 = 2;
        let kind = unsafe { GetDriveTypeW(&HSTRING::from(format!("{letter}:\\"))) };
        if kind != FIXED && kind != REMOVABLE {
            continue;
        }
        let Some(volume) = open(&format!(r"\\.\{letter}:")) else { continue };
        if let Some(device) = ask::<STORAGE_DEVICE_NUMBER>(&volume, IOCTL_STORAGE_GET_DEVICE_NUMBER, &[]) {
            found.entry(device.DeviceNumber).or_default().push(letter);
            continue;
        }
        // A volume over several disks.
        let mut buffer = super::buffer(1024);
        let size = (buffer.len() * 8) as u32;
        let start = buffer.as_mut_ptr().cast::<core::ffi::c_void>();
        let code = IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS;
        if unsafe { DeviceIoControl(volume.0, code, None, 0, Some(start), size, Some(&mut 0), None) }.is_ok() {
            let extents = unsafe { &*start.cast::<VOLUME_DISK_EXTENTS>() };
            let first = extents.Extents.as_ptr();
            for i in 0..(extents.NumberOfDiskExtents as usize).min(40) {
                let disk = unsafe { (*first.add(i)).DiskNumber };
                let list = found.entry(disk).or_default();
                if !list.contains(&letter) {
                    list.push(letter);
                }
            }
        }
    }
    found
}

fn size(letter: char) -> Option<u64> {
    let mut total = 0;
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(format!("{letter}:\\")), None, Some(&mut total), None) }.ok()?;
    Some(total)
}

fn page_files() -> Vec<char> {
    use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    let path = r"SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management";
    let Some((_, data)) = Key::open(HKEY_LOCAL_MACHINE, path).and_then(|key| key.raw("ExistingPageFiles")) else {
        return Vec::new();
    };
    let units: Vec<u16> = data.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
    // "\??\C:\pagefile.sys"
    let files = String::from_utf16_lossy(&units);
    files.split('\0').filter_map(|file| file.trim_start_matches(r"\??\").chars().next()).collect()
}
