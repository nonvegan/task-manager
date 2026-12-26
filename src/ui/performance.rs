//! The page Performance: a list of processors, memory, disks, networks and graphics cards, and one of them at large.

use task_manager::graph::{Histories, STEPS, ceiling, ceiling_of_bytes, grid};
use task_manager::model::*;
use task_manager::settings::{CpuView, Page, Settings, Speed};
use task_manager::sys::collector::Focus;
use task_manager::text;

use super::draw::{Align, Font, Rect, rect};
use super::parts::{Act, Frame, Menu, Part};
use super::theme::{Color, Theme};

/// Which number of a part.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Line {
    Main,
    Kernel,
    Read,
    Write,
    Dedicated,
    Shared,
    Each(usize),
    EachKernel(usize),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Summary {
    #[default]
    None,
    /// Only the graph.
    Graph,
    /// Only the list.
    List,
}

#[derive(Default)]
pub struct Performance {
    pub part: Part,
    pub totals: Totals,
    pub facts: Facts,
    /// The past of processors and memory, of disks and networks, and of graphics cards. They are looked at more or
    /// less often, depending on what is on the screen.
    often: Histories<(Part, Line)>,
    rest: Histories<(Part, Line)>,
    gpus: Histories<(Part, Line)>,
    pub summary: Summary,
    /// Which engines the four graphs of a graphics card show.
    pub engines: [usize; 4],
    pub scroll: f32,
    /// The network on the page Network.
    pub network: Option<u64>,
}

const LIST: f32 = 214.0;
const ENTRY: f32 = 62.0;
const FULL: f32 = 100.0;

struct Graph {
    title: String,
    right: String,
    lines: Vec<(Line, bool)>,
    top: f32,
    color: Color,
    unit: Unit,
}

#[derive(Clone, Copy, PartialEq)]
enum Unit {
    Percent,
    Bytes,
    Bits,
    Size,
}

fn write(unit: Unit, value: f32) -> String {
    match unit {
        Unit::Percent => text::percent(value),
        Unit::Bytes => text::speed(value.into()),
        Unit::Bits => text::bits(value.into()),
        Unit::Size => text::size(value as u64),
    }
}

impl Performance {
    pub fn new() -> Self {
        Self { engines: [0, 1, 2, 3], ..Default::default() }
    }

    pub fn focus(&self) -> Focus {
        match self.part {
            Part::Cpu => Focus::Cpu,
            Part::Memory => Focus::Memory,
            Part::Gpu(_) => Focus::Gpu,
            _ => Focus::Other,
        }
    }

    pub fn update(&mut self, mut totals: Totals) {
        let mut values = vec![
            ((Part::Cpu, Line::Main), totals.cpu.total.map(|load| load.all)),
            ((Part::Cpu, Line::Kernel), totals.cpu.total.map(|load| load.kernel)),
            ((Part::Memory, Line::Main), Some(totals.memory.used() as f32)),
        ];
        for (i, load) in totals.cpu.each.iter().enumerate() {
            values.push(((Part::Cpu, Line::Each(i)), Some(load.all)));
            values.push(((Part::Cpu, Line::EachKernel(i)), Some(load.kernel)));
        }
        self.often.push(totals.at, values);
        if totals.quick {
            (self.totals.at, self.totals.cpu, self.totals.memory) = (totals.at, totals.cpu, totals.memory);
            return;
        }
        let mut values: Vec<((Part, Line), Option<f32>)> = Vec::new();
        for disk in &totals.disks {
            let part = Part::Disk(disk.facts.number);
            values.push(((part, Line::Main), disk.active));
            values.push(((part, Line::Read), disk.read.map(|value| value as f32)));
            values.push(((part, Line::Write), disk.write.map(|value| value as f32)));
        }
        for adapter in &totals.adapters {
            let part = Part::Net(adapter.facts.luid);
            values.push(((part, Line::Read), adapter.received.map(|value| value as f32)));
            values.push(((part, Line::Write), adapter.sent.map(|value| value as f32)));
        }
        self.rest.push(totals.at, values);
        let mut values: Vec<((Part, Line), Option<f32>)> = Vec::new();
        for gpu in &totals.gpus {
            let part = Part::Gpu(gpu.facts.luid);
            values.push(((part, Line::Main), gpu.load));
            values.push(((part, Line::Dedicated), Some(gpu.dedicated as f32)));
            values.push(((part, Line::Shared), Some(gpu.shared as f32)));
            values.extend(gpu.engines.iter().enumerate().map(|(i, &load)| ((part, Line::Each(i)), Some(load))));
        }
        if totals.no_gpus {
            totals.gpus = std::mem::take(&mut self.totals.gpus);
        } else {
            self.gpus.push(totals.at, values);
        }
        self.totals = totals;
        if !self.parts().contains(&self.part) && !self.waits() {
            self.part = Part::Cpu;
        }
    }

    /// What a part did in the last minutes.
    fn past(&self, part: Part) -> &Histories<(Part, Line)> {
        match part {
            Part::Cpu | Part::Memory => &self.often,
            Part::Gpu(_) => &self.gpus,
            _ => &self.rest,
        }
    }

    /// Graphics cards come a moment later than the rest.
    fn waits(&self) -> bool {
        matches!(self.part, Part::Gpu(_)) && self.totals.gpus.is_empty()
    }

    pub fn parts(&self) -> Vec<Part> {
        let mut parts = vec![Part::Cpu, Part::Memory];
        parts.extend(self.totals.disks.iter().map(|disk| Part::Disk(disk.facts.number)));
        parts.extend(self.totals.adapters.iter().map(|adapter| Part::Net(adapter.facts.luid)));
        parts.extend(self.totals.gpus.iter().map(|gpu| Part::Gpu(gpu.facts.luid)));
        parts
    }

    fn disk(&self, number: u32) -> Option<&Disk> {
        self.totals.disks.iter().find(|disk| disk.facts.number == number)
    }
    pub fn adapter(&self, luid: u64) -> Option<&Adapter> {
        self.totals.adapters.iter().find(|adapter| adapter.facts.luid == luid)
    }
    fn card(&self, luid: u64) -> Option<(usize, &Gpu)> {
        self.totals.gpus.iter().enumerate().find(|(_, gpu)| gpu.facts.luid == luid)
    }

    pub fn title(&self, part: Part) -> String {
        match part {
            Part::Cpu => "CPU".into(),
            Part::Memory => "Memory".into(),
            Part::Disk(number) => match self.disk(number).map(|disk| disk.facts.letters.as_str()) {
                Some(letters) if !letters.is_empty() => format!("Disk {number} ({letters})"),
                _ => format!("Disk {number}"),
            },
            Part::Net(luid) => self.adapter(luid).map(|adapter| adapter.facts.name.clone()).unwrap_or_default(),
            Part::Gpu(luid) => self.card(luid).map(|(i, _)| format!("GPU {i}")).unwrap_or_default(),
        }
    }

    /// What stands below the name in the list.
    fn lines_below(&self, part: Part) -> Vec<String> {
        let totals = &self.totals;
        match part {
            Part::Cpu => {
                let load = totals.cpu.total.map(|load| text::whole_percent(load.all)).unwrap_or_default();
                vec![match totals.cpu.mhz {
                    Some(mhz) => format!("{load}  {}", text::gigahertz(mhz)),
                    None => load,
                }]
            }
            Part::Memory => vec![format!(
                "{} ({})",
                text::part(totals.memory.used(), totals.memory.total),
                text::whole_percent(totals.memory.percent())
            )],
            Part::Disk(number) => {
                let Some(disk) = self.disk(number) else { return Vec::new() };
                let mut lines: Vec<String> = disk.facts.kind.iter().map(|kind| kind.to_string()).collect();
                lines.extend(disk.active.map(text::whole_percent));
                lines
            }
            Part::Net(luid) => {
                let Some(adapter) = self.adapter(luid) else { return Vec::new() };
                let mut lines = Vec::new();
                if adapter.facts.model != adapter.facts.name {
                    lines.push(adapter.facts.model.clone());
                }
                if let (Some(sent), Some(received)) = (adapter.sent, adapter.received) {
                    lines.push(format!("S: {}  R: {}", text::bits(sent), text::bits(received)));
                }
                lines
            }
            Part::Gpu(luid) => {
                let Some((_, gpu)) = self.card(luid) else { return Vec::new() };
                let mut value = gpu.load.map(text::whole_percent).unwrap_or_default();
                if let Some(warmth) = gpu.celsius {
                    value += &format!("  ({warmth:.0} \u{b0}C)");
                }
                vec![gpu.facts.name.clone(), value]
            }
        }
    }

    pub fn page(&mut self, f: &mut Frame, area: Rect, settings: &Settings, mouse: (f32, f32)) {
        if self.summary == Summary::Graph {
            let part = self.part;
            let hovers = f.p.sees(&area);
            f.area(area, Act::Graph(0));
            if hovers {
                self.graphs(f, area.inside(10.0, 8.0), part, settings, mouse, true);
            }
            return;
        }
        let width = if self.summary == Summary::List { area.w } else { LIST };
        self.list(f, rect(area.x, area.y, width, area.h), settings);
        if self.summary == Summary::List {
            return;
        }
        f.p.line(area.x + LIST, area.y, area.h, true, f.t.line);
        self.detail(f, rect(area.x + LIST + 1.0, area.y, area.w - LIST - 1.0, area.h), settings, mouse);
    }

    pub fn furthest(&self, height: f32) -> f32 {
        (self.parts().len() as f32 * ENTRY + 8.0 - height).max(0.0)
    }

    fn list(&mut self, f: &mut Frame, area: Rect, settings: &Settings) {
        let t = f.t;
        self.scroll = self.scroll.clamp(0.0, self.furthest(area.h));
        f.p.clip(area);
        f.area(area, Act::Nothing);
        let span = span(settings.speed);
        for (i, part) in self.parts().into_iter().enumerate() {
            let entry = rect(area.x, area.y + 4.0 + i as f32 * ENTRY - self.scroll, area.w, ENTRY);
            if !entry.meets(&area) {
                continue;
            }
            let act = Act::Side(part);
            if part == self.part && self.summary == Summary::None {
                f.p.fill(entry, t.select);
            }
            if f.hovers(&act) || f.presses(&act) {
                f.p.fill(entry, if f.presses(&act) { t.press } else { t.hover });
            }
            let mut x = entry.x + 12.0;
            if settings.small_graphs {
                let small = rect(x, entry.y + 9.0, 64.0, ENTRY - 18.0);
                let color = color(&t, part);
                let (lines, top): (&[Line], f32) = match part {
                    Part::Memory => (&[Line::Main], self.totals.memory.total.max(1) as f32),
                    Part::Net(_) => (&[Line::Read, Line::Write], self.speed_top(part, span)),
                    _ => (&[Line::Main], FULL),
                };
                f.p.fill(small, t.back);
                for (i, &line) in lines.iter().enumerate() {
                    self.curve(f, small, (part, line), span, top, color, i == 0, false);
                }
                f.p.outline(small, 0.0, color.mix(t.back, 0.35));
                x += 74.0;
            }
            let inner = entry.right() - x - 8.0;
            let lines = self.lines_below(part);
            let mut y = entry.y + if lines.len() > 1 { 5.0 } else { 11.0 };
            f.p.text(&self.title(part), rect(x, y, inner, 20.0), Font::Tab, Align::Left, t.text);
            y += 19.0;
            for line in lines.iter().take(2) {
                f.p.text(line, rect(x, y, inner, 16.0), Font::Small, Align::Left, t.dim);
                y += 15.0;
            }
            if f.focus.as_ref() == Some(&act) {
                f.p.outline(entry.inside(1.0, 1.0), 2.0, t.text);
            }
            f.area(entry, act).stop = true;
        }
        f.p.unclip();
    }

    /// Networks have no full speed that would make a useful scale, so the scale follows what is there.
    fn speed_top(&self, part: Part, span: u64) -> f32 {
        let past = self.past(part);
        let most = past.most(&(part, Line::Read), span).max(past.most(&(part, Line::Write), span));
        match part {
            // Round in bits, as it is written.
            Part::Net(_) => ceiling(most * 8.0).max(100e3) / 8.0,
            _ => ceiling_of_bytes(most).max(100.0 * 1024.0),
        }
    }

    /// One line of a graph with what is below it.
    #[allow(clippy::too_many_arguments)]
    fn curve(
        &self,
        f: &mut Frame,
        area: Rect,
        key: (Part, Line),
        span: u64,
        top: f32,
        color: Color,
        fill: bool,
        dashed: bool,
    ) {
        if !f.p.sees(&area) {
            return;
        }
        f.p.clip(area);
        for line in self.past(key.0).lines(&key, span) {
            let place = |&(x, value): &(f32, f32)| {
                let y = area.bottom() - (value / top).clamp(0.0, 1.0) * (area.h - 1.5) - 0.75;
                (area.x + x * area.w, y)
            };
            let points: Vec<(f32, f32)> = line.iter().map(place).collect();
            f.p.graph(&points, area.bottom(), fill.then(|| color.alpha(0.14)), color, dashed);
        }
        f.p.unclip();
    }

    /// A graph with its frame and lines, and the value under the mouse.
    fn graph(&self, f: &mut Frame, area: Rect, part: Part, graph: &Graph, span: u64, index: usize, mouse: (f32, f32)) {
        let t = f.t;
        if !f.p.sees(&area) {
            f.area(area, Act::Graph(index));
            return;
        }
        let weak = graph.color.alpha(if t.dark { 0.16 } else { 0.13 });
        if area.h > 40.0 && area.w > 60.0 {
            for i in 1..10 {
                let y = area.y + area.h * i as f32 / 10.0;
                if area.h > 120.0 || i % 5 == 0 {
                    f.p.line(area.x, y, area.w, false, weak);
                }
            }
            // The lines go along with the time.
            let step = span / 20;
            let first = self.past(part).now() % step.max(1);
            for i in 0..=20 {
                let x = 1.0 - (first + i * step) as f32 / span as f32;
                if x > 0.0 && (area.w > 240.0 || i % 4 == 0) {
                    f.p.line(area.x + x * area.w, area.y, area.h, true, weak);
                }
            }
        }
        for (i, &(line, dashed)) in graph.lines.iter().enumerate() {
            let fill = i == 0 || matches!(line, Line::Kernel | Line::EachKernel(_));
            self.curve(f, area, (part, line), span, graph.top, graph.color, fill, dashed);
        }
        f.p.outline(area, 0.0, graph.color.mix(t.back, 0.3));

        if f.hover == Some(Act::Graph(index)) && area.contains(mouse.0, mouse.1) {
            let x = (mouse.0 - area.x) / area.w;
            let mut parts = Vec::new();
            let mut ago = 0;
            for &(line, _) in &graph.lines {
                let Some((value, when)) = self.past(part).near(&(part, line), span, x) else { continue };
                ago = when;
                let place = area.right() - when as f32 / span as f32 * area.w;
                let y = area.bottom() - (value / graph.top).clamp(0.0, 1.0) * area.h;
                f.p.line(place, area.y, area.h, true, t.text.alpha(0.35));
                f.p.round(rect(place - 3.0, y - 3.0, 6.0, 6.0), 3.0, graph.color);
                let name = match line {
                    Line::Kernel | Line::EachKernel(_) => "kernel ",
                    Line::Read if graph.unit == Unit::Bits => "received ",
                    Line::Write if graph.unit == Unit::Bits => "sent ",
                    Line::Read => "read ",
                    Line::Write => "write ",
                    _ => "",
                };
                parts.push(format!("{name}{}", write(graph.unit, value)));
            }
            if !parts.is_empty() {
                let label = format!("{}   {} s ago", parts.join("   "), (ago as f32 / 1000.0).round());
                let width = f.p.width(&label, Font::Small) + 16.0;
                let left = (mouse.0 + 12.0).min(area.right() - width - 4.0).max(area.x + 4.0);
                let place = rect(left, area.y + 6.0, width, 22.0);
                if width < area.w {
                    f.p.round(place, 2.0, t.bar);
                    f.p.outline(place, 2.0, t.line);
                    f.p.text(&label, place, Font::Small, Align::Middle, t.text);
                }
            }
        }
        f.area(area, Act::Graph(index));
    }

    fn graphs(&self, f: &mut Frame, area: Rect, part: Part, settings: &Settings, mouse: (f32, f32), bare: bool) {
        let t = f.t;
        let span = span(settings.speed);
        let color = color(&t, part);
        let time = span_text(settings.speed);
        // The words above and below a graph.
        let above = |f: &mut Frame, x: f32, y: f32, w: f32, left: &str, right: &str| {
            f.p.text(left, rect(x, y, w * 0.8, 18.0), Font::Small, Align::Left, t.dim);
            f.p.text(right, rect(x + w * 0.5, y, w * 0.5, 18.0), Font::Small, Align::Right, t.dim);
        };
        match part {
            Part::Cpu if settings.cpu_view != CpuView::Overall && !self.totals.cpu.each.is_empty() => {
                let count = self.totals.cpu.each.len();
                let nodes = &self.facts.cpu.nodes;
                let by_node = settings.cpu_view == CpuView::Nodes;
                let count = if by_node { nodes.iter().max().map_or(1, |&node| node as usize + 1) } else { count };
                above(f, area.x, area.y, area.w, &format!("% Utilization over {time}"), "100%");
                let area = rect(area.x, area.y + 18.0, area.w, area.h - 20.0);
                let gap = if count > 32 { 3.0 } else { 6.0 };
                let (columns, rows) = grid(count, area.w, area.h);
                let w = (area.w - gap * (columns - 1) as f32) / columns as f32;
                let h = (area.h - gap * (rows - 1) as f32) / rows as f32;
                for i in 0..count {
                    let (column, row) = (i % columns, i / columns);
                    let place = rect(area.x + column as f32 * (w + gap), area.y + row as f32 * (h + gap), w, h);
                    let mut lines = vec![(Line::Each(i), false)];
                    if by_node && count == 1 {
                        lines = vec![(Line::Main, false)];
                    }
                    if settings.kernel {
                        lines.push(if by_node && count == 1 {
                            (Line::Kernel, false)
                        } else {
                            (Line::EachKernel(i), false)
                        });
                    }
                    let graph = Graph {
                        title: String::new(),
                        right: String::new(),
                        lines,
                        top: FULL,
                        color,
                        unit: Unit::Percent,
                    };
                    f.p.fill(place, t.back);
                    self.graph(f, place, part, &graph, span, i, mouse);
                }
            }
            Part::Gpu(luid) => {
                let Some((_, gpu)) = self.card(luid) else { return };
                let count = gpu.facts.engines.len().clamp(1, 4);
                let rows = count.div_ceil(2);
                let small = if bare { 0.0 } else { 62.0 };
                let gap = 12.0;
                let columns = if count > 1 { 2 } else { 1 };
                let w = (area.w - gap * (columns - 1) as f32) / columns as f32;
                let h = ((area.h - 2.0 * (small + 24.0)) / rows as f32 - 26.0).max(30.0);
                for slot in 0..count {
                    let engine = self.engines[slot].min(gpu.facts.engines.len().saturating_sub(1));
                    let x = area.x + (slot % columns) as f32 * (w + gap);
                    let y = area.y + (slot / columns) as f32 * (h + 26.0);
                    let name = gpu.facts.engines.get(engine).map_or("", String::as_str);
                    let act = Act::Menu(Menu::Engine(slot));
                    let label = f.p.width(name, Font::Small) + 18.0;
                    let place = rect(x, y + 2.0, label + 4.0, 20.0);
                    f.shade(place, 2.0, &act);
                    f.p.text(name, rect(x + 2.0, y + 2.0, label, 20.0), Font::Small, Align::Left, t.dim);
                    let arrow = rect(x + label - 12.0, y + 3.0, 12.0, 20.0);
                    f.p.text(super::draw::icon::DOWN, arrow, Font::SmallIcon, Align::Middle, t.dim);
                    f.area(place, act).stop = true;
                    let load = gpu.engines.get(engine).map(|&load| text::whole_percent(load)).unwrap_or_default();
                    f.p.text(&load, rect(x + w * 0.5, y + 2.0, w * 0.5, 20.0), Font::Small, Align::Right, t.dim);
                    let lines = vec![(Line::Each(engine), false)];
                    let graph = Graph {
                        title: String::new(),
                        right: String::new(),
                        lines,
                        top: FULL,
                        color,
                        unit: Unit::Percent,
                    };
                    self.graph(f, rect(x, y + 23.0, w, h), part, &graph, span, slot, mouse);
                }
                if small > 0.0 {
                    let kinds = [
                        ("Dedicated GPU memory usage", Line::Dedicated, gpu.facts.dedicated),
                        ("Shared GPU memory usage", Line::Shared, gpu.facts.shared),
                    ];
                    let mut y = area.y + rows as f32 * (h + 26.0);
                    for (i, (name, line, most)) in kinds.into_iter().enumerate() {
                        above(f, area.x, y + 2.0, area.w, name, &text::size(most));
                        let lines = vec![(line, false)];
                        let top = most.max(1) as f32;
                        let graph =
                            Graph { title: String::new(), right: String::new(), lines, top, color, unit: Unit::Size };
                        self.graph(f, rect(area.x, y + 21.0, area.w, small), part, &graph, span, count + i, mouse);
                        y += small + 24.0;
                    }
                }
            }
            _ => {
                let mut graphs = Vec::new();
                let graph = |title: &str, right: String, lines: Vec<(Line, bool)>, top: f32, unit: Unit| Graph {
                    title: title.into(),
                    right,
                    lines,
                    top,
                    color,
                    unit,
                };
                match part {
                    Part::Cpu => {
                        let mut lines = vec![(Line::Main, false)];
                        if settings.kernel {
                            lines.push((Line::Kernel, false));
                        }
                        graphs.push((1.0, graph("% Utilization", "100%".into(), lines, FULL, Unit::Percent)));
                    }
                    Part::Memory => {
                        let total = self.totals.memory.total;
                        let lines = vec![(Line::Main, false)];
                        graphs.push((
                            1.0,
                            graph("Memory usage", text::size(total), lines, total.max(1) as f32, Unit::Size),
                        ));
                    }
                    Part::Disk(_) => {
                        let lines = vec![(Line::Main, false)];
                        graphs.push((0.68, graph("Active time", "100%".into(), lines, FULL, Unit::Percent)));
                        let top = self.speed_top(part, span);
                        let lines = vec![(Line::Read, false), (Line::Write, true)];
                        graphs.push((
                            0.32,
                            graph("Disk transfer rate", text::speed(top.into()), lines, top, Unit::Bytes),
                        ));
                    }
                    _ => {
                        let top = self.speed_top(part, span);
                        let lines = vec![(Line::Read, false), (Line::Write, true)];
                        graphs.push((1.0, graph("Throughput", text::bits(top.into()), lines, top, Unit::Bits)));
                    }
                }
                let composition = part == Part::Memory && !bare;
                let mut y = area.y;
                let room = area.h - if composition { 64.0 } else { 0.0 };
                let count = graphs.len();
                for (i, (share, graph)) in graphs.into_iter().enumerate() {
                    let whole = room * share;
                    above(f, area.x, y, area.w, &graph.title, &graph.right);
                    self.graph(f, rect(area.x, y + 18.0, area.w, whole - 38.0), part, &graph, span, i, mouse);
                    let last = if i + 1 == count { "0" } else { "" };
                    above(f, area.x, y + whole - 19.0, area.w, time, last);
                    y += whole;
                }
                if composition {
                    self.composition(f, rect(area.x, y, area.w, 56.0), color);
                }
            }
        }
    }

    /// What the memory is used for, as one bar.
    fn composition(&self, f: &mut Frame, area: Rect, color: Color) {
        let t = f.t;
        let memory = &self.totals.memory;
        f.p.text("Memory composition", rect(area.x, area.y, area.w, 18.0), Font::Small, Align::Left, t.dim);
        let bar = rect(area.x, area.y + 19.0, area.w, area.h - 20.0);
        let total = memory.total.max(1) as f32;
        if let Some([modified, standby, free]) = memory.lists {
            let used = memory.total.saturating_sub(modified + standby + free);
            let packed = memory.compressed.filter(|&size| size > 0);
            let more = packed.map(|size| format!(" ({} of it compressed)", text::size(size))).unwrap_or_default();
            let parts = [
                (
                    used,
                    0.34,
                    format!("In use: {}{more}\nMemory used by processes, drivers and Windows", text::size(used)),
                ),
                (
                    modified,
                    0.2,
                    format!("Modified: {}\nHas to be written to the disk before it can be used", text::size(modified)),
                ),
                (
                    standby,
                    0.09,
                    format!("Standby: {}\nHolds files and programs that are not in use now", text::size(standby)),
                ),
                (free, 0.0, format!("Free: {}\nHolds nothing, and is used first", text::size(free))),
            ];
            let mut x = bar.x;
            for (i, (size, strength, tip)) in parts.into_iter().enumerate() {
                let width = if i == 3 { bar.right() - x } else { bar.w * size as f32 / total };
                let part = rect(x, bar.y, width, bar.h);
                f.p.fill(part, color.alpha(strength));
                if i > 0 {
                    f.p.line(x, bar.y, bar.h, true, color.mix(t.back, 0.3));
                }
                f.area(part, Act::Graph(10 + i)).tip = Some(tip);
                x += width;
            }
        }
        f.p.outline(bar, 0.0, color.mix(t.back, 0.3));
    }

    fn detail(&mut self, f: &mut Frame, area: Rect, settings: &Settings, mouse: (f32, f32)) {
        let t = f.t;
        let part = self.part;
        f.area(area, Act::Nothing);
        let area = area.inside(18.0, 10.0);
        let (left, right) = self.numbers(part);
        let model = self.model(part);
        let title = self.title(part);
        let width = f.p.width(&title, Font::Title).min(area.w * 0.6);
        f.p.text(&title, rect(area.x, area.y, width + 2.0, 34.0), Font::Title, Align::Left, t.text);
        let place = rect(area.x + width + 16.0, area.y + 8.0, area.w - width - 16.0, 24.0);
        f.p.text(&model, place, Font::Tab, Align::Right, t.text);

        // The numbers get the room they need, the graph takes the rest.
        let rows = left.chunks(3).count();
        let needed = (rows as f32 * 44.0).max(right.len() as f32 * 18.0) + 8.0;
        let stats = needed.min(area.h * 0.5);
        let graph = rect(area.x, area.y + 40.0, area.w, (area.h - 40.0 - stats).max(60.0));
        self.graphs(f, graph, part, settings, mouse, false);

        let below = rect(area.x, graph.bottom() + 8.0, area.w, area.bottom() - graph.bottom() - 4.0);
        f.p.clip(below);
        // The same columns in every row, so that the numbers stand below each other.
        let mut columns = [66.0f32; 3];
        for (i, (label, value, mark)) in left.iter().enumerate() {
            let mark = if mark.is_some() { 8.0 } else { 0.0 };
            let width = f.p.width(value, Font::Big).max(f.p.width(label, Font::Small)) + mark;
            columns[i % 3] = columns[i % 3].max(width);
        }
        let mut furthest = below.x;
        for (row, chunk) in left.chunks(3).enumerate() {
            let mut x = below.x;
            for ((label, value, mark), column) in chunk.iter().zip(columns) {
                let mut inner = x;
                if let Some(dashed) = mark {
                    let color = color(&t, part);
                    let y = below.y + row as f32 * 44.0;
                    for i in 0..if *dashed { 5 } else { 1 } {
                        let part = if *dashed {
                            rect(x, y + 5.0 + i as f32 * 8.0, 2.0, 5.0)
                        } else {
                            rect(x, y + 5.0, 2.0, 37.0)
                        };
                        f.p.fill(part, color);
                    }
                    inner += 8.0;
                }
                let y = below.y + row as f32 * 44.0;
                f.p.text(label, rect(inner, y, column + 4.0, 18.0), Font::Small, Align::Left, t.dim);
                f.p.text(value, rect(inner, y + 17.0, column + 4.0, 24.0), Font::Big, Align::Left, t.text);
                x += column + 20.0;
            }
            furthest = furthest.max(x);
        }
        let x = furthest.max(below.x + below.w * 0.42).min(below.right() - 120.0) + 6.0;
        let label = right.iter().map(|(label, _)| f.p.width(label, Font::Small)).fold(0.0, f32::max) + 12.0;
        for (i, (name, value)) in right.iter().enumerate() {
            let y = below.y + i as f32 * 18.0;
            f.p.text(name, rect(x, y, label, 18.0), Font::Small, Align::Left, t.dim);
            f.copyable(rect(x + label, y, below.right() - x - label, 18.0), value, Font::Small, Align::Left);
        }
        f.p.unclip();
    }

    fn model(&self, part: Part) -> String {
        match part {
            Part::Cpu => self.facts.cpu.name.clone(),
            Part::Memory => {
                let memory = &self.facts.memory;
                let size = if memory.installed > 0 { memory.installed } else { self.totals.memory.total };
                format!("{} {}", text::size(size), memory.kind.unwrap_or("")).trim().to_string()
            }
            Part::Disk(number) => self.disk(number).map(|disk| disk.facts.model.clone()).unwrap_or_default(),
            Part::Net(luid) => self.adapter(luid).map(|adapter| adapter.facts.model.clone()).unwrap_or_default(),
            Part::Gpu(luid) => self.card(luid).map(|(_, gpu)| gpu.facts.name.clone()).unwrap_or_default(),
        }
    }

    /// The large numbers on the left, with a sample of their line if there is more than one, and the facts on the right.
    #[allow(clippy::type_complexity)]
    pub fn numbers(&self, part: Part) -> (Vec<(&'static str, String, Option<bool>)>, Vec<(&'static str, String)>) {
        let mut left: Vec<(&'static str, String, Option<bool>)> = Vec::new();
        let mut right: Vec<(&'static str, String)> = Vec::new();
        let speed = |value: Option<f64>| value.map(text::speed).unwrap_or_default();
        let bits = |value: Option<f64>| value.map(text::bits).unwrap_or_default();
        match part {
            Part::Cpu => {
                let cpu = &self.totals.cpu;
                let facts = &self.facts.cpu;
                left.push((
                    "Utilization",
                    cpu.total.map(|load| text::whole_percent(load.all)).unwrap_or_default(),
                    None,
                ));
                left.push(("Speed", cpu.mhz.map(text::gigahertz).unwrap_or_default(), None));
                left.push(("Up time", text::days(cpu.up), None));
                left.push(("Processes", text::count(cpu.processes.into()), None));
                left.push(("Threads", text::count(cpu.threads.into()), None));
                left.push(("Handles", text::count(cpu.handles.into()), None));
                if facts.base_mhz > 0 {
                    right.push(("Base speed", text::gigahertz(facts.base_mhz.into())));
                }
                right.push(("Sockets", facts.sockets.to_string()));
                right.push(("Cores", facts.cores.to_string()));
                right.push(("Logical processors", facts.logical.to_string()));
                if let Some(state) = facts.virtualization {
                    right.push(("Virtualization", state.into()));
                }
                if facts.hypervisor {
                    right.push(("Virtual machine", "Yes".into()));
                }
                for (name, size) in ["L1 cache", "L2 cache", "L3 cache"].into_iter().zip(facts.cache) {
                    if size > 0 {
                        right.push((name, text::size(size)));
                    }
                }
            }
            Part::Memory => {
                let memory = &self.totals.memory;
                let facts = &self.facts.memory;
                let used = match memory.compressed.filter(|&size| size > 0) {
                    Some(packed) => format!("{} ({})", text::size(memory.used()), text::size(packed)),
                    None => text::size(memory.used()),
                };
                let name =
                    if memory.compressed.is_some_and(|size| size > 0) { "In use (Compressed)" } else { "In use" };
                left.push((name, used, None));
                left.push(("Available", text::size(memory.available), None));
                left.push(("Cached", text::size(memory.cached), None));
                left.push(("Committed", text::part(memory.committed, memory.limit), None));
                left.push(("Paged pool", text::size(memory.paged), None));
                left.push(("Non-paged pool", text::size(memory.nonpaged), None));
                if let Some(mhz) = facts.mhz {
                    // Two transfers in each beat, and this is how many there are.
                    right.push(("Speed", format!("{mhz} MT/s")));
                }
                if let Some((used, all)) = facts.slots {
                    right.push(("Slots used", format!("{used} of {all}")));
                }
                if let Some(form) = facts.form {
                    right.push(("Form factor", form.into()));
                }
                if facts.installed > memory.total && memory.total > 0 {
                    right.push(("Hardware reserved", text::size(facts.installed - memory.total)));
                }
            }
            Part::Disk(number) => {
                let Some(disk) = self.disk(number) else { return (left, right) };
                left.push(("Active time", disk.active.map(text::whole_percent).unwrap_or_default(), None));
                let response = disk.response.map(|ms| format!("{ms:.1} ms")).unwrap_or_default();
                left.push(("Average response time", response, None));
                left.push(("Read speed", speed(disk.read), Some(false)));
                left.push(("Write speed", speed(disk.write), Some(true)));
                left.swap(1, 2);
                left.swap(2, 3);
                let yes = |on: bool| if on { "Yes" } else { "No" }.to_string();
                right.push(("Capacity", text::size(disk.facts.capacity)));
                if disk.facts.formatted > 0 {
                    right.push(("Formatted", text::size(disk.facts.formatted)));
                }
                right.push(("System disk", yes(disk.facts.system)));
                right.push(("Page file", yes(disk.facts.page_file)));
                if let Some(kind) = disk.facts.kind {
                    right.push(("Type", kind.into()));
                }
            }
            Part::Net(luid) => {
                let Some(adapter) = self.adapter(luid) else { return (left, right) };
                let facts = &adapter.facts;
                left.push(("Send", bits(adapter.sent), Some(true)));
                left.push(("Receive", bits(adapter.received), Some(false)));
                right.push(("Adapter name", facts.name.clone()));
                if let Some(wifi) = &facts.wifi {
                    right.push(("SSID", wifi.network.clone()));
                }
                if !facts.dns.is_empty() {
                    right.push(("DNS name", facts.dns.clone()));
                }
                let kind = match (facts.kind, &facts.wifi) {
                    (AdapterKind::Wifi, Some(wifi)) => wifi.kind,
                    (AdapterKind::Wifi, None) => "Wi-Fi",
                    (AdapterKind::Ethernet, _) => "Ethernet",
                    (AdapterKind::Bluetooth, _) => "Bluetooth PAN",
                    (AdapterKind::Mobile, _) => "Mobile",
                    (AdapterKind::Other, _) => "Other",
                };
                right.push(("Connection type", kind.into()));
                right.extend(facts.ipv4.iter().map(|address| ("IPv4 address", address.clone())));
                right.extend(facts.ipv6.iter().map(|address| ("IPv6 address", address.clone())));
                if let Some(wifi) = &facts.wifi {
                    right.push(("Signal strength", format!("{}%", wifi.signal)));
                }
                if !facts.mac.is_empty() {
                    right.push(("Physical address", facts.mac.clone()));
                }
                if adapter.link > 0 {
                    right.push(("Link speed", text::link(adapter.link as f64, 0)));
                }
            }
            Part::Gpu(luid) => {
                let Some((_, gpu)) = self.card(luid) else { return (left, right) };
                let facts = &gpu.facts;
                left.push(("Utilization", gpu.load.map(text::whole_percent).unwrap_or_default(), None));
                left.push(("Dedicated GPU memory", text::part(gpu.dedicated, facts.dedicated), None));
                left.push(("Shared GPU memory", text::part(gpu.shared, facts.shared), None));
                let all = text::part(gpu.dedicated + gpu.shared, facts.dedicated + facts.shared);
                left.push(("GPU memory", all, None));
                if let Some(warmth) = gpu.celsius {
                    left.push(("GPU temperature", format!("{warmth:.0} \u{b0}C"), None));
                }
                let known = [
                    ("Driver version", &facts.driver),
                    ("Driver date", &facts.driver_date),
                    ("DirectX version", &facts.directx),
                    ("Physical location", &facts.place),
                ];
                right.extend(known.into_iter().filter_map(|(name, value)| Some((name, value.clone()?))));
            }
        }
        (left, right)
    }

    /// Everything about a part, for the clipboard.
    pub fn copy(&self) -> String {
        let (left, right) = self.numbers(self.part);
        let mut text = format!("{}\r\n\r\n\t{}\r\n\r\n", self.title(self.part), self.model(self.part));
        for (name, value) in right {
            text += &format!("\t{name}:\t{value}\r\n");
        }
        text += "\r\n";
        for (name, value, _) in left {
            text += &format!("\t{name}\t{value}\r\n");
        }
        text
    }

    /// The upper part of the page Network: one adapter with its graph and its addresses.
    pub fn network(&mut self, f: &mut Frame, area: Rect, settings: &Settings, mouse: (f32, f32)) {
        let t = f.t;
        f.area(area, Act::Nothing);
        let known = self.network.filter(|&luid| self.adapter(luid).is_some());
        let Some(luid) = known.or_else(|| self.busiest()) else {
            f.p.text("No network is connected.", area, Font::Body, Align::Middle, t.dim);
            return;
        };
        self.network = Some(luid);
        let part = Part::Net(luid);
        let area = area.inside(14.0, 10.0);
        let facts_width = 300.0f32.min(area.w * 0.45);
        let graph = rect(area.x, area.y, area.w - facts_width - 20.0, area.h);
        let span = span(settings.speed);
        let top = self.speed_top(part, span);

        let title = self.title(part);
        if self.totals.adapters.len() > 1 {
            let width = (f.p.width(&title, Font::Body) + 42.0).min(graph.w * 0.6);
            f.choice(rect(graph.x, graph.y, width, 24.0), &title, Act::Menu(Menu::Adapter));
        } else {
            f.p.text(&title, rect(graph.x, graph.y, graph.w * 0.7, 24.0), Font::Tab, Align::Left, t.text);
        }
        let right = rect(graph.x + graph.w * 0.5, graph.y + 8.0, graph.w * 0.5, 18.0);
        f.p.text(&text::bits(top.into()), right, Font::Small, Align::Right, t.dim);
        let place = rect(graph.x, graph.y + 28.0, graph.w, graph.h - 46.0);
        let lines = vec![(Line::Read, false), (Line::Write, true)];
        let color = t.network;
        let what = Graph { title: String::new(), right: String::new(), lines, top, color, unit: Unit::Bits };
        self.graph(f, place, part, &what, span, 0, mouse);
        let below = rect(graph.x, graph.bottom() - 17.0, graph.w, 17.0);
        f.p.text(span_text(settings.speed), below, Font::Small, Align::Left, t.dim);
        f.p.text("0", below, Font::Small, Align::Right, t.dim);

        let (left, right) = self.numbers(part);
        let mut x = area.right() - facts_width;
        for (label, value, dashed) in &left {
            let dashed = *dashed == Some(true);
            for i in 0..if dashed { 5 } else { 1 } {
                let y = area.y + 2.0;
                let mark = if dashed { rect(x, y + i as f32 * 8.0, 2.0, 5.0) } else { rect(x, y, 2.0, 37.0) };
                f.p.fill(mark, color);
            }
            f.p.text(label, rect(x + 8.0, area.y - 2.0, 120.0, 18.0), Font::Small, Align::Left, t.dim);
            f.p.text(value, rect(x + 8.0, area.y + 15.0, 130.0, 24.0), Font::Big, Align::Left, t.text);
            x += 140.0;
        }
        let x = area.right() - facts_width;
        let room = ((area.h - 44.0) / 18.0).floor() as usize;
        for (i, (name, value)) in right.iter().filter(|(name, _)| *name != "Adapter name").take(room).enumerate() {
            let y = area.y + 46.0 + i as f32 * 18.0;
            f.p.text(name, rect(x, y, 96.0, 18.0), Font::Small, Align::Left, t.dim);
            f.copyable(rect(x + 98.0, y, facts_width - 98.0, 18.0), value, Font::Small, Align::Left);
        }
    }

    fn busiest(&self) -> Option<u64> {
        let all = &self.totals.adapters;
        all.iter().max_by_key(|adapter| adapter.total_received).map(|adapter| adapter.facts.luid)
    }
}

/// How long a graph goes back, in milliseconds.
fn span(speed: Speed) -> u64 {
    speed.interval().map_or(1000, |interval| interval.as_millis() as u64) * STEPS
}

fn span_text(speed: Speed) -> &'static str {
    match speed {
        Speed::High => "30 seconds",
        Speed::Low => "4 minutes",
        Speed::Normal | Speed::Paused => "60 seconds",
    }
}

fn color(theme: &Theme, part: Part) -> Color {
    match part {
        Part::Cpu => theme.cpu,
        Part::Memory => theme.memory,
        Part::Disk(_) => theme.disk,
        Part::Net(_) => theme.network,
        Part::Gpu(_) => theme.gpu,
    }
}

/// Rows of the window with the details of all networks: a name, and the value for each of them.
pub fn network_details(totals: &Totals) -> Vec<(&'static str, Vec<String>)> {
    let all = &totals.adapters;
    let row = |name, value: &dyn Fn(&Adapter) -> String| (name, all.iter().map(value).collect::<Vec<_>>());
    let share = |a: &Adapter| match (a.sent, a.received) {
        (Some(sent), Some(received)) if a.link > 0 => {
            text::percent((sent.max(received) * 800.0 / a.link as f64) as f32)
        }
        _ => String::new(),
    };
    vec![
        row("Property", &|a| a.facts.name.clone()),
        row("Utilization", &share),
        row("Link speed", &|a| if a.link > 0 { text::link(a.link as f64, 0) } else { String::new() }),
        row("Send", &|a| a.sent.map(text::bits).unwrap_or_default()),
        row("Receive", &|a| a.received.map(text::bits).unwrap_or_default()),
        row("Bytes sent", &|a| text::count(a.total_sent)),
        row("Bytes received", &|a| text::count(a.total_received)),
        row("Bytes", &|a| text::count(a.total_sent + a.total_received)),
        row("Unicasts received", &|a| text::count(a.packets[0])),
        row("Unicasts sent", &|a| text::count(a.packets[1])),
        row("Other packets received", &|a| text::count(a.packets[2])),
        row("Other packets sent", &|a| text::count(a.packets[3])),
        row("Dropped", &|a| text::count(a.packets[4])),
        row("Errors", &|a| text::count(a.packets[5])),
    ]
}

/// Used where a page without a list of its own is asked for one.
pub fn has_list(page: Page) -> bool {
    !matches!(page, Page::Performance | Page::Settings)
}
