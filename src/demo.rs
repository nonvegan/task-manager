//! A computer that does not exist, to look at every page without Windows and with more than any real one has.
//! Only with the feature `demo`, never in the real program. `DEMO_MANY=1` makes the lists very long.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Arc;

use crate::connections::Tracker;
use crate::model::*;
use crate::settings::Page;
use crate::sys::collector::{Collector, Focus, Moment, Update, Want};

/// Name, description, publisher, how many processes, memory of the first in MB, window title, color.
const PROGRAMS: [(&str, &str, &str, u32, u64, &str, u32); 22] = [
    (
        "firefox.exe",
        "Firefox",
        "Mozilla Corporation",
        14,
        612,
        "Rust Programming Language \u{2014} Mozilla Firefox",
        0xff7139,
    ),
    (
        "Code.exe",
        "Visual Studio Code",
        "Microsoft Corporation",
        11,
        418,
        "main.rs - task-manager - Visual Studio Code",
        0x2f80d0,
    ),
    ("explorer.exe", "Windows Explorer", "Microsoft Corporation", 1, 96, "Documents", 0xf0c040),
    ("Spotify.exe", "Spotify", "Spotify AB", 6, 231, "Spotify Premium", 0x1db954),
    ("steam.exe", "Steam", "Valve Corporation", 1, 118, "", 0x2a475e),
    ("steamwebhelper.exe", "Steam Client WebHelper", "Valve Corporation", 7, 164, "", 0x2a475e),
    ("Discord.exe", "Discord", "Discord Inc.", 6, 203, "", 0x5865f2),
    ("OneDrive.exe", "Microsoft OneDrive", "Microsoft Corporation", 1, 62, "", 0x0078d4),
    ("SearchApp.exe", "Search application", "Microsoft Corporation", 1, 141, "", 0x7a7a7a),
    ("SecurityHealthSystray.exe", "Windows Security notification icon", "Microsoft Corporation", 1, 3, "", 0x0078d4),
    ("NVDisplay.Container.exe", "NVIDIA Container", "NVIDIA Corporation", 2, 21, "", 0x76b900),
    ("RuntimeBroker.exe", "Runtime Broker", "Microsoft Corporation", 4, 9, "", 0x7a7a7a),
    ("MsMpEng.exe", "Antimalware Service Executable", "Microsoft Corporation", 1, 187, "", 0x0078d4),
    ("audiodg.exe", "Windows Audio Device Graph Isolation", "Microsoft Corporation", 1, 14, "", 0x7a7a7a),
    ("dwm.exe", "Desktop Window Manager", "Microsoft Corporation", 1, 84, "", 0x7a7a7a),
    ("csrss.exe", "Client Server Runtime Process", "Microsoft Corporation", 2, 2, "", 0x7a7a7a),
    ("winlogon.exe", "Windows Logon Application", "Microsoft Corporation", 1, 2, "", 0x7a7a7a),
    ("services.exe", "Services and Controller app", "Microsoft Corporation", 1, 6, "", 0x7a7a7a),
    ("lsass.exe", "Local Security Authority Process", "Microsoft Corporation", 1, 9, "", 0x7a7a7a),
    ("System", "", "", 1, 0, "", 0x7a7a7a),
    ("Registry", "", "", 1, 71, "", 0x7a7a7a),
    ("Memory Compression", "", "", 1, 402, "", 0x7a7a7a),
];

const SERVICES: [(&str, &str, &str); 16] = [
    ("Dhcp", "DHCP Client", "LocalServiceNetworkRestricted"),
    ("Dnscache", "DNS Client", "NetworkService"),
    ("EventLog", "Windows Event Log", "LocalServiceNetworkRestricted"),
    ("Schedule", "Task Scheduler", "netsvcs"),
    ("Themes", "Themes", "netsvcs"),
    ("UserManager", "User Manager", "netsvcs"),
    ("Winmgmt", "Windows Management Instrumentation", "netsvcs"),
    ("BFE", "Base Filtering Engine", "LocalServiceNoNetworkFirewall"),
    ("mpssvc", "Windows Defender Firewall", "LocalServiceNoNetworkFirewall"),
    ("AudioSrv", "Windows Audio", "LocalServiceNetworkRestricted"),
    ("RpcSs", "Remote Procedure Call (RPC)", "rpcss"),
    ("LanmanServer", "Server", "netsvcs"),
    ("LanmanWorkstation", "Workstation", "NetworkService"),
    ("Spooler", "Print Spooler", ""),
    ("wuauserv", "Windows Update", "netsvcs"),
    ("BITS", "Background Intelligent Transfer Service", "netsvcs"),
];

const STATIONS: [(&str, u32, bool); 2] = [("ana", 1, true), ("guest", 2, false)];

#[derive(Default)]
pub struct Demo {
    time: u64,
    seed: u64,
    procs: Vec<Proc>,
    windows: Vec<AppWindow>,
    services: Vec<Service>,
    files: Vec<(Text, FileInfo)>,
    sent: bool,
    tracker: Tracker,
    totals: Totals,
    ends: Vec<(Ends, u32)>,
}

fn icon(color: u32) -> Arc<Picture> {
    let mut pixels = Vec::new();
    for y in 0..16i32 {
        for x in 0..16i32 {
            let corner = [(0, 0), (15, 0), (0, 15), (15, 15)]
                .iter()
                .any(|&(a, b): &(i32, i32)| (x - a).abs() + (y - b).abs() < 3);
            let light = (5..11).contains(&x) && (5..11).contains(&y);
            let part = |shift: u32| (color >> shift & 0xff) as u8;
            pixels.extend(match (corner, light) {
                (true, _) => [0; 4],
                (_, true) => [255; 4],
                _ => [part(0), part(8), part(16), 255],
            });
        }
    }
    Arc::new(Picture { width: 16, height: 16, pixels })
}

impl Demo {
    fn random(&mut self, below: f32) -> f32 {
        self.seed = self.seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.seed >> 40) as f32 / (1u64 << 24) as f32 * below
    }

    fn start(&mut self) {
        self.seed = 7;
        let many = std::env::var_os("DEMO_MANY").is_some();
        let mut pid = 4;
        let mut add = |demo: &mut Self,
                       name: &str,
                       parent: u32,
                       user: &str,
                       session: u32,
                       megabytes: u64,
                       path: Option<String>| {
            pid += 4 * (1 + demo.random(180.0) as u32);
            let path: Option<Text> = path.map(Into::into);
            let more = demo.random(60.0) as u32;
            demo.procs.push(Proc {
                id: ProcId { pid: if name == "System" { 4 } else { pid }, created: u64::from(pid) },
                parent,
                name: name.into(),
                session,
                threads: 4 + more,
                handles: 120 + more * 31,
                priority: 8,
                cpu_time: u64::from(more) * 70_000_000,
                set: (megabytes * 5 / 4) << 20,
                private_set: (megabytes << 20) + (u64::from(more) << 14),
                peak_set: (megabytes * 3 / 2) << 20,
                commit: (megabytes * 6 / 5) << 20,
                paged: 260_000,
                nonpaged: 31_000,
                faults: more * 5213,
                io: [u64::from(more) * 213, u64::from(more) * 87, 4211, 99_123_221, 12_123_111, 8_812],
                info: Arc::new(Info {
                    command: path.as_ref().map(|path| format!("\"{path}\"").into()),
                    file: path.clone(),
                    path,
                    user: Some(user.into()),
                    platform: Some(if more > 55 { "x86" } else { "x64" }),
                    elevated: Some(session == 0),
                    virtualization: if session == 0 { Virtualization::NotAllowed } else { Virtualization::Off },
                    dep: Some(true),
                    dpi: Some("Per monitor"),
                    ..Default::default()
                }),
                ..Default::default()
            });
            demo.procs.last().map_or(0, |process| process.id.pid)
        };
        for (name, description, publisher, count, megabytes, title, color) in PROGRAMS {
            let windows = matches!(color, 0x7a7a7a) || name == "explorer.exe";
            let folder = if windows { r"C:\Windows\System32" } else { r"C:\Program Files\App" };
            let folder = if name == "explorer.exe" { r"C:\Windows" } else { folder };
            let path = name.contains('.').then(|| format!(r"{folder}\{name}"));
            let session = u32::from(
                !windows || matches!(name, "explorer.exe" | "SearchApp.exe" | "RuntimeBroker.exe" | "dwm.exe"),
            );
            let user = if session == 1 { r"DESKTOP\ana" } else { r"NT AUTHORITY\SYSTEM" };
            let first = add(self, name, 0, user, session, megabytes, path.clone());
            for i in 1..count {
                add(self, name, first, user, session, (megabytes / (i + 1) as u64).max(4), path.clone());
            }
            if !title.is_empty() {
                self.windows.push(AppWindow { handle: first as isize, pid: first, title: title.into(), hung: false });
            }
            if let Some(path) = path {
                let info = FileInfo {
                    description: Some(description.into()),
                    publisher: Some(publisher.into()),
                    icon: Some(icon(color)),
                };
                self.files.push((path.as_str().into(), info));
            }
        }
        let host = r"C:\Windows\System32\svchost.exe";
        for (i, (name, title, group)) in SERVICES.into_iter().enumerate() {
            let shares = matches!(name, "mpssvc" | "LanmanWorkstation");
            let pid = match (i, shares) {
                (14.., _) => 0,
                (_, true) => self.services[i - if name == "mpssvc" { 1 } else { 11 }].pid,
                _ => add(self, "svchost.exe", 0, r"NT AUTHORITY\LOCAL SERVICE", 0, 5 + i as u64 * 3, Some(host.into())),
            };
            let status = if pid == 0 { ServiceStatus::Stopped } else { ServiceStatus::Running };
            let group = Some(group).filter(|group| !group.is_empty()).map(Into::into);
            self.services.push(Service {
                name: name.into(),
                title: title.into(),
                pid,
                status,
                group,
                can_stop: i != 10,
            });
        }
        let info = FileInfo {
            description: Some("Host Process for Windows Services".into()),
            publisher: Some("Microsoft Corporation".into()),
            icon: Some(icon(0x7a7a7a)),
        };
        self.files.push((host.into(), info));
        for i in 0..if many { 560 } else { 0 } {
            let name = format!("worker{:03}.exe", i % 190);
            add(self, &name, 0, r"DESKTOP\ana", 1, 3 + i % 50, Some(format!(r"C:\Tools\{name}")));
        }
        self.procs[4].suspended = false;
        for process in &mut self.procs {
            if &*process.name == "SearchApp.exe" {
                process.suspended = true;
            }
            process.efficiency = Some(&*process.name == "Discord.exe");
        }
        let owners: Vec<(u32, bool)> =
            self.procs.iter().map(|p| (p.id.pid, &*p.name == "firefox.exe" || p.name.contains("team"))).collect();
        for i in 0..if many { 1400u32 } else { 64 } {
            let (pid, busy) = owners[(i as usize * 7) % owners.len()];
            let pid = if busy || i % 3 == 0 { pid } else { owners[i as usize % 14].0 };
            let six = i % 9 == 4;
            let udp = i % 6 == 5;
            let local: IpAddr = match (six, i % 5) {
                (true, _) => Ipv6Addr::new(0x2001, 0xdb8, 0x12, 0x3400, 0x5c1, 0x9f, 0xfe2a, 0x71b3).into(),
                (_, 0) => Ipv4Addr::UNSPECIFIED.into(),
                _ => Ipv4Addr::new(192, 168, 1, 24).into(),
            };
            let listens = i % 5 == 0 && !udp;
            let remote: IpAddr = if six {
                Ipv6Addr::new(0x2001, 0xdb8, 0x4006, 0x80e, 0, 0, 0, 0x2000 + i as u16).into()
            } else {
                Ipv4Addr::new(
                    [203, 198, 192][i as usize % 3],
                    [0, 51, 0][i as usize % 3],
                    [113, 100, 2][i as usize % 3],
                    (i * 37 % 250) as u8 + 1,
                )
                .into()
            };
            let ends = Ends {
                protocol: if udp { Protocol::Udp } else { Protocol::Tcp },
                local,
                local_port: if listens {
                    [135, 445, 5040, 7680, 27036][i as usize / 5 % 5]
                } else {
                    49_700 + i as u16 * 3
                },
                remote: (!udp && !listens).then_some((remote, if i % 4 == 0 { 80 } else { 443 })),
                pid,
            };
            self.ends.push((
                ends,
                if udp {
                    0
                } else if listens {
                    2
                } else if i % 11 == 0 {
                    11
                } else {
                    5
                },
            ));
        }
        self.totals = totals();
    }

    pub fn look(&mut self, want: &Want, _forget: &[u32], to: &Collector) -> bool {
        if self.procs.is_empty() {
            self.start();
        }
        self.time += 1;
        let time = self.time as f32;
        if !self.sent {
            self.sent = true;
            to.send(Update::Services(Arc::new(self.services.clone())));
            for (file, info) in self.files.clone() {
                to.send(Update::File(file, info));
            }
            let facts = Facts {
                cpu: CpuFacts {
                    name: "AMD Ryzen 7 5800X 8-Core Processor".into(),
                    base_mhz: 3800,
                    sockets: 1,
                    cores: 8,
                    logical: 16,
                    nodes: vec![0; 16],
                    virtualization: Some("Enabled"),
                    hypervisor: false,
                    cache: [512 << 10, 4 << 20, 32 << 20],
                },
                memory: MemoryFacts {
                    installed: 32 << 30,
                    mhz: Some(3200),
                    slots: Some((2, 4)),
                    form: Some("DIMM"),
                    kind: Some("DDR4"),
                },
            };
            to.send(Update::Facts(Box::new(facts)));
        }
        let network = want.network;
        let first = self.time == 1;
        let mut procs = std::mem::take(&mut self.procs);
        for (i, process) in procs.iter_mut().enumerate() {
            let busy = if i % 9 == 0 {
                7.0
            } else if i % 3 == 0 {
                0.6
            } else {
                0.04
            };
            let mut some = |most: f32| (!first).then(|| self.random(most));
            process.cpu = some(busy);
            process.cycle = process.cpu;
            process.disk = some(busy * 90_000.0).map(|v| if v < 40_000.0 { 0.0 } else { v });
            process.network = some(busy * 60_000.0).filter(|_| network).map(|v| if v < 30_000.0 { 0.0 } else { v });
            process.gpu = Some(if i % 14 == 0 { some(9.0).unwrap_or(0.0) } else { 0.0 });
            process.gpu_engine = (i % 14 == 0).then(|| "GPU 0 - 3D".into());
            process.gpu_dedicated = Some(if i % 14 == 0 { 210 << 20 } else { 0 });
            process.gpu_shared = Some(0);
            process.set_change = Some(0);
            process.faults_change = Some(0);
            process.user_objects = Some(20);
            process.gdi_objects = Some(31);
            process.cpu_time += (process.cpu.unwrap_or(0.0) * 1e5) as u64;
        }
        self.procs = procs;
        if want.visible && !matches!(want.page, Page::Performance | Page::Settings | Page::History) {
            let mut all = self.procs.clone();
            all.push(Proc {
                id: ProcId { pid: INTERRUPTS, created: 0 },
                name: "System interrupts".into(),
                cpu: Some(0.1),
                ..Default::default()
            });
            let windows = Arc::new(self.windows.clone());
            to.send(Update::Processes(Moment { procs: Arc::new(all), windows, network, gpu: None }));
        }
        if want.page == Page::Users {
            let session = |&(user, id, active): &(&str, u32, bool)| Session {
                id,
                user: user.into(),
                domain: "DESKTOP".into(),
                station: if active { "Console".into() } else { "".into() },
                client: "".into(),
                active,
                ours: active,
            };
            to.send(Update::Sessions(STATIONS.iter().map(session).collect()));
        }
        if want.page == Page::Network {
            // A few come and go.
            let mut list = self.ends.clone();
            for i in 0..3u16 {
                let mut ends = list[1].0;
                ends.local_port = 60_000 + (self.time as u16 / (3 + i)) * 4 + i;
                list.push((ends, 5));
            }
            let speeds = super::sys::elevated() || std::env::var_os("DEMO_ADMIN").is_some();
            let speeds: Option<HashMap<Ends, [f32; 2]>> = speeds.then(|| {
                let open = list.iter().filter(|(ends, _)| ends.remote.is_some());
                open.step_by(4).map(|&(ends, _)| (ends, [self.random(9e4), self.random(2e6)])).collect()
            });
            to.send(Update::Connections(self.tracker.update(self.time * 1000, &list, speeds.as_ref())));
        }
        self.wave(time, want.focus);
        if self.time == 1 {
            // A whole minute at once, for pictures of full graphs.
            let now = crate::sys::now();
            for i in (1..=62u64).rev() {
                self.wave(61.0 - i as f32, want.focus);
                self.totals.at = now.saturating_sub(i * 1000);
                to.send(Update::Totals(Box::new(self.totals.clone())));
            }
        }
        self.totals.at = crate::sys::now();
        to.send(Update::Totals(Box::new(self.totals.clone())));
        first
    }

    fn wave(&mut self, time: f32, focus: Focus) {
        let wave = |fast: f32, shift: f32| ((time / fast + shift).sin() + 1.0) / 2.0;
        let jump = self.random(9.0);
        let all = 8.0 + 24.0 * wave(6.0, 0.0) * wave(17.0, 1.0) + jump;
        let each: Vec<Load> = (0..16)
            .map(|i| {
                let all = (all * (0.3 + 1.6 * wave(4.0 + i as f32, i as f32)) + self.random(8.0)).min(100.0);
                Load { all, kernel: all * 0.3 }
            })
            .collect();
        let noise = [self.random(1.0), self.random(1.0), self.random(1.0)];
        let totals = &mut self.totals;
        totals.cpu.total = Some(Load { all, kernel: all * 0.3 });
        totals.cpu.each = each;
        totals.cpu.mhz = (focus == Focus::Cpu).then_some(4180.0 + f64::from(jump) * 20.0);
        totals.cpu.up += 1;
        totals.memory.available = (17 << 30) - (wave(40.0, 0.0) * 1.5 * (1u64 << 30) as f32) as u64;
        totals.memory.compressed = Some(402 << 20);
        let used = totals.memory.used();
        totals.memory.lists = Some([310 << 20, 14 << 30, totals.memory.total - used - (14 << 30) - (310 << 20)]);
        for (i, disk) in totals.disks.iter_mut().enumerate() {
            let burst = if wave(3.0, i as f32 * 2.0) > 0.7 { noise[i] } else { noise[i] * 0.03 };
            disk.active = Some(burst * 60.0);
            disk.read = Some(f64::from(burst) * 48e6);
            disk.write = Some(f64::from(noise[2]) * 6e6);
            disk.response = Some(f64::from(noise[i]) * 1.9);
        }
        for (i, adapter) in totals.adapters.iter_mut().enumerate() {
            let part = if i == 0 { 1.0 } else { 0.02 };
            adapter.received = Some(f64::from(part * (wave(5.0, 0.0) * 2.6e6 + noise[0] * 7e5)));
            adapter.sent = Some(f64::from(part * (wave(9.0, 2.0) * 3e5 + noise[1] * 2e5)));
            adapter.total_received += adapter.received.unwrap_or(0.0) as u64;
            adapter.total_sent += adapter.sent.unwrap_or(0.0) as u64;
        }
        for gpu in &mut totals.gpus {
            let load = 6.0 + 30.0 * wave(7.0, 1.0) + noise[2] * 6.0;
            gpu.load = Some(load);
            gpu.engines = vec![load, noise[0] * 4.0, 12.0 * wave(11.0, 0.0), 0.0, 0.0];
            gpu.dedicated = 1_900 << 20;
            gpu.shared = 210 << 20;
        }
    }
}

fn totals() -> Totals {
    let disk = |number, model: &str, letters: &str, capacity: u64, kind, system| Disk {
        facts: Arc::new(DiskFacts {
            number,
            model: model.into(),
            letters: letters.into(),
            capacity,
            formatted: capacity - (1 << 29),
            system,
            page_file: system,
            kind: Some(kind),
        }),
        ..Default::default()
    };
    let adapter = |luid, kind, name: &str, model: &str, address: &str, wifi, link| Adapter {
        facts: Arc::new(AdapterFacts {
            luid,
            kind,
            name: name.into(),
            model: model.into(),
            dns: "home.example".into(),
            ipv4: vec![address.into()],
            ipv6: vec!["2001:db8:12:3400:5c1:9f:fe2a:71b3".into(), "fe80::5c1:9f:fe2a:71b3".into()],
            mac: "02-00-5E-10-00-01".into(),
            wifi,
        }),
        link,
        total_received: 48_112_344_120,
        total_sent: 5_120_334_121,
        packets: [41_221_009, 12_233_410, 211_093, 41_224, 3, 0],
        ..Default::default()
    };
    let wifi = Wifi { network: "Home".into(), signal: 84, kind: "802.11ax" };
    Totals {
        at: 0,
        quick: false,
        no_gpus: false,
        cpu: Cpu { processes: 214, threads: 3121, handles: 98_213, up: 268_123, ..Default::default() },
        memory: Memory {
            total: (32 << 30) - (90 << 20),
            committed: 21 << 30,
            limit: 37 << 30,
            cached: 14 << 30,
            paged: 712 << 20,
            nonpaged: 581 << 20,
            ..Default::default()
        },
        disks: vec![
            disk(0, "Samsung SSD 980 PRO 1TB", "C:", 1_000_204_886_016, "SSD (NVMe)", true),
            disk(1, "WDC WD40EZRZ-00GXCB0", "D: E:", 4_000_787_030_016, "HDD", false),
        ],
        adapters: vec![
            adapter(
                1,
                AdapterKind::Ethernet,
                "Ethernet",
                "Intel(R) Ethernet Controller I225-V",
                "192.168.1.24",
                None,
                1_000_000_000,
            ),
            adapter(
                2,
                AdapterKind::Wifi,
                "Wi-Fi",
                "Intel(R) Wi-Fi 6 AX200 160MHz",
                "192.168.1.31",
                Some(wifi),
                1_201_000_000,
            ),
        ],
        gpus: vec![Gpu {
            facts: Arc::new(GpuFacts {
                luid: 3,
                name: "NVIDIA GeForce RTX 3070".into(),
                engines: ["3D", "Copy", "Video Decode", "Video Encode", "Compute 0"].map(String::from).to_vec(),
                dedicated: 8 << 30,
                shared: 16 << 30,
                driver: Some("31.0.15.3699".into()),
                driver_date: Some("2023-08-14".into()),
                directx: Some("12 (FL 12.2)".into()),
                place: Some("PCI bus 9, device 0, function 0".into()),
            }),
            celsius: Some(47.0),
            ..Default::default()
        }],
    }
}

pub fn startup() -> Vec<StartupItem> {
    let item = |name: &str, path: &str, enabled, cost: Option<(u64, u64)>| StartupItem {
        name: name.into(),
        key: name.into(),
        place: StartupPlace::Registry { everyone: false, wow: false },
        command: format!("\"{path}\" --background").into(),
        path: Some(path.into()),
        app: None,
        enabled,
        disabled_at: None,
        cost: cost.map(|(cpu, disk)| StartupCost { cpu, disk }),
    };
    vec![
        item("Discord", r"C:\Program Files\App\Discord.exe", true, Some((1_410_000, 61 << 20))),
        item("OneDrive", r"C:\Program Files\App\OneDrive.exe", true, Some((420_000, 2 << 20))),
        item("Spotify", r"C:\Program Files\App\Spotify.exe", false, None),
        item("Steam", r"C:\Program Files\App\steam.exe", true, Some((880_000, 12 << 20))),
        item("Windows Security", r"C:\Program Files\App\SecurityHealthSystray.exe", true, Some((31_000, 90 << 10))),
        item("Updater", r"C:\Program Files\Updater\updater.exe", true, None),
    ]
}

pub fn history() -> Vec<Usage> {
    let programs = PROGRAMS.iter().take(10).enumerate();
    let usage = |(i, &(name, description, ..)): (usize, &(&str, &str, &str, u32, u64, &str, u32))| Usage {
        name: description.into(),
        source: if name == "explorer.exe" {
            r"C:\Windows\explorer.exe".into()
        } else {
            format!(r"C:\Program Files\App\{name}").into()
        },
        cpu: Some(36_000_000_000 * (10 - i as u64)),
        received: (9_100 << 20) >> (i * 2),
        sent: (610 << 20) >> (i * 2),
        ..Default::default()
    };
    programs.map(usage).collect()
}
