//! Reads what Windows answers when asked for all processes (`NtQuerySystemInformation`, class 5).
//!
//! The answer is one block of memory: for every process a fixed part, its threads, an extension with the disk
//! counters, and its name. Microsoft does not document all of it, so every read here checks its bounds.

/// Where things are in the fixed part, in 64-bit Windows.
mod at {
    pub const NEXT: usize = 0;
    pub const THREADS: usize = 4;
    pub const PRIVATE_SET: usize = 8;
    pub const CYCLES: usize = 24;
    pub const CREATED: usize = 32;
    pub const USER_TIME: usize = 40;
    pub const KERNEL_TIME: usize = 48;
    pub const NAME_LENGTH: usize = 56;
    pub const NAME_POINTER: usize = 64;
    pub const PRIORITY: usize = 72;
    pub const PID: usize = 80;
    pub const PARENT: usize = 88;
    pub const HANDLES: usize = 96;
    pub const SESSION: usize = 100;
    pub const FAULTS: usize = 128;
    pub const PEAK_SET: usize = 136;
    pub const SET: usize = 144;
    pub const PAGED: usize = 160;
    pub const NONPAGED: usize = 176;
    pub const COMMIT: usize = 184;
    pub const IO: usize = 208;
    pub const END: usize = 256;
}
const THREAD: usize = 80;
const THREAD_STATE: usize = 68;
const THREAD_REASON: usize = 72;
const WAITING: u32 = 5;
const SUSPENDED: u32 = 5;
/// The extension was this large when it was new, in Windows 8.
const SMALL_EXTENSION: usize = 0x38;
/// Since a later Windows 10 it is this large, and has the number of the job.
const LARGE_EXTENSION: usize = 0x170;
const JOB: usize = 0x160;

/// One process as Windows tells it. Times are in units of 100 ns, sizes in bytes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawProc {
    pub name: String,
    pub pid: u32,
    pub parent: u32,
    pub created: u64,
    pub session: u32,
    pub threads: u32,
    pub handles: u32,
    pub priority: i32,
    /// Every thread is suspended.
    pub suspended: bool,
    pub cpu_time: u64,
    pub cycles: u64,
    pub set: u64,
    pub private_set: u64,
    pub peak_set: u64,
    pub commit: u64,
    pub paged: u64,
    pub nonpaged: u64,
    pub faults: u32,
    /// Reads, writes, others: how many, then how many bytes.
    pub io: [u64; 6],
    /// Bytes read from and written to disks. Not every system has it.
    pub disk: Option<(u64, u64)>,
    pub job: Option<u32>,
}

fn u16_at(buffer: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(buffer.get(at..at + 2)?.try_into().ok()?))
}
fn u32_at(buffer: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(buffer.get(at..at + 4)?.try_into().ok()?))
}
fn u64_at(buffer: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(buffer.get(at..at + 8)?.try_into().ok()?))
}

/// All processes in `buffer`, which was at `address` when Windows filled it (the names are pointers into it).
pub fn parse(buffer: &[u8], address: u64) -> Vec<RawProc> {
    let mut all = Vec::with_capacity(400);
    let mut start = 0;
    while let Some((process, next)) = one(buffer, start, address) {
        all.push(process);
        if next == 0 {
            break;
        }
        start += next;
    }
    all
}

fn one(buffer: &[u8], start: usize, address: u64) -> Option<(RawProc, usize)> {
    let fixed = buffer.get(start..start + at::END)?;
    let next = u32_at(fixed, at::NEXT)? as usize;
    let end = if next == 0 { buffer.len() } else { (start + next).min(buffer.len()) };
    let long = |at| u64_at(fixed, at);
    let threads = u32_at(fixed, at::THREADS)?;

    let length = usize::from(u16_at(fixed, at::NAME_LENGTH)?);
    let name_at = long(at::NAME_POINTER)?.checked_sub(address).map(|at| at as usize);
    let name_at = name_at.filter(|&at| length > 0 && at >= start && at + length <= buffer.len());
    let name = name_at.map_or(String::new(), |at| {
        let units: Vec<u16> =
            buffer[at..at + length].chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
        String::from_utf16_lossy(&units)
    });

    let first = start + at::END;
    let after = first + threads as usize * THREAD;
    let suspended = threads > 0
        && after <= end
        && (0..threads as usize).all(|i| {
            let thread = first + i * THREAD;
            u32_at(buffer, thread + THREAD_STATE) == Some(WAITING)
                && u32_at(buffer, thread + THREAD_REASON) == Some(SUSPENDED)
        });

    // Between the threads and the name. Systems without the extension have the name right there.
    let room = name_at.unwrap_or(end).min(end).saturating_sub(after);
    let disk = (room >= SMALL_EXTENSION).then(|| Some((u64_at(buffer, after)?, u64_at(buffer, after + 8)?))).flatten();
    let job = (room >= LARGE_EXTENSION).then(|| u32_at(buffer, after + JOB)).flatten().filter(|&job| job != 0);

    let mut io = [0; 6];
    for (i, value) in io.iter_mut().enumerate() {
        *value = long(at::IO + i * 8)?;
    }
    Some((
        RawProc {
            name,
            pid: long(at::PID)? as u32,
            parent: long(at::PARENT)? as u32,
            created: long(at::CREATED)?,
            session: u32_at(fixed, at::SESSION)?,
            threads,
            handles: u32_at(fixed, at::HANDLES)?,
            priority: u32_at(fixed, at::PRIORITY)? as i32,
            suspended,
            cpu_time: long(at::USER_TIME)?.wrapping_add(long(at::KERNEL_TIME)?),
            cycles: long(at::CYCLES)?,
            set: long(at::SET)?,
            private_set: long(at::PRIVATE_SET)?,
            peak_set: long(at::PEAK_SET)?,
            commit: long(at::COMMIT)?,
            paged: long(at::PAGED)?,
            nonpaged: long(at::NONPAGED)?,
            faults: u32_at(fixed, at::FAULTS)?,
            io,
            disk,
            job,
        },
        next,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADDRESS: u64 = 0x1_0000;

    fn put(buffer: &mut [u8], at: usize, bytes: &[u8]) {
        buffer[at..at + bytes.len()].copy_from_slice(bytes);
    }

    fn add(buffer: &mut Vec<u8>, name: &str, pid: u64, states: &[(u32, u32)], extension: usize, last: bool) {
        let start = buffer.len();
        let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let name_at = at::END + states.len() * THREAD + extension;
        let size = (name_at + units.len()).next_multiple_of(8);
        buffer.resize(start + size, 0);
        let part = &mut buffer[start..];
        put(part, at::NEXT, &(if last { 0 } else { size as u32 }).to_le_bytes());
        put(part, at::THREADS, &(states.len() as u32).to_le_bytes());
        put(part, at::PID, &pid.to_le_bytes());
        put(part, at::USER_TIME, &7u64.to_le_bytes());
        put(part, at::KERNEL_TIME, &5u64.to_le_bytes());
        if !name.is_empty() {
            put(part, at::NAME_LENGTH, &(units.len() as u16).to_le_bytes());
            put(part, at::NAME_POINTER, &(ADDRESS + (start + name_at) as u64).to_le_bytes());
            put(part, name_at, &units);
        }
        for (i, (state, reason)) in states.iter().enumerate() {
            put(part, at::END + i * THREAD + THREAD_STATE, &state.to_le_bytes());
            put(part, at::END + i * THREAD + THREAD_REASON, &reason.to_le_bytes());
        }
        if extension >= SMALL_EXTENSION {
            let after = at::END + states.len() * THREAD;
            put(part, after, &1000u64.to_le_bytes());
            put(part, after + 8, &2000u64.to_le_bytes());
        }
        if extension >= LARGE_EXTENSION {
            put(part, at::END + states.len() * THREAD + JOB, &42u32.to_le_bytes());
        }
    }

    #[test]
    fn reads_names_times_and_counters() {
        let mut buffer = Vec::new();
        add(&mut buffer, "", 0, &[(2, 0)], LARGE_EXTENSION, false);
        add(&mut buffer, "Größe.exe", 1234, &[(5, 5), (5, 6)], LARGE_EXTENSION, false);
        add(&mut buffer, "asleep.exe", 8, &[(5, 5), (5, 5)], SMALL_EXTENSION, false);
        add(&mut buffer, "old.exe", 12, &[(5, 6)], 0, true);
        let all = parse(&buffer, ADDRESS);
        assert_eq!(all.len(), 4);
        assert_eq!((all[1].name.as_str(), all[1].pid, all[1].cpu_time), ("Größe.exe", 1234, 12));
        assert_eq!((all[1].disk, all[1].job, all[1].suspended), (Some((1000, 2000)), Some(42), false));
        assert_eq!((all[2].disk, all[2].job, all[2].suspended), (Some((1000, 2000)), None, true));
        assert_eq!((all[3].disk, all[3].name.as_str()), (None, "old.exe"));
    }

    #[test]
    fn a_broken_answer_is_no_crash() {
        let mut buffer = Vec::new();
        add(&mut buffer, "a.exe", 4, &[(5, 5)], LARGE_EXTENSION, false);
        add(&mut buffer, "b.exe", 8, &[(5, 5)], LARGE_EXTENSION, true);
        for length in 0..buffer.len() {
            parse(&buffer[..length], ADDRESS);
        }
        put(&mut buffer, at::THREADS, &u32::MAX.to_le_bytes());
        put(&mut buffer, at::NAME_POINTER, &u64::MAX.to_le_bytes());
        let all = parse(&buffer, ADDRESS);
        assert_eq!((all[0].name.as_str(), all[0].disk), ("", None));
    }
}
