//! Processors and memory.

use windows::Win32::System::ProcessStatus::PERFORMANCE_INFORMATION;
use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
use windows::Win32::System::SystemInformation::*;
use windows::Win32::System::Threading::{
    GetActiveProcessorCount, GetActiveProcessorGroupCount, IsProcessorFeaturePresent, PF_VIRT_FIRMWARE_ENABLED,
    PROCESSOR_FEATURE_ID,
};
use windows::core::BOOL;

use super::late;
use super::registry::Key;
use crate::model::{Cpu, CpuFacts, Load, Memory, MemoryFacts};
use crate::smbios;

late! { "ntdll.dll":
    fn NtQuerySystemInformation(class: i32, buffer: *mut u8, size: u32, needed: *mut u32) -> i32;
    fn NtQuerySystemInformationEx(class: i32, input: *const u16, input_size: u32, buffer: *mut u8, size: u32, needed: *mut u32) -> i32;
}
// Part of kernel32 under this name since Windows 7, so psapi.dll need not be loaded.
late! { "kernel32.dll":
    fn K32GetPerformanceInfo(information: *mut PERFORMANCE_INFORMATION, size: u32) -> BOOL;
}

const PROCESSOR_TIMES: i32 = 8;

/// Units of 100 ns since Windows started. The kernel time contains the idle time, the time for interrupts and for
/// what they put off (DPC).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Times {
    idle: u64,
    kernel: u64,
    user: u64,
    later: u64,
    interrupt: u64,
    interrupts: u32,
}

#[derive(Default)]
pub struct Processors {
    /// When it looked last, in units of 100 ns.
    at: u64,
    last: Vec<Times>,
    shown: Cpu,
    /// Time for interrupts, of all processors.
    pub interrupts: u64,
}

fn times() -> Vec<Times> {
    let mut all = Vec::new();
    for group in 0..unsafe { GetActiveProcessorGroupCount() } {
        let count = unsafe { GetActiveProcessorCount(group) } as usize;
        let mut part = vec![Times::default(); count];
        let size = (count * size_of::<Times>()) as u32;
        let into = part.as_mut_ptr().cast();
        let mut used = 0;
        let mut status = unsafe { NtQuerySystemInformationEx(PROCESSOR_TIMES, &group, 2, into, size, &mut used) };
        if group == 0 && status.is_none_or(|status| status < 0) {
            status = unsafe { NtQuerySystemInformation(PROCESSOR_TIMES, into, size, &mut used) };
        }
        if status.is_some_and(|status| status >= 0) {
            part.truncate(used as usize / size_of::<Times>());
            all.extend(part);
        }
    }
    all
}

impl Processors {
    pub fn count(&self) -> u32 {
        self.last.len().max(1) as u32
    }

    /// Looks again. If the last look was a moment ago, the last numbers stay.
    pub fn look(&mut self) -> Cpu {
        const TOO_SOON: u64 = 2_500_000;
        let now = super::file_time();
        if now.saturating_sub(self.at) >= TOO_SOON {
            self.at = now;
            let new = times();
            self.interrupts = new.iter().map(|t| t.later + t.interrupt).sum();
            if new.len() == self.last.len() && !new.is_empty() {
                let mut sum = [0.0; 3];
                self.shown.each.clear();
                for (new, old) in new.iter().zip(&self.last) {
                    let step = |new: u64, old: u64| new.saturating_sub(old) as f64;
                    let idle = step(new.idle, old.idle);
                    let kernel = (step(new.kernel, old.kernel) - idle).max(0.0);
                    let user = step(new.user, old.user);
                    let part = [kernel, user, idle];
                    for (sum, part) in sum.iter_mut().zip(part) {
                        *sum += part;
                    }
                    self.shown.each.push(load(part));
                }
                self.shown.total = Some(load(sum));
            }
            self.last = new;
        }
        Cpu { up: super::now() / 1000, ..self.shown.clone() }
    }
}

/// Cycles that no process used, of all processors.
pub fn idle_cycles(processors: u32) -> Option<u64> {
    const IDLE_CYCLES: i32 = 83;
    let mut each = vec![0u64; processors.max(1) as usize];
    let mut used = 0;
    let into = each.as_mut_ptr().cast();
    let status = unsafe { NtQuerySystemInformation(IDLE_CYCLES, into, each.len() as u32 * 8, &mut used) }?;
    // The answer is about one group of processors. With more than 64, some would be missing.
    let all = status >= 0 && used as usize == each.len() * 8;
    all.then(|| each.iter().sum())
}

fn load([kernel, user, idle]: [f64; 3]) -> Load {
    let all = kernel + user + idle;
    if all <= 0.0 {
        return Load::default();
    }
    Load { all: ((kernel + user) / all * 100.0) as f32, kernel: (kernel / all * 100.0) as f32 }
}

fn performance() -> Option<PERFORMANCE_INFORMATION> {
    let size = size_of::<PERFORMANCE_INFORMATION>() as u32;
    let mut info = PERFORMANCE_INFORMATION { cb: size, ..Default::default() };
    unsafe { K32GetPerformanceInfo(&mut info, size) }?.as_bool().then_some(info)
}

/// How much memory there is and how much is free.
pub fn memory() -> Memory {
    let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    if unsafe { GlobalMemoryStatusEx(&mut status) }.is_err() {
        return Memory::default();
    }
    Memory { total: status.ullTotalPhys, available: status.ullAvailPhys, ..Default::default() }
}

/// All about the memory, and how many processes, threads and handles there are. Windows goes through every process to
/// count them, so this is only for the page that shows it.
pub fn count(cpu: &mut Cpu) -> Memory {
    let Some(info) = performance() else { return memory() };
    (cpu.processes, cpu.threads, cpu.handles) = (info.ProcessCount, info.ThreadCount, info.HandleCount);
    let bytes = |pages: usize| (pages * info.PageSize) as u64;
    Memory {
        total: bytes(info.PhysicalTotal),
        available: bytes(info.PhysicalAvailable),
        committed: bytes(info.CommitTotal),
        limit: bytes(info.CommitLimit),
        cached: bytes(info.SystemCache),
        paged: bytes(info.KernelPaged),
        nonpaged: bytes(info.KernelNonpaged),
        compressed: None,
        lists: None,
    }
}

pub fn memory_facts() -> MemoryFacts {
    let provider = FIRMWARE_TABLE_PROVIDER(u32::from_be_bytes(*b"RSMB"));
    let size = unsafe { GetSystemFirmwareTable(provider, 0, None) };
    let mut table = vec![0; size as usize];
    let size = unsafe { GetSystemFirmwareTable(provider, 0, Some(&mut table)) };
    table.truncate(size as usize);
    let mut facts = smbios::memory(&table);
    let mut kilobytes = 0;
    if unsafe { GetPhysicallyInstalledSystemMemory(&mut kilobytes) }.is_ok() {
        facts.installed = kilobytes << 10;
    }
    facts
}

pub fn facts() -> CpuFacts {
    let mut facts = CpuFacts::default();
    if let Some(key) = Key::open(HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0") {
        let name = key.text("ProcessorNameString").unwrap_or_default();
        facts.name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        facts.base_mhz = key.number("~MHz").unwrap_or(0);
    }
    let groups = unsafe { GetActiveProcessorGroupCount() };
    // Where the processors of each group start in the list of all.
    let mut start = vec![0];
    for group in 0..groups {
        start.push(start[usize::from(group)] + unsafe { GetActiveProcessorCount(group) });
    }
    facts.logical = *start.last().unwrap_or(&0);
    facts.nodes = vec![0; facts.logical as usize];

    let mut size = 0;
    let _ = unsafe { GetLogicalProcessorInformationEx(RelationAll, None, &mut size) };
    let mut buffer = super::buffer(size as usize);
    let first = buffer.as_mut_ptr().cast::<u8>();
    if unsafe { GetLogicalProcessorInformationEx(RelationAll, Some(first.cast()), &mut size) }.is_ok() {
        let mut at = 0;
        while at + 8 <= size as usize {
            let part = unsafe { &*first.add(at).cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>() };
            match part.Relationship {
                RelationProcessorPackage => facts.sockets += 1,
                RelationProcessorCore => facts.cores += 1,
                RelationCache => {
                    let cache = unsafe { part.Anonymous.Cache };
                    if (1..=3).contains(&cache.Level) {
                        facts.cache[usize::from(cache.Level) - 1] += u64::from(cache.CacheSize);
                    }
                }
                RelationNumaNode => {
                    let node = unsafe { part.Anonymous.NumaNode };
                    let mask = unsafe { node.Anonymous.GroupMask };
                    let first = start.get(usize::from(mask.Group)).copied().unwrap_or(0) as usize;
                    for bit in (0..usize::BITS as usize).filter(|bit| mask.Mask >> bit & 1 != 0) {
                        if let Some(place) = facts.nodes.get_mut(first + bit) {
                            *place = node.NodeNumber;
                        }
                    }
                }
                _ => {}
            }
            if part.Size == 0 {
                break;
            }
            at += part.Size as usize;
        }
    }
    // With a hypervisor running, Windows itself is a guest, and the processor no longer says that it could.
    let hypervisor = std::arch::x86_64::__cpuid(1).ecx >> 31 & 1 != 0;
    facts.hypervisor = hypervisor;
    let on = |feature: PROCESSOR_FEATURE_ID| unsafe { IsProcessorFeaturePresent(feature) }.as_bool();
    facts.virtualization = Some(if hypervisor || on(PF_VIRT_FIRMWARE_ENABLED) { "Enabled" } else { "Disabled" });
    facts
}
