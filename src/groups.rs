//! Puts processes together the way the page Processes shows them: one row for an app, with all of its processes.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::model::{AppWindow, Proc, Service, Text};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    App,
    Background,
    Windows,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::App, Kind::Background, Kind::Windows];
    pub fn title(self) -> &'static str {
        ["Apps", "Background processes", "Windows processes"][self as usize]
    }
    /// For the column Type.
    pub fn name(self) -> &'static str {
        ["App", "Background process", "Windows process"][self as usize]
    }
}

/// What a row adds up. `None` if nothing in it is known.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sums {
    pub cpu: Option<f32>,
    pub memory: u64,
    pub disk: Option<f32>,
    pub network: Option<f32>,
    pub gpu: Option<f32>,
    pub gpu_engine: Option<Text>,
}

impl Sums {
    pub fn of<'a>(procs: impl IntoIterator<Item = &'a Proc>) -> Self {
        let mut sums = Self::default();
        let mut busiest = 0.0;
        let add = |sum: &mut Option<f32>, value: Option<f32>| {
            if let Some(value) = value {
                *sum = Some(sum.unwrap_or(0.0) + value);
            }
        };
        for process in procs {
            sums.memory += process.private_set;
            add(&mut sums.cpu, process.cpu);
            add(&mut sums.disk, process.disk);
            add(&mut sums.network, process.network);
            add(&mut sums.gpu, process.gpu);
            if process.gpu_engine.is_some() && process.gpu.unwrap_or(0.0) >= busiest {
                busiest = process.gpu.unwrap_or(0.0);
                sums.gpu_engine = process.gpu_engine.clone();
            }
        }
        for sum in [&mut sums.cpu, &mut sums.gpu] {
            *sum = sum.map(|sum| sum.min(100.0));
        }
        sums
    }
}

/// One row of the first level. The numbers are places in the lists that `group` got.
#[derive(Clone, Debug)]
pub struct Group {
    pub kind: Kind,
    /// The first process is the one that started the others.
    pub procs: Vec<usize>,
    pub windows: Vec<usize>,
    pub services: Vec<usize>,
    pub sums: Sums,
}

/// Programs of Windows itself that are not in its folder, or that do not say where they are.
const SYSTEM: [&str; 22] = [
    "system",
    "registry",
    "memory compression",
    "secure system",
    "system interrupts",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "lsaiso.exe",
    "svchost.exe",
    "dwm.exe",
    "fontdrvhost.exe",
    "sihost.exe",
    "lsm.exe",
    "ntoskrnl.exe",
    "logonui.exe",
    "wudfhost.exe",
    "userinit.exe",
    "explorer.exe",
];

fn is_system(process: &Proc) -> bool {
    let known = SYSTEM.iter().any(|name| process.name.eq_ignore_ascii_case(name));
    // A program that only calls itself svchost.exe does not belong to Windows.
    known
        && process.info.path.as_deref().is_none_or(|path| {
            let path = path.to_ascii_lowercase();
            path.contains(r"\windows\")
        })
}

/// Processes with the same identity belong together: the same Store package, or the same file.
fn identity(process: &Proc) -> Text {
    let info = &process.info;
    info.package.clone().or_else(|| info.path.clone()).unwrap_or_else(|| process.name.clone())
}

fn is_host(process: &Proc) -> bool {
    process.name.eq_ignore_ascii_case("svchost.exe")
}

pub fn group(procs: &[Proc], windows: &[AppWindow], services: &[Service]) -> Vec<Group> {
    let place: HashMap<u32, usize> = procs.iter().enumerate().map(|(i, process)| (process.id.pid, i)).collect();
    let identities: Vec<Text> = procs.iter().map(identity).collect();
    let mut first_of_package: HashMap<(&str, u32), usize> = HashMap::new();

    // Goes up from a process to the one that its group is named after.
    let parent = |i: usize| -> Option<usize> {
        let process = &procs[i];
        let up = *place.get(&process.parent)?;
        // The number of the parent may belong to a newer process by now.
        if up == i || procs[up].id.created > process.id.created || is_host(process) {
            return None;
        }
        let console = process.name.eq_ignore_ascii_case("conhost.exe");
        (identities[up] == identities[i] || (console && !is_system(&procs[up]))).then_some(up)
    };
    let mut root = vec![0; procs.len()];
    for i in 0..procs.len() {
        let mut top = i;
        let mut seen = 0;
        while let Some(up) = parent(top) {
            top = up;
            seen += 1;
            if seen > procs.len() {
                break;
            }
        }
        if procs[top].info.package.is_some() {
            top = *first_of_package.entry((&identities[top], procs[top].session)).or_insert(top);
        }
        root[i] = top;
    }

    let mut order: Vec<usize> = Vec::new();
    let mut members: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, &top) in root.iter().enumerate() {
        if procs[i].id.pid == 0 {
            continue;
        }
        let list = members.entry(top).or_insert_with(|| {
            order.push(top);
            Vec::new()
        });
        if i == top { list.insert(0, i) } else { list.push(i) }
    }

    let mut windows_of: HashMap<usize, Vec<usize>> = HashMap::new();
    for (w, window) in windows.iter().enumerate() {
        if let Some(&i) = place.get(&window.pid) {
            windows_of.entry(root[i]).or_default().push(w);
        }
    }
    let mut services_of: HashMap<u32, Vec<usize>> = HashMap::new();
    for (s, service) in services.iter().enumerate().filter(|(_, service)| service.pid != 0) {
        services_of.entry(service.pid).or_default().push(s);
    }

    order
        .into_iter()
        .map(|top| {
            let list = members.remove(&top).unwrap_or_default();
            let windows = windows_of.remove(&top).unwrap_or_default();
            let kind = if !windows.is_empty() {
                Kind::App
            } else if is_system(&procs[top]) {
                Kind::Windows
            } else {
                Kind::Background
            };
            Group {
                kind,
                services: services_of.remove(&procs[top].id.pid).unwrap_or_default(),
                sums: Sums::of(list.iter().map(|&i| &procs[i])),
                procs: list,
                windows,
            }
        })
        .collect()
}

/// What a process is called: "Firefox", or "Service Host: DNS Client".
pub fn name(process: &Proc, description: Option<&str>, services: &[&Service]) -> String {
    if is_host(process) && !services.is_empty() {
        if let [service] = services {
            return format!("Service Host: {}", service.title);
        }
        if let Some(group) = services.iter().find_map(|service| service.group.as_deref()) {
            return format!("Service Host: {}", host_group(group));
        }
    }
    match description.map(str::trim) {
        Some(description) if !description.is_empty() => description.to_string(),
        _ if process.name.contains('.') => Path::new(&*process.name)
            .file_name()
            .map_or_else(|| process.name.to_string(), |n| n.to_string_lossy().into()),
        _ => process.name.to_string(),
    }
}

/// The original writes some of the group names out.
fn host_group(group: &str) -> &str {
    match group.to_ascii_lowercase().as_str() {
        "localsystemnetworkrestricted" => "Local System (Network Restricted)",
        "localservicenetworkrestricted" => "Local Service (Network Restricted)",
        "localservicenonetwork" => "Local Service (No Network)",
        "localservicenonetworkfirewall" => "Local Service (No Network, Firewall)",
        "localservicenoimpersonation" => "Local Service (No Impersonation)",
        "localserviceandnoimpersonation" => "Local Service (No Impersonation)",
        "localservice" => "Local Service",
        "networkservice" => "Network Service",
        "networkservicenetworkrestricted" => "Network Service (Network Restricted)",
        "netsvcs" => "Local System",
        "rpcss" => "Remote Procedure Call",
        "dcomlaunch" => "DCOM Server Process Launcher",
        "unistacksvcgroup" => "Unistack Service Group",
        _ => group,
    }
}

/// `start` and everything it started, and so on; the last ones first, so that nothing is left to start more.
pub fn tree(procs: &[Proc], start: usize) -> Vec<usize> {
    let mut found = vec![start];
    let mut seen = HashSet::from([start]);
    let mut next = 0;
    while next < found.len() {
        let up = &procs[found[next]];
        for (i, process) in procs.iter().enumerate() {
            let child = process.parent == up.id.pid && process.id.created >= up.id.created && process.id.pid != 0;
            if child && seen.insert(i) {
                found.push(i);
            }
        }
        next += 1;
    }
    found.reverse();
    found
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::model::{Info, ProcId};

    fn process(pid: u32, parent: u32, path: &str) -> Proc {
        let name = path.rsplit('\\').next().unwrap();
        Proc {
            id: ProcId { pid, created: u64::from(pid) },
            parent,
            name: name.into(),
            private_set: 10,
            cpu: Some(1.0),
            info: Arc::new(Info { path: path.contains('\\').then(|| path.into()), ..Default::default() }),
            ..Default::default()
        }
    }

    fn window(pid: u32) -> AppWindow {
        AppWindow { handle: pid as isize, pid, title: "Window".into(), hung: false }
    }

    #[test]
    fn an_app_has_its_processes_below_it() {
        let procs = [
            process(0, 0, "System Idle Process"),
            process(4, 0, "System"),
            process(10, 4, r"C:\Windows\explorer.exe"),
            process(20, 10, r"C:\Web\web.exe"),
            process(21, 20, r"C:\Web\web.exe"),
            process(22, 21, r"C:\Web\web.exe"),
            process(23, 10, r"C:\Web\web.exe"),
            process(30, 20, r"C:\Other\other.exe"),
        ];
        let groups = group(&procs, &[window(21)], &[]);
        let list: Vec<(Kind, Vec<usize>)> = groups.iter().map(|g| (g.kind, g.procs.clone())).collect();
        assert_eq!(
            list,
            [
                (Kind::Windows, vec![1]),
                (Kind::Windows, vec![2]),
                (Kind::App, vec![3, 4, 5]),
                (Kind::Background, vec![6]),
                (Kind::Background, vec![7]),
            ]
        );
        assert_eq!((groups[2].sums.memory, groups[2].sums.cpu, groups[2].sums.disk), (30, Some(3.0), None));
    }

    #[test]
    fn a_false_name_does_not_make_a_program_part_of_windows() {
        let procs = [process(5, 0, r"C:\Users\me\svchost.exe"), process(6, 0, r"C:\Windows\System32\svchost.exe")];
        let kinds: Vec<Kind> = group(&procs, &[], &[]).iter().map(|g| g.kind).collect();
        assert_eq!(kinds, [Kind::Background, Kind::Windows]);
    }

    #[test]
    fn a_parent_that_is_younger_is_none() {
        let mut procs = [process(9, 1, r"C:\a\a.exe"), process(5, 9, r"C:\a\a.exe")];
        procs[0].id.created = 50;
        assert_eq!(group(&procs, &[], &[]).len(), 2);
        assert_eq!(tree(&procs, 0), [0]);
    }

    #[test]
    fn a_circle_of_parents_ends() {
        let mut procs = [process(1, 2, r"C:\a\a.exe"), process(2, 1, r"C:\a\a.exe")];
        procs[0].id.created = 1;
        procs[1].id.created = 1;
        let _ = group(&procs, &[], &[]);
        assert_eq!(tree(&procs, 0), [1, 0]);
    }

    #[test]
    fn names() {
        let host = process(6, 0, r"C:\Windows\System32\svchost.exe");
        let service =
            |title: &str| Service { title: title.into(), group: Some("netsvcs".into()), ..Default::default() };
        let (dns, dhcp) = (service("DNS Client"), service("DHCP Client"));
        assert_eq!(name(&host, Some("Host Process"), &[&dns]), "Service Host: DNS Client");
        assert_eq!(name(&host, None, &[&dns, &dhcp]), "Service Host: Local System");
        assert_eq!(name(&host, Some(" "), &[]), "svchost.exe");
        assert_eq!(name(&process(7, 0, r"C:\a\a.exe"), Some("Program A"), &[]), "Program A");
    }

    #[test]
    fn the_whole_tree_ends_from_the_leaves() {
        let procs = [process(1, 0, "a"), process(2, 1, "b"), process(3, 2, "c"), process(4, 0, "d")];
        assert_eq!(tree(&procs, 0), [2, 1, 0]);
    }
}
