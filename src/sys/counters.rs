//! Performance counters, for the numbers that Windows gives nowhere else without administrator rights.

use std::collections::HashMap;

use windows::Win32::System::Performance::*;
use windows::core::{HSTRING, PCWSTR};

use super::{late, wide_at};
use crate::model::Text;

late! { "pdh.dll":
    fn PdhOpenQueryW(source: PCWSTR, user: usize, query: *mut PDH_HQUERY) -> u32;
    fn PdhAddEnglishCounterW(query: PDH_HQUERY, path: PCWSTR, user: usize, counter: *mut PDH_HCOUNTER) -> u32;
    fn PdhCollectQueryData(query: PDH_HQUERY) -> u32;
    fn PdhGetFormattedCounterValue(counter: PDH_HCOUNTER, format: u32, kind: *mut u32, value: *mut PDH_FMT_COUNTERVALUE) -> u32;
    fn PdhGetFormattedCounterArrayW(counter: PDH_HCOUNTER, format: u32, size: *mut u32, count: *mut u32, items: *mut PDH_FMT_COUNTERVALUE_ITEM_W) -> u32;
    fn PdhCloseQuery(query: PDH_HQUERY) -> u32;
}

const DOUBLE: u32 = 0x200;
/// Without this, everything above 100 becomes 100.
const NO_CAP: u32 = 0x8000;

struct Query {
    query: PDH_HQUERY,
    counters: Vec<Option<PDH_HCOUNTER>>,
}

impl Query {
    fn new(paths: &[&str]) -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) }? != 0 {
            return None;
        }
        let add = |path: &&str| {
            let mut counter = PDH_HCOUNTER::default();
            let path = HSTRING::from(*path);
            let answer = unsafe { PdhAddEnglishCounterW(query, PCWSTR(path.as_ptr()), 0, &mut counter) };
            (answer == Some(0)).then_some(counter)
        };
        Some(Self { counters: paths.iter().map(add).collect(), query })
    }

    fn collect(&self) -> bool {
        unsafe { PdhCollectQueryData(self.query) == Some(0) }
    }

    fn value(&self, index: usize) -> Option<f64> {
        let mut value = PDH_FMT_COUNTERVALUE::default();
        let counter = self.counters[index]?;
        let answer = unsafe { PdhGetFormattedCounterValue(counter, DOUBLE | NO_CAP, std::ptr::null_mut(), &mut value) };
        (answer == Some(0) && value.CStatus <= 1).then(|| unsafe { value.Anonymous.doubleValue })
    }

    /// Calls `each` with the name and value of every instance.
    fn values(&self, index: usize, buffer: &mut Vec<u64>, mut each: impl FnMut(&str, f64)) {
        const MORE: u32 = 0x8000_07d2;
        let Some(counter) = self.counters[index] else { return };
        let mut count = 0;
        for _ in 0..4 {
            let mut size = (buffer.len() * 8) as u32;
            let items = buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            let answer =
                unsafe { PdhGetFormattedCounterArrayW(counter, DOUBLE | NO_CAP, &mut size, &mut count, items) };
            match answer {
                Some(0) => {
                    for item in unsafe { std::slice::from_raw_parts(items, count as usize) } {
                        if item.FmtValue.CStatus <= 1 {
                            let name = unsafe { wide_at(item.szName.0) };
                            each(&name, unsafe { item.FmtValue.Anonymous.doubleValue });
                        }
                    }
                    return;
                }
                Some(MORE) => *buffer = super::buffer(size as usize + 4096),
                _ => return,
            }
        }
    }
}

impl Drop for Query {
    fn drop(&mut self) {
        let _ = unsafe { PdhCloseQuery(self.query) };
    }
}

/// The current speed of the processors, in percent of the base speed.
pub struct ProcessorSpeed(Option<Query>);

impl ProcessorSpeed {
    pub fn new() -> Self {
        let query = Query::new(&[r"\Processor Information(_Total)\% Processor Performance"]);
        if let Some(query) = &query {
            query.collect();
        }
        Self(query)
    }
    pub fn percent(&self) -> Option<f64> {
        let query = self.0.as_ref()?;
        query.collect();
        query.value(0).filter(|&percent| percent > 0.0)
    }
}

/// What the memory is used for: modified, standby, free.
pub struct MemoryLists(Option<Query>);

impl MemoryLists {
    pub fn new() -> Self {
        Self(Query::new(&[
            r"\Memory\Modified Page List Bytes",
            r"\Memory\Standby Cache Normal Priority Bytes",
            r"\Memory\Standby Cache Reserve Bytes",
            r"\Memory\Standby Cache Core Bytes",
            r"\Memory\Free & Zero Page List Bytes",
        ]))
    }
    pub fn read(&self) -> Option<[u64; 3]> {
        let query = self.0.as_ref()?;
        query.collect();
        let value = |index| query.value(index).map(|bytes| bytes as u64);
        Some([value(0)?, value(1)? + value(2)? + value(3)?, value(4)?])
    }
}

/// The graphics processor use of one process.
#[derive(Clone, Debug, Default)]
pub struct GpuUse {
    /// Percent of the engine it uses most.
    pub load: f32,
    /// "GPU 0 - 3D"
    pub engine: Option<Text>,
    pub dedicated: u64,
    pub shared: u64,
}

pub struct GpuProcesses {
    query: Option<Query>,
    buffer: Vec<u64>,
    started: bool,
}

impl GpuProcesses {
    pub fn new() -> Self {
        let query = Query::new(&[
            r"\GPU Engine(*)\Utilization Percentage",
            r"\GPU Process Memory(*)\Dedicated Usage",
            r"\GPU Process Memory(*)\Shared Usage",
        ]);
        Self { query, buffer: super::buffer(64 << 10), started: false }
    }

    /// `None` until there are two looks to compare, and on computers without these counters. `cards` has the number
    /// of each graphics card by its LUID. Also answers how busy the busiest engine is, with all processes together.
    pub fn read(&mut self, cards: &HashMap<u64, usize>) -> Option<(HashMap<u32, GpuUse>, f32)> {
        let query = self.query.as_ref()?;
        if !query.collect() {
            return None;
        }
        if !std::mem::replace(&mut self.started, true) {
            return None;
        }
        // Several instances can belong to one engine of a process, so they are added up first.
        let mut engines: HashMap<(u32, u64, u32), (f32, String)> = HashMap::new();
        query.values(0, &mut self.buffer, |name, value| {
            if let Some(instance) = Instance::read(name) {
                let sum = engines.entry((instance.pid, instance.luid, instance.engine)).or_default();
                sum.0 += value as f32;
                if sum.1.is_empty() {
                    sum.1 = instance.kind.to_string();
                }
            }
        });
        let mut uses: HashMap<u32, GpuUse> = HashMap::new();
        let mut together: HashMap<(u64, u32), f32> = HashMap::new();
        for ((pid, luid, engine), (load, kind)) in engines {
            *together.entry((luid, engine)).or_default() += load;
            let entry = uses.entry(pid).or_default();
            if load > entry.load {
                entry.load = load.min(100.0);
                entry.engine = cards.get(&luid).map(|card| format!("GPU {card} - {}", engine_name(&kind)).into());
            }
        }
        for (index, dedicated) in [(1, true), (2, false)] {
            query.values(index, &mut self.buffer, |name, value| {
                if let Some(instance) = Instance::read(name) {
                    let entry = uses.entry(instance.pid).or_default();
                    *if dedicated { &mut entry.dedicated } else { &mut entry.shared } += value as u64;
                }
            });
        }
        let busiest = together.into_values().fold(0.0, f32::max).min(100.0);
        Some((uses, busiest))
    }
}

/// "pid_1234_luid_0x00000000_0x0000D1F5_phys_0_eng_3_engtype_VideoDecode"
#[derive(Debug, PartialEq)]
struct Instance<'a> {
    pid: u32,
    luid: u64,
    engine: u32,
    kind: &'a str,
}

impl<'a> Instance<'a> {
    fn read(name: &'a str) -> Option<Self> {
        let after = |mark: &str| name.split_once(mark).map(|(_, rest)| rest);
        let pid = after("pid_")?.split('_').next()?.parse().ok()?;
        let mut luid = after("luid_")?.split('_');
        let mut part = || u64::from_str_radix(luid.next()?.trim_start_matches("0x"), 16).ok();
        let luid = part()? << 32 | part()?;
        let engine = after("_eng_").and_then(|rest| rest.split('_').next()?.parse().ok()).unwrap_or(0);
        Some(Self { pid, luid, engine, kind: after("engtype_").unwrap_or("") })
    }
}

/// "VideoDecode" -> "Video Decode"
pub fn engine_name(kind: &str) -> String {
    let mut name = String::new();
    let mut last = ' ';
    for letter in kind.chars() {
        if letter.is_ascii_uppercase() && last.is_ascii_lowercase() {
            name.push(' ');
        }
        name.push(letter);
        last = letter;
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instances_are_read() {
        let name = "pid_1234_luid_0x00000001_0x0000D1F5_phys_0_eng_3_engtype_VideoDecode";
        let instance = Instance { pid: 1234, luid: 0x1_0000_d1f5, engine: 3, kind: "VideoDecode" };
        assert_eq!(Instance::read(name), Some(instance));
        assert_eq!(Instance::read("pid_7_luid_0x0_0x1_phys_0").map(|i| (i.pid, i.kind)), Some((7, "")));
        assert_eq!(Instance::read("_Total"), None);
        assert_eq!(engine_name("VideoDecode"), "Video Decode");
        assert_eq!(engine_name("3D"), "3D");
    }
}
