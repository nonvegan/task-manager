//! What each part of this program costs, for the benchmark. Off unless it is asked for.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentThread};
use windows::Win32::System::WindowsProgramming::{QueryProcessCycleTime, QueryThreadCycleTime};

use super::registry::Key;

static ON: AtomicBool = AtomicBool::new(false);
static STATE: Mutex<Option<State>> = Mutex::new(None);

/// The start is not a part of it.
const SKIP: Duration = Duration::from_secs(10);

struct State {
    begin: Instant,
    /// Open or minimized, since when, and what the process had used by then.
    now: Option<(bool, Instant, u64)>,
    seconds: [f64; 2],
    all: [u64; 2],
    parts: BTreeMap<(bool, &'static str), u64>,
}

fn state() -> MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn of_thread() -> u64 {
    let mut cycles = 0;
    let _ = unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) };
    cycles
}

fn of_process() -> u64 {
    let mut cycles = 0;
    let _ = unsafe { QueryProcessCycleTime(GetCurrentProcess(), &mut cycles) };
    cycles
}

pub fn start() {
    let (seconds, all) = ([0.0; 2], [0; 2]);
    *state() = Some(State { begin: Instant::now(), now: None, seconds, all, parts: BTreeMap::new() });
    ON.store(true, Ordering::Release);
}

/// Does the work, and remembers what it cost.
pub fn part<T>(name: &'static str, work: impl FnOnce() -> T) -> T {
    if !ON.load(Ordering::Acquire) {
        return work();
    }
    let before = of_thread();
    let answer = work();
    let cost = of_thread().saturating_sub(before);
    if let Some(state) = state().as_mut()
        && let Some((open, ..)) = state.now
    {
        *state.parts.entry((open, name)).or_default() += cost;
    }
    answer
}

/// Says whether the window is open or minimized.
pub fn seen(open: bool) {
    if !ON.load(Ordering::Acquire) {
        return;
    }
    if let Some(state) = state().as_mut().filter(|state| state.begin.elapsed() > SKIP)
        && state.now.is_none_or(|(before, ..)| before != open)
    {
        state.turn(Some(open));
    }
}

impl State {
    fn turn(&mut self, open: Option<bool>) {
        let (time, cycles) = (Instant::now(), of_process());
        if let Some((open, since, before)) = self.now {
            self.seconds[usize::from(open)] += (time - since).as_secs_f64();
            self.all[usize::from(open)] += cycles.saturating_sub(before);
        }
        self.now = open.map(|open| (open, time, cycles));
    }
}

/// Lines such as `open: disks=0.31`, in milliseconds of processor time per second.
pub fn report() -> String {
    let mut text = String::new();
    let Some(mut state) = state().take() else { return text };
    state.turn(None);
    let key = Key::open(HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0");
    let mhz = key.and_then(|key| key.number("~MHz")).filter(|&mhz| mhz > 0);
    let Some(mhz) = mhz else { return text };
    for (open, name) in [(true, "open"), (false, "minimized")] {
        let seconds = state.seconds[usize::from(open)];
        if seconds < 1.0 {
            continue;
        }
        let per_second = |cycles: u64| cycles as f64 / (f64::from(mhz) * 1000.0) / seconds;
        let parts = state.parts.iter().filter(|((of, _), _)| *of == open);
        let all = std::iter::once(("everything", state.all[usize::from(open)]));
        for (part, cycles) in all.chain(parts.map(|((_, part), &cycles)| (*part, cycles))) {
            text += &format!("{name}: {part}={:.2}\r\n", per_second(cycles));
        }
    }
    text
}
