//! A list with columns, without the drawing: which columns there are, what is selected, how far it is scrolled.

use std::collections::HashSet;

pub struct Column {
    pub id: &'static str,
    pub title: &'static str,
    pub width: f32,
    /// Numbers stand on the right.
    pub right: bool,
    /// Shown before anybody chose something else.
    pub on: bool,
    /// Explains the column when the mouse rests on it.
    pub tip: &'static str,
}

pub const fn left(id: &'static str, title: &'static str, width: f32, on: bool, tip: &'static str) -> Column {
    Column { id, title, width, right: false, on, tip }
}

pub const fn right(id: &'static str, title: &'static str, width: f32, on: bool, tip: &'static str) -> Column {
    Column { id, title, width, right: true, on, tip }
}

/// What people can change about the columns. This is what gets saved.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    /// Places in the list of columns, from left to right.
    pub order: Vec<usize>,
    pub width: Vec<f32>,
    pub shown: Vec<bool>,
    pub sort: usize,
    pub descending: bool,
}

pub const NARROWEST: f32 = 40.0;
const WIDEST: f32 = 2000.0;

impl Look {
    pub fn new(columns: &[Column], sort: &str, descending: bool) -> Self {
        Self {
            order: (0..columns.len()).collect(),
            width: columns.iter().map(|column| column.width).collect(),
            shown: columns.iter().map(|column| column.on).collect(),
            sort: columns.iter().position(|column| column.id == sort).unwrap_or(0),
            descending,
        }
    }

    /// The first column always stays.
    pub fn visible(&self) -> impl Iterator<Item = usize> + '_ {
        self.order.iter().copied().filter(|&column| self.shown[column] || column == 0)
    }

    pub fn resize(&mut self, column: usize, width: f32) {
        self.width[column] = width.clamp(NARROWEST, WIDEST);
    }

    /// Puts a column in front of another one, or at the end. The first one does not move.
    pub fn place(&mut self, column: usize, before: Option<usize>) {
        if column == 0 || before == Some(0) || before == Some(column) {
            return;
        }
        self.order.retain(|&c| c != column);
        let at = before.and_then(|before| self.order.iter().position(|&c| c == before)).unwrap_or(self.order.len());
        self.order.insert(at, column);
    }

    /// A click on a header: sorts by it, or the other way round. Numbers start with the largest.
    pub fn click(&mut self, column: usize, columns: &[Column]) {
        if self.sort == column {
            self.descending = !self.descending;
        } else {
            self.sort = column;
            self.descending = columns[column].right;
        }
    }

    /// "name:260:1,pid:60:0;name;up"
    pub fn write(&self, columns: &[Column]) -> String {
        let list: Vec<String> = self
            .order
            .iter()
            .map(|&c| format!("{}:{}:{}", columns[c].id, self.width[c].round(), u8::from(self.shown[c])))
            .collect();
        let way = if self.descending { "down" } else { "up" };
        format!("{};{};{way}", list.join(","), columns[self.sort].id)
    }

    /// Takes over what it understands. Columns that a newer version brings stay as they are.
    pub fn read(&mut self, columns: &[Column], text: &str) {
        let mut parts = text.split(';');
        let find = |id: &str| columns.iter().position(|column| column.id == id);
        let mut order = Vec::new();
        for entry in parts.next().unwrap_or("").split(',') {
            let mut fields = entry.split(':');
            let Some(column) = fields.next().and_then(find).filter(|column| !order.contains(column)) else { continue };
            order.push(column);
            if let Some(width) = fields.next().and_then(|width| width.parse::<f32>().ok()).filter(|w| w.is_finite()) {
                self.resize(column, width);
            }
            match fields.next() {
                Some("1") => self.shown[column] = true,
                Some("0") => self.shown[column] = false,
                _ => {}
            }
        }
        let missing: Vec<usize> = (0..columns.len()).filter(|column| !order.contains(column)).collect();
        order.extend(missing);
        order.retain(|&column| column != 0);
        order.insert(0, 0);
        self.order = order;
        if let Some(sort) = parts.next().and_then(find) {
            self.sort = sort;
            self.descending = parts.next() == Some("down");
        }
    }
}

/// Says which thing a row is about, so that it stays selected when the order changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Key(pub u8, pub u64, pub u64);

impl Key {
    /// For things that have a name and no number.
    pub fn named(kind: u8, name: &str) -> Self {
        // FNV-1a
        let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
        Self(kind, hash, name.len() as u64)
    }
}

/// One row to draw.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Line {
    pub key: Key,
    /// The page knows what this is.
    pub item: usize,
    pub depth: u8,
    /// Whether it is open, if there is something below it.
    pub open: Option<bool>,
    /// A title above the rows that follow. It cannot be selected.
    pub title: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
}

/// The rows, what is selected and where the view is.
#[derive(Default)]
pub struct List {
    pub lines: Vec<Line>,
    pub selected: HashSet<Key>,
    /// The row that the keyboard moves from.
    pub focus: Option<Key>,
    /// The other end of a selection with Shift.
    anchor: Option<Key>,
    pub scroll: f32,
    pub scroll_x: f32,
}

impl List {
    /// New rows. What is gone is no longer selected.
    pub fn set(&mut self, lines: Vec<Line>) {
        self.lines = lines;
        if !self.selected.is_empty() || self.focus.is_some() {
            let there: HashSet<Key> = self.lines.iter().map(|line| line.key).collect();
            self.selected.retain(|key| there.contains(key));
            self.focus = self.focus.filter(|key| there.contains(key));
            self.anchor = self.anchor.filter(|key| there.contains(key));
        }
    }

    pub fn place(&self, key: Key) -> Option<usize> {
        self.lines.iter().position(|line| line.key == key)
    }

    /// Selected rows, from top to bottom.
    pub fn chosen(&self) -> impl Iterator<Item = &Line> {
        self.lines.iter().filter(|line| self.selected.contains(&line.key))
    }

    pub fn only(&mut self, key: Key) {
        self.selected.clear();
        self.selected.insert(key);
        self.focus = Some(key);
        self.anchor = Some(key);
    }

    pub fn clear(&mut self) {
        self.selected.clear();
    }

    pub fn click(&mut self, row: usize, control: bool, shift: bool) {
        let Some(line) = self.lines.get(row).filter(|line| !line.title).copied() else { return };
        if shift {
            self.reach(row, control);
        } else if control {
            if !self.selected.remove(&line.key) {
                self.selected.insert(line.key);
            }
            self.focus = Some(line.key);
            self.anchor = Some(line.key);
        } else {
            self.only(line.key);
        }
    }

    /// Selects everything from the anchor to `row`.
    fn reach(&mut self, row: usize, keep: bool) {
        let from = self.anchor.and_then(|key| self.place(key)).unwrap_or(row);
        if !keep {
            self.selected.clear();
        }
        let range = from.min(row)..=from.max(row);
        self.selected.extend(self.lines[range].iter().filter(|line| !line.title).map(|line| line.key));
        self.focus = Some(self.lines[row].key);
        self.anchor = self.anchor.or(self.focus);
    }

    pub fn all(&mut self) {
        self.selected = self.lines.iter().filter(|line| !line.title).map(|line| line.key).collect();
    }

    /// The row that the keyboard goes to. `page` is how many rows fit in the view.
    pub fn step(&mut self, step: Step, page: usize, shift: bool) -> Option<usize> {
        let last = self.lines.len().checked_sub(1)?;
        let now = self.focus.and_then(|key| self.place(key));
        let page = page.max(1);
        let (mut row, down) = match (step, now) {
            (Step::Home, _) | (Step::Down | Step::Up | Step::PageUp | Step::PageDown, None) => (0, true),
            (Step::End, _) => (last, false),
            (Step::Up, Some(now)) => (now.saturating_sub(1), false),
            (Step::Down, Some(now)) => ((now + 1).min(last), true),
            (Step::PageUp, Some(now)) => (now.saturating_sub(page), false),
            (Step::PageDown, Some(now)) => ((now + page).min(last), true),
        };
        // Titles are skipped, first in the direction of the step, then back.
        let skip = |row: &mut usize, down: bool| {
            while self.lines[*row].title {
                match if down { (*row < last).then(|| *row + 1) } else { row.checked_sub(1) } {
                    Some(next) => *row = next,
                    None => return false,
                }
            }
            true
        };
        if !skip(&mut row, down) && !skip(&mut row, !down) {
            return None;
        }
        if shift {
            self.reach(row, false)
        } else {
            self.only(self.lines[row].key)
        }
        Some(row)
    }

    /// The next row whose name starts with what was typed, after the current one and then from the top.
    pub fn find(&mut self, typed: &str, name: impl Fn(&Line) -> String) -> Option<usize> {
        let count = self.lines.len();
        let now = self.focus.and_then(|key| self.place(key));
        // The first letter goes on to the next row; more letters may stay.
        let start = now.map_or(0, |now| if typed.chars().count() == 1 { now + 1 } else { now });
        let typed = typed.to_lowercase();
        let row = (0..count)
            .map(|i| (start + i) % count)
            .find(|&row| !self.lines[row].title && name(&self.lines[row]).to_lowercase().starts_with(&typed))?;
        self.only(self.lines[row].key);
        Some(row)
    }

    pub fn furthest(&self, row: f32, view: f32) -> f32 {
        (self.lines.len() as f32 * row - view).max(0.0)
    }

    pub fn clamp(&mut self, row: f32, view: f32) {
        self.scroll = self.scroll.clamp(0.0, self.furthest(row, view));
    }

    /// Where to scroll so that a row can be seen.
    pub fn show(&self, place: usize, row: f32, view: f32) -> f32 {
        let top = place as f32 * row;
        let scroll = self.scroll.min(top).max(top + row - view);
        scroll.clamp(0.0, self.furthest(row, view))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COLUMNS: [Column; 3] = [
        left("name", "Name", 200.0, true, ""),
        right("cpu", "CPU", 60.0, true, ""),
        left("user", "User", 90.0, false, ""),
    ];

    fn list() -> List {
        let line = |n: u64, title| Line { key: Key(0, n, 0), title, ..Default::default() };
        List {
            lines: vec![line(0, true), line(1, false), line(2, false), line(3, true), line(4, false)],
            ..Default::default()
        }
    }

    fn chosen(list: &List) -> Vec<u64> {
        list.chosen().map(|line| line.key.1).collect()
    }

    #[test]
    fn a_look_survives_saving() {
        let mut look = Look::new(&COLUMNS, "cpu", true);
        look.resize(1, 3.0);
        look.place(2, Some(1));
        look.shown[2] = true;
        let text = look.write(&COLUMNS);
        assert_eq!(text, "name:200:1,user:90:1,cpu:40:1;cpu;down");
        let mut again = Look::new(&COLUMNS, "name", false);
        again.read(&COLUMNS, &text);
        assert_eq!(again, look);
        assert_eq!(again.visible().collect::<Vec<_>>(), [0, 2, 1]);
    }

    #[test]
    fn nonsense_in_the_file_does_no_harm() {
        let mut look = Look::new(&COLUMNS, "name", false);
        look.read(&COLUMNS, "cpu:NaN:7,cpu:50:0,what:1:1,,name;nothing;sideways");
        assert_eq!(look.order, [0, 1, 2]);
        assert_eq!((look.width[1], look.sort), (60.0, 0));
    }

    #[test]
    fn numbers_sort_from_the_largest() {
        let mut look = Look::new(&COLUMNS, "name", false);
        look.click(1, &COLUMNS);
        assert_eq!((look.sort, look.descending), (1, true));
        look.click(1, &COLUMNS);
        assert_eq!((look.sort, look.descending), (1, false));
    }

    #[test]
    fn selecting_with_mouse_and_keyboard() {
        let mut list = list();
        assert_eq!(list.step(Step::Down, 3, false), Some(1));
        assert_eq!(list.step(Step::Up, 3, false), Some(1));
        list.click(4, false, true);
        assert_eq!(chosen(&list), [1, 2, 4]);
        list.click(2, true, false);
        assert_eq!(chosen(&list), [1, 4]);
        list.click(0, false, false);
        assert_eq!(chosen(&list), [1, 4]);
        assert_eq!(list.step(Step::End, 3, false), Some(4));
        assert_eq!(list.step(Step::Up, 3, false), Some(2));
        assert_eq!(chosen(&list), [2]);
        list.all();
        assert_eq!(chosen(&list), [1, 2, 4]);
        list.set(vec![Line { key: Key(0, 4, 0), ..Default::default() }]);
        assert_eq!(chosen(&list), [4]);
        list.set(vec![]);
        assert_eq!(list.step(Step::Down, 3, false), None);
    }

    #[test]
    fn typing_finds_names() {
        let mut list = list();
        let name = |line: &Line| ["", "Alpha", "Beta", "", "Album"][line.key.1 as usize].to_string();
        assert_eq!(list.find("a", name), Some(1));
        assert_eq!(list.find("a", name), Some(4));
        assert_eq!(list.find("al", name), Some(4));
        assert_eq!(list.find("b", name), Some(2));
        assert_eq!(list.find("x", name), None);
    }

    #[test]
    fn scrolling_to_a_row() {
        let mut list = list();
        assert_eq!(list.show(4, 20.0, 50.0), 50.0);
        list.scroll = 50.0;
        assert_eq!(list.show(4, 20.0, 50.0), 50.0);
        assert_eq!(list.show(0, 20.0, 50.0), 0.0);
        list.scroll = 999.0;
        list.clamp(20.0, 50.0);
        assert_eq!(list.scroll, 50.0);
        list.clamp(20.0, 500.0);
        assert_eq!(list.scroll, 0.0);
    }
}
