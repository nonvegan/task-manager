//! Connections: which are new, which have closed, and how fast each one is.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use crate::model::{Connection, Ends, Fresh, Protocol};

/// How long a new or a closed connection stays marked, in milliseconds.
const MARKED: u64 = 2500;

/// One "sent" or "received" event of `Microsoft-Windows-Kernel-Network`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event {
    pub pid: u32,
    pub bytes: u32,
    pub sent: bool,
    pub protocol: Protocol,
    pub source: (IpAddr, u16),
    pub target: (IpAddr, u16),
}

/// The numbers of the events that carry data. TCP and UDP, each for IPv4 and IPv6, sent and received.
pub const EVENTS: [u16; 8] = [10, 11, 26, 27, 42, 43, 58, 59];

pub fn read_event(id: u16, data: &[u8]) -> Option<Event> {
    if !EVENTS.contains(&id) {
        return None;
    }
    let number = |at: usize| Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?));
    // Ports are in network order.
    let port = |at: usize| Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?));
    let six = matches!(id, 26 | 27 | 58 | 59);
    let address = |at: usize| -> Option<IpAddr> {
        Some(if six {
            Ipv6Addr::from(<[u8; 16]>::try_from(data.get(at..at + 16)?).ok()?).into()
        } else {
            Ipv4Addr::from(<[u8; 4]>::try_from(data.get(at..at + 4)?).ok()?).into()
        })
    };
    let size = if six { 16 } else { 4 };
    let ports = 8 + 2 * size;
    Some(Event {
        pid: number(0)?,
        bytes: number(4)?,
        sent: matches!(id, 10 | 26 | 42 | 58),
        protocol: if id < 42 { Protocol::Tcp } else { Protocol::Udp },
        target: (address(8)?, port(ports)?),
        source: (address(8 + size)?, port(ports + 2)?),
    })
}

type End = (IpAddr, u16);

/// Bytes since the last look, added up as events come in.
#[derive(Default)]
pub struct Traffic {
    /// Process, protocol, sent; source and target.
    ends: HashMap<(u32, Protocol, bool, End, End), u64>,
    /// Sent and received by each process, with connections that were too short to be seen.
    pub processes: HashMap<u32, [u64; 2]>,
}

impl Traffic {
    pub fn add(&mut self, event: Event) {
        let bytes = u64::from(event.bytes);
        *self.ends.entry((event.pid, event.protocol, event.sent, event.source, event.target)).or_default() += bytes;
        self.processes.entry(event.pid).or_default()[usize::from(!event.sent)] += bytes;
    }

    /// Sent and received bytes of each connection in the list.
    ///
    /// For what was received, Windows versions disagree about which end they call the source. So the end that is ours
    /// is the one that is in the list.
    pub fn assign(&self, list: &[(Ends, u32)]) -> HashMap<Ends, [u64; 2]> {
        let mut tcp: HashMap<(u32, End, End), Ends> = HashMap::new();
        let mut udp: HashMap<(u32, u16), Vec<Ends>> = HashMap::new();
        for (ends, _) in list {
            match ends.remote {
                Some(remote) => drop(tcp.insert((ends.pid, (ends.local, ends.local_port), remote), *ends)),
                None if ends.protocol == Protocol::Udp => {
                    udp.entry((ends.pid, ends.local_port)).or_default().push(*ends);
                }
                None => {}
            }
        }
        let mut found: HashMap<Ends, [u64; 2]> = HashMap::new();
        for (&(pid, protocol, sent, source, target), bytes) in &self.ends {
            let order = if sent { [(source, target), (target, source)] } else { [(target, source), (source, target)] };
            let ends = order.into_iter().find_map(|(ours, theirs)| match protocol {
                Protocol::Tcp => tcp.get(&(pid, ours, theirs)).copied(),
                Protocol::Udp => {
                    let sockets = udp.get(&(pid, ours.1))?;
                    let exact = sockets.iter().find(|ends| ends.local == ours.0);
                    let any = |ends: &&Ends| ends.local.is_unspecified() && ends.local.is_ipv4() == ours.0.is_ipv4();
                    exact.or_else(|| sockets.iter().find(any)).copied()
                }
            });
            if let Some(ends) = ends {
                found.entry(ends).or_default()[usize::from(!sent)] += bytes;
            }
        }
        found
    }
}

struct Entry {
    state: u32,
    /// When it was first seen, unless it was there from the beginning.
    since: Option<u64>,
    gone: Option<u64>,
}

/// Remembers the last list, to mark what changed.
#[derive(Default)]
pub struct Tracker {
    known: HashMap<Ends, Entry>,
    started: bool,
}

impl Tracker {
    /// `now` in milliseconds. `speeds` has bytes per second, or is `None` if nobody may know them.
    pub fn update(
        &mut self,
        now: u64,
        list: &[(Ends, u32)],
        speeds: Option<&HashMap<Ends, [f32; 2]>>,
    ) -> Vec<Connection> {
        let before = self.started;
        for entry in self.known.values_mut() {
            entry.gone = entry.gone.or(Some(now));
        }
        for &(ends, state) in list {
            let entry = self.known.entry(ends).or_insert(Entry { state, since: before.then_some(now), gone: None });
            // It came back while it was still marked as closed.
            if entry.gone.is_some_and(|gone| gone < now) {
                entry.since = Some(now);
            }
            entry.gone = None;
            entry.state = state;
        }
        self.started = true;
        let recent = |time: u64| now.saturating_sub(time) < MARKED;
        self.known.retain(|_, entry| entry.gone.is_none_or(recent));
        self.known
            .iter()
            .map(|(ends, entry)| {
                let speed = speeds.map(|speeds| speeds.get(ends).copied().unwrap_or_default());
                Connection {
                    ends: *ends,
                    state: entry.state,
                    fresh: match entry {
                        Entry { gone: Some(_), .. } => Fresh::Closed,
                        Entry { since: Some(since), .. } if recent(*since) => Fresh::New,
                        _ => Fresh::No,
                    },
                    sent: speed.map(|speed| speed[0]),
                    received: speed.map(|speed| speed[1]),
                }
            })
            .collect()
    }
}

/// "192.168.1.5:443", "[fe80::1]:443"
pub fn with_port(address: IpAddr, port: u16) -> String {
    match address {
        IpAddr::V4(address) => format!("{address}:{port}"),
        IpAddr::V6(address) => format!("[{address}]:{port}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tcp(pid: u32, local_port: u16) -> Ends {
        let remote = Some(("1.2.3.4".parse().unwrap(), 443));
        Ends { protocol: Protocol::Tcp, local: "10.0.0.2".parse().unwrap(), local_port, remote, pid }
    }

    fn udp(pid: u32, local: &str, local_port: u16) -> Ends {
        Ends { protocol: Protocol::Udp, local: local.parse().unwrap(), local_port, remote: None, pid }
    }

    fn data(pid: u32, bytes: u32, target: &str, source: &str, ports: [u16; 2]) -> Vec<u8> {
        let mut data = [pid.to_le_bytes(), bytes.to_le_bytes()].concat();
        for address in [target, source] {
            match address.parse().unwrap() {
                IpAddr::V4(address) => data.extend(address.octets()),
                IpAddr::V6(address) => data.extend(address.octets()),
            }
        }
        data.extend(ports.iter().flat_map(|port| port.to_be_bytes()));
        data.extend([0; 8]);
        data
    }

    #[test]
    fn events_are_read() {
        let event = read_event(10, &data(7, 1500, "1.2.3.4", "10.0.0.2", [443, 50000])).unwrap();
        assert_eq!((event.pid, event.bytes, event.sent, event.protocol), (7, 1500, true, Protocol::Tcp));
        assert_eq!(event.target, ("1.2.3.4".parse().unwrap(), 443));
        assert_eq!(event.source, ("10.0.0.2".parse().unwrap(), 50000));
        let event = read_event(59, &data(7, 80, "fe80::1", "fe80::2", [53, 9])).unwrap();
        assert_eq!((event.sent, event.protocol, event.source.1), (false, Protocol::Udp, 9));
        assert_eq!(read_event(12, &[0; 64]), None);
        assert_eq!(read_event(10, &[0; 19]), None);
    }

    #[test]
    fn traffic_finds_its_connection_whichever_end_is_the_source() {
        let mut traffic = Traffic::default();
        for (id, target, source, ports) in [
            (10, "1.2.3.4", "10.0.0.2", [443, 50000]),
            (11, "1.2.3.4", "10.0.0.2", [443, 50000]),
            (11, "10.0.0.2", "1.2.3.4", [50000, 443]),
            (42, "8.8.8.8", "10.0.0.2", [53, 6000]),
            (43, "10.0.0.2", "8.8.8.8", [6000, 53]),
            // A connection that was gone before we looked.
            (10, "9.9.9.9", "10.0.0.2", [443, 50001]),
        ] {
            traffic.add(read_event(id, &data(7, 100, target, source, ports)).unwrap());
        }
        let list = [(tcp(7, 50000), 5), (udp(7, "0.0.0.0", 6000), 0), (udp(7, "::", 6000), 0)];
        let found = traffic.assign(&list);
        assert_eq!(found[&list[0].0], [100, 200]);
        assert_eq!(found[&list[1].0], [100, 100]);
        assert!(!found.contains_key(&list[2].0));
        assert_eq!(traffic.processes[&7], [300, 300]);
    }

    #[test]
    fn new_and_closed_are_marked_for_a_while() {
        let mut tracker = Tracker::default();
        let fresh = |list: Vec<Connection>, port| list.iter().find(|c| c.ends.local_port == port).map(|c| c.fresh);
        let (a, b) = ((tcp(1, 1), 5), (tcp(1, 2), 5));
        assert_eq!(fresh(tracker.update(0, &[a], None), 1), Some(Fresh::No));
        assert_eq!(fresh(tracker.update(1000, &[a, b], None), 2), Some(Fresh::New));
        assert_eq!(fresh(tracker.update(2000, &[a, b], None), 2), Some(Fresh::New));
        assert_eq!(fresh(tracker.update(4000, &[a, b], None), 2), Some(Fresh::No));
        assert_eq!(fresh(tracker.update(5000, &[a], None), 2), Some(Fresh::Closed));
        assert_eq!(fresh(tracker.update(6000, &[a, b], None), 2), Some(Fresh::New));
        assert_eq!(fresh(tracker.update(7000, &[a], None), 2), Some(Fresh::Closed));
        assert_eq!(fresh(tracker.update(10000, &[a], None), 2), None);
    }

    #[test]
    fn speeds_are_unknown_without_rights_and_zero_with() {
        let mut tracker = Tracker::default();
        assert_eq!(tracker.update(0, &[(tcp(1, 1), 5)], None)[0].sent, None);
        assert_eq!(tracker.update(1, &[(tcp(1, 1), 5)], Some(&HashMap::new()))[0].sent, Some(0.0));
    }

    #[test]
    fn ports_after_addresses() {
        assert_eq!(with_port("1.2.3.4".parse().unwrap(), 80), "1.2.3.4:80");
        assert_eq!(with_port("fe80::1".parse().unwrap(), 80), "[fe80::1]:80");
    }
}
