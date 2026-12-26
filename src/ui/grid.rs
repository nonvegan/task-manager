//! Draws a list with columns, and scrolls it.

use std::collections::HashSet;

use task_manager::pages::{self, Cell, Data, Item, Options, Tone};
use task_manager::settings::Page;
use task_manager::table::{Column, Key, List, Look};

use super::draw::{Align, Font, Rect, icon, rect};
use super::parts::{Act, Frame, Pointer};

pub const ROW: f32 = 24.0;
const BAR: f32 = 14.0;

pub struct Table {
    pub page: Page,
    pub columns: &'static [Column],
    pub look: Look,
    pub list: List,
    pub items: Vec<Item>,
    /// Some rows can be opened.
    tree: bool,
    /// Rows that are not open or closed as they are at first.
    pub turned: HashSet<Key>,
    /// Where the scrolling goes to.
    pub goal: f32,
    /// Where the rows are.
    pub view: Rect,
    /// A header that is being dragged: which, and where the mouse is.
    pub drag: Option<(usize, f32)>,
}

/// Numbers over the headers: the use of the whole computer.
pub type Totals<'a> = &'a dyn Fn(&str) -> Option<f32>;

impl Table {
    pub fn new(page: Page, saved: Option<&String>) -> Self {
        let (columns, sort, descending) = pages::columns(page);
        let mut look = Look::new(columns, sort, descending);
        if let Some(saved) = saved {
            look.read(columns, saved);
        }
        Self {
            page,
            columns,
            look,
            list: List::default(),
            items: Vec::new(),
            tree: false,
            turned: HashSet::new(),
            goal: 0.0,
            view: Rect::default(),
            drag: None,
        }
    }

    pub fn fill(&mut self, data: &Data, options: &Options) {
        let (items, lines) = data.rows(self.page, &self.look, options, &self.turned);
        self.items = items;
        self.tree = !options.fewer && (matches!(self.page, Page::Processes | Page::Users) || options.by_process);
        self.list.set(lines);
        self.list.clamp(ROW, self.view.h);
        self.goal = self.goal.clamp(0.0, self.list.furthest(ROW, self.view.h));
    }

    pub fn item(&self, row: usize) -> Option<&Item> {
        self.items.get(self.list.lines.get(row)?.item)
    }

    /// What the selected rows are about, from top to bottom.
    pub fn chosen(&self) -> impl Iterator<Item = &Item> {
        self.list.chosen().filter_map(|line| self.items.get(line.item))
    }

    pub fn width(&self) -> f32 {
        self.look.visible().map(|column| self.look.width[column]).sum()
    }

    /// Column, left edge and width of each column that is shown.
    pub fn places(&self) -> Vec<(usize, f32, f32)> {
        let mut x = self.view.x - self.list.scroll_x;
        let place = |column| {
            let width = self.look.width[column];
            x += width;
            (column, x - width, width)
        };
        self.look.visible().map(place).collect()
    }

    pub fn furthest_x(&self) -> f32 {
        (self.width() - self.view.w).max(0.0)
    }

    pub fn row_at(&self, y: f32) -> Option<usize> {
        let row = ((y - self.view.y + self.list.scroll) / ROW).floor();
        (y >= self.view.y && y < self.view.bottom() && row >= 0.0)
            .then_some(row as usize)
            .filter(|&row| row < self.list.lines.len())
    }

    /// How many rows fit.
    pub fn page_rows(&self) -> usize {
        (self.view.h / ROW).floor().max(1.0) as usize
    }

    /// Scrolls to a row.
    pub fn show(&mut self, row: usize) {
        self.goal = self.list.show(row, ROW, self.view.h);
    }

    /// The bar that shows how far it is scrolled: where it is, and where its handle.
    pub fn bar(&self) -> Option<(Rect, Rect)> {
        let all = self.list.lines.len() as f32 * ROW;
        if all <= self.view.h || self.view.h <= 0.0 {
            return None;
        }
        let track = rect(self.view.right(), self.view.y, BAR, self.view.h);
        let size = (track.h * self.view.h / all).max(28.0).min(track.h);
        let y = track.y + (track.h - size) * self.list.scroll / self.list.furthest(ROW, self.view.h).max(1.0);
        Some((track, rect(track.x, y, BAR, size)))
    }

    pub fn bar_across(&self) -> Option<(Rect, Rect)> {
        let all = self.width();
        if self.furthest_x() <= 0.0 || self.view.w <= 0.0 {
            return None;
        }
        let track = rect(self.view.x, self.view.bottom(), self.view.w, BAR);
        let size = (track.w * self.view.w / all).max(28.0).min(track.w);
        let x = track.x + (track.w - size) * self.list.scroll_x / self.furthest_x();
        Some((track, rect(x, track.y, size, BAR)))
    }

    /// Where a dragged header would go: in front of which column, and the place of the line.
    pub fn drop_place(&self, x: f32) -> (Option<usize>, f32) {
        let places = self.places();
        for &(column, left, width) in places.iter().skip(1) {
            if x < left + width / 2.0 {
                return (Some(column), left);
            }
        }
        (None, places.last().map_or(0.0, |&(_, left, width)| left + width))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        f: &mut Frame,
        area: Rect,
        data: &Data,
        options: &Options,
        totals: Option<Totals>,
        empty: &str,
        note: impl Fn(&str) -> Option<&'static str>,
    ) {
        let t = f.t;
        let head = if options.fewer {
            0.0
        } else if totals.is_some() {
            46.0
        } else {
            30.0
        };
        let across = if self.width() > area.w - BAR && !options.fewer { BAR } else { 0.0 };
        self.view = rect(area.x, area.y + head, area.w - BAR, (area.h - head - across).max(0.0));
        self.list.scroll_x = self.list.scroll_x.clamp(0.0, self.furthest_x());
        self.list.clamp(ROW, self.view.h);
        if options.fewer {
            self.look.width[0] = self.view.w;
        }

        let focus = f.focus == Some(Act::List);
        f.area(rect(area.x, self.view.y, area.w, self.view.h), Act::List).stop = true;
        self.rows(f, data, options, focus);
        if self.list.lines.is_empty() && !empty.is_empty() {
            let place = rect(self.view.x + 20.0, self.view.y + 24.0, self.view.w - 40.0, 24.0);
            f.p.text(empty, place, Font::Body, Align::Middle, t.dim);
        }
        if head > 0.0 {
            self.header(f, rect(area.x, area.y, area.w, head), totals, note);
        }
        for (bar, act) in [(self.bar(), Act::Thumb), (self.bar_across(), Act::ThumbAcross)] {
            let Some((track, thumb)) = bar else { continue };
            let busy = f.press.as_ref() == Some(&act) || f.hover.as_ref() == Some(&act);
            let thin = if busy { 4.0 } else { 5.0 };
            let shape = if act == Act::Thumb { thumb.inside(thin, 2.0) } else { thumb.inside(2.0, thin) };
            f.p.round(shape, 3.0, t.text.alpha(if busy { 0.5 } else { 0.28 }));
            if act == Act::Thumb {
                f.area(track, Act::Track);
            }
            f.area(thumb, act);
        }
    }

    fn header(
        &mut self,
        f: &mut Frame,
        area: Rect,
        totals: Option<Totals>,
        note: impl Fn(&str) -> Option<&'static str>,
    ) {
        let t = f.t;
        f.area(area, Act::Nothing);
        f.p.clip(area);
        f.p.fill(area, t.back);
        f.p.line(area.x, area.bottom() - f.p.hair(), area.w, false, t.line);
        let places = self.places();
        for &(index, x, width) in &places {
            let column = &self.columns[index];
            let place = rect(x, area.y, width, area.h - f.p.hair());
            let act = Act::Header(index);
            if f.presses(&act) || f.hovers(&act) {
                f.p.fill(place, if f.presses(&act) { t.press } else { t.hover });
            }
            f.p.line(x + width - f.p.hair(), area.y + 6.0, area.h - 12.0, true, t.line);
            let align = if column.right { Align::Right } else { Align::Left };
            let inner = rect(x + 8.0, area.y, width - 17.0, area.h);
            let total = totals.and_then(|totals| totals(column.id));
            let title = match note(column.id) {
                Some(note) => format!("{} {note}", column.title),
                None => column.title.to_string(),
            };
            if totals.is_some() {
                if let Some(total) = total {
                    let text = task_manager::text::whole_percent(total);
                    f.p.text(&text, rect(inner.x, area.y + 4.0, inner.w, 22.0), Font::Big, align, t.text);
                }
                f.p.text(&title, rect(inner.x, area.y + 25.0, inner.w, 18.0), Font::Body, align, t.dim);
            } else {
                f.p.text(&title, rect(inner.x, area.y + 3.0, inner.w, area.h - 4.0), Font::Body, align, t.dim);
            }
            if self.look.sort == index {
                let arrow = if self.look.descending { icon::DOWN } else { icon::UP };
                let place = rect(x + width / 2.0 - 8.0, area.y - 1.0, 16.0, 9.0);
                f.p.text(arrow, place, Font::SmallIcon, Align::Middle, t.dim);
            }
            f.area(place, act).tip = Some(match column.tip == column.title {
                true => column.title.into(),
                false => format!("{}\n{}", column.title, column.tip),
            });
        }
        for &(index, x, width) in &places {
            f.area(rect(x + width - 4.0, area.y, 8.0, area.h), Act::Edge(index)).pointer = Pointer::Resize;
        }
        if let Some((_, x)) = self.drag {
            let (_, line) = self.drop_place(x);
            f.p.fill(rect(line - 1.0, area.y, 2.0, area.h), t.accent);
        }
        f.p.unclip();
    }

    fn rows(&mut self, f: &mut Frame, data: &Data, options: &Options, focus: bool) {
        let t = f.t;
        f.p.clip(self.view);
        let places = self.places();
        let first = (self.list.scroll / ROW).floor() as usize;
        let last = ((self.list.scroll + self.view.h) / ROW).ceil() as usize;
        let hovered = match &f.hover {
            Some(Act::Row(row) | Act::Twisty(row) | Act::Cell(row, _)) if f.press.is_none() => Some(*row),
            _ => None,
        };
        for row in first..last.min(self.list.lines.len()) {
            let line = self.list.lines[row];
            let y = f.p.snap(self.view.y + row as f32 * ROW - self.list.scroll);
            let whole = rect(self.view.x, y, self.view.w, ROW);
            if !line.title {
                f.area(whole, Act::Row(row));
            }
            let item = &self.items[line.item];
            let selected = self.list.selected.contains(&line.key);
            let seen = f.p.sees(&whole);
            for &(index, x, width) in &places {
                let column = &self.columns[index];
                let place = rect(x, y, width, ROW);
                if x + width < self.view.x || x > self.view.right() {
                    continue;
                }
                let copies = matches!(item, Item::Connection(_))
                    && matches!(column.id, "local" | "remote" | "local_port" | "remote_port" | "host");
                if !seen && !copies {
                    continue;
                }
                let cell = data.cell(self.page, item, column.id, options);
                if seen {
                    if let Some(heat) = cell.heat.filter(|_| !t.contrast) {
                        f.p.fill(place, t.heat.alpha(0.05 + 0.4 * heat * heat.sqrt()));
                    }
                    if index == 0 {
                        let back = match cell.tone {
                            Tone::New => Some(t.new),
                            Tone::Gone => Some(t.gone),
                            _ => None,
                        };
                        if let Some(back) = back {
                            f.p.fill(whole, back);
                        }
                    }
                }
                if index == 0 {
                    self.first(f, data, row, place, &cell, seen);
                } else if seen {
                    self.cell(f, index, row, place, &cell, copies);
                }
                if copies && !cell.text.is_empty() {
                    let area = rect(x + 4.0, y, width - 8.0, ROW).cut(&self.view);
                    f.area(area, Act::Cell(row, index)).pointer = Pointer::Hand;
                }
            }
            if seen {
                if selected {
                    f.p.fill(whole, t.select);
                }
                if hovered == Some(row) && !line.title {
                    f.p.fill(whole, t.hover);
                }
                if focus && self.list.focus == Some(line.key) {
                    f.p.outline(whole.inside(1.0, 1.0), 2.0, t.text);
                }
            }
        }
        f.p.unclip();
    }

    /// The first column has the arrow, the icon and the name.
    fn first(&self, f: &mut Frame, data: &Data, row: usize, place: Rect, cell: &Cell, seen: bool) {
        let t = f.t;
        let line = self.list.lines[row];
        let item = &self.items[line.item];
        let mut x = place.x + 8.0 + f32::from(line.depth) * 20.0;
        let opens = self.tree;
        if line.title {
            let act = Act::Twisty(row);
            if f.hovers(&act) {
                f.p.fill(rect(self.view.x, place.y, self.view.w, ROW), t.hover);
            }
            let text = rect(place.x + 10.0, place.y + 1.0, place.w - 14.0, ROW);
            f.p.text(&cell.text, text, Font::Tab, Align::Left, t.link);
            f.area(rect(self.view.x, place.y, self.view.w, ROW), act);
            return;
        }
        if let (Some(open), true) = (line.open, opens) {
            let act = Act::Twisty(row);
            let symbol = if open { icon::DOWN } else { icon::RIGHT };
            let color = if f.hovers(&act) { t.link } else { t.dim };
            f.p.text(symbol, rect(x - 4.0, place.y, 18.0, ROW), Font::SmallIcon, Align::Middle, color);
            f.area(rect(x - 6.0, place.y, 22.0, ROW), act);
        }
        if opens {
            x += 18.0;
        }
        if !seen {
            return;
        }
        let picture = rect(x, place.y + 4.0, 16.0, 16.0);
        let symbol = match item {
            Item::Service(_) => Some(icon::SERVICE),
            Item::Session(_) => Some(icon::PERSON),
            Item::Window(_) if data.icon(item).is_none() => Some(icon::WINDOW),
            _ => None,
        };
        if let Some(symbol) = symbol {
            f.p.text(symbol, picture, Font::Icon, Align::Middle, t.dim);
        } else if let Some(icon) = data.icon(item) {
            f.p.picture(icon, picture, if cell.tone == Tone::Gone { 0.5 } else { 1.0 });
        } else {
            f.p.text(icon::WINDOW, picture, Font::Icon, Align::Middle, t.off);
        }
        x += 23.0;
        let color = if cell.tone == Tone::Dim || cell.tone == Tone::Gone { t.dim } else { t.text };
        f.p.text(&cell.text, rect(x, place.y, place.right() - x - 6.0, ROW), Font::Body, Align::Left, color);
    }

    fn cell(&self, f: &mut Frame, index: usize, row: usize, place: Rect, cell: &Cell, copies: bool) {
        let t = f.t;
        let act = Act::Cell(row, index);
        let color = match cell.tone {
            _ if copies && f.hovers(&act) => t.link,
            Tone::Dim | Tone::Gone => t.dim,
            _ => t.text,
        };
        let mut inner = rect(place.x + 8.0, place.y, place.w - 17.0, ROW);
        if cell.leaf {
            f.p.text(icon::LEAF, rect(inner.x, inner.y, 14.0, ROW), Font::SmallIcon, Align::Left, rgb_leaf(t.dark));
            inner = rect(inner.x + 16.0, inner.y, inner.w - 16.0, ROW);
        }
        let align = if self.columns[index].right { Align::Right } else { Align::Left };
        f.p.text(&cell.text, inner, Font::Body, align, color);
    }

    /// The whole text of a cell that is too narrow for it.
    pub fn cut_text(
        &self,
        f: &mut super::draw::Painter,
        data: &Data,
        options: &Options,
        x: f32,
        y: f32,
    ) -> Option<String> {
        let row = self.row_at(y)?;
        let line = self.list.lines[row];
        let &(index, _, width) = self.places().iter().find(|(_, left, width)| x >= *left && x < left + width)?;
        let text = data.cell(self.page, self.items.get(line.item)?, self.columns[index].id, options).text;
        let mut room = width - 17.0;
        if index == 0 {
            room -= 14.0 + 20.0 * f32::from(line.depth);
            if self.tree {
                room -= 18.0;
            }
        }
        (f.width(&text, Font::Body) > room + 1.0).then_some(text)
    }

    /// As wide as the widest text that is shown now.
    pub fn fit(&mut self, painter: &mut super::draw::Painter, data: &Data, options: &Options, column: usize) {
        let id = self.columns[column].id;
        let mut width = painter.width(self.columns[column].title, Font::Body) + 17.0;
        let first = (self.list.scroll / ROW) as usize;
        for line in self.list.lines.iter().skip(first).take(self.page_rows() + 1).filter(|line| !line.title) {
            let text = data.cell(self.page, &self.items[line.item], id, options).text;
            let arrow = if self.tree { 18.0 } else { 0.0 };
            let before = if column == 0 { 38.0 + arrow + 20.0 * f32::from(line.depth) } else { 17.0 };
            width = width.max(painter.width(&text, Font::Body) + before + 2.0);
        }
        self.look.resize(column, width.min(700.0));
    }
}

fn rgb_leaf(dark: bool) -> super::theme::Color {
    super::theme::rgb(if dark { 0x68b04a } else { 0x3f8a1e })
}
