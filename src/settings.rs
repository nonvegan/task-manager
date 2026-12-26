//! What the program remembers, as lines of `name=value`.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Page {
    #[default]
    Processes,
    Performance,
    Network,
    History,
    Startup,
    Users,
    Details,
    Services,
    Settings,
}

impl Page {
    /// The tabs. Settings has a button of its own.
    pub const TABS: [Page; 8] = [
        Page::Processes,
        Page::Performance,
        Page::Network,
        Page::History,
        Page::Startup,
        Page::Users,
        Page::Details,
        Page::Services,
    ];
    pub fn title(self) -> &'static str {
        match self {
            Page::Processes => "Processes",
            Page::Performance => "Performance",
            Page::Network => "Network",
            Page::History => "App history",
            Page::Startup => "Startup",
            Page::Users => "Users",
            Page::Details => "Details",
            Page::Services => "Services",
            Page::Settings => "Settings",
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Page::History => "history",
            Page::Processes => "processes",
            Page::Performance => "performance",
            Page::Network => "network",
            Page::Startup => "startup",
            Page::Users => "users",
            Page::Details => "details",
            Page::Services => "services",
            Page::Settings => "settings",
        }
    }
    pub fn named(id: &str) -> Option<Page> {
        Self::TABS.into_iter().chain([Page::Settings]).find(|page| page.id() == id)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Speed {
    High,
    #[default]
    Normal,
    Low,
    Paused,
}

impl Speed {
    pub const ALL: [Speed; 4] = [Speed::High, Speed::Normal, Speed::Low, Speed::Paused];
    pub fn title(self) -> &'static str {
        ["High", "Normal", "Low", "Paused"][self as usize]
    }
    /// As in the original.
    pub fn interval(self) -> Option<Duration> {
        match self {
            Speed::High => Some(Duration::from_millis(500)),
            Speed::Normal => Some(Duration::from_secs(1)),
            Speed::Low => Some(Duration::from_secs(4)),
            Speed::Paused => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CpuView {
    #[default]
    Overall,
    Logical,
    Nodes,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub page: Page,
    /// `None`: the one that was open last.
    pub first_page: Option<Page>,
    pub fewer: bool,
    pub topmost: bool,
    pub minimize_on_use: bool,
    pub hide_minimized: bool,
    pub tray: bool,
    pub speed: Speed,
    pub by_type: bool,
    /// Also says "Suspended" on the page Processes.
    pub suspended: bool,
    pub full_names: bool,
    pub cpu_view: CpuView,
    pub kernel: bool,
    pub small_graphs: bool,
    /// Memory and network on the page Processes in percent.
    pub percent: [bool; 2],
    pub by_process: bool,
    pub host_names: bool,
    /// Left, top, width, height.
    pub window: Option<[i32; 4]>,
    pub small_window: Option<[i32; 4]>,
    pub maximized: bool,
    pub columns: BTreeMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            page: Page::Processes,
            first_page: None,
            fewer: false,
            topmost: false,
            minimize_on_use: false,
            hide_minimized: false,
            tray: true,
            speed: Speed::Normal,
            by_type: true,
            suspended: true,
            full_names: false,
            cpu_view: CpuView::Overall,
            kernel: false,
            small_graphs: true,
            percent: [false; 2],
            by_process: false,
            host_names: false,
            window: None,
            small_window: None,
            maximized: false,
            columns: BTreeMap::new(),
        }
    }
}

const CPU_VIEWS: [(CpuView, &str); 3] =
    [(CpuView::Overall, "overall"), (CpuView::Logical, "logical"), (CpuView::Nodes, "nodes")];

impl Settings {
    fn switches(&mut self) -> [(&'static str, &mut bool); 15] {
        let [memory, network] = &mut self.percent;
        [
            ("fewer_details", &mut self.fewer),
            ("always_on_top", &mut self.topmost),
            ("minimize_on_use", &mut self.minimize_on_use),
            ("hide_when_minimized", &mut self.hide_minimized),
            ("tray_icon", &mut self.tray),
            ("group_by_type", &mut self.by_type),
            ("show_suspended", &mut self.suspended),
            ("full_account_names", &mut self.full_names),
            ("kernel_times", &mut self.kernel),
            ("small_graphs", &mut self.small_graphs),
            ("memory_percent", memory),
            ("network_percent", network),
            ("group_by_process", &mut self.by_process),
            ("host_names", &mut self.host_names),
            ("maximized", &mut self.maximized),
        ]
    }

    pub fn write(&self) -> String {
        let mut copy = self.clone();
        let mut text = String::new();
        let mut line = |name: &str, value: &str| {
            let _ = write!(text, "{name}={value}\r\n");
        };
        line("page", self.page.id());
        line("first_page", self.first_page.map_or("last", Page::id));
        line("speed", &self.speed.title().to_lowercase());
        line("cpu_view", CPU_VIEWS.iter().find(|(view, _)| *view == self.cpu_view).map_or("", |(_, name)| name));
        for (name, on) in copy.switches() {
            line(name, if *on { "1" } else { "0" });
        }
        for (name, place) in [("window", self.window), ("small_window", self.small_window)] {
            if let Some([x, y, width, height]) = place {
                line(name, &format!("{x},{y},{width},{height}"));
            }
        }
        for (page, columns) in &self.columns {
            line(&format!("columns.{page}"), columns);
        }
        text
    }

    pub fn read(text: &str) -> Self {
        let mut settings = Self::default();
        for line in text.lines() {
            let Some((name, value)) = line.trim().trim_start_matches('\u{feff}').split_once('=') else { continue };
            match name {
                "page" => settings.page = Page::named(value).unwrap_or_default(),
                "first_page" => settings.first_page = Page::named(value),
                "speed" => {
                    let speed = Speed::ALL.into_iter().find(|speed| speed.title().eq_ignore_ascii_case(value));
                    settings.speed = speed.unwrap_or_default();
                }
                "cpu_view" => {
                    let view = CPU_VIEWS.iter().find(|(_, name)| *name == value);
                    settings.cpu_view = view.map_or(CpuView::Overall, |(view, _)| *view);
                }
                "window" => settings.window = place(value),
                "small_window" => settings.small_window = place(value),
                _ => {
                    if let Some(page) = name.strip_prefix("columns.") {
                        settings.columns.insert(page.to_string(), value.to_string());
                    } else if let Some((_, on)) = settings.switches().into_iter().find(|(known, _)| *known == name) {
                        *on = value == "1";
                    }
                }
            }
        }
        settings
    }
}

fn place(value: &str) -> Option<[i32; 4]> {
    let numbers: Vec<i32> = value.split(',').map_while(|number| number.trim().parse().ok()).collect();
    let place: [i32; 4] = numbers.try_into().ok()?;
    (place[2] > 0 && place[3] > 0).then_some(place)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn they_survive_saving() {
        let mut settings = Settings {
            page: Page::Network,
            first_page: Some(Page::Details),
            speed: Speed::Low,
            cpu_view: CpuView::Logical,
            tray: false,
            kernel: true,
            percent: [true, false],
            window: Some([-5, 10, 900, 700]),
            ..Default::default()
        };
        settings.columns.insert("details".into(), "name:1:1;name;up".into());
        assert_eq!(Settings::read(&settings.write()), settings);
    }

    #[test]
    fn a_broken_file_is_the_default() {
        assert_eq!(
            Settings::read("window=1,2,x\nspeed=warp\npage\nwhat=1\n=\nsmall_window=1,2,0,0"),
            Settings::default()
        );
    }
}
