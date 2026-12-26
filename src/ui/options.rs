//! The page Settings.

use task_manager::settings::Page;
use task_manager::sys::actions::{self, Replacement};

use super::app::App;
use super::draw::{Align, Font, Rect, rect};
use super::parts::*;

impl App {
    pub fn draw_settings(&mut self, f: &mut Frame, area: Rect) {
        let t = f.t;
        f.area(area, Act::Nothing);
        f.p.clip(area);
        let x = area.x + 24.0;
        let wide = (area.w - 48.0).min(720.0);
        // In a small window there is no room for everything below each other.
        let two = area.h < 600.0;
        let s = self.settings.clone();
        let mut y = area.y + 14.0;
        let heading = |f: &mut Frame, x: f32, y: &mut f32, text: &str| {
            f.p.text(text, rect(x, *y, wide, 26.0), Font::Tab, Align::Left, t.text);
            *y += 30.0;
        };
        f.p.text("Settings", rect(x, y, wide, 34.0), Font::Title, Align::Left, t.text);
        y += 46.0;
        let top = y;

        heading(f, x, &mut y, "General");
        f.p.text("Update speed", rect(x, y, 126.0, 28.0), Font::Body, Align::Left, t.text);
        f.choice(rect(x + 130.0, y, 190.0, 28.0), s.speed.title(), Act::Menu(Menu::Speed));
        y += 34.0;
        f.p.text("Start with the page", rect(x, y, 126.0, 28.0), Font::Body, Align::Left, t.text);
        let first = s.first_page.map_or("The one that was open last", Page::title);
        f.choice(rect(x + 130.0, y, 190.0, 28.0), first, Act::Menu(Menu::FirstPage));
        y += 44.0;

        let boxes = |f: &mut Frame, x: f32, y: &mut f32, all: &[(&str, bool, Switch)]| {
            for &(label, on, switch) in all {
                f.check(x, *y, label, on, Act::Do(Command::Toggle(switch)), true);
                *y += 27.0;
            }
            *y += 12.0;
        };
        heading(f, x, &mut y, "Window");
        let window = [
            ("Always on top", s.topmost, Switch::Topmost),
            ("Minimize after switching to another window", s.minimize_on_use, Switch::MinimizeOnUse),
            ("Hide when minimized", s.hide_minimized, Switch::HideMinimized),
            ("Icon with the processor use in the notification area", s.tray, Switch::Tray),
        ];
        boxes(f, x, &mut y, &window);

        let (x, mut y) = if two { (x + wide / 2.0, top) } else { (x, y) };
        heading(f, x, &mut y, "Lists");
        let lists = [
            ("Group processes by type", s.by_type, Switch::ByType),
            ("Say when a process is suspended", s.suspended, Switch::Suspended),
            ("Full account names, with the computer or domain", s.full_names, Switch::FullNames),
            ("Look up host names (asks your DNS server for every address)", s.host_names, Switch::HostNames),
        ];
        boxes(f, x, &mut y, &lists);

        heading(f, x, &mut y, "Windows");
        let now = actions::replaced();
        let on = matches!(now, Replacement::Own);
        let free = !matches!(now, Replacement::Other(_));
        let act = Act::Do(Command::Replace(!on));
        f.check(x, y, "Open this instead of the Windows Task Manager", on, act, free);
        y += 25.0;
        let rights = if self.elevated { "" } else { " Needs administrator rights." };
        let text = match now {
            Replacement::Other(file) => {
                format!(
                    "Another program has taken the place of the Windows Task Manager. Turn it off there first:\n{file}"
                )
            }
            Replacement::Old(file) => {
                format!(
                    "Windows still opens an older copy, or one that is gone. Turn this on to use this one.{rights}\n{file}"
                )
            }
            _ => format!(
                "For Ctrl+Shift+Esc, Ctrl+Alt+Del and the taskbar, for all users.{rights} Turn it off before you move or \
                 delete this program."
            ),
        };
        f.p.paragraph(&text, rect(x + 24.0, y, (area.right() - x - 40.0).min(440.0), 76.0), Font::Body, t.dim);
        f.p.unclip();
    }
}
