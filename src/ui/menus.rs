//! The menus, and what their entries do.

use task_manager::connections::with_port;
use task_manager::groups::{Kind, tree};
use task_manager::model::*;
use task_manager::pages::{Filter, Item, columns};
use task_manager::settings::{CpuView, Page, Settings, Speed};
use task_manager::sys::collector::{Done, Update};
use task_manager::sys::services::Order;
use task_manager::sys::startup::denied;
use task_manager::sys::{self, actions};
use task_manager::table::Look;
use windows::Win32::Foundation::{ERROR_CANCELLED, HWND, POINT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR};

use super::app::{App, HistoryState, Later};
use super::dialogs::Dialog;
use super::draw::Rect;
use super::parts::*;
use super::performance::{Summary, has_list};

pub struct Entry {
    text: String,
    command: Option<Command>,
    checked: bool,
    radio: bool,
    enabled: bool,
    below: Vec<Entry>,
}

fn entry(text: &str, command: Command) -> Entry {
    Entry { text: text.into(), command: Some(command), checked: false, radio: false, enabled: true, below: Vec::new() }
}
fn check(text: &str, on: bool, command: Command) -> Entry {
    Entry { checked: on, ..entry(text, command) }
}
fn choice(text: &str, on: bool, command: Command) -> Entry {
    Entry { checked: on, radio: true, ..entry(text, command) }
}
fn line() -> Entry {
    Entry { command: None, ..entry("", Command::Refresh) }
}
fn more(text: &str, below: Vec<Entry>) -> Entry {
    Entry { command: None, below, ..entry(text, Command::Refresh) }
}

impl Entry {
    fn when(self, enabled: bool) -> Self {
        Self { enabled, ..self }
    }
}

/// Shows a menu and waits for the answer. Nothing of the app may be in use here, because the window goes on.
pub fn show(window: HWND, entries: &[Entry], at: (i32, i32), right: bool) -> Option<Command> {
    fn build(entries: &[Entry], commands: &mut Vec<Command>) -> windows::core::Result<HMENU> {
        unsafe {
            let menu = CreatePopupMenu()?;
            for entry in entries {
                // An & would mark a letter for the keyboard.
                let text = HSTRING::from(entry.text.replace('&', "&&"));
                let text = PCWSTR(text.as_ptr());
                let state = if entry.enabled { MF_ENABLED } else { MF_GRAYED };
                if !entry.below.is_empty() {
                    let below = build(&entry.below, commands)?;
                    AppendMenuW(menu, MF_POPUP | state, below.0 as usize, text)?;
                } else if let Some(command) = &entry.command {
                    commands.push(command.clone());
                    let id = commands.len();
                    let checked = if entry.checked { MF_CHECKED } else { MF_UNCHECKED };
                    AppendMenuW(menu, MF_STRING | state | checked, id, text)?;
                    if entry.radio && entry.checked {
                        CheckMenuRadioItem(menu, id as u32, id as u32, id as u32, MF_BYCOMMAND.0)?;
                    }
                } else {
                    AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null())?;
                }
            }
            Ok(menu)
        }
    }
    let mut commands = Vec::new();
    let menu = build(entries, &mut commands).ok()?;
    let side = if right { TPM_RIGHTALIGN } else { TPM_LEFTALIGN };
    let flags = side | TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
    let chosen = unsafe { TrackPopupMenuEx(menu, flags.0, at.0, at.1, window, None) };
    let _ = unsafe { DestroyMenu(menu) };
    usize::try_from(chosen.0).ok()?.checked_sub(1).and_then(|i| commands.get(i).cloned())
}

/// For the icon in the notification area.
pub fn tray_entries(settings: &Settings) -> Vec<Entry> {
    let speeds = Speed::ALL.into_iter().map(|s| choice(s.title(), settings.speed == s, Command::Speed(s))).collect();
    vec![
        entry("Open Task Manager", Command::Show),
        line(),
        more("Update speed", speeds),
        check("Always on top", settings.topmost, Command::Toggle(Switch::Topmost)),
        check("Hide when minimized", settings.hide_minimized, Command::Toggle(Switch::HideMinimized)),
        line(),
        entry("Exit", Command::Exit),
    ]
}

/// What an action needs to know about a process.
#[derive(Clone, Debug)]
struct Target {
    pid: u32,
    created: u64,
    /// Windows to close politely first.
    windows: Vec<isize>,
}

impl App {
    fn screen(&self, x: f32, y: f32) -> (i32, i32) {
        let scale = self.scale();
        let mut point = POINT { x: (x * scale) as i32, y: (y * scale) as i32 };
        let _ = unsafe { ClientToScreen(self.window, &mut point) };
        (point.x, point.y)
    }

    fn menu(&mut self, entries: Vec<Entry>, at: Option<(f32, f32)>, right: bool) {
        let (x, y) = at.unwrap_or(self.mouse);
        let at = self.screen(x, y);
        self.later.push(Later::Menu(entries, at, right));
    }

    fn place_of(&self, act: &Act) -> Rect {
        self.areas.iter().find(|area| area.act == *act).map(|area| area.rect).unwrap_or_default()
    }

    /// A click on something, or Enter and Space.
    pub fn activate(&mut self, act: Act) {
        match act {
            Act::Tab(page) => self.open(page),
            Act::ClearSearch => self.clear_search(),
            Act::Do(command) => self.run(command),
            Act::Side(part) => self.run(Command::Part(part)),
            Act::Menu(menu) => {
                let place = self.place_of(&act);
                let entries = match menu {
                    Menu::More => self.more_menu(),
                    Menu::Adapter => {
                        let shown = self.performance.network;
                        let all = &self.performance.totals.adapters;
                        let entry = |a: &Adapter| {
                            let luid = a.facts.luid;
                            choice(&a.facts.name, shown == Some(luid), Command::Part(Part::Net(luid)))
                        };
                        all.iter().map(entry).collect()
                    }
                    Menu::State => {
                        let now = self.options.state;
                        let mut entries = vec![choice("Any state", now.is_none(), Command::State(None)), line()];
                        entries.extend(
                            (1..=12).map(|state| {
                                choice(state_name(state), now == Some(state), Command::State(Some(state)))
                            }),
                        );
                        entries
                    }
                    Menu::Speed => self.speeds(),
                    Menu::FirstPage => {
                        let now = self.settings.first_page;
                        let mut entries =
                            vec![choice("The one that was open last", now.is_none(), Command::FirstPage(None)), line()];
                        let pages = Page::TABS.into_iter();
                        entries.extend(pages.map(|p| choice(p.title(), now == Some(p), Command::FirstPage(Some(p)))));
                        entries
                    }
                    Menu::Engine(slot) => {
                        let Part::Gpu(luid) = self.performance.part else { return };
                        let gpu = self.performance.totals.gpus.iter().find(|gpu| gpu.facts.luid == luid);
                        let names = gpu.map(|gpu| gpu.facts.engines.clone()).unwrap_or_default();
                        let now = self.performance.engines[slot];
                        let entry = |(i, name): (usize, &String)| choice(name, now == i, Command::Engine(slot, i));
                        names.iter().enumerate().map(entry).collect()
                    }
                };
                let right = menu == Menu::More;
                let x = if right { place.right() } else { place.x };
                self.menu(entries, Some((x, place.bottom() + 2.0)), right);
            }
            Act::Ok | Act::Cancel | Act::Check(_) | Act::CheckAll | Act::Browse | Act::Field(_) => self.dialog_act(act),
            _ => {}
        }
        self.repaint();
    }

    fn speeds(&self) -> Vec<Entry> {
        let all = Speed::ALL.into_iter();
        all.map(|speed| choice(speed.title(), self.settings.speed == speed, Command::Speed(speed))).collect()
    }

    fn more_menu(&self) -> Vec<Entry> {
        let s = &self.settings;
        let mut entries = vec![entry("Run new task\u{2026}\tCtrl+N", Command::Run), line()];
        entries.push(entry("Refresh now\tF5", Command::Refresh));
        entries.push(more("Update speed", self.speeds()));
        entries.push(line());
        entries.push(check("Always on top", s.topmost, Command::Toggle(Switch::Topmost)));
        entries.push(check("Minimize on use", s.minimize_on_use, Command::Toggle(Switch::MinimizeOnUse)));
        entries.push(check("Hide when minimized", s.hide_minimized, Command::Toggle(Switch::HideMinimized)));
        entries.push(line());
        if self.page == Page::Processes {
            entries.push(entry("Expand all", Command::OpenAll(true)));
            entries.push(entry("Collapse all", Command::OpenAll(false)));
            entries.push(check("Group by type", s.by_type, Command::Toggle(Switch::ByType)));
            entries.push(self.percents());
            entries.push(check("Show \u{201c}Suspended\u{201d}", s.suspended, Command::Toggle(Switch::Suspended)));
            entries.push(line());
        }
        if self.page == Page::Users || self.page == Page::Network && s.by_process {
            entries.push(entry("Expand all", Command::OpenAll(true)));
            entries.push(entry("Collapse all", Command::OpenAll(false)));
            entries.push(line());
        }
        if has_list(self.page) {
            entries.push(entry("Select columns\u{2026}", Command::Columns));
            entries.push(line());
        }
        if !self.elevated {
            entries.push(entry("Restart as administrator", Command::RestartAdmin));
        }
        entries.push(entry("About Task Manager", Command::About));
        entries.push(entry("Exit", Command::Exit));
        entries
    }

    fn percents(&self) -> Entry {
        let [memory, network] = self.settings.percent;
        let both = |name: &str, on: bool, switch: Switch| {
            let turn = |wanted: bool| if on == wanted { Command::Refresh } else { Command::Toggle(switch) };
            more(name, vec![choice("Percents", on, turn(true)), choice("Values", !on, turn(false))])
        };
        more(
            "Resource values",
            vec![both("Memory", memory, Switch::MemoryPercent), both("Network", network, Switch::NetworkPercent)],
        )
    }

    pub fn header_menu(&mut self, column: usize) {
        let Some(table) = self.tables.get(&self.page) else { return };
        let mut entries = Vec::new();
        if column != 0 {
            entries.push(entry(
                &format!("Hide \u{201c}{}\u{201d}", table.columns[column].title),
                Command::HideColumn(column),
            ));
        }
        entries.push(entry("Select columns\u{2026}", Command::Columns));
        entries.push(entry("Default columns", Command::DefaultColumns));
        if self.page == Page::Processes {
            entries.push(line());
            entries.push(self.percents());
        }
        self.menu(entries, None, false);
    }

    pub fn performance_menu(&mut self) {
        let s = &self.settings;
        let mut entries = Vec::new();
        let part = self.performance.part;
        if part == Part::Cpu {
            let view = |text: &str, view: CpuView| choice(text, s.cpu_view == view, Command::CpuView(view));
            let nodes = self.performance.facts.cpu.nodes.iter().max().is_some_and(|&node| node > 0);
            entries.push(more(
                "Change graph to",
                vec![
                    view("Overall utilization", CpuView::Overall),
                    view("Logical processors", CpuView::Logical),
                    view("NUMA nodes", CpuView::Nodes).when(nodes),
                ],
            ));
            entries.push(check("Show kernel times", s.kernel, Command::Toggle(Switch::Kernel)));
            entries.push(line());
        }
        let summary = self.performance.summary != Summary::None;
        entries.push(check("Graph summary view", summary, Command::Summary));
        let parts = self.performance.parts();
        let view = |&p: &Part| choice(&self.performance.title(p), p == part, Command::Part(p));
        entries.push(more("View", parts.iter().map(view).collect()));
        let hide = if s.small_graphs { "Hide graphs" } else { "Show graphs" };
        entries.push(entry(hide, Command::Toggle(Switch::SmallGraphs)));
        if matches!(part, Part::Net(_)) {
            entries.push(entry("View network details", Command::NetworkDetails));
        }
        entries.push(line());
        entries.push(entry("Copy\tCtrl+C", Command::CopyPerformance));
        self.menu(entries, None, false);
    }

    /// The menu of the selected rows. `column` is where the mouse is.
    pub fn row_menu(&mut self, column: Option<usize>, at: Option<(f32, f32)>) {
        let page = if self.settings.fewer { Page::Processes } else { self.page };
        let Some(table) = self.tables.get(&page) else { return };
        let Some(item) = table.chosen().next().cloned() else { return };
        let single = table.chosen().count() == 1;
        let process = self.data.process_of(&item).cloned();
        let pid = process.as_ref().map_or(0, |process| process.id.pid);
        let is_real = real(pid);
        let file = process.as_ref().is_some_and(|process| process.info.path.is_some());
        let mut entries = Vec::new();
        let windows = |entries: &mut Vec<Entry>| {
            entries.push(entry("Switch to", Command::Window(WindowOrder::Switch)));
            entries.push(entry("Bring to front", Command::Window(WindowOrder::Front)));
            entries.push(entry("Minimize", Command::Window(WindowOrder::Minimize)));
            entries.push(entry("Maximize", Command::Window(WindowOrder::Maximize)));
        };
        let about = |entries: &mut Vec<Entry>| {
            entries.push(entry("Open file location", Command::OpenFile).when(single && file));
            entries.push(entry("Search online", Command::SearchOnline).when(single));
            entries.push(entry("Properties", Command::Properties).when(single && file));
        };
        match &item {
            _ if self.settings.fewer => {
                windows(&mut entries);
                entries.push(line());
                entries.push(entry("End task\tDel", Command::End));
                entries.push(line());
                entries.push(entry("Run new task\u{2026}\tCtrl+N", Command::Run));
                entries.push(check("Always on top", self.settings.topmost, Command::Toggle(Switch::Topmost)));
                about(&mut entries);
            }
            Item::Window(_) => {
                windows(&mut entries);
                entries.push(line());
                entries.push(entry("End task\tDel", Command::End));
            }
            Item::Service(i) => {
                let service = &self.data.services[*i];
                let runs = service.status == ServiceStatus::Running;
                let stopped = service.status == ServiceStatus::Stopped;
                entries.push(entry("Start", Command::Service(Order::Start)).when(stopped));
                entries.push(entry("Stop", Command::Service(Order::Stop)).when(runs && service.can_stop));
                entries.push(entry("Restart", Command::Service(Order::Restart)).when(runs && service.can_stop));
                entries.push(line());
                entries.push(entry("Open Services", Command::ManageServices));
                entries.push(entry("Search online", Command::SearchOnline));
                entries.push(entry("Go to details", Command::GoDetails).when(service.pid != 0));
            }
            Item::Session(i) => {
                let session = &self.data.sessions[*i];
                entries.push(entry("Connect\u{2026}", Command::Connect).when(!session.ours));
                entries.push(entry("Disconnect", Command::Disconnect).when(session.active));
                entries.push(entry("Sign off", Command::SignOff));
                entries.push(entry("Send message\u{2026}", Command::Send).when(session.active));
                entries.push(line());
                entries.push(entry("Manage user accounts", Command::ManageAccounts));
            }
            Item::Startup(i) => {
                let startup = &self.data.startup[*i];
                let turn = if startup.enabled { "Disable" } else { "Enable" };
                entries.push(entry(turn, Command::Startup(!startup.enabled)));
                entries.push(line());
                let file = startup.path.is_some();
                entries.push(entry("Open file location", Command::OpenFile).when(single && file));
                entries.push(entry("Search online", Command::SearchOnline).when(single));
                entries.push(entry("Properties", Command::Properties).when(single && file));
            }
            Item::History(_) => {
                entries.push(entry("Search online", Command::SearchOnline).when(single));
                entries.push(entry("Copy\tCtrl+C", Command::CopyRows));
            }
            Item::Connection(_) | Item::Owner(_) => {
                if let Item::Connection(i) = &item {
                    let ends = &self.data.connections[*i].ends;
                    let left = column.is_some_and(|column| table.columns[column].id.starts_with("local"));
                    // The address under the mouse, or else the other computer.
                    let (address, port) = ends.remote.filter(|_| !left).unwrap_or((ends.local, ends.local_port));
                    let whole = with_port(address, port);
                    entries.push(entry(&format!("Copy address  {address}"), Command::Copy(address.to_string())));
                    entries.push(entry(&format!("Copy address with port  {whole}"), Command::Copy(whole)));
                }
                let copy = if single { "Copy row\tCtrl+C" } else { "Copy rows\tCtrl+C" };
                entries.push(entry(copy, Command::CopyRows));
                entries.push(line());
                entries.push(entry("Go to process", Command::GoProcess).when(is_real));
                entries.push(entry("Go to details", Command::GoDetails).when(is_real));
                entries.push(entry("End process\tDel", Command::End).when(is_real));
                entries.push(line());
                about(&mut entries);
            }
            Item::Group(_) | Item::Proc(_) if page == Page::Details => {
                entries.push(entry("End task\tDel", Command::End).when(is_real));
                entries.push(entry("End process tree", Command::EndTree).when(is_real && single));
                entries.push(line());
                let now = actions::priority(pid);
                let priorities = actions::PRIORITIES.iter().enumerate();
                let set = priorities.map(|(i, (name, _))| choice(name, now == Some(i) && single, Command::Priority(i)));
                entries.push(more("Set priority", set.collect()).when(is_real));
                entries.push(entry("Set affinity\u{2026}", Command::Affinity).when(is_real && single));
                let slow = process.as_ref().and_then(|process| process.efficiency) == Some(true);
                entries.push(check("Efficiency mode", slow, Command::Efficiency(!slow)).when(is_real));
                entries.push(line());
                entries.push(entry("Analyze wait chain", Command::Chains).when(is_real && single));
                let state = process.as_ref().map(|process| process.info.virtualization).unwrap_or_default();
                let on = state == Virtualization::On;
                let can = on || state == Virtualization::Off;
                entries.push(check("UAC virtualization", on, Command::Virtualization(!on)).when(can && single));
                entries.push(entry("Create dump file", Command::Dump).when(is_real && single));
                entries.push(line());
                about(&mut entries);
                let services = self.data.services_of(pid).next().is_some();
                entries.push(entry("Go to service(s)", Command::GoServices).when(services));
            }
            Item::Group(i) => {
                let group = &self.data.groups[*i];
                if single && !group.windows.is_empty() {
                    entries.push(entry("Switch to", Command::Window(WindowOrder::Switch)));
                    entries.push(line());
                }
                let explorer = single && self.is_explorer(&item);
                if explorer {
                    entries.push(entry("Restart", Command::RestartExplorer));
                }
                entries.push(entry("End task\tDel", Command::End).when(is_real));
                self.process_entries(&mut entries, &process, single);
                about(&mut entries);
            }
            Item::Proc(_) => {
                entries.push(entry("End task\tDel", Command::End).when(is_real));
                self.process_entries(&mut entries, &process, single);
                about(&mut entries);
            }
            Item::Title(..) => return,
        }
        if page == Page::Processes && !self.settings.fewer {
            entries.push(line());
            entries.push(entry("Copy\tCtrl+C", Command::CopyRows));
        }
        self.menu(entries, at, false);
    }

    fn process_entries(&self, entries: &mut Vec<Entry>, process: &Option<Proc>, single: bool) {
        let Some(process) = process else { return };
        let is_real = real(process.id.pid);
        let slow = process.efficiency == Some(true);
        entries.push(check("Efficiency mode", slow, Command::Efficiency(!slow)).when(is_real));
        entries.push(self.percents());
        entries.push(line());
        entries.push(entry("Create dump file", Command::Dump).when(is_real && single));
        entries.push(entry("Go to details", Command::GoDetails).when(single));
        let services = self.data.services_of(process.id.pid).next().is_some();
        if services {
            entries.push(entry("Go to service(s)", Command::GoServices));
        }
        entries.push(line());
    }

    // ---- Doing it ----

    /// Does something away from the window. `what` is for the message when Windows does not allow it.
    fn work(&self, what: &str, work: impl FnOnce() -> windows::core::Result<()> + Send + 'static) {
        let (what, elevated) = (what.to_string(), self.elevated);
        self.collector.run(move || {
            Update::Done(match work() {
                Ok(()) => Done::Quiet,
                Err(error) if error.code() == ERROR_CANCELLED.to_hresult() => Done::Quiet,
                Err(error) if denied(&error) && !elevated => Done::Denied { what },
                Err(error) => Done::Say { title: what, text: error.message() },
            })
        });
    }

    /// The processes that the selected rows stand for.
    fn targets(&self) -> Vec<Target> {
        let page = if self.settings.fewer { Page::Processes } else { self.page };
        let Some(table) = self.tables.get(&page) else { return Vec::new() };
        let mut targets: Vec<Target> = Vec::new();
        let mut add = |process: &Proc, windows: Vec<isize>| {
            let new = targets.iter().all(|target| target.pid != process.id.pid);
            if new && real(process.id.pid) {
                targets.push(Target { pid: process.id.pid, created: process.id.created, windows });
            }
        };
        for item in table.chosen() {
            match item {
                Item::Group(i) => {
                    let group = &self.data.groups[*i];
                    for &place in &group.procs {
                        let process = &self.data.procs[place];
                        let own = |&&window: &&usize| {
                            group.kind == Kind::App && self.data.windows[window].pid == process.id.pid
                        };
                        let windows = group.windows.iter().filter(own).map(|&window| self.data.windows[window].handle);
                        add(process, windows.collect());
                    }
                }
                Item::Window(i) => {
                    let window = &self.data.windows[*i];
                    if let Some(process) = self.data.proc(window.pid) {
                        add(process, vec![window.handle]);
                    }
                }
                Item::Proc(_) | Item::Connection(_) | Item::Owner(_) => {
                    if let Some(process) = self.data.process_of(item) {
                        add(process, Vec::new());
                    }
                }
                _ => {}
            }
        }
        targets
    }

    fn names(&self, targets: &[Target]) -> String {
        match targets {
            [one] => self.data.proc(one.pid).map(|process| self.data.name(process)).unwrap_or_default(),
            many => format!("{} processes", many.len()),
        }
    }

    /// Whether Windows stops without it. Where Windows does not say so, the usual ones are taken for it.
    fn critical(&self, pid: u32) -> bool {
        const USUAL: [&str; 5] = ["csrss.exe", "smss.exe", "wininit.exe", "services.exe", "lsass.exe"];
        let usual = || {
            let name = self.data.proc(pid).map(|process| process.name.to_ascii_lowercase()).unwrap_or_default();
            USUAL.contains(&name.as_str())
        };
        pid == 4 || actions::is_critical(pid).unwrap_or_else(usual)
    }

    fn end(&mut self, targets: Vec<Target>) {
        if targets.is_empty() {
            return;
        }
        let name = self.names(&targets);
        let ids: Vec<(u32, u64)> = targets.iter().map(|target| (target.pid, target.created)).collect();
        if targets.iter().any(|target| self.critical(target.pid)) {
            self.dialog = Some(Dialog::critical(&name, ids));
            return;
        }
        let asks = matches!(self.page, Page::Details | Page::Network) && !self.settings.fewer;
        if asks {
            self.dialog = Some(Dialog::end(&name, ids));
            return;
        }
        self.work(&format!("\u{201c}{name}\u{201d} could not be ended"), move || {
            // All windows are asked at once, so several apps do not wait for each other.
            let asked: Vec<_> = targets
                .into_iter()
                .map(|target| {
                    std::thread::spawn(move || {
                        let closed = !target.windows.is_empty() && actions::close_windows(&target.windows, target.pid);
                        if closed { Ok(()) } else { actions::end(target.pid, target.created) }
                    })
                })
                .collect();
            let mut result = Ok(());
            for thread in asked {
                if let Ok(Err(error)) = thread.join() {
                    result = Err(error);
                }
            }
            result
        });
    }

    /// The program file of the first selected row.
    fn path(&self) -> Option<String> {
        let table = self.tables.get(&if self.settings.fewer { Page::Processes } else { self.page })?;
        let item = table.chosen().next()?;
        if let Item::Startup(i) = item {
            return self.data.startup[*i].path.as_deref().map(str::to_string);
        }
        self.data.process_of(item)?.info.path.as_deref().map(str::to_string)
    }

    fn switch(&mut self, switch: Switch) {
        let s = &mut self.settings;
        let place = match switch {
            Switch::Topmost => &mut s.topmost,
            Switch::MinimizeOnUse => &mut s.minimize_on_use,
            Switch::HideMinimized => &mut s.hide_minimized,
            Switch::Tray => &mut s.tray,
            Switch::ByType => &mut s.by_type,
            Switch::Suspended => &mut s.suspended,
            Switch::FullNames => &mut s.full_names,
            Switch::MemoryPercent => &mut s.percent[0],
            Switch::NetworkPercent => &mut s.percent[1],
            Switch::Kernel => &mut s.kernel,
            Switch::SmallGraphs => &mut s.small_graphs,
            Switch::ByProcess => &mut s.by_process,
            Switch::HostNames => &mut s.host_names,
            Switch::Fewer => &mut s.fewer,
        };
        *place = !*place;
        let on = *place;
        match switch {
            Switch::Topmost => self.later.push(Later::Topmost(on)),
            Switch::Tray => self.show_tray(),
            Switch::Fewer => self.resize_for_view(),
            Switch::HostNames => {
                // The names get a column of their own as soon as there are some.
                if let Some(table) = self.tables.get_mut(&Page::Network) {
                    let host = table.columns.iter().position(|column| column.id == "host").expect("there is one");
                    table.look.shown[host] = on;
                    let look = table.look.write(table.columns);
                    self.settings.columns.insert(Page::Network.id().into(), look);
                }
                self.look_up();
            }
            _ => {}
        }
        self.sync();
        self.save_soon();
    }

    pub fn run(&mut self, command: Command) {
        self.tip = None;
        let first = self.first();
        let pid = first.as_ref().map_or(0, |(_, process)| process.id.pid);
        let name = first.as_ref().map(|(_, process)| self.data.name(process)).unwrap_or_default();
        match command {
            Command::Open(page) => self.open(page),
            Command::Show => self.later.push(Later::Show(SW_SHOWNORMAL)),
            Command::Exit => self.later.push(Later::Close),
            Command::About => self.dialog = Some(Dialog::about(self.elevated)),
            Command::Refresh => {
                self.collector.refresh();
                match self.page {
                    Page::Startup => self.read_startup(),
                    Page::History => {
                        let cpu = self.history_state == HistoryState::Ready { cpu: true };
                        self.read_history(cpu);
                    }
                    _ => {}
                }
            }
            Command::Speed(speed) => {
                self.settings.speed = speed;
                self.ask();
                self.save_soon();
            }
            Command::Toggle(switch) => self.switch(switch),
            Command::OpenAll(open) => self.open_all(open),
            Command::FirstPage(page) => {
                self.settings.first_page = page;
                self.save_soon();
            }
            Command::RestartAdmin => {
                self.save();
                let mut arguments = format!("--page {} --replace", self.page.id());
                if real(pid) {
                    arguments += &format!(" --select {pid}");
                }
                let window = self.window.0 as isize;
                self.collector.run(move || {
                    if actions::restart_as_admin(&arguments).is_ok() {
                        super::close_from_elsewhere(window);
                    }
                    Update::Done(Done::Quiet)
                });
            }
            Command::Run => self.open_dialog(Dialog::run(self.elevated)),

            Command::End => {
                let targets = self.targets();
                self.end(targets);
            }
            Command::Kill(ids) => {
                self.work("The process could not be ended", move || {
                    let mut result = Ok(());
                    for (pid, created) in ids {
                        result = actions::end(pid, created).and(result);
                    }
                    result
                });
            }
            Command::EndTree => {
                let Some(place) = self.data.proc_index(pid).filter(|_| real(pid)) else { return };
                let procs = &self.data.procs;
                let list = tree(procs, place);
                let ids: Vec<(u32, u64)> = list.iter().map(|&i| (procs[i].id.pid, procs[i].id.created)).collect();
                let critical = ids.iter().any(|&(pid, _)| self.critical(pid));
                self.dialog = Some(if critical { Dialog::critical(&name, ids) } else { Dialog::tree(&name, ids) });
            }
            Command::RestartExplorer => {
                let Some((_, process)) = first else { return };
                self.work("Windows Explorer could not be restarted", move || {
                    actions::restart_explorer(process.id.pid, process.id.created)
                });
            }
            Command::Efficiency(on) => {
                let targets = self.targets();
                self.work("Efficiency mode could not be changed", move || {
                    targets.iter().try_for_each(|target| actions::set_efficiency(target.pid, on))
                });
            }
            Command::Dump => {
                let Some((_, process)) = first else { return };
                let elevated = self.elevated;
                self.collector.run(move || {
                    let what = "The dump file could not be written".to_string();
                    Update::Done(match actions::dump(process.id.pid, &process.name) {
                        Ok(path) => Done::Dump(path),
                        Err(error) if denied(&error) && !elevated => Done::Denied { what },
                        Err(error) => Done::Say { title: what, text: error.message() },
                    })
                });
            }
            Command::Chains => {
                let elevated = self.elevated;
                self.collector.run(move || {
                    let what = "The wait chain could not be read".to_string();
                    Update::Done(match actions::wait_chains(pid) {
                        Ok(chains) => Done::Chains(name, chains),
                        Err(error) if denied(&error) && !elevated => Done::Denied { what },
                        Err(error) => Done::Say { title: what, text: error.message() },
                    })
                });
            }
            Command::Virtualization(on) => {
                let collector = self.collector.clone();
                self.work("UAC virtualization could not be changed", move || {
                    let result = actions::set_virtualization(pid, on);
                    collector.forget(pid);
                    result
                });
            }
            Command::Priority(index) => {
                let targets = self.targets();
                self.work("The priority could not be changed", move || {
                    targets.iter().try_for_each(|target| actions::set_priority(target.pid, index))
                });
            }
            Command::Affinity => match actions::affinity(pid) {
                Ok((mask, all)) => self.dialog = Some(Dialog::affinity(pid, &name, mask, all)),
                Err(error) if denied(&error) && !self.elevated => self.denied("The affinity could not be read"),
                Err(error) => self.say("The affinity could not be read", &error.message()),
            },
            Command::GoDetails => self.go_to(Page::Details, pid),
            Command::GoProcess => self.go_to(Page::Processes, pid),
            Command::GoServices => {
                let services: Vec<_> = self.data.services_of(pid).map(|service| service.name.clone()).collect();
                self.clear_search();
                self.open(Page::Services);
                let Some(table) = self.tables.get_mut(&Page::Services) else { return };
                table.list.clear();
                for name in services.iter().rev() {
                    let key = task_manager::table::Key::named(4, name);
                    table.list.selected.insert(key);
                    table.list.focus = Some(key);
                }
                if let Some(row) = table.list.focus.and_then(|key| table.list.place(key)) {
                    table.show(row);
                    table.list.scroll = table.goal;
                }
            }
            Command::OpenFile => {
                if let Some(path) = self.path() {
                    self.work("The folder could not be opened", move || actions::show_file(&path));
                }
            }
            Command::Properties => {
                if let Some(path) = self.path() {
                    self.later.push(Later::Properties(path));
                }
            }
            Command::SearchOnline => self.search_online(),
            Command::Window(order) => self.window_order(order),
            Command::Copy(text) => self.copied(&text),
            Command::CopyRows if self.page == Page::Performance => self.run(Command::CopyPerformance),
            Command::CopyRows => {
                let page = if self.settings.fewer { Page::Processes } else { self.page };
                let Some(table) = self.tables.get(&page) else { return };
                let rows: Vec<String> = table
                    .chosen()
                    .map(|item| self.data.copy(page, item, &table.look, table.columns, &self.options))
                    .collect();
                if !rows.is_empty() {
                    self.copied(&rows.join("\r\n"));
                }
            }

            Command::Columns => {
                if let Some(table) = self.tables.get(&self.page) {
                    self.dialog = Some(Dialog::columns(&table.look));
                }
            }
            Command::HideColumn(column) => {
                if let Some(table) = self.table() {
                    table.look.shown[column] = false;
                }
                self.save_look();
            }
            Command::DefaultColumns => {
                let (all, sort, descending) = columns(self.page);
                if let Some(table) = self.table() {
                    table.look = Look::new(all, sort, descending);
                }
                self.save_look();
                self.fill();
            }

            Command::Service(order) => {
                let page = self.page;
                let item = self.tables.get(&page).and_then(|table| table.chosen().next().cloned());
                let Some(Item::Service(i)) = item else { return };
                let service = self.data.services[i].clone();
                let verb = match order {
                    Order::Start => "started",
                    Order::Stop => "stopped",
                    Order::Restart => "restarted",
                };
                self.work(&format!("\u{201c}{}\u{201d} could not be {verb}", service.title), move || {
                    sys::services::control(&service.name, order)
                });
            }
            Command::ManageServices => self.start("Services could not be opened", "services.msc", ""),
            Command::ResourceMonitor => self.start("Resource Monitor could not be opened", "resmon.exe", ""),
            Command::ManageAccounts => {
                self.start("The accounts could not be opened", "control.exe", "/name Microsoft.UserAccounts");
            }
            Command::Startup(on) => {
                let chosen: Vec<StartupItem> = self.tables[&Page::Startup]
                    .chosen()
                    .filter_map(
                        |item| if let Item::Startup(i) = item { Some(self.data.startup[*i].clone()) } else { None },
                    )
                    .collect();
                self.work("This could not be changed", move || {
                    chosen.iter().try_for_each(|item| sys::startup::enable(item, on))
                });
            }
            Command::History => self.read_history(true),
            Command::Disconnect | Command::SignOff | Command::Connect | Command::Send => self.session_command(command),

            Command::Part(part) => {
                if let (Part::Net(luid), Page::Network) = (part, self.page) {
                    self.performance.network = Some(luid);
                } else {
                    self.performance.part = part;
                    self.focus = Act::Side(part);
                }
                self.ask();
            }
            Command::CpuView(view) => {
                self.settings.cpu_view = view;
                self.save_soon();
            }
            Command::Engine(slot, engine) => self.performance.engines[slot] = engine,
            Command::Summary => {
                let none = self.performance.summary == Summary::None;
                self.performance.summary = if none { Summary::Graph } else { Summary::None };
            }
            Command::CopyPerformance => {
                let text = self.performance.copy();
                self.copied(&text);
            }
            Command::NetworkDetails => self.dialog = Some(Dialog::Network),

            Command::Filter(filter) => {
                self.options.filter = filter;
                if filter == Filter::Udp {
                    self.options.state = None;
                }
                self.fill();
            }
            Command::State(state) => {
                self.options.state = state;
                if state.is_some() && self.options.filter == Filter::Udp {
                    self.options.filter = Filter::All;
                }
                self.fill();
            }
            Command::Replace(on) => {
                let what = "Windows did not allow the change";
                self.work(what, move || actions::set_replacement(on));
            }
        }
        self.repaint();
    }

    fn start(&self, what: &str, file: &'static str, arguments: &'static str) {
        self.work(what, move || {
            // By its whole path, so that no other program with this name can take its place.
            let file = format!(r"{}\System32\{file}", sys::windows_folder());
            actions::run(&file, arguments, false)
        });
    }

    fn search_online(&mut self) {
        let Some(table) = self.tables.get(&if self.settings.fewer { Page::Processes } else { self.page }) else {
            return;
        };
        let Some(item) = table.chosen().next() else { return };
        let words = match item {
            Item::Startup(_) | Item::History(_) => self.data.cell(table.page, item, "name", &self.options).text,
            Item::Service(i) => format!("{} {}", self.data.services[*i].name, self.data.services[*i].title),
            _ => {
                let Some(process) = self.data.process_of(item) else { return };
                let name = self.data.name(process);
                if name == *process.name { name } else { format!("{} {name}", process.name) }
            }
        };
        self.work("The browser could not be opened", move || actions::search_online(&words));
    }

    fn window_order(&mut self, order: WindowOrder) {
        let Some((item, process)) = self.first() else { return };
        let handles: Vec<isize> = match &item {
            Item::Window(i) => vec![self.data.windows[*i].handle],
            Item::Group(i) => self.data.groups[*i].windows.iter().map(|&w| self.data.windows[w].handle).collect(),
            _ => self.data.windows.iter().filter(|w| w.pid == process.id.pid).map(|w| w.handle).collect(),
        };
        for &window in handles.iter().rev() {
            match order {
                WindowOrder::Switch if Some(&window) != handles.first() => {}
                WindowOrder::Switch | WindowOrder::Front => actions::switch_to(window),
                WindowOrder::Minimize => actions::show_window(window, SW_MINIMIZE),
                WindowOrder::Maximize => actions::show_window(window, SW_MAXIMIZE),
            }
        }
        if order == WindowOrder::Switch && self.settings.minimize_on_use {
            self.later.push(Later::Show(SW_MINIMIZE));
        }
    }

    fn session_command(&mut self, command: Command) {
        let table = &self.tables[&Page::Users];
        let chosen = table.chosen().find_map(|item| if let Item::Session(i) = item { Some(*i) } else { None });
        let Some(session) = chosen.map(|i| self.data.sessions[i].clone()) else { return };
        let id = session.id;
        match command {
            Command::Disconnect => self.dialog = Some(Dialog::disconnect(&session)),
            Command::SignOff => self.dialog = Some(Dialog::sign_off(&session)),
            Command::Connect => self.open_dialog(Dialog::Connect { session: id, user: session.user.to_string() }),
            _ => self.open_dialog(Dialog::Send { session: id, user: session.user.to_string() }),
        }
    }

    pub fn session_work(&self, session: u32, sign_off: bool) {
        let what = if sign_off { "The user could not be signed off" } else { "The user could not be disconnected" };
        self.work(what, move || if sign_off { sys::users::sign_off(session) } else { sys::users::disconnect(session) });
    }

    pub fn send_message(&self, session: u32, title: String, text: String) {
        self.work("The message could not be sent", move || sys::users::send(session, &title, &text));
    }

    pub fn connect(&self, session: u32, password: String) {
        self.work("The connection could not be made", move || sys::users::connect(session, &password));
    }

    pub fn set_affinity(&self, pid: u32, mask: usize) {
        self.work("The affinity could not be changed", move || actions::set_affinity(pid, mask));
    }

    pub fn run_typed(&self, text: String, admin: bool) {
        let what = format!("\u{201c}{text}\u{201d} could not be started");
        self.work(&what, move || actions::run_typed(&text, admin));
    }

    pub fn show_dump(&self, path: std::path::PathBuf) {
        self.work("The folder could not be opened", move || actions::show_file(&path.to_string_lossy()));
    }
}
