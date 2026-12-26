//! What the window shows and how it answers to mouse and keys. Everything that could call back into the window waits
//! in `later` until this is done.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use task_manager::model::*;
use task_manager::pages::{Data, Filter, Item, Options, startup_file};
use task_manager::settings::{Page, Settings};
#[cfg(not(feature = "demo"))]
use task_manager::sys;
use task_manager::sys::actions;
use task_manager::sys::collector::{Collector, Done, Update, Want};
use task_manager::sys::procs::{Depth, Extra};
use task_manager::table::{Key, Step};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{InvalidateRect, ScreenToClient};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::dialogs::Dialog;
use super::draw::{Align, Font, Painter, Rect, icon, rect};
use super::grid::{ROW, Table};
use super::menus::Entry;
use super::parts::*;
use super::performance::{Performance, Summary, has_list};
use super::theme::{self, Theme};

pub const TOP: f32 = 40.0;
pub const BOTTOM: f32 = 46.0;
const ADAPTER: f32 = 196.0;
const TOOLS: f32 = 38.0;

/// Things that make Windows send messages, so they wait until nothing here is in use.
pub enum Later {
    /// At a place on the screen; `true`: the right edge of the menu is there.
    Menu(Vec<Entry>, (i32, i32), bool),
    Show(SHOW_WINDOW_CMD),
    Place([i32; 4]),
    Topmost(bool),
    /// Gives the keyboard to the window, the search field or a field of a dialog.
    Focus(Focused),
    Properties(String),
    /// Lets somebody pick a program for the field.
    Browse,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focused {
    Window,
    Search,
    Field(usize),
}

pub struct Note {
    pub text: String,
    pub at: (f32, f32),
    pub since: Instant,
}

const NOTE: Duration = Duration::from_millis(1100);
const FADE: Duration = Duration::from_millis(200);
const SLIDE: Duration = Duration::from_millis(140);

pub struct App {
    pub window: HWND,
    pub painter: Option<Painter>,
    pub theme: Theme,
    pub animations: bool,
    pub settings: Settings,
    pub collector: Collector,
    pub data: Data,
    pub options: Options,
    pub page: Page,
    pub tables: HashMap<Page, Table>,
    pub performance: Performance,
    pub dialog: Option<Dialog>,
    pub elevated: bool,
    pub minimized: bool,
    /// How busy the graphics cards are, by the numbers of the processes.
    gpu: Option<f32>,
    /// Which view the size of the window belongs to.
    pub shown_fewer: bool,

    pub areas: Vec<Area>,
    pub hover: Option<Act>,
    pub press: Option<Act>,
    pub focus: Act,
    /// The keyboard was used last, so the place where it is gets shown.
    pub keyboard: bool,
    pub mouse: (f32, f32),
    /// Where the button went down, and the scroll position at that moment.
    grab: (f32, f32, f32),
    typed: (String, Option<Instant>),
    /// Text of the thing under the mouse, once it rests.
    pub tip: Option<(String, (f32, f32))>,
    pub note: Option<Note>,
    /// The line below the tabs moves from here.
    slide: Option<((f32, f32), Instant)>,
    under: (f32, f32),
    pub later: Vec<Later>,
    /// A process that a page is to show, once it knows it.
    pub goal: Option<(Page, u32, Instant)>,
    pub firmware: Option<u32>,
    pub history_state: HistoryState,
    pub first_list: Option<Instant>,
    pub fields: Vec<(Rect, bool)>,
    pub search_field: Rect,
    pub tray_level: Option<u32>,
    animating: bool,
    stepped: Instant,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum HistoryState {
    #[default]
    Unknown,
    Reading,
    Ready {
        cpu: bool,
    },
    Failed(String),
}

impl App {
    pub fn new(settings: Settings, collector: Collector, elevated: bool) -> Self {
        let page = settings.first_page.unwrap_or(settings.page);
        let list = |page: Page| (page, Table::new(page, settings.columns.get(page.id())));
        let mut app = Self {
            window: HWND::default(),
            painter: None,
            theme: Theme::now(),
            animations: theme::animations(),
            tables: Page::TABS.into_iter().filter(|&page| has_list(page)).map(list).collect(),
            collector,
            data: Data::default(),
            options: Options::default(),
            page,
            performance: Performance::new(),
            dialog: None,
            elevated,
            minimized: false,
            gpu: None,
            shown_fewer: settings.fewer,
            areas: Vec::new(),
            hover: None,
            press: None,
            focus: Act::List,
            keyboard: false,
            mouse: (-1.0, -1.0),
            grab: (0.0, 0.0, 0.0),
            typed: (String::new(), None),
            tip: None,
            note: None,
            slide: None,
            under: (0.0, 0.0),
            later: Vec::new(),
            goal: None,
            firmware: None,
            history_state: HistoryState::Unknown,
            first_list: None,
            fields: Vec::new(),
            search_field: Rect::default(),
            tray_level: None,
            animating: false,
            stepped: Instant::now(),
            settings,
        };
        app.sync();
        app
    }

    pub fn scale(&self) -> f32 {
        self.painter.as_ref().map_or(1.0, |painter| painter.scale)
    }

    // ---- What to collect and to show ----

    /// Takes over changed settings.
    pub fn sync(&mut self) {
        let s = &self.settings;
        self.options.by_type = s.by_type;
        self.options.suspended = s.suspended;
        self.options.full_names = s.full_names;
        self.options.percent = s.percent;
        self.options.by_process = s.by_process;
        self.options.fewer = s.fewer;
        self.ask();
        self.fill();
        self.repaint();
    }

    fn shows(&self, columns: &[&str]) -> bool {
        self.tables
            .get(&self.page)
            .is_some_and(|table| table.look.visible().any(|column| columns.contains(&table.columns[column].id)))
    }

    pub fn wanted(&self) -> Want {
        let more = !self.settings.fewer;
        let details = self.page == Page::Details;
        let facts = details || self.page == Page::Processes && self.shows(&["command"]);
        let lists = matches!(self.page, Page::Processes | Page::Users | Page::Details);
        Want {
            page: self.page,
            visible: !self.minimized,
            fewer: self.settings.fewer,
            interval: self.settings.speed.interval(),
            focus: if self.page == Page::Performance { self.performance.focus() } else { Default::default() },
            depth: if facts && more { Depth::Facts } else { Depth::Path },
            extra: Extra {
                objects: more && details && self.shows(&["user_objects", "gdi_objects"]),
                efficiency: more && (self.page == Page::Processes || details && self.shows(&["throttling"])),
            },
            gpu: more && lists && self.shows(&["gpu", "engine", "gpu_dedicated", "gpu_shared"]),
            network: more && (self.page == Page::Network || lists && self.shows(&["network"])),
            cycles: more && details && self.shows(&["cycle"]),
        }
    }

    pub fn ask(&self) {
        self.collector.want(self.wanted());
    }

    pub fn table(&mut self) -> Option<&mut Table> {
        let page = if self.settings.fewer { Page::Processes } else { self.page };
        self.tables.get_mut(&page)
    }

    pub fn fill(&mut self) {
        let page = if self.settings.fewer { Page::Processes } else { self.page };
        let Some(table) = self.tables.get_mut(&page) else { return };
        table.fill(&self.data, &self.options);
        self.reach();
    }

    /// Selects the process that somebody wanted to go to.
    fn reach(&mut self) {
        let Some((page, pid, since)) = self.goal else { return };
        if page != self.page {
            return;
        }
        if since.elapsed() > Duration::from_secs(4) {
            self.goal = None;
            return;
        }
        let Some(process) = self.data.proc(pid) else { return };
        let id = process.id;
        let mut key = Key(2, pid.into(), id.created);
        if page == Page::Processes {
            let place = self.data.proc_index(pid);
            let group = self.data.groups.iter().find(|group| place.is_some_and(|place| group.procs.contains(&place)));
            let Some(group) = group else { return };
            let first = self.data.procs[group.procs[0]].id;
            let title = Key(0, group.kind as u64, 0);
            let first = Key(1, first.pid.into(), first.created);
            let table = self.tables.get_mut(&page).expect("the page has a list");
            table.turned.remove(&title);
            if group.procs.len() > 1 {
                table.turned.insert(first)
            } else {
                key = first;
                false
            };
        }
        let table = self.tables.get_mut(&page).expect("the page has a list");
        table.fill(&self.data, &self.options);
        if let Some(row) = table.list.place(key) {
            table.list.only(key);
            table.show(row);
            table.list.scroll = table.goal;
            self.goal = None;
        }
    }

    pub fn go_to(&mut self, page: Page, pid: u32) {
        self.options.search.clear();
        self.clear_search();
        self.goal = Some((page, pid, Instant::now()));
        self.open(page);
    }

    pub fn open(&mut self, page: Page) {
        if self.settings.fewer {
            self.settings.fewer = false;
            self.options.fewer = false;
        }
        if self.page != page {
            self.slide = Some((self.under, Instant::now()));
            self.page = page;
            self.settings.page = page;
            self.tip = None;
            self.hover = None;
            self.focus = Act::List;
            self.animate();
        }
        match page {
            Page::Startup => self.read_startup(),
            Page::History if self.history_state == HistoryState::Unknown => self.read_history(false),
            _ => {}
        }
        self.ask();
        self.fill();
        self.repaint();
    }

    pub fn read_startup(&mut self) {
        #[cfg(not(feature = "demo"))]
        self.collector.run(|| Update::Startup(sys::startup::list(), sys::startup::firmware_time()));
        #[cfg(feature = "demo")]
        self.collector.run(|| Update::Startup(task_manager::demo::startup(), Some(7100)));
    }

    pub fn read_history(&mut self, cpu: bool) {
        self.history_state = HistoryState::Reading;
        #[cfg(not(feature = "demo"))]
        self.collector.run(move || {
            let usages =
                if cpu { sys::history::everything() } else { sys::history::network().map_err(|e| e.message()) };
            Update::History(usages, cpu)
        });
        #[cfg(feature = "demo")]
        self.collector.run(move || Update::History(Ok(task_manager::demo::history()), cpu));
    }

    /// Takes what the collector has found. Answers whether a list of processes was in it.
    pub fn receive(&mut self) -> bool {
        // As in the original: holding Ctrl holds the lists, to click on something that moves.
        let held = unsafe { GetKeyState(VK_CONTROL.0.into()) < 0 && GetForegroundWindow() == self.window };
        let held = held && !self.data.procs.is_empty() && self.dialog.is_none();
        let (mut lists, mut filled) = (false, false);
        for update in self.collector.take() {
            match update {
                Update::Totals(totals) => {
                    self.data.memory_total = totals.memory.total;
                    if !totals.quick {
                        self.data.link = totals.adapters.iter().map(|adapter| adapter.link).max().unwrap_or(0);
                    }
                    self.performance.update(*totals);
                    self.repaint();
                }
                Update::Facts(facts) => self.performance.facts = *facts,
                Update::Processes(_) if held => {}
                Update::Connections(_) if held && !self.data.connections.is_empty() => {}
                Update::Processes(moment) => {
                    self.gpu = moment.gpu;
                    self.data.set_processes(moment.procs, moment.windows, moment.network);
                    (lists, filled) = (true, true);
                }
                Update::Services(services) => {
                    self.data.set_services(services);
                    lists = true;
                }
                Update::Connections(connections) => {
                    self.data.connections = connections;
                    self.look_up();
                    lists = true;
                }
                Update::Sessions(sessions) => {
                    self.data.sessions = sessions;
                    lists = true;
                }
                Update::File(file, info) => {
                    self.data.files.insert(file, info);
                    lists = true;
                }
                Update::Host(address, name) => {
                    self.data.hosts.insert(address, name);
                    lists = true;
                }
                Update::Startup(items, firmware) => {
                    for file in items.iter().filter_map(startup_file).filter(|_| cfg!(not(feature = "demo"))) {
                        self.collector.file(&file);
                    }
                    self.data.startup = items;
                    self.firmware = firmware;
                    lists = true;
                }
                Update::History(Ok(usages), cpu) => {
                    for usage in usages.iter().filter(|usage| usage.picture.is_none() && cfg!(not(feature = "demo"))) {
                        self.collector.file(&usage.source);
                    }
                    self.data.history = usages;
                    self.history_state = HistoryState::Ready { cpu };
                    lists = true;
                }
                Update::History(Err(error), cpu) => {
                    // Without the processor times, the networks may still be there.
                    if cpu && !self.data.history.is_empty() {
                        self.history_state = HistoryState::Ready { cpu: false };
                        self.say("The processor times could not be read", &error);
                    } else {
                        self.history_state = HistoryState::Failed(error);
                    }
                    self.repaint();
                }
                Update::Done(done) => self.done(done),
            }
        }
        if lists {
            self.fill();
            self.repaint();
        }
        filled
    }

    fn done(&mut self, done: Done) {
        match done {
            Done::Quiet => {}
            Done::Say { title, text } => self.say(&title, &text),
            Done::Denied { what } => self.denied(&what),
            Done::Dump(path) => self.dialog = Some(Dialog::Dump(path)),
            Done::Chains(name, chains) => self.dialog = Some(Dialog::Chains(name, chains)),
        }
        if self.page == Page::Startup {
            self.read_startup();
        }
        self.collector.refresh();
        self.repaint();
    }

    /// Host names are only asked for when somebody turned that on.
    pub fn look_up(&mut self) {
        if !self.settings.host_names {
            return;
        }
        for (address, _) in self.data.connections.iter().filter_map(|connection| connection.ends.remote) {
            if !self.data.hosts.contains_key(&address) && !address.is_unspecified() && !address.is_loopback() {
                self.collector.host(address);
            }
        }
    }

    // ---- Drawing ----

    pub fn repaint(&self) {
        if !self.window.is_invalid() && !self.minimized {
            let _ = unsafe { InvalidateRect(Some(self.window), None, false) };
        }
    }

    fn repaint_part(&self, area: Rect) {
        let scale = self.scale();
        let area = RECT {
            left: (area.x * scale).floor() as i32 - 3,
            top: (area.y * scale).floor() as i32 - 3,
            right: (area.right() * scale).ceil() as i32 + 3,
            bottom: (area.bottom() * scale).ceil() as i32 + 3,
        };
        let _ = unsafe { InvalidateRect(Some(self.window), Some(&area), false) };
    }

    pub fn paint(&mut self) {
        let Some(mut painter) = self.painter.take() else { return };
        let back = self.theme.back;
        task_manager::sys::costs::part("drawing", || {
            painter.paint(self.window, back, |p, client| self.draw(p, client))
        });
        self.painter = Some(painter);
    }

    /// Draws once while nobody can see it. Loading fonts takes most of the time of the first picture.
    pub fn rehearse(&mut self) {
        let Some(mut painter) = self.painter.take() else { return };
        let back = self.theme.back;
        painter.rehearse(self.window, back, |p, client| {
            self.draw(p, client);
            let all = "ABCDEFGHIJKLMNOPQRSTUVWXYZ abcdefghijklmnopqrstuvwxyz 0123456789 .,%()-/";
            for font in [Font::Body, Font::Small] {
                p.text(all, client, font, Align::Left, self.theme.text);
            }
        });
        self.painter = Some(painter);
    }

    fn draw(&mut self, p: &mut Painter, client: Rect) {
        if self.dialog.is_some()
            && matches!(self.focus, Act::List | Act::Tab(_) | Act::Do(_) | Act::Menu(_) | Act::Side(_))
        {
            self.focus = Act::Ok;
        }
        let mut f = Frame {
            p,
            t: self.theme,
            areas: Vec::with_capacity(256),
            hover: self.hover.clone(),
            press: self.press.clone(),
            focus: self.keyboard.then(|| self.focus.clone()),
        };
        if self.settings.fewer {
            self.draw_fewer(&mut f, client);
        } else {
            let body = rect(0.0, TOP, client.w, client.h - TOP - BOTTOM);
            self.draw_page(&mut f, body);
            self.draw_top(&mut f, rect(0.0, 0.0, client.w, TOP));
            self.draw_bottom(&mut f, rect(0.0, client.h - BOTTOM, client.w, BOTTOM));
        }
        self.fields.clear();
        if self.dialog.is_some() {
            f.areas.clear();
            f.p.fill(client, self.theme.veil());
            f.area(client, Act::Nothing);
            self.draw_dialog(&mut f, client);
        }
        self.draw_above(&mut f, client);
        self.areas = f.areas;
    }

    fn draw_top(&mut self, f: &mut Frame, area: Rect) {
        let t = f.t;
        f.area(area, Act::Nothing);
        f.p.line(area.x, area.bottom() - f.p.hair(), area.w, false, t.line);
        let widths: Vec<f32> = Page::TABS.iter().map(|page| f.p.width(page.title(), Font::Tab)).collect();
        let icons = 72.0;
        let room = area.w - icons - 20.0 - widths.iter().sum::<f32>();
        // The words come first, then the search field gets what is left.
        let padding = ((room - 170.0) / 16.0).clamp(6.0, 11.0);
        let mut x = 4.0;
        let mut under = (self.under.0, 0.0);
        for (page, width) in Page::TABS.into_iter().zip(widths) {
            let tab = rect(x, 0.0, width + 2.0 * padding, area.h - 1.0);
            let act = Act::Tab(page);
            f.shade(tab, 0.0, &act);
            let color = if page == self.page { t.text } else { t.dim };
            f.p.text(page.title(), tab, Font::Tab, Align::Middle, color);
            if f.focus.as_ref() == Some(&act) {
                f.p.outline(tab.inside(2.0, 4.0), RADIUS, t.text);
            }
            if page == self.page {
                under = (x + padding, width);
            }
            f.area(tab, act).stop = true;
            x += width + 2.0 * padding;
        }
        let (from, part) = match self.slide {
            Some((from, since)) if from.1 > 0.0 && self.animations => (from, ease(since, SLIDE)),
            _ => (under, 1.0),
        };
        let shown = (from.0 + (under.0 - from.0) * part, from.1 + (under.1 - from.1) * part);
        self.under = shown;
        if shown.1 > 1.0 {
            f.p.fill(rect(shown.0, area.h - 3.0, shown.1, 2.0), t.accent);
        }

        let settings = rect(area.w - 36.0, 4.0, 32.0, 32.0);
        let more = rect(area.w - 70.0, 4.0, 32.0, 32.0);
        f.icon_button(more, icon::MORE, Act::Menu(Menu::More), "More options");
        if self.page == Page::Settings {
            f.p.round(settings, RADIUS, t.select);
        }
        f.icon_button(settings, icon::SETTINGS, Act::Do(Command::Open(Page::Settings)), "Settings");

        self.search_field = Rect::default();
        if has_list(self.page) {
            let width = (more.x - x - 16.0).clamp(80.0, 210.0);
            let field = rect(more.x - width - 8.0, 7.0, width, 26.0);
            let busy = self.searching();
            let act = Act::Search;
            f.p.round(field, RADIUS, t.field);
            let line = if busy {
                t.accent
            } else if f.hovers(&act) {
                t.dim
            } else {
                t.button_line
            };
            f.p.outline(field, RADIUS, line);
            f.p.text(icon::SEARCH, rect(field.x + 6.0, field.y, 16.0, 26.0), Font::MiddleIcon, Align::Middle, t.dim);
            if !busy && self.options.search.is_empty() {
                let text = rect(field.x + 27.0, field.y, field.w - 30.0, 26.0);
                f.p.text("Search (Ctrl+F)", text, Font::Body, Align::Left, t.dim);
            } else if self.dialog.is_some() {
                // The field itself is hidden behind a dialog.
                let text = rect(field.x + 27.0, field.y, field.w - 52.0, 26.0);
                f.p.text(&self.options.search, text, Font::Body, Align::Left, t.text);
            }
            f.area(field, act).pointer = Pointer::Text;
            let mut inner = rect(field.x + 26.0, field.y + 5.0, field.w - 32.0, 16.0);
            if !self.options.search.is_empty() {
                let clear = rect(field.right() - 24.0, field.y + 2.0, 22.0, 22.0);
                f.shade(clear, 2.0, &Act::ClearSearch);
                f.p.text(icon::CLOSE, clear, Font::SmallIcon, Align::Middle, t.dim);
                f.area(clear, Act::ClearSearch);
                inner.w -= 18.0;
            }
            self.search_field = inner;
        }
    }

    pub fn searching(&self) -> bool {
        super::searching()
    }

    /// What the button at the bottom does, and whether it can now.
    fn main_action(&self) -> Option<(&'static str, Command, bool)> {
        let table = self.tables.get(&if self.settings.fewer { Page::Processes } else { self.page })?;
        let first = table.chosen().next();
        let real = first.and_then(|item| self.data.process_of(item)).is_some_and(|process| real(process.id.pid));
        match self.page {
            _ if self.settings.fewer => Some(("End task", Command::End, first.is_some())),
            Page::Processes => {
                let explorer = first.is_some_and(|item| self.is_explorer(item));
                let single = table.chosen().count() == 1;
                if explorer && single {
                    return Some(("Restart", Command::RestartExplorer, true));
                }
                let service = matches!(first, Some(Item::Service(_)));
                Some(("End task", Command::End, real && !service))
            }
            Page::Network => Some(("End process", Command::End, real)),
            Page::Details => Some(("End task", Command::End, real)),
            Page::Users => match first {
                Some(Item::Proc(_)) => Some(("End task", Command::End, real)),
                _ => Some(("Disconnect", Command::Disconnect, first.is_some())),
            },
            Page::Startup => {
                let on = matches!(first, Some(&Item::Startup(i)) if self.data.startup[i].enabled);
                Some(if on || first.is_none() {
                    ("Disable", Command::Startup(false), first.is_some())
                } else {
                    ("Enable", Command::Startup(true), true)
                })
            }
            _ => None,
        }
    }

    pub fn is_explorer(&self, item: &Item) -> bool {
        matches!(item, Item::Group(_) | Item::Proc(_))
            && self.data.process_of(item).and_then(|p| p.info.path.as_deref()).is_some_and(actions::is_explorer)
    }

    fn draw_bottom(&mut self, f: &mut Frame, area: Rect) {
        let t = f.t;
        f.area(area, Act::Nothing);
        f.p.fill(area, t.bar);
        f.p.line(area.x, area.y, area.w, false, t.line);
        let act = Act::Do(Command::Toggle(Switch::Fewer));
        self.draw_fold(f, rect(area.x + 10.0, area.y + 9.0, 0.0, 28.0), "Fewer details", icon::UP_CIRCLE, act);

        let mut x = area.x + 140.0;
        let y = area.y + 9.0;
        let link = match self.page {
            Page::Performance => Some(("Open Resource Monitor", Command::ResourceMonitor)),
            Page::Services => Some(("Open Services", Command::ManageServices)),
            Page::Users => Some(("Manage user accounts", Command::ManageAccounts)),
            _ => None,
        };
        if let Some((label, command)) = link {
            f.link(rect(x, y, 200.0, 28.0), label, Act::Do(command));
            x += f.p.width(label, Font::Body) + 24.0;
        }
        let needs = self.needs_admin();
        if let Some(text) = needs {
            let width = f.p.width(text, Font::Body);
            f.p.text(icon::SHIELD, rect(x, y, 16.0, 28.0), Font::Icon, Align::Middle, t.dim);
            x += 22.0;
            f.p.text(text, rect(x, y, width, 28.0), Font::Body, Align::Left, t.dim);
            f.link(rect(x + width + 8.0, y, 180.0, 28.0), "Restart as administrator", Act::Do(Command::RestartAdmin));
        }
        if self.settings.speed.interval().is_none() && needs.is_none() {
            let text = rect(x, y, 260.0, 28.0);
            f.p.text("Paused. F5 looks again.", text, Font::Body, Align::Left, t.dim);
        }
        if let Some((label, command, enabled)) = self.main_action() {
            let width = f.button_width(label);
            f.button(
                rect(area.right() - width - 12.0, area.y + 9.0, width, 28.0),
                label,
                Act::Do(command),
                enabled,
                false,
            );
        }
    }

    /// What stays empty without administrator rights on this page.
    fn needs_admin(&self) -> Option<&'static str> {
        if self.elevated {
            return None;
        }
        match self.page {
            Page::Network if self.shows(&["sent", "received"]) => Some("Speeds need administrator rights."),
            Page::Processes | Page::Users if self.shows(&["network"]) => Some("Network needs administrator rights."),
            _ => None,
        }
    }

    fn draw_fold(&self, f: &mut Frame, at: Rect, label: &str, symbol: &str, act: Act) {
        let area = rect(at.x, at.y, f.p.width(label, Font::Body) + 36.0, at.h);
        f.shade(area, RADIUS, &act);
        f.p.text(symbol, rect(area.x + 6.0, area.y, 16.0, area.h), Font::Icon, Align::Middle, f.t.text);
        f.p.text(label, rect(area.x + 28.0, area.y, area.w - 28.0, area.h), Font::Body, Align::Left, f.t.text);
        if f.focus.as_ref() == Some(&act) {
            f.p.outline(area, RADIUS, f.t.text);
        }
        f.area(area, act).stop = true;
    }

    fn draw_fewer(&mut self, f: &mut Frame, client: Rect) {
        let t = f.t;
        let list = rect(0.0, 6.0, client.w, client.h - BOTTOM - 6.0);
        let table = self.tables.get_mut(&Page::Processes).expect("the page has a list");
        let width = table.look.width[0];
        let shown = table.look.shown.clone();
        table.look.shown.fill(false);
        let empty = if self.first_list.is_some() { "There are no running apps" } else { "" };
        table.draw(f, list, &self.data, &self.options, None, empty, |_| None);
        table.look.shown = shown;
        table.look.width[0] = width;
        let area = rect(0.0, client.h - BOTTOM, client.w, BOTTOM);
        f.area(area, Act::Nothing);
        f.p.fill(area, t.bar);
        f.p.line(0.0, area.y, area.w, false, t.line);
        let act = Act::Do(Command::Toggle(Switch::Fewer));
        self.draw_fold(f, rect(10.0, area.y + 9.0, 0.0, 28.0), "More details", icon::DOWN_CIRCLE, act);
        let enabled = self.main_action().is_some_and(|(_, _, enabled)| enabled);
        let button = rect(area.right() - 96.0, area.y + 9.0, 84.0, 28.0);
        f.button(button, "End task", Act::Do(Command::End), enabled, false);
    }

    fn draw_page(&mut self, f: &mut Frame, area: Rect) {
        let t = f.t;
        let mut list = area;
        match self.page {
            Page::Performance => {
                return self.performance.page(f, area, &self.settings, self.mouse);
            }
            Page::Settings => return self.draw_settings(f, area),
            Page::Network => {
                let height = ADAPTER.min(area.h * 0.45);
                self.performance.network(f, rect(area.x, area.y, area.w, height), &self.settings, self.mouse);
                self.draw_tools(f, rect(area.x, area.y + height, area.w, TOOLS));
                list = rect(area.x, area.y + height + TOOLS, area.w, area.h - height - TOOLS);
            }
            Page::Startup | Page::History => {
                let strip = rect(area.x + 12.0, area.y, area.w - 24.0, 34.0);
                f.area(rect(area.x, area.y, area.w, 34.0), Act::Nothing);
                self.draw_strip(f, strip);
                list = rect(area.x, area.y + 34.0, area.w, area.h - 34.0);
                f.p.line(area.x, list.y, area.w, false, t.line);
            }
            _ => {}
        }
        let (totals, gpu) = (&self.performance.totals, self.gpu);
        let sums = |column: &str| match column {
            "cpu" => totals.cpu.total.map(|load| load.all),
            "memory" if totals.memory.total > 0 => Some(totals.memory.percent()),
            "disk" => totals.disk(),
            "network" => totals.network(),
            // The processes together, so that the rows below add up to it.
            "gpu" => gpu.or(totals.gpu()),
            _ => None,
        };
        let tall = matches!(self.page, Page::Processes | Page::Users);
        let traced = self.elevated;
        let network = self.page == Page::Network;
        let history = self.page == Page::History;
        let note = move |column: &str| {
            let speed = if network { matches!(column, "sent" | "received") } else { column == "network" };
            (speed && !traced && !history).then_some("(admin)")
        };
        let empty = self.empty_text();
        let Some(table) = self.tables.get_mut(&self.page) else { return };
        table.draw(f, list, &self.data, &self.options, tall.then_some(&sums), &empty, note);
    }

    fn empty_text(&self) -> String {
        if !self.options.search.is_empty() {
            return format!("Nothing found for \u{201c}{}\u{201d}", self.options.search);
        }
        match (self.page, &self.history_state) {
            (Page::History, HistoryState::Failed(error)) => format!("Windows gave no numbers: {error}"),
            (Page::History, HistoryState::Ready { .. }) => "Windows has not counted anything yet".into(),
            (Page::History, _) => "Reading\u{2026}".into(),
            (Page::Network, _) if self.options.filter != Filter::All || self.options.state.is_some() => {
                "No connection passes the filter".into()
            }
            _ => String::new(),
        }
    }

    /// The line above the lists of the pages App history and Startup.
    fn draw_strip(&mut self, f: &mut Frame, area: Rect) {
        let t = f.t;
        if self.page == Page::Startup {
            let known = self.firmware.map(|ms| format!("Last BIOS time: {:.1} seconds", f64::from(ms) / 1000.0));
            f.p.text(&known.unwrap_or_default(), area, Font::Body, Align::Right, t.dim);
            let measured = self.data.startup.iter().any(|item| item.cost.is_some());
            if !self.elevated && !measured && !self.data.startup.is_empty() {
                let text = "Startup impact needs administrator rights.";
                let width = f.p.width(text, Font::Body);
                f.p.text(icon::SHIELD, rect(area.x, area.y, 16.0, area.h), Font::Icon, Align::Middle, t.dim);
                f.p.text(text, rect(area.x + 22.0, area.y, width, area.h), Font::Body, Align::Left, t.dim);
                let link = rect(area.x + width + 30.0, area.y, 170.0, area.h);
                f.link(link, "Restart as administrator", Act::Do(Command::RestartAdmin));
            }
            return;
        }
        let text = "Network use of the last 30 days, as Windows has counted it.";
        let width = f.p.width(text, Font::Body);
        f.p.text(text, area, Font::Body, Align::Left, t.dim);
        let link = rect(area.x + width + 10.0, area.y, 260.0, area.h);
        match self.history_state {
            HistoryState::Ready { cpu: false } if self.elevated => {
                f.link(link, "Read CPU times too", Act::Do(Command::History));
            }
            HistoryState::Ready { cpu: false } | HistoryState::Failed(_) if !self.elevated => {
                let label = "CPU times: restart as administrator";
                f.link(link, label, Act::Do(Command::RestartAdmin));
            }
            HistoryState::Reading if !self.data.history.is_empty() => {
                f.p.text("Reading\u{2026}", link, Font::Body, Align::Left, t.dim);
            }
            _ => {}
        }
    }

    /// Filters over the list of connections.
    fn draw_tools(&mut self, f: &mut Frame, area: Rect) {
        let t = f.t;
        f.area(area, Act::Nothing);
        f.p.line(area.x, area.y, area.w, false, t.line);
        f.p.line(area.x, area.bottom() - f.p.hair(), area.w, false, t.line);
        let (mut x, y) = (area.x + 14.0, area.y + 7.0);
        for (filter, label) in [(Filter::All, "All"), (Filter::Tcp, "TCP"), (Filter::Udp, "UDP")] {
            let act = Act::Do(Command::Filter(filter));
            let place = rect(x, y, 46.0, 24.0);
            let on = self.options.filter == filter;
            if on {
                f.p.round(place, RADIUS, t.select);
            }
            f.shade(place, RADIUS, &act);
            f.p.text(label, place, Font::Body, Align::Middle, if on { t.text } else { t.dim });
            if f.focus.as_ref() == Some(&act) {
                f.p.outline(place, RADIUS, t.text);
            }
            f.area(place, act).stop = true;
            x += 48.0;
        }
        x += 8.0;
        let state = match self.options.state {
            Some(state) => state_name(state),
            None => "Any state",
        };
        f.choice(rect(x, y, 126.0, 24.0), state, Act::Menu(Menu::State));
        x += 142.0;
        let group = Act::Do(Command::Toggle(Switch::ByProcess));
        x += f.check(x, y, "Group by process", self.settings.by_process, group, true) + 16.0;
        let names = Act::Do(Command::Toggle(Switch::HostNames));
        x += f.check(x, y, "Host names", self.settings.host_names, names, true) + 12.0;
        let place = f.areas.last_mut().expect("the box was just drawn");
        place.tip = Some("Asks your DNS server for the name of every address".into());
        let table = &self.tables[&Page::Network];
        let count = table.items.iter().filter(|item| matches!(item, Item::Connection(_))).count();
        let text = match count {
            1 => "1 connection".into(),
            _ => format!("{} connections", task_manager::text::count(count as u64)),
        };
        let width = area.right() - x - 14.0;
        if width > 90.0 {
            f.p.text(&text, rect(x, y, width, 24.0), Font::Body, Align::Right, t.dim);
        }
    }

    /// What floats over everything: a tip, and "Copied".
    fn draw_above(&mut self, f: &mut Frame, client: Rect) {
        let t = f.t;
        if let Some((text, at)) = &self.tip {
            let width = text.lines().map(|line| f.p.width(line, Font::Body)).fold(0.0, f32::max).min(520.0);
            let height = f.p.height(text, Font::Body, width + 1.0);
            let x = (at.0 + 2.0).min(client.w - width - 20.0).max(4.0);
            let mut y = at.1 + 22.0;
            if y + height + 12.0 > client.h {
                y = (at.1 - height - 16.0).max(2.0);
            }
            let place = rect(x, y, width + 17.0, height + 9.0);
            f.p.fill(place, t.bar);
            f.p.outline(place, 0.0, t.button_line);
            f.p.paragraph(text, rect(x + 8.0, y + 4.0, width + 1.0, height), Font::Body, t.text);
        }
        if let Some(note) = &self.note {
            let left = NOTE.saturating_sub(note.since.elapsed());
            let part = if self.animations { (left.as_secs_f32() / FADE.as_secs_f32()).min(1.0) } else { 1.0 };
            let width = f.p.width(&note.text, Font::Body) + 40.0;
            let x = (note.at.0 + 10.0).min(client.w - width - 6.0).max(4.0);
            let y = (note.at.1 - 34.0).max(4.0);
            let place = rect(x, y, width, 26.0);
            f.p.round(place, RADIUS, t.text.alpha(0.9 * part));
            let color = t.back.alpha(part);
            f.p.text(icon::CHECK, rect(x + 9.0, y, 12.0, 26.0), Font::SmallIcon, Align::Middle, color);
            f.p.text(&note.text, rect(x + 28.0, y, width - 30.0, 26.0), Font::Body, Align::Left, color);
        }
    }

    // ---- Movement ----

    /// Runs `step` every few milliseconds until nothing moves.
    pub fn animate(&mut self) {
        if !self.animating && !self.window.is_invalid() {
            self.animating = true;
            self.stepped = Instant::now();
            unsafe { SetTimer(Some(self.window), super::MOVE, USER_TIMER_MINIMUM, None) };
        }
    }

    pub fn step(&mut self) {
        let mut moves = false;
        let smooth = self.animations;
        // By the time that has passed, so that a slow computer takes larger steps and not longer.
        let passed = std::mem::replace(&mut self.stepped, Instant::now()).elapsed().as_secs_f32().max(0.01);
        let part = 1.0 - (-passed / 0.035).exp();
        if let Some(table) = self.table() {
            let left = table.goal - table.list.scroll;
            if left != 0.0 {
                table.list.scroll =
                    if left.abs() < 0.6 || !smooth { table.goal } else { table.list.scroll + left * part };
                moves = true;
            }
        }
        if let Some((_, since)) = self.slide {
            if since.elapsed() >= SLIDE || !self.animations {
                self.slide = None;
            }
            moves = true;
        }
        if let Some(note) = &self.note {
            let age = note.since.elapsed();
            if age >= NOTE {
                self.note = None;
            }
            // It stands still until it fades.
            if age >= NOTE || (smooth && age + FADE >= NOTE) {
                self.repaint();
            }
        }
        if moves {
            self.repaint();
            self.track();
        } else if self.note.is_none() {
            self.animating = false;
            let _ = unsafe { KillTimer(Some(self.window), super::MOVE) };
        }
    }

    pub fn copied(&mut self, text: &str) {
        if super::set_clipboard(self.window, text) {
            let at = if self.keyboard { (20.0, 80.0) } else { self.mouse };
            self.note = Some(Note { text: "Copied".into(), at, since: Instant::now() });
            self.tip = None;
            self.animate();
            self.repaint();
        } else {
            self.say("The text could not be copied", "Another program holds the clipboard. Please try again.");
        }
    }

    // ---- Mouse ----

    fn area_at(&self, x: f32, y: f32) -> Option<&Area> {
        self.areas.iter().rev().find(|area| area.rect.contains(x, y))
    }

    pub fn point(&self, x: i32, y: i32) -> (f32, f32) {
        (x as f32 / self.scale(), y as f32 / self.scale())
    }

    /// Finds out again what is under the mouse, after something moved below it.
    pub fn track(&mut self) {
        let mut point = POINT::default();
        let inside = unsafe {
            GetCursorPos(&mut point).is_ok()
                && WindowFromPoint(point) == self.window
                && ScreenToClient(self.window, &mut point).as_bool()
        };
        if inside && self.press.is_none() {
            let (x, y) = self.point(point.x, point.y);
            self.set_hover(x, y);
        }
    }

    fn set_hover(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        let new = self.area_at(x, y).map(|area| (area.act.clone(), area.rect));
        let act = new.as_ref().map(|(act, _)| act.clone());
        if act != self.hover {
            // Between cells of the same row, the row stays marked.
            let places: Vec<Rect> =
                [self.hover.clone(), act.clone()].iter().flatten().filter_map(|act| self.whole(act)).collect();
            self.hover = act;
            for place in places {
                self.repaint_part(place);
            }
        } else if let Some((Act::Graph(_), place)) = new {
            self.repaint_part(place);
        }
    }

    /// Everything that changes its look with an area.
    fn whole(&self, act: &Act) -> Option<Rect> {
        let row = match act {
            Act::Row(row) | Act::Twisty(row) | Act::Cell(row, _) => Some(*row),
            _ => None,
        };
        let place = self.areas.iter().find(|area| match (&area.act, row) {
            (Act::Row(other) | Act::Twisty(other), Some(row)) => *other == row,
            (other, _) => other == act,
        })?;
        Some(place.rect)
    }

    pub fn mouse_move(&mut self, x: f32, y: f32) {
        let moved = (x - self.mouse.0).abs() + (y - self.mouse.1).abs() > 1.0;
        if !moved {
            return;
        }
        if self.tip.take().is_some() {
            self.repaint();
        }
        let _ = unsafe { SetTimer(Some(self.window), super::REST, 550, None) };
        let Some(press) = self.press.clone() else {
            return self.set_hover(x, y);
        };
        self.mouse = (x, y);
        let grab = self.grab;
        match press {
            Act::Thumb | Act::Track => {
                if let Some(table) = self.table() {
                    if let Some((track, thumb)) = table.bar() {
                        let part = (y - grab.1) / (track.h - thumb.h).max(1.0);
                        table.goal = (grab.2 + part * table.list.furthest(ROW, table.view.h))
                            .clamp(0.0, table.list.furthest(ROW, table.view.h));
                        table.list.scroll = table.goal;
                        self.repaint();
                    }
                }
            }
            Act::ThumbAcross => {
                if let Some(table) = self.table() {
                    if let Some((track, thumb)) = table.bar_across() {
                        let part = (x - grab.0) / (track.w - thumb.w).max(1.0);
                        table.list.scroll_x = (grab.2 + part * table.furthest_x()).clamp(0.0, table.furthest_x());
                        self.repaint();
                    }
                }
            }
            Act::Edge(column) => {
                if let Some(table) = self.table() {
                    table.look.resize(column, grab.2 + x - grab.0);
                    self.repaint();
                }
            }
            Act::Header(column) if column != 0 => {
                let far = (x - grab.0).abs() > 6.0;
                if let Some(table) = self.table().filter(|table| far || table.drag.is_some()) {
                    table.drag = Some((column, x));
                    self.repaint();
                }
            }
            _ => {
                let act = self.area_at(x, y).map(|area| area.act.clone());
                if act != self.hover {
                    self.hover = act;
                    self.repaint();
                }
            }
        }
    }

    pub fn mouse_leave(&mut self) {
        self.mouse = (-1.0, -1.0);
        self.tip = None;
        if self.press.is_none() && self.hover.take().is_some() {
            self.repaint();
        }
    }

    pub fn mouse_down(&mut self, x: f32, y: f32, twice: bool) {
        self.mouse = (x, y);
        self.keyboard = false;
        self.tip = None;
        self.later.push(Later::Focus(Focused::Window));
        let act = self.area_at(x, y).map(|area| area.act.clone());
        self.hover.clone_from(&act);
        self.press.clone_from(&act);
        let (control, shift) = keys();
        let scroll = self.table().map_or(0.0, |table| table.list.scroll);
        self.grab = (x, y, scroll);
        match act {
            Some(Act::Row(row) | Act::Cell(row, _)) => {
                self.focus = Act::List;
                if let Some(table) = self.table() {
                    table.list.click(row, control, shift);
                }
                if twice {
                    self.press = None;
                    self.double_click(row);
                }
            }
            Some(Act::Twisty(row)) => {
                self.press = None;
                self.turn(row, None);
            }
            Some(Act::List) => {
                if let Some(table) = self.table() {
                    table.list.clear();
                }
            }
            Some(Act::Track) => {
                // A click beside the handle goes there, and from then on it follows the mouse.
                if let Some(table) = self.table() {
                    if let Some((track, thumb)) = table.bar() {
                        let part = (y - track.y - thumb.h / 2.0) / (track.h - thumb.h).max(1.0);
                        table.goal = part.clamp(0.0, 1.0) * table.list.furthest(ROW, table.view.h);
                        table.list.scroll = table.goal;
                        self.grab.2 = table.goal;
                    }
                }
            }
            Some(Act::ThumbAcross) => self.grab.2 = self.table().map_or(0.0, |table| table.list.scroll_x),
            Some(Act::Edge(column)) => {
                if twice {
                    self.press = None;
                    let page = self.page;
                    if let (Some(table), Some(painter)) = (self.tables.get_mut(&page), &mut self.painter) {
                        table.fit(painter, &self.data, &self.options, column);
                    }
                } else {
                    self.grab.2 = self.table().map_or(0.0, |table| table.look.width[column]);
                }
            }
            Some(Act::Side(part)) => {
                self.performance.part = part;
                self.focus = Act::Side(part);
                if twice {
                    self.press = None;
                    let small = self.performance.summary == Summary::List;
                    self.performance.summary = if small { Summary::None } else { Summary::List };
                }
                self.ask();
            }
            Some(Act::Graph(_)) if twice && self.page == Page::Performance => {
                self.press = None;
                self.run(Command::Summary);
            }
            Some(Act::Search) => {
                self.press = None;
                self.later.push(Later::Focus(Focused::Search));
            }
            Some(Act::Field(i)) => self.later.push(Later::Focus(Focused::Field(i))),
            Some(Act::Menu(_)) => {
                // Menus open on the way down, as everywhere in Windows.
                self.press = None;
                let act = act.expect("it was matched");
                self.activate(act);
            }
            _ => {}
        }
        self.repaint();
    }

    pub fn mouse_up(&mut self, x: f32, y: f32, press: Option<Act>) {
        let Some(press) = press else { return };
        if let Act::Header(column) = press {
            let page = self.page;
            let Some(table) = self.tables.get_mut(&page) else { return };
            if let Some((column, x)) = table.drag.take() {
                let (before, _) = table.drop_place(x);
                table.look.place(column, before);
            } else if self.hover == Some(press) {
                table.look.click(column, table.columns);
                self.fill();
            }
            self.save_look();
            return self.repaint();
        }
        if let Act::Edge(_) = press {
            self.save_look();
        }
        let there = self.area_at(x, y).map(|area| area.act.clone());
        if there.as_ref() == Some(&press) {
            match &press {
                Act::Cell(row, column) => {
                    let (control, shift) = keys();
                    if !control && !shift {
                        self.copy_cell(*row, *column);
                    }
                }
                Act::Row(_) | Act::Side(_) | Act::Graph(_) | Act::List => {}
                _ => self.activate(press),
            }
        }
        self.set_hover(x, y);
        self.repaint();
    }

    pub fn wheel(&mut self, notches: f32, across: bool) {
        if self.dialog.is_some() {
            return self.dialog_wheel(notches);
        }
        self.tip = None;
        if self.page == Page::Performance && !self.settings.fewer {
            self.performance.scroll -= notches * 48.0;
            return self.repaint();
        }
        // A touchpad sends many small steps, which are smooth by themselves.
        let smooth = self.animations && notches.fract() == 0.0;
        let Some(table) = self.table() else { return };
        if across {
            table.list.scroll_x = (table.list.scroll_x - notches * 60.0).clamp(0.0, table.furthest_x());
            return self.repaint();
        }
        table.goal = (table.goal - notches * 3.0 * ROW).clamp(0.0, table.list.furthest(ROW, table.view.h));
        if smooth {
            self.animate();
        } else {
            table.list.scroll = table.goal;
            self.repaint();
            self.track();
        }
    }

    pub fn right_up(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.tip = None;
        if self.dialog.is_some() {
            return;
        }
        let act = self.area_at(x, y).map(|area| area.act.clone());
        match act {
            Some(Act::Row(row) | Act::Cell(row, _)) => {
                let column = if let Some(Act::Cell(_, column)) = act { Some(column) } else { None };
                if let Some(table) = self.table() {
                    let key = table.list.lines[row].key;
                    if !table.list.selected.contains(&key) {
                        table.list.only(key);
                    }
                    table.list.focus = Some(key);
                }
                self.repaint();
                self.row_menu(column, None);
            }
            Some(Act::Header(column)) => self.header_menu(column),
            Some(Act::Side(part)) => {
                self.performance.part = part;
                self.ask();
                self.repaint();
                self.performance_menu();
            }
            Some(_) if self.page == Page::Performance && !self.settings.fewer => self.performance_menu(),
            _ => {}
        }
    }

    /// The mouse rests: says what is there.
    pub fn rest(&mut self) {
        let _ = unsafe { KillTimer(Some(self.window), super::REST) };
        let (x, y) = self.mouse;
        if self.press.is_some() || x < 0.0 {
            return;
        }
        let Some(area) = self.area_at(x, y) else { return };
        let mut text = area.tip.clone();
        if text.is_none() && matches!(area.act, Act::Row(_) | Act::Cell(..)) {
            let page = if self.settings.fewer { Page::Processes } else { self.page };
            if let (Some(table), Some(painter)) = (self.tables.get(&page), &mut self.painter) {
                text = table.cut_text(painter, &self.data, &self.options, x, y);
            }
        }
        if let Some(text) = text {
            // Very long commands would fill the screen.
            let text =
                if text.chars().count() > 600 { text.chars().take(600).chain(['\u{2026}']).collect() } else { text };
            self.tip = Some((text, (x, y)));
            self.repaint();
        }
    }

    fn double_click(&mut self, row: usize) {
        if self.settings.fewer {
            return self.run(Command::Window(WindowOrder::Switch));
        }
        let Some(table) = self.table() else { return };
        if table.list.lines[row].open.is_some() {
            return self.turn(row, None);
        }
        if let Some(Item::Window(_)) = table.item(row) {
            self.run(Command::Window(WindowOrder::Switch));
        }
    }

    /// Opens or closes a row.
    fn turn(&mut self, row: usize, open: Option<bool>) {
        let Some(table) = self.table() else { return };
        let Some(line) = table.list.lines.get(row).copied() else { return };
        if line.open.is_none() || open == line.open {
            return;
        }
        if !table.turned.remove(&line.key) {
            table.turned.insert(line.key);
        }
        self.fill();
        self.repaint();
    }

    pub fn open_all(&mut self, open: bool) {
        let searched = !self.options.search.is_empty();
        let Some(table) = self.table() else { return };
        table.turned.clear();
        let groups = matches!(table.page, Page::Processes | Page::Users);
        // Some rows are open at first, others closed.
        let keys: Vec<Key> = table
            .list
            .lines
            .iter()
            .filter(|line| line.open.is_some() && !searched)
            .filter(|line| if groups { open && !line.title } else { !open })
            .map(|line| line.key)
            .collect();
        table.turned.extend(keys);
        self.fill();
        self.fill_opened(open);
        self.repaint();
    }

    /// Rows below a title that was closed are only known after it is open.
    fn fill_opened(&mut self, open: bool) {
        if self.page != Page::Processes || !open {
            return;
        }
        let Some(table) = self.table() else { return };
        let keys: Vec<Key> = table
            .list
            .lines
            .iter()
            .filter(|line| line.open == Some(false) && !line.title)
            .map(|line| line.key)
            .collect();
        table.turned.extend(keys);
        self.fill();
    }

    fn copy_cell(&mut self, row: usize, column: usize) {
        if let Some(text) = self.address(row, column) {
            self.copied(&text);
        }
    }

    /// What a click on a cell of a connection copies: the address, with its port if the port was clicked.
    fn address(&self, row: usize, column: usize) -> Option<String> {
        let table = self.tables.get(&self.page)?;
        let Item::Connection(i) = table.item(row)? else { return None };
        let connection = &self.data.connections[*i];
        let ends = &connection.ends;
        let port = |(address, port)| task_manager::connections::with_port(address, port);
        match table.columns[column].id {
            "local" => Some(ends.local.to_string()),
            "local_port" => Some(port((ends.local, ends.local_port))),
            "remote" => ends.remote.map(|(address, _)| address.to_string()),
            "remote_port" => ends.remote.map(port),
            id => Some(self.data.connection_text(connection, id)).filter(|text| !text.is_empty()),
        }
    }

    // ---- Keyboard ----

    pub fn key(&mut self, key: VIRTUAL_KEY, from: Focused) -> bool {
        let (control, shift) = keys();
        self.tip = None;
        if self.dialog.is_some() {
            return self.dialog_key(key, from, shift);
        }
        if control && key == VK_TAB {
            let all: Vec<Page> = Page::TABS.into_iter().chain([Page::Settings]).collect();
            let now = all.iter().position(|&page| page == self.page).unwrap_or(0);
            let next = if shift { now + all.len() - 1 } else { now + 1 } % all.len();
            self.open(all[next]);
            return true;
        }
        if control {
            match key.0 {
                n @ 0x31..=0x39 => {
                    let page = Page::TABS.into_iter().chain([Page::Settings]).nth(usize::from(n - 0x31));
                    self.open(page.expect("there are nine"));
                    return true;
                }
                0x46 if self.search_field.w > 0.0 => {
                    self.later.push(Later::Focus(Focused::Search));
                    return true;
                }
                0x4e => {
                    self.run(Command::Run);
                    return true;
                }
                _ => {}
            }
        }
        if key == VK_F5 {
            self.run(Command::Refresh);
            return true;
        }
        if from == Focused::Search {
            return match key {
                VK_ESCAPE => {
                    self.clear_search();
                    self.later.push(Later::Focus(Focused::Window));
                    true
                }
                VK_TAB | VK_RETURN | VK_DOWN => {
                    self.later.push(Later::Focus(Focused::Window));
                    self.focus = Act::List;
                    self.keyboard = true;
                    self.list_step(Step::Down, false, true);
                    self.repaint();
                    true
                }
                _ => false,
            };
        }
        match key {
            VK_TAB => self.next_stop(shift),
            VK_ESCAPE if !self.options.search.is_empty() => self.clear_search(),
            VK_RETURN | VK_SPACE if self.focus != Act::List && self.stops().contains(&self.focus) => {
                self.keyboard = true;
                self.activate(self.focus.clone());
            }
            VK_UP | VK_DOWN if self.page == Page::Performance && !self.settings.fewer => {
                let parts = self.performance.parts();
                let now = parts.iter().position(|&part| part == self.performance.part).unwrap_or(0);
                let next = if key == VK_UP { now.saturating_sub(1) } else { (now + 1).min(parts.len() - 1) };
                self.run(Command::Part(parts[next]));
            }
            VK_DELETE => {
                if let Some((_, command @ (Command::End | Command::RestartExplorer), true)) = self.main_action() {
                    self.run(command);
                }
            }
            _ if control && key.0 == 0x41 => {
                if let Some(table) = self.table() {
                    table.list.all();
                    self.repaint();
                }
            }
            _ if control && key.0 == 0x43 => self.run(Command::CopyRows),
            VK_UP => self.list_step(Step::Up, shift, false),
            VK_DOWN => self.list_step(Step::Down, shift, false),
            VK_PRIOR => self.list_step(Step::PageUp, shift, false),
            VK_NEXT => self.list_step(Step::PageDown, shift, false),
            VK_HOME => self.list_step(Step::Home, shift, false),
            VK_END => self.list_step(Step::End, shift, false),
            VK_LEFT | VK_RIGHT => self.fold(key == VK_RIGHT),
            _ => return false,
        }
        true
    }

    /// Alt with a letter, as in the original.
    pub fn alt(&mut self, letter: u8) -> bool {
        if self.dialog.is_some() {
            return false;
        }
        match letter {
            b'E' | b'D' => {
                let Some((_, command, true)) = self.main_action() else { return false };
                let disables = matches!(command, Command::Startup(_) | Command::Disconnect);
                if disables != (letter == b'D') {
                    return false;
                }
                self.run(command);
                true
            }
            _ => false,
        }
    }

    fn list_step(&mut self, step: Step, shift: bool, keep: bool) {
        self.keyboard = true;
        self.focus = Act::List;
        let Some(table) = self.table() else { return };
        if keep && table.list.focus.is_some() {
            return;
        }
        let page = table.page_rows();
        if let Some(row) = table.list.step(step, page, shift) {
            table.show(row);
        }
        self.animate();
        self.repaint();
    }

    /// The arrows to the left and to the right close and open rows.
    fn fold(&mut self, open: bool) {
        let Some(table) = self.table() else { return };
        let Some(row) = table.list.focus.and_then(|key| table.list.place(key)) else { return };
        let line = table.list.lines[row];
        if line.open == Some(!open) {
            return self.turn(row, Some(open));
        }
        if !open && line.depth > 0 {
            let above = (0..row).rev().find(|&above| table.list.lines[above].depth < line.depth);
            if let Some(above) = above {
                table.list.only(table.list.lines[above].key);
                table.show(above);
                self.animate();
                self.repaint();
            }
        }
    }

    pub fn typed(&mut self, letter: char) {
        if letter.is_control() || self.dialog.is_some() || self.focus != Act::List {
            return;
        }
        if letter == ' ' && self.typed.0.is_empty() {
            return;
        }
        let recent = self.typed.1.is_some_and(|at| at.elapsed() < Duration::from_secs(1));
        if !recent {
            self.typed.0.clear();
        }
        self.typed.0.push(letter);
        self.typed.1 = Some(Instant::now());
        let typed = self.typed.0.clone();
        let page = if self.settings.fewer { Page::Processes } else { self.page };
        let Some(table) = self.tables.get_mut(&page) else { return };
        let (data, options, items) = (&self.data, &self.options, &table.items);
        let name = |line: &task_manager::table::Line| data.cell(page, &items[line.item], "name", options).text;
        if let Some(row) = table.list.find(&typed, name) {
            table.show(row);
            self.keyboard = true;
            self.animate();
            self.repaint();
        }
    }

    fn stops(&self) -> Vec<Act> {
        self.areas.iter().filter(|area| area.stop).map(|area| area.act.clone()).collect()
    }

    pub fn next_stop(&mut self, back: bool) {
        let stops = self.stops();
        if stops.is_empty() {
            return;
        }
        let now = stops.iter().position(|stop| *stop == self.focus);
        let next = match (now, back) {
            (None, _) => 0,
            (Some(now), false) => (now + 1) % stops.len(),
            (Some(now), true) => (now + stops.len() - 1) % stops.len(),
        };
        self.focus = stops[next].clone();
        self.keyboard = true;
        if let Act::Field(i) = self.focus {
            self.later.push(Later::Focus(Focused::Field(i)));
        } else {
            self.later.push(Later::Focus(Focused::Window));
        }
        self.repaint();
    }

    pub fn set_search(&mut self, text: &str) {
        let text = text.trim().to_lowercase();
        if text != self.options.search {
            self.options.search = text;
            if let Some(table) = self.table() {
                table.list.scroll = 0.0;
                table.goal = 0.0;
            }
            self.fill();
            self.repaint();
        }
    }

    pub fn clear_search(&mut self) {
        super::clear_search();
        self.set_search("");
        self.repaint();
    }

    pub fn save_look(&mut self) {
        let page = self.page;
        if let Some(table) = self.tables.get(&page) {
            self.settings.columns.insert(page.id().into(), table.look.write(table.columns));
        }
        self.save_soon();
        self.ask();
    }

    pub fn save_soon(&self) {
        if !self.window.is_invalid() {
            unsafe { SetTimer(Some(self.window), super::SAVE, 800, None) };
        }
    }

    /// A process of the first selected row, and the row.
    pub fn first(&self) -> Option<(Item, Proc)> {
        let page = if self.settings.fewer { Page::Processes } else { self.page };
        let item = self.tables.get(&page)?.chosen().next()?.clone();
        let process = self.data.process_of(&item)?.clone();
        Some((item, process))
    }
}

/// From 0 to 1, fast at first.
fn ease(since: Instant, length: Duration) -> f32 {
    let part = (since.elapsed().as_secs_f32() / length.as_secs_f32()).min(1.0);
    1.0 - (1.0 - part).powi(3)
}

/// Whether Ctrl and Shift are down.
pub fn keys() -> (bool, bool) {
    unsafe { (GetKeyState(VK_CONTROL.0.into()) < 0, GetKeyState(VK_SHIFT.0.into()) < 0) }
}
