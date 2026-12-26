//! How numbers are written. The same everywhere, with a point, whatever the language of Windows is.

const KB: f64 = 1024.0;
const MB: f64 = KB * 1024.0;
const GB: f64 = MB * 1024.0;
const TB: f64 = GB * 1024.0;

/// 1234567 -> "1,234,567"
pub fn count(number: u64) -> String {
    let digits = number.to_string();
    let mut text = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

pub fn signed(number: i64, form: impl Fn(u64) -> String) -> String {
    format!("{}{}", if number < 0 { "-" } else { "" }, form(number.unsigned_abs()))
}

/// With `digits` after the point, and commas between the thousands.
fn number(value: f64, digits: usize) -> String {
    let text = format!("{value:.digits$}");
    let (whole, rest) = text.split_once('.').map_or((text.as_str(), ""), |(w, r)| (w, r));
    let whole = whole.parse().map_or(whole.to_string(), count);
    if rest.is_empty() { whole } else { format!("{whole}.{rest}") }
}

/// "12.3%"
pub fn percent(value: f32) -> String {
    let value = value.clamp(0.0, 100.0);
    if value < 0.05 { "0%".into() } else { number(f64::from(value), 1) + "%" }
}

pub fn whole_percent(value: f32) -> String {
    format!("{:.0}%", value.clamp(0.0, 100.0))
}

/// Two digits, as the original writes the processor use of a single process: "07"
pub fn two_digits(value: f32) -> String {
    format!("{:02.0}", value.clamp(0.0, 100.0))
}

/// "123.4 MB", for the memory of a process.
pub fn megabytes(bytes: u64) -> String {
    number(bytes as f64 / MB, 1) + " MB"
}

/// "1,234 K"
pub fn kilobytes(bytes: u64) -> String {
    count(bytes.div_ceil(1024)) + " K"
}

/// "1.5 GB", with the unit that fits.
pub fn size(bytes: u64) -> String {
    let bytes = bytes as f64;
    let (value, unit) = match bytes {
        b if b >= TB => (b / TB, "TB"),
        b if b >= GB => (b / GB, "GB"),
        b if b >= MB => (b / MB, "MB"),
        b if b >= KB => (b / KB, "KB"),
        b => return format!("{b:.0} bytes"),
    };
    format!("{} {unit}", number(value, if value < 100.0 { 1 } else { 0 }))
}

/// "5.2/15.9 GB"
pub fn part(used: u64, all: u64) -> String {
    let (unit, name) = if all as f64 >= GB { (GB, "GB") } else { (MB, "MB") };
    format!("{}/{} {name}", number(used as f64 / unit, 1), number(all as f64 / unit, 1))
}

/// Disk speed of a process: "0.1 MB/s". Less than that is there, but not worth a number.
pub fn disk_speed(bytes: f32) -> String {
    let value = f64::from(bytes) / MB;
    if value <= 0.0 { "0 MB/s".into() } else { number(value.max(0.1), 1) + " MB/s" }
}

/// Network speed of a process, in bits as the original does: "0.1 Mbps".
pub fn network_speed(bytes: f32) -> String {
    let value = f64::from(bytes) * 8.0 / 1e6;
    if value <= 0.0 { "0 Mbps".into() } else { number(value.max(0.1), 1) + " Mbps" }
}

/// "1.2 MB/s", with the unit that fits.
pub fn speed(bytes: f64) -> String {
    match bytes {
        b if b >= GB => format!("{} GB/s", number(b / GB, 1)),
        b if b >= MB => format!("{} MB/s", number(b / MB, 1)),
        b if b >= KB => format!("{} KB/s", number(b / KB, 1)),
        b if b > 0.0 => format!("{} B/s", number(b.max(1.0), 0)),
        _ => "0 B/s".into(),
    }
}

/// "12.3 Mbps", from bytes in a second.
pub fn bits(bytes: f64) -> String {
    link(bytes * 8.0, 1)
}

/// The speed of a connection: "1.0 Gbps", "866 Mbps".
pub fn link(bits: f64, digits: usize) -> String {
    match bits {
        b if b >= 1e9 => format!("{} Gbps", number(b / 1e9, 1)),
        b if b >= 1e6 => format!("{} Mbps", number(b / 1e6, digits)),
        b => format!("{} Kbps", number(b / 1e3, if b > 0.0 { digits } else { 0 })),
    }
}

/// Processor time, from units of 100 ns: "1:02:03"
pub fn duration(time: u64) -> String {
    let seconds = time / 10_000_000;
    format!("{}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
}

/// Up time: "3:04:05:06"
pub fn days(seconds: u64) -> String {
    format!("{}:{:02}:{:02}:{:02}", seconds / 86400, seconds / 3600 % 24, seconds / 60 % 60, seconds % 60)
}

pub fn gigahertz(mhz: f64) -> String {
    format!("{:.2} GHz", mhz / 1000.0)
}

/// Whether `text` contains `part`. `part` has to be in lower case already.
pub fn contains(text: &str, part: &str) -> bool {
    if part.is_empty() {
        return true;
    }
    if text.is_ascii() && part.is_ascii() {
        let (text, part) = (text.as_bytes(), part.as_bytes());
        return text.windows(part.len()).any(|window| window.eq_ignore_ascii_case(part));
    }
    text.to_lowercase().contains(part)
}

/// Orders names the way people do: without regard to capital letters.
pub fn compare(a: &str, b: &str) -> std::cmp::Ordering {
    let lower = |c: char| c.to_lowercase().next().unwrap_or(c);
    a.chars().map(lower).cmp(b.chars().map(lower)).then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!(count(0), "0");
        assert_eq!(count(999), "999");
        assert_eq!(count(1234567), "1,234,567");
        assert_eq!(signed(-2048, kilobytes), "-2 K");
        assert_eq!(percent(0.0), "0%");
        assert_eq!(percent(0.04), "0%");
        assert_eq!(percent(10.0), "10.0%");
        assert_eq!(percent(7.26), "7.3%");
        assert_eq!(percent(130.0), "100.0%");
        assert_eq!(two_digits(7.4), "07");
        assert_eq!(megabytes(1_572_864_000), "1,500.0 MB");
        assert_eq!(kilobytes(1), "1 K");
    }

    #[test]
    fn sizes_and_speeds() {
        assert_eq!(size(12), "12 bytes");
        assert_eq!(size(1 << 30), "1.0 GB");
        assert_eq!(size(500 << 30), "500 GB");
        assert_eq!(part(8 << 30, 16 << 30), "8.0/16.0 GB");
        assert_eq!(disk_speed(0.0), "0 MB/s");
        assert_eq!(disk_speed(100.0), "0.1 MB/s");
        assert_eq!(network_speed(125_000.0), "1.0 Mbps");
        assert_eq!(speed(0.0), "0 B/s");
        assert_eq!(speed(2048.0), "2.0 KB/s");
        assert_eq!(link(1e9, 0), "1.0 Gbps");
        assert_eq!(link(866.7e6, 0), "867 Mbps");
        assert_eq!(bits(0.0), "0 Kbps");
    }

    #[test]
    fn times() {
        assert_eq!(duration(37_230_000_000), "1:02:03");
        assert_eq!(days(273906), "3:04:05:06");
    }

    #[test]
    fn searching_and_ordering() {
        assert!(contains("Firefox", "fox"));
        assert!(contains("Übersicht", "über"));
        assert!(!contains("Firefox", "foxes"));
        assert!(contains("", ""));
        assert_eq!(compare("apple", "Banana"), std::cmp::Ordering::Less);
    }
}
