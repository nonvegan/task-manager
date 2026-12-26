//! Turns counters that only grow into "how much in the last second".

use std::collections::HashMap;

use crate::model::{Proc, ProcId};

/// Looks that are closer together than this (100 ns units) give jumpy numbers, so the last ones stay.
const TOO_SOON: u64 = 2_500_000;

#[derive(Default)]
struct Old {
    cpu_time: u64,
    cycles: u64,
    disk: Option<u64>,
    set: u64,
    faults: u32,
    cpu: Option<f32>,
    cycle: Option<f32>,
    disk_rate: Option<f32>,
    set_change: Option<i64>,
    faults_change: Option<u32>,
}

#[derive(Default)]
pub struct Rates {
    last: HashMap<ProcId, Old>,
    at: Option<u64>,
    idle: Option<u64>,
}

impl Rates {
    /// Fills in the rates of `procs`. `disk` has the bytes read and written of each of them, `now` is in units of
    /// 100 ns, `processors` is how many there are, `idle` the cycles that no process used.
    pub fn update(&mut self, procs: &mut [Proc], disk: &[Option<u64>], now: u64, processors: u32, idle: Option<u64>) {
        let passed = self.at.map(|at| now.saturating_sub(at));
        let soon = passed.is_some_and(|passed| passed < TOO_SOON);
        let cycles = |process: &Proc| {
            // What Windows says for the idle process itself is not complete.
            let old = self.last.get(&process.id).map_or(0, |old| old.cycles);
            if process.id.pid == 0 { 0 } else { process.cycles.saturating_sub(old) }
        };
        let used: u64 = procs.iter().map(cycles).sum();
        let unused = idle.zip(self.idle).map(|(new, old)| new.saturating_sub(old));
        for (process, &disk) in procs.iter_mut().zip(disk) {
            let old = self.last.get(&process.id);
            match (passed, old) {
                (Some(_), Some(old)) if soon => {
                    process.cpu = old.cpu;
                    process.cycle = old.cycle;
                    process.disk = old.disk_rate;
                    process.set_change = old.set_change;
                    process.faults_change = old.faults_change;
                }
                (Some(passed), old) if !soon => {
                    // A process that was not there last time has used all of its time since then.
                    let fresh = Old { disk: disk.map(|_| 0), set: process.set, ..Default::default() };
                    let old = old.unwrap_or(&fresh);
                    let time = process.cpu_time.saturating_sub(old.cpu_time) as f64;
                    let share = time / (passed as f64 * f64::from(processors.max(1))) * 100.0;
                    process.cpu = Some(share.min(100.0) as f32);
                    process.cycle = unused.filter(|unused| used + unused > 0).map(|unused| {
                        let own = if process.id.pid == 0 { unused } else { process.cycles.saturating_sub(old.cycles) };
                        (own as f64 / (used + unused) as f64 * 100.0) as f32
                    });
                    process.disk = disk.zip(old.disk).map(|(new, old)| rate(new, old, passed));
                    process.set_change = Some(process.set as i64 - old.set as i64);
                    process.faults_change = Some(process.faults.wrapping_sub(old.faults));
                }
                _ => {}
            }
        }
        if soon {
            return;
        }
        self.at = Some(now);
        self.idle = idle;
        self.last.clear();
        self.last.extend(procs.iter().zip(disk).map(|(process, &disk)| {
            let old = Old {
                cpu_time: process.cpu_time,
                cycles: process.cycles,
                disk,
                set: process.set,
                faults: process.faults,
                cpu: process.cpu,
                cycle: process.cycle,
                disk_rate: process.disk,
                set_change: process.set_change,
                faults_change: process.faults_change,
            };
            (process.id, old)
        }));
    }

    /// Forgets everything, after a pause that would make the next numbers an average over a long time.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Bytes per second.
fn rate(new: u64, old: u64, passed: u64) -> f32 {
    (new.saturating_sub(old) as f64 / (passed as f64 / 1e7)) as f32
}

/// The same for one counter of the whole computer.
#[derive(Clone, Copy, Debug, Default)]
pub struct Counter(Option<(u64, u64)>);

impl Counter {
    /// The counter is `value` at `now`; both only grow. Answers how much it grew per unit of `now`.
    pub fn step(&mut self, value: u64, now: u64) -> Option<f64> {
        let old = self.0.replace((value, now));
        let (old_value, old_now) = old?;
        // Counters start over when a device comes back.
        if value < old_value || now <= old_now {
            return None;
        }
        Some((value - old_value) as f64 / (now - old_now) as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: u64 = 10_000_000;

    fn process(pid: u32, cpu_time: u64) -> Proc {
        Proc { id: ProcId { pid, created: 1 }, cpu_time, ..Default::default() }
    }

    #[test]
    fn the_first_look_knows_no_rates() {
        let mut rates = Rates::default();
        let mut procs = [process(4, 100)];
        rates.update(&mut procs, &[Some(5)], SECOND, 4, None);
        assert_eq!((procs[0].cpu, procs[0].disk), (None, None));
    }

    #[test]
    fn shares_and_speeds() {
        let mut rates = Rates::default();
        rates.update(&mut [process(4, 0)], &[Some(1000)], SECOND, 4, None);
        let mut procs = [process(4, 2 * SECOND), process(8, SECOND)];
        rates.update(&mut procs, &[Some(3000), None], 2 * SECOND, 4, None);
        assert_eq!((procs[0].cpu, procs[0].disk), (Some(50.0), Some(2000.0)));
        assert_eq!((procs[1].cpu, procs[1].disk), (Some(25.0), None));
        // Asked again at once: the same numbers, not zero.
        let mut again = [process(4, 2 * SECOND)];
        rates.update(&mut again, &[Some(3000)], 2 * SECOND + 1, 4, None);
        assert_eq!((again[0].cpu, again[0].disk), (Some(50.0), Some(2000.0)));
    }

    #[test]
    fn a_number_used_again_is_another_process() {
        let mut rates = Rates::default();
        rates.update(&mut [process(4, 50 * SECOND)], &[None], SECOND, 1, None);
        let mut procs = [Proc { id: ProcId { pid: 4, created: 2 }, cpu_time: SECOND / 2, ..Default::default() }];
        rates.update(&mut procs, &[None], 2 * SECOND, 1, None);
        assert_eq!(procs[0].cpu, Some(50.0));
    }

    #[test]
    fn counters() {
        let mut counter = Counter::default();
        assert_eq!(counter.step(10, 1), None);
        assert_eq!(counter.step(30, 3), Some(10.0));
        assert_eq!(counter.step(5, 4), None);
        assert_eq!(counter.step(6, 5), Some(1.0));
    }

    #[test]
    fn cycles_are_shares_of_all() {
        let mut rates = Rates::default();
        let with = |cycles| Proc { cycles, ..process(4, 0) };
        rates.update(&mut [with(100)], &[None], SECOND, 1, Some(1000));
        let mut procs = [with(200)];
        rates.update(&mut procs, &[None], 2 * SECOND, 1, Some(1300));
        assert_eq!(procs[0].cycle, Some(25.0));
        rates.update(&mut procs, &[None], 3 * SECOND, 1, None);
        assert_eq!(procs[0].cycle, None);
    }
}
