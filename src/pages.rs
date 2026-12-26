//! What the lists show: their columns, the texts in them and the order of the rows. Without the drawing.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::Arc;

use crate::connections::with_port;
use crate::groups::{self, Group, Kind, Sums};
use crate::model::*;
use crate::settings::Page;
use crate::table::{Column, Key, Line, Look, left, right};
use crate::text;

const PATH_TIP: &str = "The program file on the disk";
const CPU_TIP: &str = "Processor time, in percent of all processors";
const MEMORY_TIP: &str = "Memory that only this process uses";
const DISK_TIP: &str = "Read from and written to all disks";
const GPU_TIP: &str = "The busiest engine of the graphics processors";

pub static PROCESSES: [Column; 13] = [
    left("name", "Name", 330.0, true, "Name"),
    left("type", "Type", 130.0, false, "App, background process or part of Windows"),
    left("status", "Status", 130.0, true, "Suspended, not responding or in efficiency mode"),
    left("publisher", "Publisher", 160.0, false, "Who made the program"),
    right("pid", "PID", 60.0, false, "Process ID"),
    left("process", "Process name", 140.0, false, "Name of the program file"),
    left("command", "Command line", 260.0, false, "What the process was started with"),
    right("cpu", "CPU", 72.0, true, CPU_TIP),
    right("memory", "Memory", 84.0, true, MEMORY_TIP),
    right("disk", "Disk", 84.0, true, DISK_TIP),
    right("network", "Network", 112.0, true, "Sent and received over all networks"),
    right("gpu", "GPU", 72.0, true, GPU_TIP),
    left("engine", "GPU engine", 130.0, false, "The engine that is used most"),
];

pub static CONNECTIONS: [Column; 11] = [
    left("name", "Process", 160.0, true, "The program that has the connection"),
    right("pid", "PID", 54.0, true, "Process ID"),
    left("protocol", "Protocol", 64.0, true, "TCP or UDP, over IPv4 or IPv6"),
    left("local", "Local address", 140.0, true, "This computer. Click to copy"),
    right("local_port", "Port", 52.0, true, "Port on this computer. Click to copy with the address"),
    left("remote", "Remote address", 168.0, true, "The other computer. Click to copy. Windows knows it for TCP only"),
    right("remote_port", "Port", 52.0, true, "Port on the other computer. Click to copy with the address"),
    left("host", "Host name", 200.0, false, "Only known when looking up host names is on"),
    left("state", "State", 88.0, true, "State of a TCP connection"),
    right("sent", "Send", 90.0, true, "Sent in a second"),
    right("received", "Receive", 102.0, true, "Received in a second"),
];

pub static HISTORY: [Column; 6] = [
    left("name", "Name", 300.0, true, "Name"),
    right("cpu", "CPU time", 100.0, true, "Time that processors worked for it in the last weeks"),
    right("network", "Network", 100.0, true, "Received and sent in the last 30 days"),
    right("received", "Downloads", 100.0, true, "Received in the last 30 days"),
    right("sent", "Uploads", 100.0, true, "Sent in the last 30 days"),
    left("source", "Program", 340.0, false, PATH_TIP),
];

pub static STARTUP: [Column; 9] = [
    left("name", "Name", 260.0, true, "Name"),
    left("publisher", "Publisher", 200.0, true, "Who made the program"),
    left("status", "Status", 90.0, true, "Whether it starts when you sign in"),
    left("impact", "Startup impact", 110.0, true, "How much it slowed down the last sign-in, by Microsoft's limits"),
    left("place", "Startup type", 110.0, false, "Where Windows is told to start it"),
    right("disk", "Disk I/O at startup", 120.0, false, "Read and written right after signing in"),
    right("cpu", "CPU at startup", 100.0, false, "Processor time right after signing in"),
    left("running", "Running now", 90.0, false, "Whether the program runs right now"),
    left("command", "Command line", 340.0, false, "What Windows starts"),
];

pub static USERS: [Column; 11] = [
    left("name", "User", 300.0, true, "User"),
    right("id", "ID", 50.0, false, "Number of the session"),
    left("session", "Session", 90.0, false, "Console, or a remote connection"),
    left("client", "Client name", 120.0, false, "The computer that the user sits at"),
    left("status", "Status", 130.0, true, "Whether the user is connected"),
    right("cpu", "CPU", 72.0, true, CPU_TIP),
    right("memory", "Memory", 84.0, true, MEMORY_TIP),
    right("disk", "Disk", 84.0, true, DISK_TIP),
    right("network", "Network", 112.0, true, "Sent and received over all networks"),
    right("gpu", "GPU", 72.0, false, GPU_TIP),
    left("engine", "GPU engine", 130.0, false, "The engine that is used most"),
];

pub static DETAILS: [Column; 45] = [
    left("name", "Name", 200.0, true, "Name of the program file"),
    right("pid", "PID", 60.0, true, "Process ID"),
    left("status", "Status", 90.0, true, "Running or suspended"),
    left("user", "User name", 120.0, true, "The account that it runs as"),
    right("session", "Session ID", 70.0, false, "Number of the session"),
    right("job", "Job object ID", 80.0, false, "The job object that limits it"),
    right("cpu", "CPU", 50.0, true, CPU_TIP),
    right("time", "CPU time", 80.0, false, "Processor time since it started"),
    right("cycle", "Cycle", 50.0, false, "Processor cycles, in percent of all"),
    right("set", "Working set (memory)", 100.0, false, "Memory in use, also what it shares"),
    right("peak", "Peak working set (memory)", 100.0, false, "The largest working set it had"),
    right("set_change", "Working set delta (memory)", 100.0, false, "Change of the working set since the last look"),
    right(
        "active",
        "Memory (active private working set)",
        110.0,
        true,
        "Memory that only it uses; nothing while suspended",
    ),
    right("memory", "Memory (private working set)", 110.0, false, MEMORY_TIP),
    right("shared", "Memory (shared working set)", 110.0, false, "Memory that others may use too"),
    right("commit", "Commit size", 90.0, false, "Memory that Windows has promised to it"),
    right("paged", "Paged pool", 80.0, false, "Memory of the kernel that can go to the page file"),
    right("nonpaged", "NP pool", 80.0, false, "Memory of the kernel that stays in memory"),
    right("faults", "Page faults", 90.0, false, "Times that something was not in its working set"),
    right("faults_change", "PF delta", 80.0, false, "Page faults since the last look"),
    left("priority", "Base priority", 90.0, false, "Who goes first when processors are busy"),
    right("handles", "Handles", 70.0, false, "Open files, keys and other objects"),
    right("threads", "Threads", 60.0, false, "Threads"),
    right("user_objects", "User objects", 80.0, false, "Windows, menus and the like"),
    right("gdi_objects", "GDI objects", 80.0, false, "Pens, fonts, bitmaps and the like"),
    right("reads", "I/O reads", 90.0, false, "Read operations"),
    right("writes", "I/O writes", 90.0, false, "Write operations"),
    right("others", "I/O other", 90.0, false, "Operations that neither read nor write"),
    right("read_bytes", "I/O read bytes", 110.0, false, "Bytes read"),
    right("write_bytes", "I/O write bytes", 110.0, false, "Bytes written"),
    right("other_bytes", "I/O other bytes", 110.0, false, "Bytes of other operations"),
    left("path", "Image path name", 300.0, false, PATH_TIP),
    left("command", "Command line", 340.0, false, "What the process was started with"),
    left("platform", "Platform", 70.0, false, "64 bit or 32 bit"),
    left("elevated", "Elevated", 70.0, false, "Has administrator rights"),
    left("virtualization", "UAC virtualization", 110.0, true, "Old programs write to a copy of protected folders"),
    left("description", "Description", 200.0, true, "What the program calls itself"),
    left("dep", "Data Execution Prevention", 120.0, false, "Data cannot be run as a program"),
    left("dpi", "DPI awareness", 120.0, false, "How it deals with dense screens"),
    left("throttling", "Power throttling", 100.0, false, "Efficiency mode"),
    right("gpu", "GPU", 50.0, false, GPU_TIP),
    left("engine", "GPU engine", 130.0, false, "The engine that is used most"),
    right("gpu_dedicated", "Dedicated GPU memory", 110.0, false, "Memory of the graphics card"),
    right("gpu_shared", "Shared GPU memory", 110.0, false, "Memory of the computer, for graphics"),
    left("shadow_stack", "Hardware-enforced Stack Protection", 130.0, false, "The processor guards return addresses"),
];

pub static SERVICES: [Column; 5] = [
    left("name", "Name", 220.0, true, "Name"),
    right("pid", "PID", 60.0, true, "Process ID"),
    left("title", "Description", 340.0, true, "The name for people"),
    left("status", "Status", 90.0, true, "Whether it runs"),
    left("group", "Group", 240.0, true, "Services of a group share a process"),
];

/// The columns of a page, and which one it is sorted by at first.
pub fn columns(page: Page) -> (&'static [Column], &'static str, bool) {
    match page {
        Page::Processes => (&PROCESSES, "name", false),
        Page::Network => (&CONNECTIONS, "name", false),
        Page::History => (&HISTORY, "name", false),
        Page::Startup => (&STARTUP, "name", false),
        Page::Users => (&USERS, "name", false),
        Page::Details => (&DETAILS, "name", false),
        Page::Services => (&SERVICES, "name", false),
        Page::Performance | Page::Settings => (&[], "", false),
    }
}

/// What a row is about. The numbers are places in the lists of `Data`.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Title(Kind, usize),
    Group(usize),
    Proc(usize),
    Window(usize),
    Service(usize),
    Session(usize),
    /// The process that owns the connections below.
    Owner(u32),
    Connection(usize),
    Startup(usize),
    History(usize),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Normal,
    Dim,
    New,
    Gone,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cell {
    pub text: String,
    /// How busy, from 0 to 1.
    pub heat: Option<f32>,
    pub tone: Tone,
    pub leaf: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Tcp,
    Udp,
}

/// How the lists are to be shown.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    /// In small letters.
    pub search: String,
    pub by_type: bool,
    pub suspended: bool,
    pub full_names: bool,
    /// Memory and network in percent.
    pub percent: [bool; 2],
    pub by_process: bool,
    pub filter: Filter,
    /// The number of a TCP state.
    pub state: Option<u32>,
    pub fewer: bool,
}

/// Everything that the collector has told.
#[derive(Default)]
pub struct Data {
    pub procs: Arc<Vec<Proc>>,
    pub windows: Arc<Vec<AppWindow>>,
    /// The speeds of networks are measured.
    pub traced: bool,
    pub services: Arc<Vec<Service>>,
    pub connections: Vec<Connection>,
    pub sessions: Vec<Session>,
    pub startup: Vec<StartupItem>,
    pub history: Vec<Usage>,
    pub files: HashMap<Text, FileInfo>,
    pub hosts: HashMap<IpAddr, Option<Text>>,
    pub memory_total: u64,
    /// Bits per second of the fastest network.
    pub link: u64,

    pub groups: Vec<Group>,
    place: HashMap<u32, usize>,
    services_of: HashMap<u32, Vec<usize>>,
}

enum Value {
    None,
    Number(f64),
    Text(String),
}

impl Value {
    fn text(text: impl Into<String>) -> Self {
        let text = text.into();
        if text.is_empty() { Value::None } else { Value::Text(text) }
    }
    fn number(number: Option<impl Into<f64>>) -> Self {
        number.map_or(Value::None, |number| Value::Number(number.into()))
    }
}

/// What is not known goes last, whichever way the rest is sorted.
fn order(a: &Value, b: &Value, descending: bool) -> std::cmp::Ordering {
    use std::cmp::Ordering::*;
    let way = |order: std::cmp::Ordering| if descending { order.reverse() } else { order };
    match (a, b) {
        (Value::None, Value::None) => Equal,
        (Value::None, _) => Greater,
        (_, Value::None) => Less,
        (Value::Number(a), Value::Number(b)) => way(a.total_cmp(b)),
        (Value::Text(a), Value::Text(b)) => way(text::compare(a, b)),
        (Value::Number(_), Value::Text(_)) => Less,
        (Value::Text(_), Value::Number(_)) => Greater,
    }
}

const YES: [&str; 2] = ["No", "Yes"];
const ON: [&str; 2] = ["Disabled", "Enabled"];

fn choose(value: Option<bool>, names: [&'static str; 2]) -> &'static str {
    value.map_or("", |value| names[usize::from(value)])
}

pub fn priority_name(base: i32) -> &'static str {
    match base {
        i32::MIN..=0 => "",
        1..=4 => "Low",
        5..=6 => "Below normal",
        7..=9 => "Normal",
        10..=12 => "Above normal",
        13..=15 => "High",
        _ => "Realtime",
    }
}

fn heat_of(value: f32, full: f32) -> Option<f32> {
    Some((value / full).clamp(0.0, 1.0).sqrt())
}

impl Data {
    pub fn set_processes(&mut self, procs: Arc<Vec<Proc>>, windows: Arc<Vec<AppWindow>>, traced: bool) {
        self.place = procs.iter().enumerate().map(|(i, process)| (process.id.pid, i)).collect();
        (self.procs, self.windows, self.traced) = (procs, windows, traced);
        self.regroup();
    }

    pub fn set_services(&mut self, services: Arc<Vec<Service>>) {
        self.services_of.clear();
        for (i, service) in services.iter().enumerate().filter(|(_, service)| service.pid != 0) {
            self.services_of.entry(service.pid).or_default().push(i);
        }
        self.services = services;
        self.regroup();
    }

    fn regroup(&mut self) {
        self.groups = groups::group(&self.procs, &self.windows, &self.services);
    }

    pub fn proc(&self, pid: u32) -> Option<&Proc> {
        self.place.get(&pid).map(|&i| &self.procs[i])
    }

    pub fn proc_index(&self, pid: u32) -> Option<usize> {
        self.place.get(&pid).copied()
    }

    pub fn services_of(&self, pid: u32) -> impl Iterator<Item = &Service> {
        self.services_of.get(&pid).into_iter().flatten().map(|&i| &self.services[i])
    }

    pub fn file(&self, process: &Proc) -> Option<&FileInfo> {
        self.files.get(process.info.file.as_ref()?)
    }

    /// The name for people.
    pub fn name(&self, process: &Proc) -> String {
        let services: Vec<&Service> = self.services_of(process.id.pid).collect();
        groups::name(process, self.file(process).and_then(|file| file.description.as_deref()), &services)
    }

    /// The process that a row stands for: the first one of a group, the owner of a connection.
    pub fn process_of(&self, item: &Item) -> Option<&Proc> {
        match item {
            Item::Group(group) => Some(&self.procs[self.groups[*group].procs[0]]),
            Item::Proc(process) => Some(&self.procs[*process]),
            Item::Window(window) => self.proc(self.windows[*window].pid),
            Item::Service(service) => self.proc(self.services[*service].pid),
            Item::Owner(pid) => self.proc(*pid),
            Item::Connection(connection) => self.proc(self.connections[*connection].ends.pid),
            _ => None,
        }
    }

    pub fn icon(&self, item: &Item) -> Option<&Arc<Picture>> {
        match item {
            Item::Startup(i) => {
                let item = &self.startup[*i];
                self.files.get(startup_file(item)?.as_ref())?.icon.as_ref()
            }
            Item::History(i) => {
                let usage = &self.history[*i];
                usage.picture.as_ref().or_else(|| self.files.get(&usage.source)?.icon.as_ref())
            }
            Item::Service(_) | Item::Session(_) | Item::Title(..) => None,
            _ => self.file(self.process_of(item)?)?.icon.as_ref(),
        }
    }

    fn key(&self, item: &Item) -> Key {
        let of = |kind: u8, process: &Proc| Key(kind, process.id.pid.into(), process.id.created);
        match item {
            Item::Title(kind, _) => Key(0, *kind as u64, 0),
            Item::Group(group) => of(1, &self.procs[self.groups[*group].procs[0]]),
            Item::Proc(process) => of(2, &self.procs[*process]),
            Item::Window(window) => Key(3, self.windows[*window].handle as u64, self.windows[*window].pid.into()),
            Item::Service(service) => Key::named(4, &self.services[*service].name),
            Item::Session(session) => Key(5, self.sessions[*session].id.into(), 0),
            Item::Connection(connection) => {
                use std::hash::{DefaultHasher, Hash, Hasher};
                let mut hasher = DefaultHasher::new();
                self.connections[*connection].ends.hash(&mut hasher);
                Key(6, hasher.finish(), 0)
            }
            Item::Owner(pid) => Key(7, (*pid).into(), 0),
            Item::Startup(i) => Key::named(8, &format!("{:?}{}", self.startup[*i].place, self.startup[*i].key)),
            Item::History(i) => Key::named(9, &self.history[*i].source),
        }
    }

    /// The rows of a page, sorted. `turned` has the rows that are not open or closed as they are at first.
    pub fn rows(&self, page: Page, look: &Look, options: &Options, turned: &HashSet<Key>) -> (Vec<Item>, Vec<Line>) {
        let mut rows = Rows { data: self, page, look, options, turned, items: Vec::new(), lines: Vec::new() };
        match page {
            _ if options.fewer => rows.apps(),
            Page::Processes => rows.processes(),
            Page::Network => rows.connections(),
            Page::History => rows.flat((0..self.history.len()).map(Item::History).collect()),
            Page::Startup => rows.flat((0..self.startup.len()).map(Item::Startup).collect()),
            Page::Users => rows.users(),
            Page::Details => rows.flat((0..self.procs.len()).map(Item::Proc).collect()),
            Page::Services => rows.flat((0..self.services.len()).map(Item::Service).collect()),
            Page::Performance | Page::Settings => {}
        }
        (rows.items, rows.lines)
    }

    fn memory_text(&self, bytes: u64, options: &Options) -> String {
        if options.percent[0] && self.memory_total > 0 {
            return text::percent(bytes as f32 / self.memory_total as f32 * 100.0);
        }
        text::megabytes(bytes)
    }

    fn network_text(&self, bytes: f32, options: &Options) -> String {
        if options.percent[1] && self.link > 0 {
            return text::percent(bytes * 800.0 / self.link as f32);
        }
        text::network_speed(bytes)
    }

    /// Cells that a row of the pages Processes and Users has in common.
    fn sums_cell(&self, sums: &Sums, column: &str, options: &Options) -> Cell {
        let (text, heat) = match column {
            "cpu" => (sums.cpu.map(text::percent), sums.cpu.and_then(|value| heat_of(value, 100.0))),
            "memory" => {
                let share = sums.memory as f32 / self.memory_total.max(1) as f32;
                (Some(self.memory_text(sums.memory, options)), heat_of(share, 0.5))
            }
            "disk" => (sums.disk.map(text::disk_speed), sums.disk.and_then(|value| heat_of(value, 200e6))),
            "network" => (
                sums.network.map(|v| self.network_text(v, options)),
                sums.network.and_then(|value| heat_of(value, 50e6)),
            ),
            "gpu" => (sums.gpu.map(text::percent), sums.gpu.and_then(|value| heat_of(value, 100.0))),
            "engine" => (sums.gpu_engine.as_ref().map(|engine| engine.to_string()), None),
            _ => (None, None),
        };
        Cell { text: text.unwrap_or_default(), heat, ..Default::default() }
    }

    fn sums_value(sums: &Sums, column: &str) -> Value {
        match column {
            "cpu" => Value::number(sums.cpu),
            "memory" => Value::Number(sums.memory as f64),
            "disk" => Value::number(sums.disk),
            "network" => Value::number(sums.network),
            "gpu" => Value::number(sums.gpu),
            "engine" => Value::text(sums.gpu_engine.as_deref().unwrap_or("")),
            _ => Value::None,
        }
    }

    fn session_procs(&self, session: &Session) -> impl Iterator<Item = usize> {
        let id = session.id;
        // Windows itself counts processes in the first session that are nobody's.
        self.procs.iter().enumerate().filter(move |(_, p)| p.session == id && p.id.pid != 0).map(|(i, _)| i)
    }

    fn session_sums(&self, session: &Session) -> Sums {
        Sums::of(self.session_procs(session).map(|i| &self.procs[i]))
    }

    /// The text of a cell, and how it looks.
    pub fn cell(&self, page: Page, item: &Item, column: &str, options: &Options) -> Cell {
        let plain = |text: String| Cell { text, ..Default::default() };
        let dim = |text: String| Cell { text, tone: Tone::Dim, ..Default::default() };
        match item {
            Item::Title(kind, count) if column == "name" => plain(format!("{} ({count})", kind.title())),
            Item::Title(..) => Cell::default(),
            Item::Window(window) => match column {
                "name" => plain(self.windows[*window].title.to_string()),
                "status" if self.windows[*window].hung => plain("Not responding".into()),
                _ => Cell::default(),
            },
            Item::Service(i) => {
                let service = &self.services[*i];
                match (page, column) {
                    (Page::Services, "name") => plain(service.name.to_string()),
                    (_, "name") | (Page::Services, "title") => plain(service.title.to_string()),
                    (Page::Services, "pid") if service.pid != 0 => plain(service.pid.to_string()),
                    (Page::Services, "status") if service.status == ServiceStatus::Stopped => {
                        dim(service.status.name().into())
                    }
                    (Page::Services, "status") => plain(service.status.name().into()),
                    (Page::Services, "group") => plain(service.group.as_deref().unwrap_or("").into()),
                    _ => Cell::default(),
                }
            }
            Item::Group(i) => {
                let group = &self.groups[*i];
                match column {
                    "name" if group.procs.len() > 1 && !options.fewer => {
                        plain(format!("{} ({})", self.name(&self.procs[group.procs[0]]), group.procs.len()))
                    }
                    "type" => plain(group.kind.name().into()),
                    "status" => self.status(&group.procs, &group.windows, options),
                    "cpu" | "memory" | "disk" | "network" | "gpu" | "engine" => {
                        self.sums_cell(&group.sums, column, options)
                    }
                    _ => self.process_cell(page, group.procs[0], column, options),
                }
            }
            Item::Proc(i) => self.process_cell(page, *i, column, options),
            Item::Session(i) => {
                let session = &self.sessions[*i];
                match column {
                    "name" => {
                        plain(format!("{} ({})", self.user(session, options), self.session_procs(session).count()))
                    }
                    "id" => plain(session.id.to_string()),
                    "session" => plain(session.station.to_string()),
                    "client" => plain(session.client.to_string()),
                    "status" if !session.active => plain("Disconnected".into()),
                    _ => self.sums_cell(&self.session_sums(session), column, options),
                }
            }
            Item::Owner(pid) => match column {
                "name" => plain(format!("{} ({})", self.owner(*pid), self.owned(*pid, options).count())),
                "pid" => plain(pid.to_string()),
                "sent" | "received" => {
                    let sum = self.owner_speed(*pid, column == "sent", options);
                    plain(sum.map(|speed| text::speed(speed.into())).unwrap_or_default())
                }
                _ => Cell::default(),
            },
            Item::Connection(i) => self.connection_cell(&self.connections[*i], column),
            Item::Startup(i) => {
                let item = &self.startup[*i];
                let file = startup_file(item).and_then(|file| self.files.get(file.as_ref()));
                match column {
                    "name" => plain(self.startup_name(item)),
                    "publisher" => plain(file.and_then(|file| file.publisher.as_deref()).unwrap_or("").into()),
                    "status" if item.enabled => plain("Enabled".into()),
                    "status" => dim("Disabled".into()),
                    "impact" => match (item.cost, item.enabled) {
                        (_, false) => dim("None".into()),
                        (Some(cost), _) => plain(cost.impact().into()),
                        (None, _) => dim("Not measured".into()),
                    },
                    "place" => plain(place_name(item.place).into()),
                    "disk" => plain(item.cost.map(|cost| text::megabytes(cost.disk)).unwrap_or_default()),
                    "cpu" => {
                        plain(item.cost.map(|cost| format!("{} ms", text::count(cost.cpu / 1000))).unwrap_or_default())
                    }
                    "running" => plain(if self.runs(item) { "Running".into() } else { String::new() }),
                    "command" => plain(item.command.to_string()),
                    _ => Cell::default(),
                }
            }
            Item::History(i) => {
                let usage = &self.history[*i];
                let (sum, most) = match column {
                    "name" => return plain(self.usage_name(usage)),
                    "source" => return plain(usage.source.to_string()),
                    "cpu" => {
                        let most = self.history.iter().filter_map(|usage| usage.cpu).max().unwrap_or(0);
                        let heat = usage.cpu.and_then(|cpu| heat_of(cpu as f32, most.max(1) as f32));
                        return Cell {
                            text: usage.cpu.map(text::duration).unwrap_or_default(),
                            heat,
                            ..Default::default()
                        };
                    }
                    "network" => (usage.received + usage.sent, self.most(|usage| usage.received + usage.sent)),
                    "received" => (usage.received, self.most(|usage| usage.received)),
                    "sent" => (usage.sent, self.most(|usage| usage.sent)),
                    _ => return Cell::default(),
                };
                Cell { text: text::megabytes(sum), heat: heat_of(sum as f32, most as f32), ..Default::default() }
            }
        }
    }

    fn most(&self, of: impl Fn(&Usage) -> u64) -> u64 {
        self.history.iter().map(of).max().unwrap_or(0).max(1)
    }

    pub fn user(&self, session: &Session, options: &Options) -> String {
        if options.full_names && !session.domain.is_empty() {
            return format!("{}\\{}", session.domain, session.user);
        }
        session.user.to_string()
    }

    fn usage_name(&self, usage: &Usage) -> String {
        let known = self.files.get(&usage.source).and_then(|file| file.description.as_deref());
        known.filter(|name| !name.trim().is_empty()).unwrap_or(&usage.name).to_string()
    }

    fn startup_name(&self, item: &StartupItem) -> String {
        let file = startup_file(item).and_then(|file| self.files.get(file.as_ref()));
        let known = file.and_then(|file| file.description.as_deref()).filter(|name| !name.trim().is_empty());
        known.unwrap_or(&item.name).to_string()
    }

    fn runs(&self, item: &StartupItem) -> bool {
        let Some(path) = &item.path else { return false };
        self.procs.iter().any(|p| p.info.path.as_ref().is_some_and(|running| running.eq_ignore_ascii_case(path)))
    }

    fn status(&self, procs: &[usize], windows: &[usize], options: &Options) -> Cell {
        if windows.iter().any(|&window| self.windows[window].hung) {
            return Cell { text: "Not responding".into(), ..Default::default() };
        }
        if options.suspended && !procs.is_empty() && procs.iter().all(|&process| self.procs[process].suspended) {
            return Cell { text: "Suspended".into(), tone: Tone::Dim, ..Default::default() };
        }
        if procs.iter().any(|&process| self.procs[process].efficiency == Some(true)) {
            return Cell { text: "Efficiency mode".into(), leaf: true, tone: Tone::Dim, ..Default::default() };
        }
        Cell::default()
    }

    fn process_cell(&self, page: Page, place: usize, column: &str, options: &Options) -> Cell {
        let process = &self.procs[place];
        let info = &process.info;
        let own = |text: &Option<Text>| text.as_deref().unwrap_or("").to_string();
        let kilo = |bytes: u64| text::kilobytes(bytes);
        if page != Page::Details {
            return match column {
                "name" => Cell { text: self.name(process), ..Default::default() },
                "status" => {
                    let windows: Vec<usize> =
                        (0..self.windows.len()).filter(|&window| self.windows[window].pid == process.id.pid).collect();
                    self.status(&[place], &windows, options)
                }
                "publisher" => {
                    let publisher = self.file(process).and_then(|file| file.publisher.as_deref());
                    Cell { text: publisher.unwrap_or("").into(), ..Default::default() }
                }
                "process" => Cell { text: process.name.to_string(), ..Default::default() },
                "pid" | "command" => self.process_cell(Page::Details, place, column, options),
                _ => self.sums_cell(&Sums::of([process]), column, options),
            };
        }
        let text = match column {
            "name" => process.name.to_string(),
            "pid" if process.id.pid == INTERRUPTS => "-".into(),
            "pid" => process.id.pid.to_string(),
            "status" if process.suspended => {
                return Cell { text: "Suspended".into(), tone: Tone::Dim, ..Default::default() };
            }
            "status" => "Running".into(),
            "user" => {
                let user = info.user.as_deref().unwrap_or("");
                let short = user.rsplit('\\').next().unwrap_or(user);
                if options.full_names { user.into() } else { short.into() }
            }
            "session" => process.session.to_string(),
            "job" => process.job.filter(|&job| job != 0).map(|job| job.to_string()).unwrap_or_default(),
            "cpu" => process.cpu.map(text::two_digits).unwrap_or_default(),
            "cycle" => process.cycle.map(text::two_digits).unwrap_or_default(),
            "time" => text::duration(process.cpu_time),
            "set" => kilo(process.set),
            "peak" => kilo(process.peak_set),
            "set_change" => process.set_change.map(|change| text::signed(change, kilo)).unwrap_or_default(),
            "active" => kilo(if process.suspended { 0 } else { process.private_set }),
            "memory" => kilo(process.private_set),
            "shared" => kilo(process.set.saturating_sub(process.private_set)),
            "commit" => kilo(process.commit),
            "paged" => kilo(process.paged),
            "nonpaged" => kilo(process.nonpaged),
            "faults" => text::count(process.faults.into()),
            "faults_change" => process.faults_change.map(|change| text::count(change.into())).unwrap_or_default(),
            "priority" => priority_name(process.priority).into(),
            "handles" => text::count(process.handles.into()),
            "threads" => text::count(process.threads.into()),
            "user_objects" => process.user_objects.map(|count| text::count(count.into())).unwrap_or_default(),
            "gdi_objects" => process.gdi_objects.map(|count| text::count(count.into())).unwrap_or_default(),
            "reads" => text::count(process.io[0]),
            "writes" => text::count(process.io[1]),
            "others" => text::count(process.io[2]),
            "read_bytes" => text::count(process.io[3]),
            "write_bytes" => text::count(process.io[4]),
            "other_bytes" => text::count(process.io[5]),
            "path" => own(&info.path),
            "command" => own(&info.command),
            "platform" => info.platform.unwrap_or("").into(),
            "elevated" => choose(info.elevated, YES).into(),
            "virtualization" => ["", "Not allowed", "Disabled", "Enabled"][info.virtualization as usize].into(),
            "description" => self.name(process),
            "dep" => choose(info.dep, ON).into(),
            "dpi" => info.dpi.unwrap_or("").into(),
            "throttling" => choose(process.efficiency, ON).into(),
            "gpu" => process.gpu.map(text::two_digits).unwrap_or_default(),
            "engine" => own(&process.gpu_engine),
            "gpu_dedicated" => process.gpu_dedicated.map(kilo).unwrap_or_default(),
            "gpu_shared" => process.gpu_shared.map(kilo).unwrap_or_default(),
            "shadow_stack" => choose(info.shadow_stack, ON).into(),
            _ => String::new(),
        };
        Cell { text, ..Default::default() }
    }

    /// The name of the process that has a connection. Without one, Windows itself holds it for a while.
    fn owner(&self, pid: u32) -> String {
        match self.proc(pid) {
            Some(_) if pid == 0 => "No process".into(),
            Some(process) => self.name(process),
            None if pid == 0 => "No process".into(),
            None => format!("Process {pid}"),
        }
    }

    fn owned<'a>(&'a self, pid: u32, options: &'a Options) -> impl Iterator<Item = &'a Connection> {
        self.connections.iter().filter(move |c| c.ends.pid == pid && self.passes(c, options))
    }

    fn owner_speed(&self, pid: u32, sent: bool, options: &Options) -> Option<f32> {
        self.owned(pid, options).filter_map(|c| if sent { c.sent } else { c.received }).reduce(|a, b| a + b)
    }

    fn passes(&self, connection: &Connection, options: &Options) -> bool {
        let protocol = match options.filter {
            Filter::All => true,
            Filter::Tcp => connection.ends.protocol == Protocol::Tcp,
            Filter::Udp => connection.ends.protocol == Protocol::Udp,
        };
        protocol && options.state.is_none_or(|state| connection.state == state)
    }

    pub fn connection_text(&self, connection: &Connection, column: &str) -> String {
        let ends = &connection.ends;
        match column {
            "name" => self.owner(ends.pid),
            "pid" => ends.pid.to_string(),
            "protocol" => match (ends.protocol, ends.local.is_ipv6()) {
                (Protocol::Tcp, false) => "TCP".into(),
                (Protocol::Tcp, true) => "TCPv6".into(),
                (Protocol::Udp, false) => "UDP".into(),
                (Protocol::Udp, true) => "UDPv6".into(),
            },
            "local" => ends.local.to_string(),
            "local_port" => ends.local_port.to_string(),
            "remote" => ends.remote.map(|(address, _)| address.to_string()).unwrap_or_default(),
            "remote_port" => ends.remote.map(|(_, port)| port.to_string()).unwrap_or_default(),
            "host" => {
                let known = ends.remote.and_then(|(address, _)| self.hosts.get(&address)?.as_deref());
                known.unwrap_or("").to_string()
            }
            "state" => state_name(connection.state).into(),
            "sent" => connection.sent.map(|speed| text::speed(speed.into())).unwrap_or_default(),
            "received" => connection.received.map(|speed| text::speed(speed.into())).unwrap_or_default(),
            _ => String::new(),
        }
    }

    fn connection_cell(&self, connection: &Connection, column: &str) -> Cell {
        let tone = match connection.fresh {
            Fresh::New => Tone::New,
            Fresh::Closed => Tone::Gone,
            Fresh::No => Tone::Normal,
        };
        Cell { text: self.connection_text(connection, column), tone, ..Default::default() }
    }

    fn value(&self, page: Page, item: &Item, column: &str, options: &Options) -> Value {
        let text = || Value::text(self.cell(page, item, column, options).text);
        match item {
            Item::Group(i) => {
                let group = &self.groups[*i];
                match column {
                    "name" => Value::Text(self.name(&self.procs[group.procs[0]])),
                    "pid" => Value::Number(self.procs[group.procs[0]].id.pid.into()),
                    "type" | "status" | "publisher" | "process" | "command" => text(),
                    _ => Self::sums_value(&group.sums, column),
                }
            }
            Item::Proc(i) => {
                let process = &self.procs[*i];
                match column {
                    "cpu" | "disk" | "network" | "gpu" => Self::sums_value(&Sums::of([process]), column),
                    "pid" => Value::Number(process.id.pid.into()),
                    "session" => Value::Number(process.session.into()),
                    "job" => Value::number(process.job.filter(|&job| job != 0)),
                    "cycle" => Value::number(process.cycle),
                    "time" => Value::Number(process.cpu_time as f64),
                    "set" => Value::Number(process.set as f64),
                    "peak" => Value::Number(process.peak_set as f64),
                    "set_change" => Value::number(process.set_change.map(|change| change as f64)),
                    "active" => Value::Number(if process.suspended { 0.0 } else { process.private_set as f64 }),
                    "memory" => Value::Number(process.private_set as f64),
                    "shared" => Value::Number(process.set.saturating_sub(process.private_set) as f64),
                    "commit" => Value::Number(process.commit as f64),
                    "paged" => Value::Number(process.paged as f64),
                    "nonpaged" => Value::Number(process.nonpaged as f64),
                    "faults" => Value::Number(process.faults.into()),
                    "faults_change" => Value::number(process.faults_change),
                    "priority" => Value::Number(process.priority.into()),
                    "handles" => Value::Number(process.handles.into()),
                    "threads" => Value::Number(process.threads.into()),
                    "user_objects" => Value::number(process.user_objects),
                    "gdi_objects" => Value::number(process.gdi_objects),
                    "reads" => Value::Number(process.io[0] as f64),
                    "writes" => Value::Number(process.io[1] as f64),
                    "others" => Value::Number(process.io[2] as f64),
                    "read_bytes" => Value::Number(process.io[3] as f64),
                    "write_bytes" => Value::Number(process.io[4] as f64),
                    "other_bytes" => Value::Number(process.io[5] as f64),
                    "gpu_dedicated" => Value::number(process.gpu_dedicated.map(|bytes| bytes as f64)),
                    "gpu_shared" => Value::number(process.gpu_shared.map(|bytes| bytes as f64)),
                    _ => text(),
                }
            }
            Item::Service(i) => match column {
                "pid" => Value::number(Some(self.services[*i].pid).filter(|&pid| pid != 0)),
                _ => text(),
            },
            Item::Session(i) => match column {
                "name" | "session" | "client" | "status" => text(),
                "id" => Value::Number(self.sessions[*i].id.into()),
                _ => Self::sums_value(&self.session_sums(&self.sessions[*i]), column),
            },
            Item::Owner(pid) => match column {
                "name" => Value::Text(self.owner(*pid)),
                "pid" => Value::Number((*pid).into()),
                "sent" | "received" => Value::number(self.owner_speed(*pid, column == "sent", options)),
                _ => Value::None,
            },
            Item::Connection(i) => {
                let connection = &self.connections[*i];
                let ends = &connection.ends;
                // Addresses in the order of their numbers: 10.0.0.9 before 10.0.0.10.
                let address = |address: IpAddr| {
                    let bits = match address {
                        IpAddr::V4(four) => u128::from(four.to_bits()),
                        IpAddr::V6(six) => six.to_bits(),
                    };
                    Value::Text(format!("{}{bits:032x}", u8::from(address.is_ipv6())))
                };
                match column {
                    "pid" => Value::Number(ends.pid.into()),
                    "local" => address(ends.local),
                    "local_port" => Value::Number(ends.local_port.into()),
                    "remote" => ends.remote.map_or(Value::None, |(remote, _)| address(remote)),
                    "remote_port" => Value::number(ends.remote.map(|(_, port)| port)),
                    "sent" => Value::number(connection.sent),
                    "received" => Value::number(connection.received),
                    _ => Value::text(self.connection_text(connection, column)),
                }
            }
            Item::Startup(i) => {
                let item = &self.startup[*i];
                match column {
                    "disk" => Value::number(item.cost.map(|cost| cost.disk as f64)),
                    "cpu" => Value::number(item.cost.map(|cost| cost.cpu as f64)),
                    "impact" => match (item.cost, item.enabled) {
                        (Some(cost), true) => Value::Number(match cost.impact() {
                            "High" => 0.0,
                            "Medium" => 1.0,
                            _ => 2.0,
                        }),
                        (None, true) => Value::Number(3.0),
                        _ => Value::Number(4.0),
                    },
                    _ => text(),
                }
            }
            Item::History(i) => {
                let usage = &self.history[*i];
                match column {
                    "cpu" => Value::number(usage.cpu.map(|cpu| cpu as f64)),
                    "network" => Value::Number((usage.received + usage.sent) as f64),
                    "received" => Value::Number(usage.received as f64),
                    "sent" => Value::Number(usage.sent as f64),
                    _ => text(),
                }
            }
            Item::Title(..) | Item::Window(_) => text(),
        }
    }

    /// Whether a row has the text that somebody searches for.
    fn found(&self, page: Page, item: &Item, search: &str) -> bool {
        if search.is_empty() {
            return true;
        }
        let process = |process: &Proc| {
            text::contains(&self.name(process), search)
                || text::contains(&process.name, search)
                || process.id.pid.to_string().contains(search)
                || self.file(process).and_then(|f| f.publisher.as_deref()).is_some_and(|p| text::contains(p, search))
        };
        match item {
            Item::Group(i) => {
                let group = &self.groups[*i];
                group.procs.iter().any(|&i| process(&self.procs[i]))
                    || group.windows.iter().any(|&w| text::contains(&self.windows[w].title, search))
                    || group.services.iter().any(|&s| text::contains(&self.services[s].name, search))
            }
            Item::Proc(i) => {
                let one = &self.procs[*i];
                process(one)
                    || page == Page::Details && one.info.user.as_deref().is_some_and(|u| text::contains(u, search))
            }
            Item::Connection(i) => {
                let connection = &self.connections[*i];
                let ends = &connection.ends;
                let shown = ["name", "pid", "protocol", "host", "state"];
                shown.iter().any(|column| text::contains(&self.connection_text(connection, column), search))
                    || text::contains(&with_port(ends.local, ends.local_port), search)
                    || ends.remote.is_some_and(|(address, port)| text::contains(&with_port(address, port), search))
                    || self.proc(ends.pid).is_some_and(|process| text::contains(&process.name, search))
            }
            Item::Service(i) => {
                let service = &self.services[*i];
                text::contains(&service.name, search)
                    || text::contains(&service.title, search)
                    || (service.pid != 0 && service.pid.to_string().contains(search))
                    || service.group.as_deref().is_some_and(|group| text::contains(group, search))
            }
            Item::Startup(_) => ["name", "publisher", "command"]
                .iter()
                .any(|column| text::contains(&self.cell(page, item, column, &Options::default()).text, search)),
            Item::History(i) => {
                text::contains(&self.usage_name(&self.history[*i]), search)
                    || text::contains(&self.history[*i].source, search)
            }
            _ => true,
        }
    }

    /// One row as text, with tabs between the cells.
    pub fn copy(&self, page: Page, item: &Item, look: &Look, columns: &[Column], options: &Options) -> String {
        let cells: Vec<String> =
            look.visible().map(|column| self.cell(page, item, columns[column].id, options).text).collect();
        cells.join("\t")
    }
}

/// Under which name the icon and the publisher of a startup program are known.
pub fn startup_file(item: &StartupItem) -> Option<Text> {
    item.app.clone().or_else(|| item.path.clone())
}

fn place_name(place: StartupPlace) -> &'static str {
    match place {
        StartupPlace::Registry { .. } => "Registry",
        StartupPlace::Folder { .. } => "Folder",
        StartupPlace::Package => "App",
    }
}

struct Rows<'a> {
    data: &'a Data,
    page: Page,
    look: &'a Look,
    options: &'a Options,
    turned: &'a HashSet<Key>,
    items: Vec<Item>,
    lines: Vec<Line>,
}

impl Rows<'_> {
    fn add(&mut self, item: Item, depth: u8, open: Option<bool>) {
        let title = matches!(item, Item::Title(..));
        self.lines.push(Line { key: self.data.key(&item), item: self.items.len(), depth, open, title });
        self.items.push(item);
    }

    fn sort(&self, items: &mut Vec<Item>) {
        let column = columns(self.page).0[self.look.sort].id;
        let mut keyed: Vec<(Value, Value, Item)> = std::mem::take(items)
            .into_iter()
            .map(|item| {
                let value = self.data.value(self.page, &item, column, self.options);
                // Equal rows stay in the order of their names, whichever way the rest goes.
                let name = match column {
                    "name" => Value::None,
                    _ => self.data.value(self.page, &item, "name", self.options),
                };
                (value, name, item)
            })
            .collect();
        keyed.sort_by(|a, b| order(&a.0, &b.0, self.look.descending).then_with(|| order(&a.1, &b.1, false)));
        items.extend(keyed.into_iter().map(|(_, _, item)| item));
    }

    fn search(&self, items: &mut Vec<Item>) {
        items.retain(|item| self.data.found(self.page, item, &self.options.search));
    }

    fn flat(&mut self, mut items: Vec<Item>) {
        self.search(&mut items);
        self.sort(&mut items);
        for item in items {
            self.add(item, 0, None);
        }
    }

    /// Apps only, by name: the small view.
    fn apps(&mut self) {
        // Not itself, as in the original: its window is what one looks at.
        let own = |i: usize| self.data.groups[i].procs.iter().any(|&p| self.data.procs[p].id.pid == std::process::id());
        let apps = |&i: &usize| self.data.groups[i].kind == Kind::App && !own(i);
        let mut items: Vec<Item> = (0..self.data.groups.len()).filter(apps).map(Item::Group).collect();
        let name = |item: &Item| self.data.process_of(item).map(|process| self.data.name(process)).unwrap_or_default();
        items.sort_by_cached_key(|item| name(item).to_lowercase());
        for item in items {
            self.add(item, 0, None);
        }
    }

    fn processes(&mut self) {
        let mut items: Vec<Item> = (0..self.data.groups.len()).map(Item::Group).collect();
        self.search(&mut items);
        self.sort(&mut items);
        if !self.options.by_type {
            for item in items {
                self.group(item, 0);
            }
            return;
        }
        for kind in Kind::ALL {
            let of = |item: &Item| matches!(item, Item::Group(i) if self.data.groups[*i].kind == kind);
            let list: Vec<Item> = items.iter().filter(|item| of(item)).cloned().collect();
            if list.is_empty() {
                continue;
            }
            let title = Item::Title(kind, list.len());
            let open = !self.turned.contains(&self.data.key(&title));
            self.add(title, 0, Some(open));
            for item in list.into_iter().filter(|_| open) {
                self.group(item, 0);
            }
        }
    }

    fn group(&mut self, item: Item, depth: u8) {
        let Item::Group(i) = item else { return };
        let group = &self.data.groups[i];
        let more = group.procs.len() > 1 || !group.windows.is_empty() || !group.services.is_empty();
        let open = more.then(|| self.turned.contains(&self.data.key(&item)));
        self.add(item, depth, open);
        if open != Some(true) {
            return;
        }
        if group.procs.len() > 1 {
            let mut procs: Vec<Item> = group.procs.iter().map(|&process| Item::Proc(process)).collect();
            self.sort(&mut procs);
            for process in procs {
                self.add(process, depth + 1, None);
            }
        }
        for &window in &group.windows {
            self.add(Item::Window(window), depth + 1, None);
        }
        for &service in &group.services {
            self.add(Item::Service(service), depth + 1, None);
        }
    }

    fn users(&mut self) {
        let mut sessions: Vec<Item> = (0..self.data.sessions.len()).map(Item::Session).collect();
        self.sort(&mut sessions);
        for item in sessions {
            let Item::Session(i) = item else { continue };
            let session = &self.data.sessions[i];
            let mut procs: Vec<Item> = self.data.session_procs(session).map(Item::Proc).collect();
            self.search(&mut procs);
            let searched = !self.options.search.is_empty();
            if searched && procs.is_empty() && !text::contains(&session.user, &self.options.search) {
                continue;
            }
            let open = self.turned.contains(&self.data.key(&item)) || searched;
            self.add(item, 0, Some(open));
            if open {
                self.sort(&mut procs);
                for process in procs {
                    self.add(process, 1, None);
                }
            }
        }
    }

    fn connections(&mut self) {
        let all = 0..self.data.connections.len();
        let mut items: Vec<Item> =
            all.filter(|&i| self.data.passes(&self.data.connections[i], self.options)).map(Item::Connection).collect();
        self.search(&mut items);
        self.sort(&mut items);
        if !self.options.by_process {
            for item in items {
                self.add(item, 0, None);
            }
            return;
        }
        let mut lists: HashMap<u32, Vec<Item>> = HashMap::new();
        let mut owners = Vec::new();
        for item in items {
            let Item::Connection(i) = item else { continue };
            let pid = self.data.connections[i].ends.pid;
            lists
                .entry(pid)
                .or_insert_with(|| {
                    owners.push(Item::Owner(pid));
                    Vec::new()
                })
                .push(item);
        }
        self.sort(&mut owners);
        for owner in owners {
            let Item::Owner(pid) = owner else { continue };
            let open = !self.turned.contains(&self.data.key(&owner));
            self.add(owner, 0, Some(open));
            for item in lists.remove(&pid).unwrap_or_default().into_iter().filter(|_| open) {
                self.add(item, 1, None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: u32, name: &str, cpu: f32) -> Proc {
        Proc {
            id: ProcId { pid, created: 1 },
            name: name.into(),
            cpu: Some(cpu),
            private_set: 1 << 20,
            ..Default::default()
        }
    }

    fn window(pid: u32, title: &str) -> AppWindow {
        AppWindow { handle: pid as isize, pid, title: title.into(), hung: false }
    }

    fn data() -> Data {
        let mut data = Data { memory_total: 1 << 30, ..Default::default() };
        let mut second = process(11, "fox.exe", 3.0);
        second.parent = 10;
        let procs = vec![
            process(10, "fox.exe", 1.0),
            second,
            process(20, "bear.exe", 2.0),
            process(4, "System", 0.0),
            process(30, "ape.exe", 50.0),
        ];
        data.set_processes(Arc::new(procs), Arc::new(vec![window(10, "A page"), window(20, "Honey")]), false);
        data
    }

    fn names(data: &Data, page: Page, look: &Look, options: &Options, turned: &HashSet<Key>) -> Vec<String> {
        let (items, lines) = data.rows(page, look, options, turned);
        lines.iter().map(|line| data.cell(page, &items[line.item], "name", options).text).collect()
    }

    fn look(page: Page, sort: &str, down: bool) -> Look {
        Look::new(columns(page).0, sort, down)
    }

    #[test]
    fn every_column_has_an_id_of_its_own() {
        for page in Page::TABS {
            let ids: HashSet<&str> = columns(page).0.iter().map(|column| column.id).collect();
            assert_eq!(ids.len(), columns(page).0.len());
        }
    }

    #[test]
    fn processes_by_type_and_open_groups() {
        let data = data();
        let mut options = Options { by_type: true, ..Default::default() };
        let by_name = look(Page::Processes, "name", false);
        let mut turned = HashSet::new();
        let all = [
            "Apps (2)",
            "bear.exe",
            "fox.exe (2)",
            "Background processes (1)",
            "ape.exe",
            "Windows processes (1)",
            "System",
        ];
        assert_eq!(names(&data, Page::Processes, &by_name, &options, &turned), all);
        let (items, lines) = data.rows(Page::Processes, &by_name, &options, &turned);
        assert_eq!(items[lines[2].item], Item::Group(0));
        turned.insert(lines[2].key);
        let open = names(&data, Page::Processes, &by_name, &options, &turned);
        assert_eq!(open[2..6], ["fox.exe (2)", "fox.exe", "fox.exe", "A page"]);
        options.by_type = false;
        let by_cpu = look(Page::Processes, "cpu", true);
        assert_eq!(
            names(&data, Page::Processes, &by_cpu, &options, &HashSet::new()),
            ["ape.exe", "fox.exe (2)", "bear.exe", "System"]
        );
        options.search = "hon".into();
        assert_eq!(names(&data, Page::Processes, &by_cpu, &options, &HashSet::new()), ["bear.exe"]);
        options.fewer = true;
        assert_eq!(names(&data, Page::Processes, &by_cpu, &options, &HashSet::new()), ["bear.exe", "fox.exe"]);
    }

    #[test]
    fn unknown_values_are_last_both_ways() {
        let mut data = data();
        let mut procs = data.procs.to_vec();
        procs[0].cpu = None;
        data.set_processes(Arc::new(procs), Arc::default(), false);
        for down in [false, true] {
            let (items, _) =
                data.rows(Page::Details, &look(Page::Details, "cpu", down), &Options::default(), &HashSet::new());
            assert_eq!(items.last(), Some(&Item::Proc(0)));
        }
        assert_eq!(data.cell(Page::Details, &Item::Proc(0), "cpu", &Options::default()).text, "");
    }

    #[test]
    fn connections_are_filtered_grouped_and_sorted_by_number() {
        let mut data = data();
        let connection = |pid, protocol, remote: Option<&str>, state, sent| Connection {
            ends: Ends {
                protocol,
                local: "10.0.0.1".parse().unwrap(),
                local_port: 5000 + pid as u16,
                remote: remote.map(|remote| (remote.parse().unwrap(), 443)),
                pid,
            },
            state,
            fresh: Fresh::No,
            sent,
            received: None,
        };
        data.connections = vec![
            connection(10, Protocol::Tcp, Some("10.0.0.10"), 5, Some(10.0)),
            connection(10, Protocol::Tcp, Some("10.0.0.9"), 5, Some(20.0)),
            connection(20, Protocol::Udp, None, 0, None),
        ];
        let mut options = Options::default();
        let by_remote = look(Page::Network, "remote", false);
        let (items, _) = data.rows(Page::Network, &by_remote, &options, &HashSet::new());
        assert_eq!(items, [Item::Connection(1), Item::Connection(0), Item::Connection(2)]);
        options.by_process = true;
        let by_sent = look(Page::Network, "sent", true);
        let (items, lines) = data.rows(Page::Network, &by_sent, &options, &HashSet::new());
        assert_eq!(items[0], Item::Owner(10));
        assert_eq!(data.cell(Page::Network, &items[0], "sent", &options).text, "30 B/s");
        assert_eq!(lines.iter().map(|line| line.depth).collect::<Vec<_>>(), [0, 1, 1, 0, 1]);
        options = Options { filter: Filter::Udp, ..Default::default() };
        assert_eq!(data.rows(Page::Network, &by_sent, &options, &HashSet::new()).0, [Item::Connection(2)]);
        options = Options { search: ".9:443".into(), ..Default::default() };
        assert_eq!(data.rows(Page::Network, &by_sent, &options, &HashSet::new()).0, [Item::Connection(1)]);
    }

    #[test]
    fn users_have_their_processes() {
        let mut data = data();
        data.sessions =
            vec![Session { id: 0, user: "ann".into(), domain: "PC".into(), active: true, ..Default::default() }];
        let mut options = Options { full_names: true, ..Default::default() };
        let look = look(Page::Users, "name", false);
        assert_eq!(names(&data, Page::Users, &look, &options, &HashSet::new()), ["PC\\ann (5)"]);
        options.search = "ape".into();
        assert_eq!(names(&data, Page::Users, &look, &options, &HashSet::new()), ["PC\\ann (5)", "ape.exe"]);
    }
}
