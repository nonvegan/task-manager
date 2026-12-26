//! Memory modules, from the tables of the firmware (SMBIOS).

use crate::model::MemoryFacts;

/// Reads what `GetSystemFirmwareTable("RSMB")` answers: a header of 8 bytes, then the tables.
pub fn memory(raw: &[u8]) -> MemoryFacts {
    let mut facts = MemoryFacts::default();
    let mut slots = 0;
    let mut used = 0;
    let mut rest = raw.get(8..).unwrap_or(&[]);
    while let Some((kind, table, next)) = split(rest) {
        rest = next;
        if kind == 127 {
            break;
        }
        // 17: one place for a memory module.
        if kind != 17 {
            continue;
        }
        let word = |at: usize| table.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
        let long = |at: usize| table.get(at..at + 4).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes);
        slots += 1;
        let size = match word(0x0c) {
            None | Some(0 | 0xffff) => continue,
            Some(0x7fff) => u64::from(long(0x1c).unwrap_or(0) & 0x7fff_ffff) << 20,
            Some(size) if size & 0x8000 != 0 => u64::from(size & 0x7fff) << 10,
            Some(size) => u64::from(size) << 20,
        };
        used += 1;
        facts.installed += size;
        // What it runs at, or what it could.
        let speed = [word(0x20), word(0x15)].into_iter().flatten().find(|&speed| speed != 0 && speed != 0xffff);
        facts.mhz = facts.mhz.or(speed.map(u32::from));
        facts.form = facts.form.or(match table.get(0x0e) {
            Some(3) => Some("SIMM"),
            Some(9) => Some("DIMM"),
            Some(0x0b) => Some("Row of chips"),
            Some(0x0d) => Some("SODIMM"),
            Some(0x0f) => Some("FB-DIMM"),
            _ => None,
        });
        facts.kind = facts.kind.or(match table.get(0x12) {
            Some(0x18) => Some("DDR3"),
            Some(0x1a) => Some("DDR4"),
            Some(0x1b) => Some("LPDDR"),
            Some(0x1c) => Some("LPDDR2"),
            Some(0x1d) => Some("LPDDR3"),
            Some(0x1e) => Some("LPDDR4"),
            Some(0x22) => Some("DDR5"),
            Some(0x23) => Some("LPDDR5"),
            _ => None,
        });
    }
    facts.slots = (slots > 0).then_some((used, slots));
    facts
}

/// The kind of the first table, the table, and what follows it. Texts come after a table and end with two zeros.
fn split(tables: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let length = usize::from(*tables.get(1)?);
    if length < 4 {
        return None;
    }
    let table = tables.get(..length)?;
    let texts = &tables[length..];
    let end = texts.windows(2).position(|pair| pair == [0, 0])? + 2;
    Some((table[0], table, &texts[end..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn module(size: u16, large: u32) -> Vec<u8> {
        let mut table = vec![0; 0x28];
        table[0] = 17;
        table[1] = 0x28;
        table[0x0c..0x0e].copy_from_slice(&size.to_le_bytes());
        table[0x0e] = 9;
        table[0x12] = 0x1a;
        table[0x15..0x17].copy_from_slice(&3600u16.to_le_bytes());
        table[0x1c..0x20].copy_from_slice(&large.to_le_bytes());
        table[0x20..0x22].copy_from_slice(&3200u16.to_le_bytes());
        table.extend(b"DIMM 0\0Bank\0\0");
        table
    }

    #[test]
    fn modules_and_empty_slots() {
        let mut raw = vec![0; 8];
        raw.extend([0, 5, 0, 0, 9, 0, 0]);
        raw.extend(module(8192, 0));
        raw.extend(module(0x7fff, 32768));
        raw.extend(module(0, 0));
        raw.extend([127, 4, 0, 0, 0, 0]);
        let facts = memory(&raw);
        assert_eq!(facts.installed, 40 << 30);
        assert_eq!((facts.mhz, facts.slots), (Some(3200), Some((2, 3))));
        assert_eq!((facts.form, facts.kind), (Some("DIMM"), Some("DDR4")));
        for length in 0..raw.len() {
            memory(&raw[..length]);
        }
    }

    #[test]
    fn nothing_is_nothing() {
        assert_eq!(memory(&[]), MemoryFacts::default());
        assert_eq!(memory(&[0; 100]).slots, None);
    }
}
