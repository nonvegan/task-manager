//! Graphics cards: how busy each engine is, and the memory. These are the functions that display drivers and the
//! original use; Microsoft documents them for driver developers.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Arc;

use windows::Wdk::Graphics::Direct3D::*;
use windows::Win32::Foundation::{LUID, NTSTATUS};
use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;

use super::costs;
use super::counters::engine_name;
use super::registry::Key;
use super::{late, wide};
use crate::model::{Gpu, GpuFacts};
use crate::rates::Counter;

late! { "gdi32.dll":
    fn D3DKMTEnumAdapters2(list: *mut D3DKMT_ENUMADAPTERS2) -> NTSTATUS;
    fn D3DKMTQueryAdapterInfo(query: *mut D3DKMT_QUERYADAPTERINFO) -> NTSTATUS;
    fn D3DKMTQueryStatistics(query: *mut D3DKMT_QUERYSTATISTICS) -> NTSTATUS;
    fn D3DKMTCloseAdapter(adapter: *const D3DKMT_CLOSEADAPTER) -> NTSTATUS;
}

struct Card {
    adapter: u32,
    luid: LUID,
    facts: Arc<GpuFacts>,
    engines: Vec<Counter>,
    /// For each part of the memory, whether it is shared with the computer.
    segments: Vec<bool>,
    shown: Gpu,
}

impl Drop for Card {
    fn drop(&mut self) {
        unsafe { D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: self.adapter }) };
    }
}

#[derive(Default)]
pub struct Gpus {
    cards: Vec<Card>,
    searched: Option<u64>,
}

fn number(luid: LUID) -> u64 {
    u64::from(luid.HighPart as u32) << 32 | u64::from(luid.LowPart)
}

fn ask<T>(adapter: u32, kind: KMTQUERYADAPTERINFOTYPE, answer: &mut T) -> bool {
    let mut query = D3DKMT_QUERYADAPTERINFO {
        hAdapter: adapter,
        Type: kind,
        pPrivateDriverData: (&raw mut *answer).cast::<c_void>(),
        PrivateDriverDataSize: size_of::<T>() as u32,
    };
    unsafe { D3DKMTQueryAdapterInfo(&mut query) }.is_some_and(NTSTATUS::is_ok)
}

/// The structure as zeros. It is made of numbers only, and larger than what older versions of Windows fill in.
fn statistics(luid: LUID, kind: i32, part: u32) -> Option<D3DKMT_QUERYSTATISTICS> {
    let mut query: D3DKMT_QUERYSTATISTICS = unsafe { std::mem::zeroed() };
    query.Type = D3DKMT_QUERYSTATISTICS_TYPE(kind);
    query.AdapterLuid = luid;
    query.Anonymous.QueryNode.NodeId = part;
    unsafe { D3DKMTQueryStatistics(&mut query) }.is_some_and(NTSTATUS::is_ok).then_some(query)
}
const ADAPTER: i32 = 0;
const SEGMENT: i32 = 3;
const NODE: i32 = 5;

impl Gpus {
    pub fn look(&mut self, now: u64, soon: bool, search: bool, warmth: bool) -> Vec<Gpu> {
        // Cards come and go with docks and driver updates.
        if self.searched.is_none_or(|at| search && now.saturating_sub(at) > 30_000) {
            self.searched = Some(now);
            costs::part("finding graphics cards", || self.search());
        }
        let time = super::file_time();
        for card in self.cards.iter_mut().filter(|_| !soon) {
            let mut busiest = None;
            costs::part("graphics engines", || {
                for (index, engine) in card.engines.iter_mut().enumerate() {
                    let running =
                        statistics(card.luid, NODE, index as u32)
                            .map(|answer| unsafe { answer.QueryResult.NodeInformation.GlobalInformation.RunningTime }
                                as u64);
                    // Both times are in units of 100 ns.
                    let load = running.and_then(|running| engine.step(running, time));
                    let load = load.map(|load| (load * 100.0).clamp(0.0, 100.0) as f32);
                    card.shown.engines[index] = load.unwrap_or(0.0);
                    busiest = [busiest, load].into_iter().flatten().reduce(f32::max);
                }
            });
            card.shown.load = busiest;
            costs::part("graphics memory", || {
                (card.shown.dedicated, card.shown.shared) = (0, 0);
                for (index, &shared) in card.segments.iter().enumerate() {
                    if let Some(answer) = statistics(card.luid, SEGMENT, index as u32) {
                        let used = unsafe { answer.QueryResult.SegmentInformation.BytesResident };
                        *if shared { &mut card.shown.shared } else { &mut card.shown.dedicated } += used;
                    }
                }
            });
            card.shown.celsius = None;
            if warmth {
                let mut data: D3DKMT_ADAPTER_PERFDATA = unsafe { std::mem::zeroed() };
                if ask(card.adapter, KMTQAITYPE_ADAPTERPERFDATA, &mut data) && data.Temperature > 0 {
                    // Tenths of a degree.
                    card.shown.celsius = Some(data.Temperature as f32 / 10.0);
                }
            }
        }
        self.cards.iter().map(|card| card.shown.clone()).collect()
    }

    /// The number that each card has on the page, by its LUID.
    pub fn numbers(&self) -> HashMap<u64, usize> {
        self.cards.iter().enumerate().map(|(index, card)| (card.facts.luid, index)).collect()
    }

    fn search(&mut self) {
        let mut list = [D3DKMT_ADAPTERINFO::default(); 32];
        let mut found = D3DKMT_ENUMADAPTERS2 { NumAdapters: list.len() as u32, pAdapters: list.as_mut_ptr() };
        if !unsafe { D3DKMTEnumAdapters2(&mut found) }.is_some_and(NTSTATUS::is_ok) {
            return;
        }
        let mut old = std::mem::take(&mut self.cards);
        for info in &list[..(found.NumAdapters as usize).min(list.len())] {
            if let Some(at) = old.iter().position(|card| card.luid == info.AdapterLuid) {
                self.cards.push(old.remove(at));
                unsafe { D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: info.hAdapter }) };
                continue;
            }
            // From here on the card closes the adapter.
            let mut card = Card {
                adapter: info.hAdapter,
                luid: info.AdapterLuid,
                facts: Arc::default(),
                engines: Vec::new(),
                segments: Vec::new(),
                shown: Gpu::default(),
            };
            if prepare(&mut card) {
                self.cards.push(card);
            }
        }
    }
}

/// Finds out what stays the same. Answers whether this is a real card.
fn prepare(card: &mut Card) -> bool {
    // Render, display, software; then others.
    let mut kind = 0u32;
    if !ask(card.adapter, KMTQAITYPE_ADAPTERTYPE, &mut kind) || kind & 1 == 0 || kind & 4 != 0 {
        return false;
    }
    let Some(answer) = statistics(card.luid, ADAPTER, 0) else { return false };
    let (segments, nodes) = unsafe {
        let info = answer.QueryResult.AdapterInformation;
        (info.NbSegments.min(64), info.NodeCount.min(64))
    };
    card.segments = (0..segments)
        .map(|index| {
            let answer = statistics(card.luid, SEGMENT, index);
            answer.is_none_or(|answer| unsafe { answer.QueryResult.SegmentInformation.Aperture } != 0)
        })
        .collect();
    card.engines = vec![Counter::default(); nodes as usize];
    card.shown.engines = vec![0.0; nodes as usize];

    let mut facts = GpuFacts { luid: number(card.luid), ..Default::default() };
    let mut names: D3DKMT_ADAPTERREGISTRYINFO = unsafe { std::mem::zeroed() };
    if ask(card.adapter, KMTQAITYPE_ADAPTERREGISTRYINFO, &mut names) {
        facts.name = wide(&{ names.AdapterString });
    }
    let mut sizes: D3DKMT_SEGMENTSIZEINFO = unsafe { std::mem::zeroed() };
    if ask(card.adapter, KMTQAITYPE_GETSEGMENTSIZE, &mut sizes) {
        facts.dedicated = sizes.DedicatedVideoMemorySize + sizes.DedicatedSystemMemorySize;
        facts.shared = sizes.SharedSystemMemorySize;
    }
    let mut place: D3DKMT_ADAPTERADDRESS = unsafe { std::mem::zeroed() };
    if ask(card.adapter, KMTQAITYPE_ADAPTERADDRESS, &mut place) {
        let (bus, device, function) = (place.BusNumber, place.DeviceNumber, place.FunctionNumber);
        facts.place = Some(format!("PCI bus {bus}, device {device}, function {function}"));
    }
    for node in 0..nodes {
        let mut data: D3DKMT_NODEMETADATA = unsafe { std::mem::zeroed() };
        data.NodeOrdinalAndAdapterIndex = node;
        let known = ask(card.adapter, KMTQAITYPE_NODEMETADATA, &mut data);
        let kind = { data.NodeData.EngineType }.0;
        let own = wide(&{ data.NodeData.FriendlyName });
        let kinds =
            ["", "3D", "VideoDecode", "VideoEncode", "VideoProcessing", "SceneAssembly", "Copy", "Overlay", "Crypto"];
        let name = match kinds.get(kind as usize) {
            _ if !known => format!("Engine {node}"),
            Some(&kind) if !kind.is_empty() => engine_name(kind),
            _ if !own.is_empty() => own,
            _ => format!("Engine {node}"),
        };
        // Cards have several engines of one kind.
        let same =
            facts.engines.iter().filter(|other| **other == name || other.starts_with(&format!("{name} "))).count();
        facts.engines.push(if same > 0 { format!("{name} {same}") } else { name });
    }
    driver(&mut facts);
    card.facts = Arc::new(facts);
    card.shown.facts = card.facts.clone();
    true
}

/// Driver and DirectX versions, which Windows keeps in the registry.
fn driver(facts: &mut GpuFacts) {
    const DISPLAY: &str = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    if let Some(class) = Key::open(HKEY_LOCAL_MACHINE, DISPLAY) {
        for name in class.keys() {
            let Some(key) = class.key(&name) else { continue };
            if key.text("DriverDesc").is_some_and(|text| text == facts.name) {
                facts.driver = key.text("DriverVersion");
                facts.driver_date = key.text("DriverDate");
                break;
            }
        }
    }
    let Some(directx) = Key::open(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\DirectX") else { return };
    for name in directx.keys() {
        let Some(key) = directx.key(&name) else { continue };
        if key.long("AdapterLuid") != Some(facts.luid) {
            continue;
        }
        let level = |level: u32| format!("{}.{}", level >> 12 & 15, level >> 8 & 15);
        facts.directx = match (key.number("MaxD3D12FeatureLevel"), key.number("MaxD3D11FeatureLevel")) {
            (Some(twelve), _) if twelve != 0 => Some(format!("12 (FL {})", level(twelve))),
            (_, Some(eleven)) if eleven != 0 => Some(format!("11 (FL {})", level(eleven))),
            _ => None,
        };
    }
}
