//! How much every connection sends and receives, from the events of Windows' own network driver. Only administrators
//! may listen to them.

use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_SUCCESS};
use windows::Win32::System::Diagnostics::Etw::*;
use windows::core::{GUID, PWSTR, w};

use crate::connections::{EVENTS, Traffic, read_event};

/// Microsoft-Windows-Kernel-Network
const PROVIDER: GUID = GUID::from_u128(0x7dd42a49_5329_4832_8dfd_43d979153a88);
const IPV4: u64 = 0x10;
const IPV6: u64 = 0x20;
const NAME: windows::core::PCWSTR = w!("Task Manager network");

pub struct NetTrace {
    session: CONTROLTRACE_HANDLE,
    reader: PROCESSTRACE_HANDLE,
    thread: Option<JoinHandle<()>>,
    traffic: Arc<Mutex<Traffic>>,
}

/// The properties, and room behind them for the name.
#[repr(C)]
struct Properties {
    main: EVENT_TRACE_PROPERTIES,
    name: [u16; 64],
}

fn properties() -> Box<Properties> {
    let mut properties = Box::new(Properties { main: EVENT_TRACE_PROPERTIES::default(), name: [0; 64] });
    let main = &mut properties.main;
    main.Wnode.BufferSize = size_of::<Properties>() as u32;
    main.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
    main.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
    main.LoggerNameOffset = std::mem::offset_of!(Properties, name) as u32;
    // Kilobytes, and how many of them.
    main.BufferSize = 64;
    main.MinimumBuffers = 8;
    main.MaximumBuffers = 32;
    main.FlushTimer = 1;
    properties
}

unsafe extern "system" fn event(record: *mut EVENT_RECORD) {
    let record = unsafe { &*record };
    if record.UserData.is_null() || record.UserContext.is_null() {
        return;
    }
    let data = unsafe { std::slice::from_raw_parts(record.UserData.cast::<u8>(), record.UserDataLength.into()) };
    if let Some(event) = read_event(record.EventHeader.EventDescriptor.Id, data) {
        let traffic = unsafe { &*record.UserContext.cast::<Mutex<Traffic>>() };
        if let Ok(mut traffic) = traffic.lock() {
            traffic.add(event);
        }
    }
}

impl NetTrace {
    pub fn start() -> Option<Self> {
        let mut session = CONTROLTRACE_HANDLE::default();
        let mut settings = properties();
        let mut answer = unsafe { StartTraceW(&mut session, NAME, &mut settings.main) };
        if answer == ERROR_ALREADY_EXISTS {
            // Left over from a program that was ended. Sessions outlive their programs.
            stop(CONTROLTRACE_HANDLE::default());
            settings = properties();
            answer = unsafe { StartTraceW(&mut session, NAME, &mut settings.main) };
        }
        if answer != ERROR_SUCCESS {
            return None;
        }

        // Windows leaves out all other events by itself.
        #[repr(C)]
        struct Wanted {
            only: u8,
            reserved: u8,
            count: u16,
            events: [u16; EVENTS.len()],
        }
        const EVENT_ID: u32 = 0x8000_0200;
        let wanted = Wanted { only: 1, reserved: 0, count: EVENTS.len() as u16, events: EVENTS };
        let mut filter =
            EVENT_FILTER_DESCRIPTOR { Ptr: &raw const wanted as u64, Size: size_of::<Wanted>() as u32, Type: EVENT_ID };
        let parameters = ENABLE_TRACE_PARAMETERS {
            Version: ENABLE_TRACE_PARAMETERS_VERSION_2,
            EnableFilterDesc: &mut filter,
            FilterDescCount: 1,
            ..Default::default()
        };
        const INFORMATION: u8 = 4;
        let on = EVENT_CONTROL_CODE_ENABLE_PROVIDER.0;
        let enable =
            |parameters| unsafe { EnableTraceEx2(session, &PROVIDER, on, INFORMATION, IPV4 | IPV6, 0, 0, parameters) };
        if enable(Some(&raw const parameters)) != ERROR_SUCCESS && enable(None) != ERROR_SUCCESS {
            stop(session);
            return None;
        }

        let traffic = Arc::new(Mutex::new(Traffic::default()));
        let mut file = EVENT_TRACE_LOGFILEW { LoggerName: PWSTR(NAME.0.cast_mut()), ..Default::default() };
        file.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
        file.Anonymous2.EventRecordCallback = Some(event);
        // Stays valid: `Drop` waits for the thread before the traffic goes away.
        file.Context = Arc::as_ptr(&traffic).cast_mut().cast();
        let reader = unsafe { OpenTraceW(&mut file) };
        if reader.Value == u64::MAX {
            stop(session);
            return None;
        }
        let thread = std::thread::Builder::new().name("network events".into()).spawn(move || {
            let _ = unsafe { ProcessTrace(&[reader], None, None) };
        });
        Some(Self { session, reader, thread: thread.ok(), traffic })
    }

    /// What has moved since the last call.
    pub fn take(&self) -> Traffic {
        // Otherwise Windows hands events over once a second, at another time than ours, and speeds jump.
        let mut settings = properties();
        let flush = EVENT_TRACE_CONTROL_FLUSH;
        if unsafe { ControlTraceW(self.session, None, &mut settings.main, flush) } == ERROR_SUCCESS {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        self.traffic.lock().map(|mut traffic| std::mem::take(&mut *traffic)).unwrap_or_default()
    }
}

fn stop(session: CONTROLTRACE_HANDLE) {
    let mut settings = properties();
    let _ = unsafe { ControlTraceW(session, NAME, &mut settings.main, EVENT_TRACE_CONTROL_STOP) };
}

impl Drop for NetTrace {
    fn drop(&mut self) {
        stop(self.session);
        let _ = unsafe { CloseTrace(self.reader) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
