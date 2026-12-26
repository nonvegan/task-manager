//! Questions and small windows. They are drawn over the page, which waits below them.

use std::path::PathBuf;

use task_manager::model::Session;
use task_manager::settings::Page;
use task_manager::table::Look;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

use super::app::{App, Focused, Later};
use super::draw::{Align, Font, Rect, rect};
use super::parts::*;
use super::performance::network_details;

#[derive(Clone, Debug)]
pub enum Reply {
    Command(Command),
    Disconnect(u32),
    SignOff(u32),
}

pub enum Dialog {
    /// With a box that has to be checked first, if there is one.
    Ask {
        title: String,
        text: String,
        yes: &'static str,
        reply: Reply,
        sure: Option<(&'static str, bool)>,
    },
    Say {
        title: String,
        text: String,
    },
    Run {
        admin: bool,
        elevated: bool,
    },
    Affinity {
        pid: u32,
        name: String,
        mask: usize,
        all: usize,
    },
    Columns {
        shown: Vec<bool>,
        scroll: f32,
    },
    Send {
        session: u32,
        user: String,
    },
    Connect {
        session: u32,
        user: String,
    },
    Dump(PathBuf),
    Chains(String, Vec<Vec<String>>),
    Network,
}

const LOST: &str = "If a program uses it, that program will close and you will lose any data that is not saved. If it is \
                    part of Windows, the system may become unstable.";

impl Dialog {
    pub fn end(name: &str, ids: Vec<(u32, u64)>) -> Self {
        Self::Ask {
            title: format!("Do you want to end \u{201c}{name}\u{201d}?"),
            text: LOST.into(),
            yes: "End process",
            reply: Reply::Command(Command::Kill(ids)),
            sure: None,
        }
    }

    pub fn tree(name: &str, ids: Vec<(u32, u64)>) -> Self {
        let count = ids.len();
        let what = if count == 1 {
            "It has started no other processes.".into()
        } else {
            format!("This ends {count} processes: it, and everything that it has started.")
        };
        Self::Ask {
            title: format!("Do you want to end the process tree of \u{201c}{name}\u{201d}?"),
            text: format!("{what} {LOST}"),
            yes: "End process tree",
            reply: Reply::Command(Command::Kill(ids)),
            sure: None,
        }
    }

    pub fn critical(name: &str, ids: Vec<(u32, u64)>) -> Self {
        Self::Ask {
            title: format!("Do you want to end the system process \u{201c}{name}\u{201d}?"),
            text:
                "Windows cannot run without it. Ending it will make Windows shut down or stop working at once, and you \
                   will lose any data that is not saved."
                    .into(),
            yes: "Shut down",
            reply: Reply::Command(Command::Kill(ids)),
            sure: Some(("Give up unsaved data and shut down", false)),
        }
    }

    pub fn disconnect(session: &Session) -> Self {
        let whom = if session.ours { "yourself".to_string() } else { format!("\u{201c}{}\u{201d}", session.user) };
        Self::Ask {
            title: format!("Do you want to disconnect {whom}?"),
            text: "Programs go on running, and are there again after the next sign-in.".into(),
            yes: "Disconnect",
            reply: Reply::Disconnect(session.id),
            sure: None,
        }
    }

    pub fn sign_off(session: &Session) -> Self {
        let whom = if session.ours { "yourself".to_string() } else { format!("\u{201c}{}\u{201d}", session.user) };
        Self::Ask {
            title: format!("Do you want to sign off {whom}?"),
            text: "All programs of this user will end. Data that is not saved will be lost.".into(),
            yes: "Sign off",
            reply: Reply::SignOff(session.id),
            sure: None,
        }
    }

    pub fn about(elevated: bool) -> Self {
        let rights =
            if elevated { "It runs with administrator rights." } else { "It runs without administrator rights." };
        Self::Say {
            title: "Task Manager".into(),
            text: format!(
                "Version {}\n{rights}\n\nA rewrite of the Windows Task Manager in Rust. It is not made by Microsoft.",
                env!("CARGO_PKG_VERSION")
            ),
        }
    }

    pub fn run(elevated: bool) -> Self {
        Self::Run { admin: elevated, elevated }
    }

    pub fn affinity(pid: u32, name: &str, mask: usize, all: usize) -> Self {
        Self::Affinity { pid, name: name.into(), mask, all }
    }

    pub fn columns(look: &Look) -> Self {
        Self::Columns { shown: look.shown.clone(), scroll: 0.0 }
    }

    /// How many fields for text it has.
    pub fn fields(&self) -> usize {
        match self {
            Dialog::Run { .. } | Dialog::Connect { .. } => 1,
            Dialog::Send { .. } => 2,
            _ => 0,
        }
    }
}

const COLUMN_ROW: f32 = 26.0;

impl App {
    pub fn say(&mut self, title: &str, text: &str) {
        self.dialog = Some(Dialog::Say { title: title.into(), text: text.trim().into() });
        self.focus = Act::Cancel;
        self.repaint();
    }

    pub fn denied(&mut self, what: &str) {
        self.dialog = Some(Dialog::Ask {
            title: what.into(),
            text: "This needs administrator rights. Task Manager can restart with them and come back to this page."
                .into(),
            yes: "Restart as administrator",
            reply: Reply::Command(Command::RestartAdmin),
            sure: None,
        });
        self.focus = Act::Ok;
        self.repaint();
    }

    /// For those with fields.
    pub fn open_dialog(&mut self, dialog: Dialog) {
        super::make_fields(self.window, self.scale(), &dialog);
        self.dialog = Some(dialog);
        self.focus = Act::Field(0);
        self.later.push(Later::Focus(Focused::Field(0)));
        self.repaint();
    }

    fn close_dialog(&mut self) {
        self.dialog = None;
        self.focus = Act::List;
        super::drop_fields();
        self.later.push(Later::Focus(Focused::Window));
        self.repaint();
    }

    pub fn dialog_act(&mut self, act: Act) {
        let Some(dialog) = &mut self.dialog else { return };
        match (act, dialog) {
            (Act::Cancel, _) => self.close_dialog(),
            (Act::Ok, _) => self.confirm(),
            (Act::Browse, _) => self.later.push(Later::Browse),
            (Act::Check(_), Dialog::Ask { sure: Some((_, on)), .. }) => *on = !*on,
            (Act::Check(_), Dialog::Run { admin, .. }) => *admin = !*admin,
            (Act::Check(i), Dialog::Affinity { mask, .. }) => *mask ^= 1 << i,
            (Act::CheckAll, Dialog::Affinity { mask, all, .. }) => *mask = if mask == all { 0 } else { *all },
            (Act::Check(i), Dialog::Columns { shown, .. }) => shown[i] = !shown[i],
            (Act::Field(i), _) => self.later.push(Later::Focus(Focused::Field(i))),
            _ => {}
        }
        self.repaint();
    }

    fn ready(&self) -> bool {
        match &self.dialog {
            Some(Dialog::Ask { sure: Some((_, on)), .. }) => *on,
            Some(Dialog::Affinity { mask, .. }) => *mask != 0,
            _ => true,
        }
    }

    fn confirm(&mut self) {
        if !self.ready() {
            return;
        }
        let texts = super::field_texts();
        let text = |i: usize| texts.get(i).cloned().unwrap_or_default();
        match self.dialog.take() {
            Some(Dialog::Ask { reply, .. }) => match reply {
                Reply::Command(command) => self.run(command),
                Reply::Disconnect(session) => self.session_work(session, false),
                Reply::SignOff(session) => self.session_work(session, true),
            },
            Some(Dialog::Run { admin, elevated }) => {
                let typed = text(0).trim().to_string();
                if typed.is_empty() {
                    self.dialog = Some(Dialog::Run { admin, elevated });
                    return;
                }
                // With administrator rights already, everything that is started has them too.
                self.run_typed(typed, admin && !elevated);
            }
            Some(Dialog::Affinity { pid, mask, .. }) => self.set_affinity(pid, mask),
            Some(Dialog::Columns { shown, .. }) => {
                let page = self.page;
                if let Some(table) = self.tables.get_mut(&page) {
                    table.look.shown = shown;
                }
                self.save_look();
                self.fill();
            }
            Some(Dialog::Send { session, .. }) => self.send_message(session, text(0), text(1)),
            Some(Dialog::Connect { session, .. }) => self.connect(session, text(0)),
            Some(Dialog::Dump(path)) => self.show_dump(path),
            _ => {}
        }
        if self.dialog.is_none() {
            self.close_dialog();
        }
    }

    pub fn dialog_key(&mut self, key: VIRTUAL_KEY, from: Focused, shift: bool) -> bool {
        match key {
            VK_ESCAPE => self.dialog_act(Act::Cancel),
            VK_RETURN => match self.focus {
                Act::Cancel | Act::Browse => self.dialog_act(self.focus.clone()),
                _ if matches!(self.dialog, Some(Dialog::Say { .. } | Dialog::Chains(..) | Dialog::Network)) => {
                    self.dialog_act(Act::Cancel);
                }
                _ => self.dialog_act(Act::Ok),
            },
            VK_TAB => self.next_stop(shift),
            VK_SPACE if from == Focused::Window => {
                self.keyboard = true;
                self.dialog_act(self.focus.clone());
            }
            VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT if from == Focused::Window => {
                self.next_stop(key == VK_UP || key == VK_LEFT);
                self.show_column();
            }
            _ => return false,
        }
        true
    }

    /// Scrolls the list of columns to the one that the keyboard is at.
    fn show_column(&mut self) {
        let (Act::Check(i), Some(Dialog::Columns { scroll, .. })) = (&self.focus, &mut self.dialog) else { return };
        let top = (*i as f32 - 1.0) * COLUMN_ROW;
        *scroll = scroll.clamp((top - 220.0).max(0.0), (top - 30.0).max(0.0));
        self.repaint();
    }

    pub fn dialog_wheel(&mut self, notches: f32) {
        if let Some(Dialog::Columns { scroll, .. }) = &mut self.dialog {
            *scroll -= notches * 3.0 * COLUMN_ROW;
            self.repaint();
        }
    }

    pub fn draw_dialog(&mut self, f: &mut Frame, client: Rect) {
        let ready = self.ready();
        let t = f.t;
        let page = self.page;
        let Some(dialog) = &mut self.dialog else { return };
        // Title, text, height of what follows, width, the button that does it, the button that closes.
        let details = matches!(dialog, Dialog::Network).then(|| network_details(&self.performance.totals));
        let (title, text, extra, width, yes, no) = match &*dialog {
            Dialog::Ask { title, text, yes, sure, .. } => {
                (title.clone(), text.clone(), if sure.is_some() { 32.0 } else { 0.0 }, 440.0, Some(*yes), "Cancel")
            }
            Dialog::Say { title, text } => (title.clone(), text.clone(), 0.0, 440.0, None, "Close"),
            Dialog::Run { .. } => (
                "Run new task".into(),
                "Type the name of a program, folder, document or address, and Windows will open it.".to_string(),
                76.0,
                460.0,
                Some("OK"),
                "Cancel",
            ),
            Dialog::Affinity { name, all, .. } => {
                let rows = all.count_ones().div_ceil(4).min(16) as f32;
                let text = format!("Which processors may run \u{201c}{name}\u{201d}?");
                ("Processor affinity".into(), text, 34.0 + rows * 26.0, 460.0, Some("OK"), "Cancel")
            }
            Dialog::Columns { .. } => {
                let text = "Choose the columns of this page.".to_string();
                ("Select columns".into(), text, (client.h - 200.0).clamp(120.0, 300.0), 380.0, Some("OK"), "Cancel")
            }
            Dialog::Send { user, .. } => {
                let text = format!("Shows a message to \u{201c}{user}\u{201d}.");
                ("Send message".into(), text, 104.0, 440.0, Some("Send"), "Cancel")
            }
            Dialog::Connect { user, .. } => {
                let text = format!("Type the password of \u{201c}{user}\u{201d} to change to their session.");
                ("Connect".into(), text, 44.0, 440.0, Some("Connect"), "Cancel")
            }
            Dialog::Dump(path) => {
                let text =
                    format!("The file is here:\n{}\n\nIt can hold passwords and other private data.", path.display());
                ("The dump file has been written".into(), text, 0.0, 480.0, Some("Open file location"), "Close")
            }
            Dialog::Chains(name, chains) if chains.is_empty() => {
                let text = "None of its threads waits for another process or thread. It works normally.".to_string();
                (format!("Wait chain of \u{201c}{name}\u{201d}"), text, 0.0, 440.0, None, "Close")
            }
            Dialog::Chains(name, chains) => {
                let lines: Vec<String> = chains.iter().map(|chain| chain.join("\n    ")).collect();
                (format!("Wait chain of \u{201c}{name}\u{201d}"), lines.join("\n\n"), 0.0, 520.0, None, "Close")
            }
            Dialog::Network => {
                let rows = details.as_ref().map_or(0, Vec::len) as f32;
                let columns = self.performance.totals.adapters.len().max(1) as f32;
                let width = (190.0 + columns * 150.0).min(client.w - 80.0).max(380.0);
                ("Network details".into(), String::new(), rows * 21.0 + 6.0, width, None, "Close")
            }
        };
        let width = f32::min(width, client.w - 24.0);
        let inner = width - 44.0;
        let title_height = f.p.height(&title, Font::Big, inner);
        let text_height =
            if text.is_empty() { 0.0 } else { f.p.height(&text, Font::Body, inner).min(client.h - 180.0) };
        let height = 20.0 + title_height + 10.0 + text_height + 14.0 + extra + 60.0;
        let place = rect((client.w - width) / 2.0, ((client.h - height) / 2.0).max(4.0), width, height);
        let (x, y) = (f.p.snap(place.x), f.p.snap(place.y));
        let place = rect(x, y, width, height);
        f.p.round(place.inside(-1.0, -1.0), 5.0, t.line);
        f.p.round(place, 4.0, t.back);
        f.area(place, Act::Nothing);
        let x = x + 22.0;
        f.p.paragraph(&title, rect(x, y + 18.0, inner, title_height), Font::Big, t.text);
        let mut y = y + 20.0 + title_height + 10.0;
        if !text.is_empty() {
            f.p.clip(rect(x, y, inner, text_height));
            f.p.paragraph(&text, rect(x, y, inner, text_height), Font::Body, t.text);
            f.p.unclip();
        }
        y += text_height + 14.0;

        let mut fields = Vec::new();
        let field = |f: &mut Frame, i: usize, area: Rect, secret: bool, fields: &mut Vec<(Rect, bool)>| {
            f.p.round(area, RADIUS, t.field);
            let line = if self.focus == Act::Field(i) { t.accent } else { t.button_line };
            f.p.outline(area, RADIUS, line);
            let place = f.area(area, Act::Field(i));
            place.stop = true;
            place.pointer = Pointer::Text;
            fields.push((rect(area.x + 8.0, area.y + 6.0, area.w - 16.0, 16.0), secret));
        };
        match dialog {
            Dialog::Ask { sure: Some((label, on)), .. } => {
                f.check(x, y, label, *on, Act::Check(0), true);
            }
            Dialog::Run { admin, elevated } => {
                field(f, 0, rect(x, y, inner - 94.0, 28.0), false, &mut fields);
                f.button(rect(x + inner - 84.0, y, 84.0, 28.0), "Browse\u{2026}", Act::Browse, true, false);
                let label = if *elevated {
                    "It will have administrator rights, as Task Manager has them now."
                } else {
                    "Run with administrator rights"
                };
                f.check(x, y + 40.0, label, *admin, Act::Check(0), !*elevated);
            }
            Dialog::Affinity { mask, all, .. } => {
                f.check(x, y, "All processors", mask == all, Act::CheckAll, true);
                let there = (0..usize::BITS as usize).filter(|i| *all >> i & 1 == 1);
                for (place, i) in there.enumerate() {
                    let (column, row) = (place % 4, place / 4);
                    let (x, y) = (x + column as f32 * inner / 4.0, y + 30.0 + row as f32 * 26.0);
                    f.check(x, y, &format!("CPU {i}"), *mask >> i & 1 == 1, Act::Check(i), true);
                }
            }
            Dialog::Columns { shown, scroll } => {
                let (all, _, _) = task_manager::pages::columns(page);
                let list = rect(x, y, inner, extra);
                let furthest = ((all.len() - 1) as f32 * COLUMN_ROW + 8.0 - list.h).max(0.0);
                *scroll = scroll.clamp(0.0, furthest);
                f.p.clip(list);
                for (i, column) in all.iter().enumerate().skip(1) {
                    let top = list.y + 4.0 + (i - 1) as f32 * COLUMN_ROW - *scroll;
                    // Also those that cannot be seen are there for the keyboard.
                    f.check(list.x + 10.0, top, column.title, shown[i], Act::Check(i), true);
                }
                f.p.unclip();
                f.p.outline(list, RADIUS, t.line);
                if furthest > 0.0 {
                    let size = (list.h * list.h / (list.h + furthest)).max(24.0);
                    let top = list.y + (list.h - size) * *scroll / furthest;
                    f.p.round(rect(list.right() - 8.0, top + 2.0, 4.0, size - 4.0), 2.0, t.text.alpha(0.3));
                }
                // Nothing outside of the list may be clicked through it.
                f.area(rect(place.x, list.bottom(), place.w, place.bottom() - list.bottom()), Act::Nothing);
                f.area(rect(place.x, place.y, place.w, list.y - place.y), Act::Nothing);
            }
            Dialog::Send { .. } => {
                for (i, label) in ["Title", "Message"].into_iter().enumerate() {
                    let y = y + i as f32 * 40.0;
                    f.p.text(label, rect(x, y, 70.0, 28.0), Font::Body, Align::Left, t.dim);
                    field(f, i, rect(x + 72.0, y, inner - 72.0, 28.0), false, &mut fields);
                }
            }
            Dialog::Connect { .. } => field(f, 0, rect(x, y, inner, 28.0), true, &mut fields),
            Dialog::Network => {
                let rows = details.unwrap_or_default();
                let count = rows.first().map_or(1, |(_, values)| values.len().max(1));
                let wide = (inner - 150.0) / count as f32;
                for (i, (name, values)) in rows.iter().enumerate() {
                    let y = y - 12.0 + i as f32 * 21.0;
                    let font = if i == 0 { Font::Strong } else { Font::Body };
                    f.p.text(name, rect(x, y, 146.0, 21.0), font, Align::Left, if i == 0 { t.text } else { t.dim });
                    for (column, value) in values.iter().enumerate() {
                        let cell = rect(x + 150.0 + column as f32 * wide, y, wide - 6.0, 21.0);
                        f.p.text(value, cell, font, Align::Right, t.text);
                    }
                }
            }
            _ => {}
        }
        let mut right = place.right() - 22.0;
        let y = place.bottom() - 48.0;
        let width = f.button_width(no);
        f.button(rect(right - width, y, width, 28.0), no, Act::Cancel, true, yes.is_none());
        right -= width + 8.0;
        if let Some(yes) = yes {
            let width = f.button_width(yes);
            f.button(rect(right - width, y, width, 28.0), yes, Act::Ok, ready, true);
        }
        self.fields = fields;
        debug_assert!(page != Page::Performance || !matches!(self.dialog, Some(Dialog::Columns { .. })));
    }
}
