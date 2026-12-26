//! The last minute of a number, for the graphs.

use std::collections::{HashMap, VecDeque};
use std::hash::Hash;

/// How many steps a graph is long, as in the original: a minute at the normal speed.
pub const STEPS: u64 = 60;
/// Enough for the slowest speed after the normal one.
const MOST: usize = 260;

/// `NaN` where nothing was measured, which leaves a gap.
#[derive(Clone, Debug, Default)]
pub struct History(VecDeque<f32>);

impl History {
    pub fn last(&self) -> Option<f32> {
        self.0.back().copied().filter(|value| !value.is_nan())
    }
}

/// Many numbers that were all measured at the same times.
pub struct Histories<K> {
    /// Milliseconds.
    times: VecDeque<u64>,
    all: HashMap<K, History>,
}

impl<K> Default for Histories<K> {
    fn default() -> Self {
        Self { times: VecDeque::new(), all: HashMap::new() }
    }
}

impl<K: Eq + Hash> Histories<K> {
    pub fn push(&mut self, at: u64, values: impl IntoIterator<Item = (K, Option<f32>)>) {
        // Two looks in a row count as one.
        let again = self.times.back().is_some_and(|last| at.saturating_sub(*last) < 200);
        if again {
            self.times.pop_back();
            self.all.values_mut().for_each(|history| history.0.truncate(self.times.len()));
        }
        let before = self.times.len();
        self.times.push_back(at);
        for (key, value) in values {
            let history = &mut self.all.entry(key).or_default().0;
            // Something new has no past. That is a gap, not a zero.
            while history.len() < before {
                history.push_front(f32::NAN);
            }
            history.push_back(value.unwrap_or(f32::NAN));
        }
        // What is gone is forgotten.
        self.all.retain(|_, history| history.0.len() == before + 1);
        if self.times.len() > MOST {
            self.times.pop_front();
            for history in self.all.values_mut() {
                history.0.pop_front();
            }
        }
    }

    pub fn last(&self, key: &K) -> Option<f32> {
        self.all.get(key)?.last()
    }

    /// The newest time.
    pub fn now(&self) -> u64 {
        self.times.back().copied().unwrap_or(0)
    }

    /// Where the points are: 0 is `span` ago and 1 is now. Each part of the answer is a line without gaps.
    pub fn lines(&self, key: &K, span: u64) -> Vec<Vec<(f32, f32)>> {
        let Some(history) = self.all.get(key) else { return Vec::new() };
        let now = self.now();
        let mut lines = vec![Vec::new()];
        let mut before = None;
        for (&time, &value) in self.times.iter().zip(&history.0) {
            let x = 1.0 - (now - time) as f32 / span.max(1) as f32;
            // Longer than any speed: the program was paused, or the computer slept.
            let pause = before.is_some_and(|before| time - before > 9_000);
            before = Some(time);
            if value.is_nan() || pause {
                lines.push(Vec::new());
            }
            if !value.is_nan() {
                lines.last_mut().expect("there is always one").push((x, value));
            }
        }
        for line in &mut lines {
            // One point before the edge is enough to reach it.
            let first = line.iter().position(|&(x, _)| x >= 0.0).unwrap_or(line.len());
            line.drain(..first.saturating_sub(1));
        }
        lines.retain(|line| line.len() > 1);
        lines
    }

    /// The largest value that can be seen.
    pub fn most(&self, key: &K, span: u64) -> f32 {
        self.lines(key, span).iter().flatten().map(|&(_, value)| value).fold(0.0, f32::max)
    }

    /// The value nearest to a place from 0 to 1, and how many milliseconds ago it was.
    pub fn near(&self, key: &K, span: u64, x: f32) -> Option<(f32, u64)> {
        let ago = ((1.0 - x).clamp(0.0, 1.0) * span as f32) as u64;
        let when = self.now().saturating_sub(ago);
        let nearest = (0..self.times.len()).min_by_key(|&i| self.times[i].abs_diff(when))?;
        let value = self.all.get(key)?.0.get(nearest).copied().filter(|value| !value.is_nan())?;
        Some((value, self.now() - self.times[nearest]))
    }
}

/// A round number that is at least `most`, for the top of a graph of speeds in bytes per second.
pub fn ceiling(most: f32) -> f32 {
    const STEPS: [f32; 3] = [1.0, 2.0, 5.0];
    let mut unit = 10e3;
    loop {
        for step in STEPS {
            if most <= step * unit {
                return step * unit;
            }
        }
        unit *= 10.0;
        if !unit.is_finite() {
            return most;
        }
    }
}

/// The same for units of 1024: "50 MB/s".
pub fn ceiling_of_bytes(most: f32) -> f32 {
    let mut unit = 1024.0;
    while most > 500.0 * unit && unit < 1e12 {
        unit *= 1024.0;
    }
    let steps = [1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0];
    steps.into_iter().map(|step| step * unit).find(|&top| most <= top).unwrap_or(most)
}

/// How many graphs stand next to each other, for `count` processors in a place of this shape.
pub fn grid(count: usize, width: f32, height: f32) -> (usize, usize) {
    if count == 0 {
        return (1, 1);
    }
    let fit = |columns: usize| {
        let rows = count.div_ceil(columns);
        let (w, h) = (width / columns as f32, height / rows as f32);
        // Graphs look best a little wider than high. Empty places count against a grid.
        let shape = (w / h / 1.6).ln().abs();
        (shape + (columns * rows - count) as f32 / count as f32 * 2.0, columns, rows)
    };
    let best = (1..=count).map(fit).min_by(|a, b| a.0.total_cmp(&b.0));
    best.map_or((1, count), |(_, columns, rows)| (columns, rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_minute_and_gaps() {
        let mut all = Histories::default();
        for i in 0..400u64 {
            let b = (i > 397).then_some(("b", Some(7.0)));
            all.push(i * 1000, [("a", (i != 390).then_some(i as f32))].into_iter().chain(b));
        }
        assert_eq!(all.last(&"a"), Some(399.0));
        let lines = all.lines(&"a", 60_000);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1].last(), Some(&(1.0, 399.0)));
        assert!(lines[0][0].0 <= 0.0 && lines[0][1].0 >= 0.0);
        assert_eq!(all.lines(&"b", 60_000), [[(1.0 - 1.0 / 60.0, 7.0), (1.0, 7.0)]]);
        assert_eq!(all.near(&"a", 60_000, 0.5), Some((369.0, 30_000)));
        assert_eq!(all.near(&"a", 60_000, 51.0 / 60.0), None);
        // A second look right after the first takes its place.
        all.push(399_100, [("a", Some(5.0))]);
        assert_eq!((all.last(&"a"), all.last(&"b"), all.now()), (Some(5.0), None, 399_100));
        // After a long pause there is no line across it.
        all.push(500_000, [("a", Some(1.0))]);
        all.push(501_000, [("a", Some(2.0))]);
        assert_eq!(all.lines(&"a", 240_000).last().unwrap().len(), 2);
    }

    #[test]
    fn round_tops() {
        assert_eq!(ceiling_of_bytes(0.0), 1024.0);
        assert_eq!(ceiling_of_bytes(41.0 * 1048576.0), 50.0 * 1048576.0);
        assert_eq!(ceiling_of_bytes(501.0 * 1024.0), 1048576.0);
        assert_eq!(ceiling(0.0), 10e3);
        assert_eq!(ceiling(10_001.0), 20e3);
        assert_eq!(ceiling(4.4e6), 5e6);
        assert!(ceiling(f32::MAX) >= 1e38);
    }

    #[test]
    fn grids_have_room_for_all() {
        assert_eq!(grid(8, 600.0, 300.0), (4, 2));
        assert_eq!(grid(1, 600.0, 300.0), (1, 1));
        for count in 1..200 {
            let (columns, rows) = grid(count, 700.0, 400.0);
            assert!(columns * rows >= count);
        }
    }
}
