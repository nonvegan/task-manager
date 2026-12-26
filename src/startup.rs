//! What each program used right after signing in. Windows writes it to
//! `System32\wdi\LogFiles\StartupInfo\<user>_StartupInfo<n>.xml`.

use crate::model::StartupCost;

/// One program of such a file.
#[derive(Clone, Debug, PartialEq)]
pub struct Started {
    /// In lower case.
    pub program: String,
    pub command: String,
    pub cost: StartupCost,
}

/// The files are UTF-16 with a mark at the beginning.
pub fn decode(bytes: &[u8]) -> String {
    match bytes {
        [0xff, 0xfe, rest @ ..] => {
            let units: Vec<u16> = rest.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
            String::from_utf16_lossy(&units)
        }
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

pub fn read(xml: &str) -> Vec<Started> {
    let mut list = Vec::new();
    for part in xml.split("<Process ").skip(1) {
        let part = part.split("</Process>").next().unwrap_or(part);
        let inside = |tag: &str| {
            let start = part.find(&format!("<{tag}"))?;
            let text = &part[start..];
            let text = &text[text.find('>')? + 1..];
            Some(plain(text[..text.find("</")?].trim()))
        };
        let Some(program) = part.split("Name=\"").nth(1).and_then(|text| text.split('"').next()) else { continue };
        let number = |tag| inside(tag).and_then(|text| text.parse().ok()).unwrap_or(0);
        list.push(Started {
            program: plain(program).to_lowercase(),
            command: inside("CommandLine").unwrap_or_default().to_lowercase(),
            cost: StartupCost { disk: number("DiskUsage"), cpu: number("CpuUsage") },
        });
    }
    list
}

fn plain(text: &str) -> String {
    let text = text.strip_prefix("<![CDATA[").map_or(text, |inner| inner.strip_suffix("]]>").unwrap_or(inner));
    text.replace("&quot;", "\"").replace("&apos;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

/// The program at the start of a command: `"C:\a b\c.exe" /x` and `C:\a b\c.exe /x` both give `C:\a b\c.exe`.
pub fn program(command: &str) -> &str {
    let command = command.trim();
    if let Some(rest) = command.strip_prefix('"') {
        return rest.split('"').next().unwrap_or(rest);
    }
    let lower = command.to_ascii_lowercase();
    let end = [".exe", ".com", ".bat", ".cmd", ".scr", ".lnk", ".vbs"]
        .iter()
        .filter_map(|ending| {
            let ends = lower.match_indices(ending).map(|(at, _)| at + ending.len());
            ends.into_iter().find(|&end| lower[end..].is_empty() || lower[end..].starts_with([' ', ',']))
        })
        .min();
    end.map_or_else(|| command.split(' ').next().unwrap_or(command), |end| &command[..end])
}

/// Enabled or not, and since when, from the registry (`StartupApproved`). An odd first number means "off"; the time
/// follows after four bytes.
pub fn approved(value: Option<&[u8]>) -> (bool, Option<u64>) {
    let Some(value) = value.filter(|value| !value.is_empty()) else { return (true, None) };
    if value[0] & 1 == 0 {
        return (true, None);
    }
    let time = value.get(4..12).and_then(|time| time.try_into().ok()).map(u64::from_le_bytes).filter(|&time| time != 0);
    (false, time)
}

/// What to write there. `now` is a Windows file time.
pub fn approval(enabled: bool, now: u64) -> [u8; 12] {
    let mut value = [0; 12];
    value[0] = if enabled { 2 } else { 3 };
    if !enabled {
        value[4..].copy_from_slice(&now.to_le_bytes());
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version="1.0" encoding="UTF-16"?><StartupData><Process Name="C:\Program Files\A &amp; B\App.exe" PID="4711" StartedInTraceSec="2.5"><StartTime>2026/01/01</StartTime><CommandLine><![CDATA["C:\Program Files\A & B\App.exe" /tray]]></CommandLine><DiskUsage Units="bytes">4194304</DiskUsage><CpuUsage Units="us">250000</CpuUsage></Process><Process Name="C:\x.exe" PID="1"><CommandLine></CommandLine></Process></StartupData>"#;

    #[test]
    fn reads_the_file_of_windows() {
        let bytes: Vec<u8> = [0xfeffu16].into_iter().chain(XML.encode_utf16()).flat_map(u16::to_le_bytes).collect();
        let list = read(&decode(&bytes));
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].program, r"c:\program files\a & b\app.exe");
        assert_eq!(list[0].command, r#""c:\program files\a & b\app.exe" /tray"#);
        assert_eq!(list[0].cost, StartupCost { disk: 4 << 20, cpu: 250_000 });
        assert_eq!(list[1].cost, StartupCost::default());
        assert!(read("<Process <Process Name=\"").len() <= 1);
    }

    #[test]
    fn programs_of_commands() {
        assert_eq!(program(r#""C:\a b\c.exe" /x"#), r"C:\a b\c.exe");
        assert_eq!(program(r"C:\a b\c.exe /x"), r"C:\a b\c.exe");
        assert_eq!(program(r"C:\x.exe.d\c.exe"), r"C:\x.exe.d\c.exe");
        assert_eq!(program("rundll32.exe a.dll,B"), "rundll32.exe");
        assert_eq!(program("%windir%\\thing /x"), "%windir%\\thing");
        assert_eq!(program(""), "");
    }

    #[test]
    fn approvals() {
        assert_eq!(approved(None), (true, None));
        assert_eq!(approved(Some(&[2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])), (true, None));
        assert_eq!(approved(Some(&approval(false, 77))), (false, Some(77)));
        assert_eq!(approved(Some(&approval(true, 77))), (true, None));
        assert_eq!(approved(Some(&[3])), (false, None));
    }
}
