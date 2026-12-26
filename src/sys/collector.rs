//! The thread that looks at the computer again and again, and only at what the window needs right now.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use super::costs;
use super::counters::{GpuProcesses, GpuUse, MemoryLists, ProcessorSpeed};
use super::cpu::Processors;
use super::disks::Disks;
use super::files::Loader;
use super::gpu::Gpus;
use super::net::{Adapters, Tables};
use super::procs::{Depth, Extra, Procs};
use super::services::Services;
use super::trace::NetTrace;
use crate::connections::{Tracker, Traffic};
use crate::model::*;
use crate::rates::Rates;
use crate::settings::Page;

/// Which part of the page Performance is open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Focus {
    #[default]
    Other,
    Cpu,
    Memory,
    Gpu,
}

/// What the window needs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Want {
    pub page: Page,
    /// Minimized or hidden: only the totals go on, so that the graphs have their last minute.
    pub visible: bool,
    /// The small view needs apps only.
    pub fewer: bool,
    /// `None`: paused.
    pub interval: Option<Duration>,
    pub focus: Focus,
    pub depth: Depth,
    pub extra: Extra,
    /// Columns about graphics processors or networks are shown.
    pub gpu: bool,
    pub network: bool,
    pub cycles: bool,
}

impl Want {
    #[cfg_attr(feature = "demo", allow(dead_code))]
    fn processes(&self) -> bool {
        self.visible
            && matches!(self.page, Page::Processes | Page::Network | Page::Users | Page::Details | Page::Startup)
            || self.visible && self.fewer
    }
}

/// The processes of one moment, with what belongs to them.
#[derive(Clone, Default)]
pub struct Moment {
    pub procs: Arc<Vec<Proc>>,
    pub windows: Arc<Vec<AppWindow>>,
    /// Whether the speeds of networks can be known.
    pub network: bool,
    /// How busy the busiest engine of the graphics cards is, if the processes were asked for that.
    pub gpu: Option<f32>,
}

pub enum Update {
    Totals(Box<Totals>),
    Facts(Box<Facts>),
    Processes(Moment),
    Services(Arc<Vec<Service>>),
    Connections(Vec<Connection>),
    Sessions(Vec<Session>),
    File(Text, FileInfo),
    Host(IpAddr, Option<Text>),
    Startup(Vec<StartupItem>, Option<u32>),
    /// The apps, or what went wrong. `true`: with processor times.
    History(Result<Vec<Usage>, String>, bool),
    /// Something that a person started has ended.
    Done(Done),
}

/// What to do in the window when some work is done.
pub enum Done {
    /// Nothing to say.
    Quiet,
    Say {
        title: String,
        text: String,
    },
    /// This needs administrator rights.
    Denied {
        what: String,
    },
    Dump(std::path::PathBuf),
    Chains(String, Vec<Vec<String>>),
}

struct State {
    want: Want,
    /// Counts up when something should be looked at now.
    again: u64,
    forget: Vec<u32>,
    stop: bool,
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    out: Mutex<Vec<Update>>,
    /// The looking has ended, and with it the network events that Windows would go on collecting.
    ended: AtomicBool,
    /// During an ordinary look: the window hears about everything at once afterwards, and draws only once.
    quiet: AtomicBool,
    wake: Box<dyn Fn() + Send + Sync>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn send(&self, update: Update) {
        {
            let mut out = lock(&self.out);
            // If the window is late, only the newest moment matters.
            let same = std::mem::discriminant(&update);
            if !matches!(update, Update::File(..) | Update::Host(..) | Update::Done(_) | Update::Totals(_)) {
                out.retain(|old| std::mem::discriminant(old) != same);
            }
            out.push(update);
        }
        if !self.quiet.load(Ordering::SeqCst) {
            (self.wake)();
        }
    }
}

#[derive(Clone)]
pub struct Collector {
    shared: Arc<Shared>,
    files: Arc<Mutex<Loader>>,
    hosts: Arc<Mutex<Hosts>>,
}

struct Hosts {
    queue: Sender<IpAddr>,
    waiting: Arc<Mutex<Receiver<IpAddr>>>,
    asked: HashSet<IpAddr>,
    running: bool,
}

impl Collector {
    /// Starts looking. `wake` is called from other threads when there is something to `take`.
    pub fn start(want: Want, icon_size: u32, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let state = State { want, again: 0, forget: Vec::new(), stop: false };
        let shared = Arc::new(Shared {
            state: Mutex::new(state),
            changed: Condvar::new(),
            out: Mutex::default(),
            ended: AtomicBool::new(false),
            quiet: AtomicBool::new(false),
            wake: Box::new(wake),
        });
        let to = shared.clone();
        let loader = Loader::new(icon_size, move |file, info| to.send(Update::File(file, info)));
        let files = Arc::new(Mutex::new(loader));
        let (queue, waiting) = channel();
        let waiting = Arc::new(Mutex::new(waiting));
        let hosts = Hosts { queue, waiting, asked: HashSet::new(), running: false };
        let collector = Self { shared, files, hosts: Arc::new(Mutex::new(hosts)) };
        let own = collector.clone();
        let work = move || {
            run(&own);
            own.shared.ended.store(true, Ordering::Release);
        };
        let _ = std::thread::Builder::new().name("collector".into()).spawn(work);
        collector
    }

    pub fn want(&self, want: Want) {
        let mut state = lock(&self.shared.state);
        if state.want != want {
            state.want = want;
            state.again += 1;
            self.shared.changed.notify_all();
        }
    }

    /// Looks again now.
    pub fn refresh(&self) {
        lock(&self.shared.state).again += 1;
        self.shared.changed.notify_all();
    }

    /// Asks again about a process whose rights were changed.
    pub fn forget(&self, pid: u32) {
        lock(&self.shared.state).forget.push(pid);
        self.refresh();
    }

    /// Ends the looking, and waits for that, but not for long.
    pub fn stop(&self) {
        lock(&self.shared.state).stop = true;
        self.shared.changed.notify_all();
        let until = Instant::now() + Duration::from_secs(2);
        while !self.shared.ended.load(Ordering::Acquire) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    pub fn take(&self) -> Vec<Update> {
        std::mem::take(&mut *lock(&self.shared.out))
    }

    /// Finds name and icon of a program or an app.
    pub fn file(&self, file: &Text) {
        lock(&self.files).want(file);
    }

    /// Finds the host name of an address.
    pub fn host(&self, address: IpAddr) {
        let mut hosts = lock(&self.hosts);
        if !hosts.asked.insert(address) {
            return;
        }
        if !std::mem::replace(&mut hosts.running, true) {
            for _ in 0..4 {
                let (waiting, shared) = (hosts.waiting.clone(), self.shared.clone());
                let work = move || {
                    loop {
                        let next = lock(&waiting).recv();
                        let Ok(address) = next else { return };
                        shared.send(Update::Host(address, super::net::host_name(address).map(Into::into)));
                    }
                };
                let _ = std::thread::Builder::new().name("host names".into()).spawn(work);
            }
        }
        let _ = hosts.queue.send(address);
    }

    /// Does something slow without holding up the window.
    pub fn run(&self, work: impl FnOnce() -> Update + Send + 'static) {
        let shared = self.shared.clone();
        let _ = std::thread::Builder::new().name("work".into()).spawn(move || {
            use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
            let ready = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
            let update = work();
            if ready {
                unsafe { CoUninitialize() };
            }
            shared.send(update);
        });
    }
}

/// Between the first two looks, so that speeds are there soon.
const FIRST: Duration = Duration::from_millis(300);

fn run(collector: &Collector) {
    let shared = &collector.shared;
    #[cfg(not(feature = "demo"))]
    let mut eyes = Eyes::default();
    #[cfg(feature = "demo")]
    let mut eyes = crate::demo::Demo::default();
    let mut last = None;
    loop {
        let started = Instant::now();
        let (want, forget, seen) = {
            let mut state = lock(&shared.state);
            if state.stop {
                return;
            }
            let forget = std::mem::take(&mut state.forget);
            (state.want, forget, state.again)
        };
        // Whoever has just opened a page gets every part of it as soon as it is there.
        let ordinary = last.replace(seen) == Some(seen);
        shared.quiet.store(ordinary, Ordering::SeqCst);
        let soon = eyes.look(&want, &forget, collector);
        if ordinary {
            shared.quiet.store(false, Ordering::SeqCst);
            (shared.wake)();
        }
        let pause = match (want.interval, soon) {
            (_, true) => Some(FIRST),
            (Some(interval), false) => Some(interval),
            (None, false) => None,
        };
        let mut state = lock(&shared.state);
        while state.again == seen && !state.stop {
            let Some(pause) = pause else {
                state = shared.changed.wait(state).unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            let Some(left) = pause.checked_sub(started.elapsed()).filter(|left| !left.is_zero()) else { break };
            state = shared.changed.wait_timeout(state, left).unwrap_or_else(PoisonError::into_inner).0;
        }
    }
}

impl Collector {
    pub(crate) fn send(&self, update: Update) {
        self.shared.send(update);
    }
}

/// Everything that remembers the last look.
#[derive(Default)]
#[cfg_attr(feature = "demo", allow(dead_code))]
struct Eyes {
    procs: Procs,
    rates: Rates,
    processors: Processors,
    disks: Disks,
    adapters: Adapters,
    gpus: Gpus,
    tables: Tables,
    tracker: Tracker,
    services: Services,
    service_list: Arc<Vec<Service>>,
    services_at: Option<u64>,
    speed: Option<ProcessorSpeed>,
    lists: Option<MemoryLists>,
    gpu_use: Option<GpuProcesses>,
    trace: Option<NetTrace>,
    /// When the network events were last taken, and what they said.
    traffic_at: Option<Instant>,
    traffic: Option<(Traffic, f64)>,
    facts: Option<Facts>,
    totals_at: Option<u64>,
    /// The same for disks and networks, and for graphics cards.
    rest_at: Option<u64>,
    gpus_at: Option<u64>,
    procs_at: Option<u64>,
    connections_shown: bool,
}

/// Looks closer together than this do not give useful speeds.
#[cfg_attr(feature = "demo", allow(dead_code))]
const TOO_SOON: u64 = 250;

/// How often disks, networks and graphics cards are looked at while nobody sees them, so that the graphs have a past.
#[cfg_attr(feature = "demo", allow(dead_code))]
const UNSEEN: u64 = 3_900;

#[cfg_attr(feature = "demo", allow(dead_code))]
impl Eyes {
    /// One look. Answers whether another one should follow soon, because the speeds are not known yet.
    fn look(&mut self, want: &Want, forget: &[u32], to: &Collector) -> bool {
        let now = super::now();
        for &pid in forget {
            self.procs.forget(pid);
        }
        let limit = want.interval.map_or(8_000, |interval| interval.as_millis() as u64 * 2 + 1_000);
        let mut again = false;

        costs::seen(want.visible);
        costs::part("network events", || self.network(want));
        if want.processes() {
            // After a while on another page, an average since then would be no speed of now.
            if self.procs_at.is_some_and(|at| now.saturating_sub(at) > limit) {
                self.rates.reset();
            }
            again |= self.procs_at.is_none_or(|at| now.saturating_sub(at) > limit);
            self.procs_at = Some(now);
            costs::part("processes", || self.processes(want, to));
        } else if want.visible && want.page == Page::Services {
            self.services(to, now, true);
        }
        if want.visible && want.page == Page::Network && !want.fewer {
            costs::part("connections", || self.connections(now, to));
        } else {
            // Next time, everything would look new.
            if std::mem::take(&mut self.connections_shown) {
                self.tracker = Tracker::default();
            }
        }
        if want.visible && want.page == Page::Users {
            to.send(Update::Sessions(super::users::sessions()));
        }
        again |= self.totals(want, now, to);

        // Slow to begin with, so the list is on the screen first.
        if want.visible && want.gpu && self.gpu_use.is_none() && self.procs_at.is_some() {
            self.gpu_use = Some(GpuProcesses::new());
            self.gpu_use(want);
        }
        again
    }

    fn gpu_use(&mut self, want: &Want) -> Option<(HashMap<u32, GpuUse>, f32)> {
        if !want.gpu {
            return None;
        }
        self.gpu_use.as_mut()?.read(&self.gpus.numbers())
    }

    fn network(&mut self, want: &Want) {
        if !(want.visible && want.network && super::elevated()) {
            self.trace = None;
            self.traffic = None;
            self.traffic_at = None;
            return;
        }
        if self.trace.is_none() {
            self.trace = NetTrace::start();
            self.traffic_at = Some(Instant::now());
            return;
        }
        let soon = self.traffic_at.is_some_and(|at| at.elapsed() < Duration::from_millis(TOO_SOON));
        if let (Some(trace), false) = (&self.trace, soon) {
            let traffic = trace.take();
            let at = self.traffic_at.replace(Instant::now());
            let seconds = at.map_or(1.0, |at| at.elapsed().as_secs_f64()).max(0.05);
            self.traffic = Some((traffic, seconds));
        }
    }

    fn processes(&mut self, want: &Want, to: &Collector) {
        let time = super::file_time();
        let (mut procs, mut disk) = self.procs.list(want.depth, want.extra);
        self.processors.look();
        procs.push(Proc {
            id: ProcId { pid: INTERRUPTS, created: 0 },
            name: "System interrupts".into(),
            cpu_time: self.processors.interrupts,
            threads: 0,
            ..Default::default()
        });
        disk.push(None);
        let count = self.processors.count();
        let idle = if want.cycles { super::cpu::idle_cycles(count) } else { None };
        self.rates.update(&mut procs, &disk, time, count, idle);

        if let Some((traffic, seconds)) = &self.traffic {
            for process in &mut procs {
                let bytes = traffic.processes.get(&process.id.pid).map_or(0, |bytes| bytes[0] + bytes[1]);
                process.network = Some((bytes as f64 / seconds) as f32);
            }
        }
        let gpu = self.gpu_use(want);
        if let Some((uses, _)) = &gpu {
            for process in &mut procs {
                let used = uses.get(&process.id.pid);
                process.gpu = Some(used.map_or(0.0, |used| used.load));
                process.gpu_engine = used.and_then(|used| used.engine.clone());
                process.gpu_dedicated = Some(used.map_or(0, |used| used.dedicated));
                process.gpu_shared = Some(used.map_or(0, |used| used.shared));
            }
        }
        let gpu = gpu.map(|(_, busiest)| busiest);
        // The services change seldom. A new service host is the sign.
        let hosts: HashSet<u32> = self.service_list.iter().map(|service| service.pid).collect();
        let host =
            |process: &Proc| process.name.eq_ignore_ascii_case("svchost.exe") && !hosts.contains(&process.id.pid);
        let new_host = procs.iter().any(host);
        self.services(to, super::now(), new_host);

        {
            let mut files = lock(&to.files);
            for file in procs.iter().filter_map(|process| process.info.file.as_ref()) {
                files.want(file);
            }
        }
        let windows = Arc::new(super::procs::windows());
        to.send(Update::Processes(Moment { procs: Arc::new(procs), windows, network: self.trace.is_some(), gpu }));
    }

    fn services(&mut self, to: &Collector, now: u64, needed: bool) {
        let old = self.services_at.is_none_or(|at| now.saturating_sub(at) > 10_000);
        if !needed && !old {
            return;
        }
        self.services_at = Some(now);
        let list = self.services.list();
        // Also sent when nothing changed: a page may be waiting for its first list.
        if *self.service_list != list {
            self.service_list = Arc::new(list);
        }
        to.send(Update::Services(self.service_list.clone()));
    }

    fn connections(&mut self, now: u64, to: &Collector) {
        self.connections_shown = true;
        let list = self.tables.read();
        let speeds = self.trace.is_some().then(|| match &self.traffic {
            Some((traffic, seconds)) => {
                let per_second = |bytes: u64| (bytes as f64 / seconds) as f32;
                traffic.assign(&list).into_iter().map(|(ends, bytes)| (ends, bytes.map(per_second))).collect()
            }
            None => HashMap::new(),
        });
        to.send(Update::Connections(self.tracker.update(now, &list, speeds.as_ref())));
    }

    /// Answers whether speeds are still missing.
    fn totals(&mut self, want: &Want, now: u64, to: &Collector) -> bool {
        let first = self.totals_at.is_none();
        let soon = self.totals_at.is_some_and(|at| now.saturating_sub(at) < TOO_SOON);
        let performance = want.visible && want.page == Page::Performance && !want.fewer;
        let network = want.visible && want.page == Page::Network;
        if performance && self.facts.is_none() {
            let facts = Facts { cpu: super::cpu::facts(), memory: super::cpu::memory_facts() };
            to.send(Update::Facts(Box::new(facts.clone())));
            self.facts = Some(facts);
        }
        if soon && !performance {
            return false;
        }
        if !soon {
            self.totals_at = Some(now);
        }
        let mut totals = Totals { at: now, ..Default::default() };
        costs::part("processors and memory", || {
            totals.cpu = self.processors.look();
            totals.memory = if performance { super::cpu::count(&mut totals.cpu) } else { super::cpu::memory() };
        });
        let seen = want.visible;
        if !seen && self.rest_at.is_some_and(|at| now.saturating_sub(at) < UNSEEN) {
            totals.quick = true;
            to.send(Update::Totals(Box::new(totals)));
            return false;
        }
        // Speeds from two looks that are too close would be wrong. Then the last ones stay.
        let soon = |last: Option<u64>| last.is_some_and(|at| now.saturating_sub(at) < TOO_SOON);
        let rest_soon = soon(self.rest_at);
        if !rest_soon {
            self.rest_at = Some(now);
        }
        totals.disks = costs::part("disks", || self.disks.look(now, rest_soon, seen));
        let wifi = performance || network;
        totals.adapters = costs::part("networks", || self.adapters.look(now, rest_soon, seen, wifi));
        // Loading the driver interface can wait until the window is there. The lists have their own numbers.
        let due = self.gpus_at.is_none_or(|at| now.saturating_sub(at) >= UNSEEN);
        totals.no_gpus = first || !(performance || due);
        if !totals.no_gpus {
            let gpus_soon = soon(self.gpus_at);
            if !gpus_soon {
                self.gpus_at = Some(now);
            }
            totals.gpus = self.gpus.look(now, gpus_soon, seen, performance);
        }
        let mut again = false;
        if performance && want.focus == Focus::Cpu {
            again = self.speed.is_none();
            let speed = self.speed.get_or_insert_with(ProcessorSpeed::new);
            let base = self.facts.as_ref().map_or(0, |facts| facts.cpu.base_mhz);
            totals.cpu.mhz = speed.percent().filter(|_| base > 0).map(|percent| f64::from(base) * percent / 100.0);
        } else {
            self.speed = None;
        }
        if performance && want.focus == Focus::Memory {
            totals.memory.lists = self.lists.get_or_insert_with(MemoryLists::new).read();
            let store = self.procs.raw().into_iter().find(|process| process.name == "Memory Compression");
            totals.memory.compressed = store.map(|store| store.set);
        } else {
            self.lists = None;
        }
        to.send(Update::Totals(Box::new(totals)));
        first || again
    }
}
