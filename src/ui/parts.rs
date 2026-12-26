//! The small things that every page is made of: buttons, boxes, links. Drawing one also says where it is.

use task_manager::model::INTERRUPTS;
use task_manager::pages::Filter;
use task_manager::settings::{CpuView, Page, Speed};
use task_manager::sys::services::Order;

use super::draw::{Align, Font, Painter, Rect, icon, rect};
use super::theme::Theme;

/// One of the things on the page Performance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Part {
    #[default]
    Cpu,
    Memory,
    Disk(u32),
    Net(u64),
    Gpu(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowOrder {
    Switch,
    Front,
    Minimize,
    Maximize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    Topmost,
    MinimizeOnUse,
    HideMinimized,
    Tray,
    ByType,
    Suspended,
    FullNames,
    MemoryPercent,
    NetworkPercent,
    Kernel,
    SmallGraphs,
    ByProcess,
    HostNames,
    Fewer,
}

/// What a menu entry, a button or a key does.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Open(Page),
    Run,
    Refresh,
    Speed(Speed),
    Toggle(Switch),
    OpenAll(bool),
    About,
    RestartAdmin,
    Exit,
    Show,

    End,
    EndTree,
    RestartExplorer,
    /// Said yes in the window that asked.
    Kill(Vec<(u32, u64)>),
    Efficiency(bool),
    Dump,
    Chains,
    Virtualization(bool),
    Priority(usize),
    Affinity,
    GoDetails,
    GoProcess,
    GoServices,
    OpenFile,
    SearchOnline,
    Properties,
    Window(WindowOrder),
    CopyRows,
    Copy(String),

    Columns,
    HideColumn(usize),
    DefaultColumns,

    Service(Order),
    ManageServices,
    Startup(bool),
    History,
    Disconnect,
    SignOff,
    Connect,
    Send,
    ManageAccounts,

    Part(Part),
    CpuView(CpuView),
    Engine(usize, usize),
    Summary,
    CopyPerformance,
    ResourceMonitor,
    NetworkDetails,

    Filter(Filter),
    State(Option<u32>),
    FirstPage(Option<Page>),
    Replace(bool),
}

/// What is at a place in the window.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Nothing,
    /// The list, for the keyboard.
    List,
    Tab(Page),
    Search,
    ClearSearch,
    /// Opens a menu below itself.
    Menu(Menu),
    Header(usize),
    Edge(usize),
    Row(usize),
    Twisty(usize),
    /// A place in the row whose text can be copied.
    Cell(usize, usize),
    Thumb,
    ThumbAcross,
    Track,
    Graph(usize),
    Side(Part),
    Do(Command),

    Ok,
    Cancel,
    Check(usize),
    CheckAll,
    Field(usize),
    Browse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Menu {
    More,
    Adapter,
    State,
    Speed,
    FirstPage,
    Engine(usize),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pointer {
    #[default]
    Arrow,
    Hand,
    Resize,
    Text,
}

pub struct Area {
    pub rect: Rect,
    pub act: Act,
    pub tip: Option<String>,
    pub pointer: Pointer,
    /// The Tab key stops here.
    pub stop: bool,
}

pub struct Frame<'a> {
    pub p: &'a mut Painter,
    pub t: Theme,
    pub areas: Vec<Area>,
    pub hover: Option<Act>,
    pub press: Option<Act>,
    /// Where the keyboard is, once it is used.
    pub focus: Option<Act>,
}

pub const RADIUS: f32 = 3.0;

impl Frame<'_> {
    pub fn area(&mut self, rect: Rect, act: Act) -> &mut Area {
        self.areas.push(Area { rect, act, tip: None, pointer: Pointer::Arrow, stop: false });
        self.areas.last_mut().expect("it was just added")
    }

    pub fn hovers(&self, act: &Act) -> bool {
        self.hover.as_ref() == Some(act) && self.press.as_ref().is_none_or(|press| press == act)
    }
    pub fn presses(&self, act: &Act) -> bool {
        self.press.as_ref() == Some(act) && self.hover.as_ref() == Some(act)
    }

    fn ring(&mut self, area: Rect, act: &Act) {
        if self.focus.as_ref() == Some(act) {
            let color = self.t.text;
            self.p.outline(area.inside(-2.0, -2.0), RADIUS + 1.0, color);
        }
    }

    /// The gray behind things that the mouse is on.
    pub fn shade(&mut self, area: Rect, radius: f32, act: &Act) {
        if self.presses(act) {
            self.p.round(area, radius, self.t.press);
        } else if self.hovers(act) {
            self.p.round(area, radius, self.t.hover);
        }
    }

    pub fn button(&mut self, area: Rect, label: &str, act: Act, enabled: bool, main: bool) {
        let t = self.t;
        let main = main && enabled;
        let (back, line, text) = match (main, enabled) {
            (true, _) => (t.accent, t.accent, t.on_accent),
            (_, true) => (t.button, t.button_line, t.text),
            _ => (t.bar, t.line, t.off),
        };
        self.p.round(area, RADIUS, back);
        if enabled {
            if main && (self.hovers(&act) || self.presses(&act)) {
                let part = if self.presses(&act) { 0.2 } else { 0.1 };
                self.p.round(area, RADIUS, t.on_accent.alpha(part));
            } else if !main {
                self.shade(area, RADIUS, &act);
            }
        }
        self.p.outline(area, RADIUS, line);
        self.p.text(label, area.inside(6.0, 0.0), Font::Body, Align::Middle, text);
        if enabled {
            self.ring(area, &act);
            self.area(area, act).stop = true;
        }
    }

    /// Wide enough for its text.
    pub fn button_width(&mut self, label: &str) -> f32 {
        (self.p.width(label, Font::Body) + 28.0).max(84.0)
    }

    pub fn icon_button(&mut self, area: Rect, symbol: &str, act: Act, tip: &str) {
        self.shade(area, RADIUS, &act);
        self.p.text(symbol, area, Font::Icon, Align::Middle, self.t.text);
        self.ring(area.inside(2.0, 2.0), &act);
        let place = self.area(area, act);
        place.stop = true;
        place.tip = Some(tip.into());
    }

    /// Answers how wide it is.
    pub fn check(&mut self, x: f32, y: f32, label: &str, on: bool, act: Act, enabled: bool) -> f32 {
        let t = self.t;
        let width = 26.0 + self.p.width(label, Font::Body);
        let area = rect(x, y, width, 24.0);
        let square = rect(x, y + 4.0, 16.0, 16.0);
        let line = if !enabled {
            t.line
        } else if self.hovers(&act) {
            t.text
        } else {
            t.dim
        };
        if on {
            self.p.round(square, 2.0, if enabled { t.accent } else { t.off });
            self.p.text(icon::CHECK, square, Font::SmallIcon, Align::Middle, t.on_accent);
        } else {
            self.p.round(square, 2.0, t.field);
            self.p.outline(square, 2.0, line);
        }
        let text = rect(x + 24.0, y, width - 22.0, 24.0);
        self.p.text(label, text, Font::Body, Align::Left, if enabled { t.text } else { t.off });
        if enabled {
            self.ring(area, &act);
            self.area(area, act).stop = true;
        }
        width
    }

    pub fn link(&mut self, area: Rect, label: &str, act: Act) {
        let color = self.t.link;
        let width = self.p.width(label, Font::Body).min(area.w);
        let area = rect(area.x, area.y, width + 1.0, area.h);
        self.p.text(label, area, Font::Body, Align::Left, color);
        if self.hovers(&act) {
            self.p.line(area.x, area.y + area.h / 2.0 + 8.0, width, false, color);
        }
        self.ring(area, &act);
        let place = self.area(area, act);
        place.pointer = Pointer::Hand;
        place.stop = true;
    }

    /// Shows a choice and opens a menu with the others.
    pub fn choice(&mut self, area: Rect, label: &str, act: Act) {
        let t = self.t;
        self.p.round(area, RADIUS, t.button);
        self.shade(area, RADIUS, &act);
        self.p.outline(area, RADIUS, t.button_line);
        self.p.text(label, rect(area.x + 9.0, area.y, area.w - 30.0, area.h), Font::Body, Align::Left, t.text);
        let arrow = rect(area.right() - 22.0, area.y, 16.0, area.h);
        self.p.text(icon::DOWN, arrow, Font::SmallIcon, Align::Middle, t.dim);
        self.ring(area, &act);
        self.area(area, act).stop = true;
    }

    /// Text that is copied with a click.
    pub fn copyable(&mut self, area: Rect, text: &str, font: Font, align: Align) {
        let act = Act::Do(Command::Copy(text.into()));
        let width = self.p.width(text, font).min(area.w);
        let x = if align == Align::Right { area.right() - width } else { area.x };
        let around = rect(x, area.y, width, area.h);
        if self.hovers(&act) {
            self.p.round(around.inside(-4.0, 0.0), RADIUS, self.t.hover);
        }
        self.p.text(text, area, font, align, self.t.text);
        let place = self.area(around, act);
        place.pointer = Pointer::Hand;
        place.tip = Some("Click to copy".into());
    }
}

/// Rows that stand for something that can be ended.
pub fn real(pid: u32) -> bool {
    pid != INTERRUPTS && pid != 0
}
