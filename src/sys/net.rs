//! Network adapters and connections.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::NetworkManagement::WiFi::*;
use windows::Win32::Networking::WinSock::*;
use windows::core::GUID;

use super::{late, wide, wide_at};
use crate::model::{Adapter, AdapterFacts, AdapterKind, Ends, Protocol, Wifi};
use crate::rates::Counter;

late! { "wlanapi.dll":
    fn WlanOpenHandle(version: u32, reserved: usize, negotiated: *mut u32, client: *mut HANDLE) -> u32;
    fn WlanQueryInterface(client: HANDLE, interface: *const GUID, code: i32, reserved: usize, size: *mut u32, data: *mut *mut core::ffi::c_void, kind: usize) -> u32;
    fn WlanFreeMemory(memory: *mut core::ffi::c_void) -> ();
    fn WlanCloseHandle(client: HANDLE, reserved: usize) -> u32;
}

struct Known {
    facts: Arc<AdapterFacts>,
    received: Counter,
    sent: Counter,
    shown: Adapter,
}

#[derive(Default)]
pub struct Adapters {
    known: Vec<Known>,
    searched: Option<u64>,
    wlan: Option<HANDLE>,
}

impl Drop for Adapters {
    fn drop(&mut self) {
        if let Some(client) = self.wlan.filter(|client| !client.is_invalid()) {
            unsafe { WlanCloseHandle(client, 0) };
        }
    }
}

impl Adapters {
    /// `now` in milliseconds. `search`: also look for new adapters. `wifi`: also ask for the name and the signal of wireless networks.
    pub fn look(&mut self, now: u64, soon: bool, search: bool, wifi: bool) -> Vec<Adapter> {
        if self.searched.is_none_or(|at| search && now.saturating_sub(at) > 5_000) {
            self.searched = Some(now);
            self.search();
        }
        if !soon {
            self.known.retain_mut(|adapter| {
                let mut row = MIB_IF_ROW2::default();
                row.InterfaceLuid.Value = adapter.facts.luid;
                if unsafe { GetIfEntry2(&mut row) }.is_err() || row.OperStatus != IfOperStatusUp {
                    return false;
                }
                let per_second = |rate: Option<f64>| rate.map(|rate| rate * 1000.0);
                adapter.shown = Adapter {
                    facts: adapter.facts.clone(),
                    received: per_second(adapter.received.step(row.InOctets, now)),
                    sent: per_second(adapter.sent.step(row.OutOctets, now)),
                    link: speed(row.ReceiveLinkSpeed.max(row.TransmitLinkSpeed)),
                    total_received: row.InOctets,
                    total_sent: row.OutOctets,
                    packets: [
                        row.InUcastPkts,
                        row.OutUcastPkts,
                        row.InNUcastPkts,
                        row.OutNUcastPkts,
                        row.InDiscards + row.OutDiscards,
                        row.InErrors + row.OutErrors,
                    ],
                };
                true
            });
        }
        if wifi {
            for index in 0..self.known.len() {
                if self.known[index].facts.kind != AdapterKind::Wifi {
                    continue;
                }
                let found = self.wifi(self.known[index].facts.luid);
                let adapter = &mut self.known[index];
                if adapter.facts.wifi != found {
                    Arc::make_mut(&mut adapter.facts).wifi = found;
                    adapter.shown.facts = adapter.facts.clone();
                }
            }
        }
        self.known.iter().map(|adapter| adapter.shown.clone()).collect()
    }

    fn search(&mut self) {
        let mut found = list();
        for facts in &mut found {
            let old = self.known.iter().find(|adapter| adapter.facts.luid == facts.luid);
            facts.wifi = old.and_then(|adapter| adapter.facts.wifi.clone());
        }
        let mut old: HashMap<u64, Known> =
            std::mem::take(&mut self.known).into_iter().map(|adapter| (adapter.facts.luid, adapter)).collect();
        for facts in found {
            let mut adapter = old.remove(&facts.luid).unwrap_or_else(|| Known {
                facts: Arc::default(),
                received: Counter::default(),
                sent: Counter::default(),
                shown: Adapter::default(),
            });
            if *adapter.facts != facts {
                adapter.facts = Arc::new(facts);
                adapter.shown.facts = adapter.facts.clone();
            }
            self.known.push(adapter);
        }
    }

    fn wifi(&mut self, luid: u64) -> Option<Wifi> {
        const CURRENT_CONNECTION: i32 = 7;
        let client = *self.wlan.get_or_insert_with(|| {
            let mut client = HANDLE::default();
            unsafe { WlanOpenHandle(2, 0, &mut 0, &mut client) };
            client
        });
        if client.is_invalid() {
            return None;
        }
        let mut row = MIB_IF_ROW2::default();
        row.InterfaceLuid.Value = luid;
        unsafe { GetIfEntry2(&mut row) }.ok().ok()?;
        let mut size = 0;
        let mut data = std::ptr::null_mut();
        let guid = &row.InterfaceGuid;
        let answer = unsafe { WlanQueryInterface(client, guid, CURRENT_CONNECTION, 0, &mut size, &mut data, 0) };
        if answer != Some(0) || data.is_null() {
            return None;
        }
        let connection = unsafe { std::ptr::read_unaligned(data.cast::<WLAN_CONNECTION_ATTRIBUTES>()) };
        unsafe { WlanFreeMemory(data) };
        let link = connection.wlanAssociationAttributes;
        let name = &link.dot11Ssid.ucSSID[..(link.dot11Ssid.uSSIDLength as usize).min(32)];
        Some(Wifi {
            network: String::from_utf8_lossy(name).into_owned(),
            signal: link.wlanSignalQuality,
            kind: match link.dot11PhyType.0 {
                4 => "802.11a",
                5 => "802.11b",
                6 => "802.11g",
                7 => "802.11n",
                8 => "802.11ac",
                10 => "802.11ax",
                11 => "802.11be",
                _ => "",
            },
        })
    }
}

/// Windows writes "unknown" as the largest number there is.
fn speed(bits: u64) -> u64 {
    if bits == u64::MAX { 0 } else { bits }
}

/// The adapters that are connected.
fn list() -> Vec<AdapterFacts> {
    const ETHERNET: u32 = 6;
    const WIFI: u32 = 71;
    const LOOPBACK: u32 = 24;
    const TUNNEL: u32 = 131;
    const MOBILE: [u32; 2] = [243, 244];
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size = 16 << 10;
    let mut buffer = Vec::new();
    let mut ready = false;
    for _ in 0..4 {
        buffer = super::buffer(size as usize);
        let start = Some(buffer.as_mut_ptr().cast());
        match unsafe { GetAdaptersAddresses(u32::from(AF_UNSPEC.0), flags, None, start, &mut size) } {
            0 => {
                ready = true;
                break;
            }
            111 => {}
            _ => break,
        }
    }
    let mut found = Vec::new();
    let mut next = if ready { buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>() } else { std::ptr::null() };
    while !next.is_null() {
        let adapter = unsafe { &*next };
        next = adapter.Next;
        if adapter.OperStatus != IfOperStatusUp || [LOOPBACK, TUNNEL].contains(&adapter.IfType) {
            continue;
        }
        let model = unsafe { wide_at(adapter.Description.0) };
        let kind = match adapter.IfType {
            _ if model.contains("Bluetooth") => AdapterKind::Bluetooth,
            ETHERNET => AdapterKind::Ethernet,
            WIFI => AdapterKind::Wifi,
            kind if MOBILE.contains(&kind) => AdapterKind::Mobile,
            _ => AdapterKind::Other,
        };
        let mut facts = AdapterFacts {
            luid: unsafe { adapter.Luid.Value },
            kind,
            name: unsafe { wide_at(adapter.FriendlyName.0) },
            model,
            dns: unsafe { wide_at(adapter.DnsSuffix.0) },
            ..Default::default()
        };
        let mac = &adapter.PhysicalAddress[..(adapter.PhysicalAddressLength as usize).min(8)];
        facts.mac = mac.iter().map(|byte| format!("{byte:02X}")).collect::<Vec<_>>().join("-");
        let mut address = adapter.FirstUnicastAddress;
        while let Some(unicast) = unsafe { address.as_ref() } {
            match unsafe { socket_address(unicast.Address.lpSockaddr) } {
                Some(IpAddr::V4(ip)) => facts.ipv4.push(ip.to_string()),
                Some(IpAddr::V6(ip)) => facts.ipv6.push(ip.to_string()),
                None => {}
            }
            address = unicast.Next;
        }
        found.push(facts);
    }
    found
}

unsafe fn socket_address(address: *const SOCKADDR) -> Option<IpAddr> {
    match unsafe { address.as_ref()?.sa_family } {
        AF_INET => {
            let v4 = unsafe { &*address.cast::<SOCKADDR_IN>() };
            Some(Ipv4Addr::from(u32::from_be(unsafe { v4.sin_addr.S_un.S_addr })).into())
        }
        AF_INET6 => {
            let v6 = unsafe { &*address.cast::<SOCKADDR_IN6>() };
            Some(Ipv6Addr::from(unsafe { v6.sin6_addr.u.Byte }).into())
        }
        _ => None,
    }
}

/// Every TCP and UDP connection, with the number of its state.
#[derive(Default)]
pub struct Tables {
    buffer: Vec<u64>,
}

impl Tables {
    pub fn read(&mut self) -> Vec<(Ends, u32)> {
        let mut list = Vec::new();
        let port = |port: u32| u16::from_be(port as u16);
        let four = |address: u32| IpAddr::from(Ipv4Addr::from(u32::from_be(address)));
        let six = |address: [u8; 16]| IpAddr::from(Ipv6Addr::from(address));
        let tcp = Protocol::Tcp;
        let udp = Protocol::Udp;
        for row in self.rows::<MIB_TCPROW_OWNER_PID>(tcp, AF_INET) {
            let remote = (row.dwState != 2).then(|| (four(row.dwRemoteAddr), port(row.dwRemotePort)));
            let (local, local_port) = (four(row.dwLocalAddr), port(row.dwLocalPort));
            list.push((Ends { protocol: tcp, local, local_port, remote, pid: row.dwOwningPid }, row.dwState));
        }
        for row in self.rows::<MIB_TCP6ROW_OWNER_PID>(tcp, AF_INET6) {
            let remote = (row.dwState != 2).then(|| (six(row.ucRemoteAddr), port(row.dwRemotePort)));
            let (local, local_port) = (six(row.ucLocalAddr), port(row.dwLocalPort));
            list.push((Ends { protocol: tcp, local, local_port, remote, pid: row.dwOwningPid }, row.dwState));
        }
        for row in self.rows::<MIB_UDPROW_OWNER_PID>(udp, AF_INET) {
            let (local, local_port) = (four(row.dwLocalAddr), port(row.dwLocalPort));
            list.push((Ends { protocol: udp, local, local_port, remote: None, pid: row.dwOwningPid }, 0));
        }
        for row in self.rows::<MIB_UDP6ROW_OWNER_PID>(udp, AF_INET6) {
            let (local, local_port) = (six(row.ucLocalAddr), port(row.dwLocalPort));
            list.push((Ends { protocol: udp, local, local_port, remote: None, pid: row.dwOwningPid }, 0));
        }
        list
    }

    /// The tables start with a number of rows; the rows begin right after it, because they consist of 32-bit numbers.
    fn rows<T: Copy>(&mut self, protocol: Protocol, family: ADDRESS_FAMILY) -> Vec<T> {
        const TOO_SMALL: u32 = 122;
        if self.buffer.is_empty() {
            self.buffer = super::buffer(64 << 10);
        }
        for _ in 0..6 {
            let mut size = (self.buffer.len() * 8) as u32;
            let into = Some(self.buffer.as_mut_ptr().cast());
            let family = u32::from(family.0);
            let answer = unsafe {
                match protocol {
                    Protocol::Tcp => GetExtendedTcpTable(into, &mut size, false, family, TCP_TABLE_OWNER_PID_ALL, 0),
                    Protocol::Udp => GetExtendedUdpTable(into, &mut size, false, family, UDP_TABLE_OWNER_PID, 0),
                }
            };
            match answer {
                0 => {
                    let start = self.buffer.as_ptr().cast::<u8>();
                    let count = unsafe { *start.cast::<u32>() } as usize;
                    let fit = (self.buffer.len() * 8 - 4) / size_of::<T>();
                    let first = unsafe { start.add(4) }.cast::<T>();
                    return (0..count.min(fit)).map(|i| unsafe { first.add(i).read_unaligned() }).collect();
                }
                TOO_SMALL => self.buffer = super::buffer(size as usize + (16 << 10)),
                _ => break,
            }
        }
        Vec::new()
    }
}

/// The name that belongs to an address. This sends a request to a name server and can take seconds.
pub fn host_name(address: IpAddr) -> Option<String> {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let mut data = WSADATA::default();
        unsafe { WSAStartup(0x202, &mut data) };
    });
    let mut name = [0u16; 1025];
    let flags = NI_NAMEREQD as i32;
    let answer = match SocketAddr::new(address, 0) {
        SocketAddr::V4(v4) => {
            let mut to = SOCKADDR_IN { sin_family: AF_INET, ..Default::default() };
            to.sin_addr.S_un.S_addr = u32::from(*v4.ip()).to_be();
            let size = socklen_t(size_of::<SOCKADDR_IN>() as i32);
            unsafe { GetNameInfoW((&raw const to).cast(), size, Some(&mut name), None, flags) }
        }
        SocketAddr::V6(v6) => {
            let mut to = SOCKADDR_IN6 { sin6_family: AF_INET6, ..Default::default() };
            to.sin6_addr.u.Byte = v6.ip().octets();
            let size = socklen_t(size_of::<SOCKADDR_IN6>() as i32);
            unsafe { GetNameInfoW((&raw const to).cast(), size, Some(&mut name), None, flags) }
        }
    };
    (answer == 0).then(|| wide(&name))
}
