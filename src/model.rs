//! What the collector tells the window. `None` means "not known", and the window shows nothing for it.

use std::net::IpAddr;
use std::sync::Arc;

pub type Text = Arc<str>;

/// A process number is used again after its process ends, so the start time belongs to it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProcId {
    pub pid: u32,
    pub created: u64,
}

/// The row "System interrupts" is not a process. It gets a number that Windows never uses.
pub const INTERRUPTS: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Virtualization {
    #[default]
    Unknown,
    NotAllowed,
    Off,
    On,
}

/// What stays the same while a process runs, or almost.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub path: Option<Text>,
    pub command: Option<Text>,
    pub user: Option<Text>,
    /// Full name of the Store package.
    pub package: Option<Text>,
    /// Name of the app in the Start menu's list, for Store apps.
    pub app: Option<Text>,
    /// "x64", "x86", "ARM64"
    pub platform: Option<&'static str>,
    pub elevated: Option<bool>,
    pub virtualization: Virtualization,
    pub critical: Option<bool>,
    pub dep: Option<bool>,
    pub shadow_stack: Option<bool>,
    pub dpi: Option<&'static str>,
    /// Under which name, publisher and icon are kept: the app of the Start menu, or the path of the program.
    pub file: Option<Text>,
    /// Windows let us ask about it.
    pub open: bool,
}

/// In front of the names of Store apps, to tell them from paths.
pub const APP: &str = "app:";

#[derive(Clone, Debug, Default)]
pub struct Proc {
    pub id: ProcId,
    pub parent: u32,
    pub name: Text,
    pub session: u32,
    pub threads: u32,
    pub handles: u32,
    pub priority: i32,
    pub suspended: bool,
    pub cpu_time: u64,
    pub cycles: u64,
    pub set: u64,
    pub private_set: u64,
    pub peak_set: u64,
    pub commit: u64,
    pub paged: u64,
    pub nonpaged: u64,
    pub faults: u32,
    pub io: [u64; 6],
    pub job: Option<u32>,

    // Since the last look.
    /// Percent of all processors.
    pub cpu: Option<f32>,
    /// Percent of all processor cycles, also those that nobody used.
    pub cycle: Option<f32>,
    /// Bytes per second.
    pub disk: Option<f32>,
    pub network: Option<f32>,
    pub set_change: Option<i64>,
    pub faults_change: Option<u32>,

    pub gpu: Option<f32>,
    pub gpu_engine: Option<Text>,
    pub gpu_dedicated: Option<u64>,
    pub gpu_shared: Option<u64>,
    pub user_objects: Option<u32>,
    pub gdi_objects: Option<u32>,
    pub efficiency: Option<bool>,
    pub info: Arc<Info>,
}

/// From the file of a program, or from its Store package.
#[derive(Clone, Debug, Default)]
pub struct FileInfo {
    pub description: Option<Text>,
    pub publisher: Option<Text>,
    pub icon: Option<Arc<Picture>>,
}

/// Blue, green, red, alpha; already multiplied with alpha.
#[derive(Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// A window that has a button on the taskbar.
#[derive(Clone, Debug, PartialEq)]
pub struct AppWindow {
    pub handle: isize,
    pub pid: u32,
    pub title: Text,
    pub hung: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Protocol {
    Tcp,
    Udp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Ends {
    pub protocol: Protocol,
    pub local: IpAddr,
    pub local_port: u16,
    /// UDP has no other end that Windows would list.
    pub remote: Option<(IpAddr, u16)>,
    pub pid: u32,
}

/// The numbers of Windows, MIB_TCP_STATE.
pub const TCP_STATES: [&str; 12] = [
    "Closed",
    "Listening",
    "SYN sent",
    "SYN received",
    "Established",
    "FIN wait 1",
    "FIN wait 2",
    "Close wait",
    "Closing",
    "Last ACK",
    "Time wait",
    "Delete TCB",
];

pub fn state_name(state: u32) -> &'static str {
    match state {
        1..=12 => TCP_STATES[state as usize - 1],
        _ => "",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fresh {
    No,
    New,
    Closed,
}

#[derive(Clone, Debug)]
pub struct Connection {
    pub ends: Ends,
    /// 0 for UDP, which has none.
    pub state: u32,
    pub fresh: Fresh,
    /// Bytes per second. `None` without administrator rights.
    pub sent: Option<f32>,
    pub received: Option<f32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Service {
    pub name: Text,
    pub title: Text,
    pub pid: u32,
    pub status: ServiceStatus,
    /// `None`: not known yet, or it has none.
    pub group: Option<Text>,
    pub can_stop: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum ServiceStatus {
    #[default]
    Stopped,
    Starting,
    Stopping,
    Running,
    Paused,
}

impl ServiceStatus {
    pub fn name(self) -> &'static str {
        ["Stopped", "Starting", "Stopping", "Running", "Paused"][self as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupPlace {
    /// `Run` in the registry; the 32-bit part of it.
    Registry {
        everyone: bool,
        wow: bool,
    },
    Folder {
        everyone: bool,
    },
    /// Family name and task are in `key`.
    Package,
}

#[derive(Clone, Debug)]
pub struct StartupItem {
    pub name: Text,
    /// What Windows calls it: the name of the value, the file or the task.
    pub key: Text,
    pub place: StartupPlace,
    pub command: Text,
    pub path: Option<Text>,
    /// The start menu name of a Store app.
    pub app: Option<Text>,
    pub enabled: bool,
    /// Windows file time.
    pub disabled_at: Option<u64>,
    pub cost: Option<StartupCost>,
}

/// What a program used right after signing in, from the files that Windows keeps about it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StartupCost {
    pub disk: u64,
    /// Microseconds.
    pub cpu: u64,
}

impl StartupCost {
    /// The limits that Microsoft gives for its Task Manager.
    pub fn impact(self) -> &'static str {
        const KB: u64 = 1024;
        match (self.cpu, self.disk) {
            (cpu, disk) if cpu > 1_000_000 || disk > 3 * KB * KB => "High",
            (cpu, disk) if cpu > 300_000 || disk > 300 * KB => "Medium",
            _ => "Low",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    pub id: u32,
    pub user: Text,
    pub domain: Text,
    /// "Console", "RDP-Tcp#0"
    pub station: Text,
    pub client: Text,
    pub active: bool,
    pub ours: bool,
}

/// One app of the last weeks.
#[derive(Clone, Debug, Default)]
pub struct Usage {
    pub name: Text,
    /// Path or app name, for its icon.
    pub source: Text,
    pub package: bool,
    /// Units of 100 ns.
    pub cpu: Option<u64>,
    pub received: u64,
    pub sent: u64,
    pub metered: u64,
    pub picture: Option<Arc<Picture>>,
}

/// Percent of one processor, or of all.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Load {
    pub all: f32,
    pub kernel: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Cpu {
    pub total: Option<Load>,
    pub each: Vec<Load>,
    /// Current speed.
    pub mhz: Option<f64>,
    pub processes: u32,
    pub threads: u32,
    pub handles: u32,
    pub up: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CpuFacts {
    pub name: String,
    pub base_mhz: u32,
    pub sockets: u32,
    pub cores: u32,
    pub logical: u32,
    /// Which NUMA node each logical processor belongs to.
    pub nodes: Vec<u32>,
    /// "Enabled", "Disabled"
    pub virtualization: Option<&'static str>,
    pub hypervisor: bool,
    /// Bytes of level 1, 2 and 3.
    pub cache: [u64; 3],
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Memory {
    pub total: u64,
    pub available: u64,
    pub committed: u64,
    pub limit: u64,
    pub cached: u64,
    pub paged: u64,
    pub nonpaged: u64,
    pub compressed: Option<u64>,
    /// Modified, standby, free.
    pub lists: Option<[u64; 3]>,
}

impl Memory {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.available)
    }
    pub fn percent(&self) -> f32 {
        if self.total == 0 { 0.0 } else { self.used() as f32 / self.total as f32 * 100.0 }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MemoryFacts {
    pub installed: u64,
    pub mhz: Option<u32>,
    pub slots: Option<(u32, u32)>,
    pub form: Option<&'static str>,
    /// "DDR4"
    pub kind: Option<&'static str>,
}

#[derive(Clone, Debug, Default)]
pub struct Disk {
    pub facts: Arc<DiskFacts>,
    /// Percent of the time.
    pub active: Option<f32>,
    /// Bytes per second.
    pub read: Option<f64>,
    pub write: Option<f64>,
    /// Milliseconds.
    pub response: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiskFacts {
    pub number: u32,
    pub model: String,
    /// "C: D:"
    pub letters: String,
    pub capacity: u64,
    pub formatted: u64,
    pub system: bool,
    pub page_file: bool,
    /// "SSD", "HDD", "SSD (NVMe)", "Removable"
    pub kind: Option<&'static str>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AdapterKind {
    #[default]
    Ethernet,
    Wifi,
    Bluetooth,
    Mobile,
    Other,
}

#[derive(Clone, Debug, Default)]
pub struct Adapter {
    pub facts: Arc<AdapterFacts>,
    pub received: Option<f64>,
    pub sent: Option<f64>,
    /// Bits per second.
    pub link: u64,
    pub total_received: u64,
    pub total_sent: u64,
    /// Unicast packets in and out, other packets in and out, dropped and wrong ones.
    pub packets: [u64; 6],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AdapterFacts {
    pub luid: u64,
    pub kind: AdapterKind,
    /// "Ethernet 2"
    pub name: String,
    /// "Intel(R) Ethernet Connection"
    pub model: String,
    pub dns: String,
    pub ipv4: Vec<String>,
    pub ipv6: Vec<String>,
    pub mac: String,
    pub wifi: Option<Wifi>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wifi {
    pub network: String,
    pub signal: u32,
    /// "802.11ac"
    pub kind: &'static str,
}

#[derive(Clone, Debug, Default)]
pub struct Gpu {
    pub facts: Arc<GpuFacts>,
    /// The busiest engine, as the original counts it.
    pub load: Option<f32>,
    pub engines: Vec<f32>,
    pub dedicated: u64,
    pub shared: u64,
    pub celsius: Option<f32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuFacts {
    pub luid: u64,
    pub name: String,
    /// "3D", "Copy", "Video Decode"
    pub engines: Vec<String>,
    pub dedicated: u64,
    pub shared: u64,
    pub driver: Option<String>,
    pub driver_date: Option<String>,
    pub directx: Option<String>,
    pub place: Option<String>,
}

/// The whole computer at one moment.
#[derive(Clone, Debug, Default)]
pub struct Totals {
    /// When, in milliseconds.
    pub at: u64,
    /// Only processors and memory were looked at this time.
    pub quick: bool,
    /// Graphics cards were not looked at this time. That takes longer than all the rest.
    pub no_gpus: bool,
    pub cpu: Cpu,
    pub memory: Memory,
    pub disks: Vec<Disk>,
    pub adapters: Vec<Adapter>,
    pub gpus: Vec<Gpu>,
}

impl Totals {
    pub fn disk(&self) -> Option<f32> {
        self.disks.iter().filter_map(|disk| disk.active).reduce(f32::max)
    }
    /// How much of its speed the busiest adapter uses.
    pub fn network(&self) -> Option<f32> {
        let load = |a: &Adapter| {
            let busy = a.received?.max(a.sent?) * 8.0;
            Some(if a.link == 0 { 0.0 } else { (busy / a.link as f64 * 100.0).min(100.0) as f32 })
        };
        self.adapters.iter().filter_map(load).reduce(f32::max)
    }
    pub fn gpu(&self) -> Option<f32> {
        self.gpus.iter().filter_map(|gpu| gpu.load).reduce(f32::max)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub cpu: CpuFacts,
    pub memory: MemoryFacts,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_impact_has_microsofts_limits() {
        let impact = |cpu, disk| StartupCost { cpu, disk }.impact();
        assert_eq!(impact(1_000_001, 0), "High");
        assert_eq!(impact(0, 4 << 20), "High");
        assert_eq!(impact(400_000, 0), "Medium");
        assert_eq!(impact(0, 301 << 10), "Medium");
        assert_eq!(impact(1000, 1000), "Low");
    }

    #[test]
    fn unknown_is_not_zero() {
        let mut totals = Totals::default();
        assert_eq!(totals.disk(), None);
        totals.disks.push(Disk { active: Some(3.0), ..Default::default() });
        totals.disks.push(Disk::default());
        assert_eq!(totals.disk(), Some(3.0));
        totals.adapters.push(Adapter {
            received: Some(125e6),
            sent: Some(0.0),
            link: 2_000_000_000,
            ..Default::default()
        });
        assert_eq!(totals.network(), Some(50.0));
    }
}
