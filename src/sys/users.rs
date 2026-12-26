//! Who is signed in.

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::RemoteDesktop::*;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::core::{BOOL, Error, HSTRING, PCWSTR, PWSTR, Result};

use super::{late, wide_at};
use crate::model::Session;

late! { "wtsapi32.dll":
    fn WTSEnumerateSessionsW(server: HANDLE, zero: u32, version: u32, list: *mut *mut WTS_SESSION_INFOW, count: *mut u32) -> BOOL;
    fn WTSQuerySessionInformationW(server: HANDLE, session: u32, class: i32, text: *mut PWSTR, bytes: *mut u32) -> BOOL;
    fn WTSFreeMemory(memory: *mut core::ffi::c_void) -> ();
    fn WTSDisconnectSession(server: HANDLE, session: u32, wait: BOOL) -> BOOL;
    fn WTSLogoffSession(server: HANDLE, session: u32, wait: BOOL) -> BOOL;
    fn WTSConnectSessionW(session: u32, target: u32, password: PCWSTR, wait: BOOL) -> BOOL;
    fn WTSSendMessageW(server: HANDLE, session: u32, title: PCWSTR, title_bytes: u32, text: PCWSTR, text_bytes: u32, style: u32, timeout: u32, answer: *mut i32, wait: BOOL) -> BOOL;
}

/// This computer.
const HERE: HANDLE = HANDLE(std::ptr::null_mut());

fn text(session: u32, class: WTS_INFO_CLASS) -> String {
    let mut text = PWSTR::null();
    let mut bytes = 0;
    unsafe {
        if !WTSQuerySessionInformationW(HERE, session, class.0, &mut text, &mut bytes).is_some_and(BOOL::as_bool) {
            return String::new();
        }
        let found = wide_at(text.0);
        WTSFreeMemory(text.0.cast());
        found
    }
}

pub fn own_session() -> u32 {
    let mut session = 0;
    let _ = unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) };
    session
}

pub fn sessions() -> Vec<Session> {
    let mut first = std::ptr::null_mut();
    let mut count = 0;
    let mut list = Vec::new();
    let own = own_session();
    unsafe {
        if !WTSEnumerateSessionsW(HERE, 0, 1, &mut first, &mut count).is_some_and(BOOL::as_bool) {
            return list;
        }
        for session in std::slice::from_raw_parts(first, count as usize) {
            let user = text(session.SessionId, WTSUserName);
            // Session 0 is for services, and a listening one has nobody yet.
            if user.is_empty() {
                continue;
            }
            list.push(Session {
                id: session.SessionId,
                user: user.into(),
                domain: text(session.SessionId, WTSDomainName).into(),
                station: wide_at(session.pWinStationName.0).into(),
                client: text(session.SessionId, WTSClientName).into(),
                active: session.State == WTSActive,
                ours: session.SessionId == own,
            });
        }
        WTSFreeMemory(first.cast());
    }
    list
}

fn check(answer: Option<BOOL>) -> Result<()> {
    if answer.is_some_and(BOOL::as_bool) { Ok(()) } else { Err(Error::from_thread()) }
}

pub fn disconnect(session: u32) -> Result<()> {
    check(unsafe { WTSDisconnectSession(HERE, session, false.into()) })
}

pub fn sign_off(session: u32) -> Result<()> {
    check(unsafe { WTSLogoffSession(HERE, session, false.into()) })
}

pub fn connect(session: u32, password: &str) -> Result<()> {
    let password = HSTRING::from(password);
    check(unsafe { WTSConnectSessionW(session, own_session(), PCWSTR(password.as_ptr()), true.into()) })
}

pub fn send(session: u32, title: &str, message: &str) -> Result<()> {
    let (title, message) = (HSTRING::from(title), HSTRING::from(message));
    let bytes = |text: &HSTRING| (text.len() * 2) as u32;
    let (a, b) = (PCWSTR(title.as_ptr()), PCWSTR(message.as_ptr()));
    check(unsafe { WTSSendMessageW(HERE, session, a, bytes(&title), b, bytes(&message), 0, 0, &mut 0, false.into()) })
}
