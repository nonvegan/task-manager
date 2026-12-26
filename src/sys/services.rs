//! Services: the list, and starting and stopping them.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_NOT_ACTIVE};
use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
use windows::Win32::System::Services::*;
use windows::core::{Error, HSTRING, PCWSTR, Result};

use super::registry::Key;
use super::wide_at;
use crate::model::{Service, ServiceStatus, Text};

struct Scm(SC_HANDLE);

impl Drop for Scm {
    fn drop(&mut self) {
        let _ = unsafe { CloseServiceHandle(self.0) };
    }
}

fn manager(access: u32) -> Result<Scm> {
    unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), access) }.map(Scm)
}

fn open(manager: &Scm, name: &str, access: u32) -> Result<Scm> {
    unsafe { OpenServiceW(manager.0, &HSTRING::from(name), access) }.map(Scm)
}

#[derive(Default)]
pub struct Services {
    manager: Option<Scm>,
    buffer: Vec<u8>,
    groups: HashMap<Text, Option<Text>>,
}

// Only the thread of the collector uses it.
unsafe impl Send for Services {}

impl Services {
    pub fn list(&mut self) -> Vec<Service> {
        if self.manager.is_none() {
            self.manager = manager(SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE).ok();
        }
        let Some(scm) = &self.manager else { return Vec::new() };
        if self.buffer.is_empty() {
            self.buffer = vec![0; 128 << 10];
        }
        let mut list = Vec::with_capacity(300);
        let mut resume = 0;
        loop {
            let (mut needed, mut count) = (0, 0);
            let answer = unsafe {
                EnumServicesStatusExW(
                    scm.0,
                    SC_ENUM_PROCESS_INFO,
                    SERVICE_WIN32,
                    SERVICE_STATE_ALL,
                    Some(&mut self.buffer),
                    &mut needed,
                    &mut count,
                    Some(&mut resume),
                    PCWSTR::null(),
                )
            };
            let more = matches!(&answer, Err(error) if error.code() == ERROR_MORE_DATA.to_hresult());
            if answer.is_err() && !more {
                break;
            }
            let first = self.buffer.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>();
            for index in 0..count as usize {
                let entry = unsafe { first.add(index).read_unaligned() };
                let status = entry.ServiceStatusProcess;
                list.push(Service {
                    name: unsafe { wide_at(entry.lpServiceName.0) }.into(),
                    title: unsafe { wide_at(entry.lpDisplayName.0) }.into(),
                    pid: status.dwProcessId,
                    status: match status.dwCurrentState {
                        SERVICE_RUNNING => ServiceStatus::Running,
                        SERVICE_START_PENDING | SERVICE_CONTINUE_PENDING => ServiceStatus::Starting,
                        SERVICE_STOP_PENDING | SERVICE_PAUSE_PENDING => ServiceStatus::Stopping,
                        SERVICE_PAUSED => ServiceStatus::Paused,
                        _ => ServiceStatus::Stopped,
                    },
                    group: None,
                    can_stop: status.dwControlsAccepted & SERVICE_ACCEPT_STOP != 0,
                });
            }
            if !more || count == 0 {
                break;
            }
        }
        for service in &mut list {
            let name = service.name.clone();
            let group = self.groups.entry(name).or_insert_with(|| group(scm, &service.name));
            service.group.clone_from(group);
        }
        list
    }
}

/// The word after `-k` in the command of a service host. The registry answers many times faster than the manager of
/// the services, and there are hundreds to ask about before the first list.
fn group(scm: &Scm, name: &str) -> Option<Text> {
    let key = Key::open(HKEY_LOCAL_MACHINE, &format!(r"SYSTEM\CurrentControlSet\Services\{name}"));
    if let Some(command) = key.and_then(|key| key.text("ImagePath")) {
        return group_of(&command).map(Into::into);
    }
    let service = open(scm, name, SERVICE_QUERY_CONFIG).ok()?;
    // Windows never needs more than 8 KB.
    let mut buffer = super::buffer(8192);
    let config = buffer.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
    unsafe { QueryServiceConfigW(service.0, Some(config), 8192, &mut 0) }.ok()?;
    let command = unsafe { wide_at((*config).lpBinaryPathName.0) };
    group_of(&command).map(Into::into)
}

fn group_of(command: &str) -> Option<&str> {
    let mut words = command.split_whitespace();
    words.find(|word| word.eq_ignore_ascii_case("-k") || word.eq_ignore_ascii_case("/k"))?;
    words.next()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Start,
    Stop,
    Restart,
}

/// Waits until it is done, so this belongs on a thread of its own.
pub fn control(name: &str, order: Order) -> Result<()> {
    let scm = manager(SC_MANAGER_CONNECT)?;
    match order {
        Order::Start => start(&scm, name),
        Order::Stop => stop(&scm, name).map(drop),
        Order::Restart => {
            let stopped = stop(&scm, name)?;
            start(&scm, name)?;
            // Those that depend on it went first and come back last.
            for name in stopped.iter().rev() {
                start(&scm, name)?;
            }
            Ok(())
        }
    }
}

fn start(scm: &Scm, name: &str) -> Result<()> {
    let service = open(scm, name, SERVICE_START | SERVICE_QUERY_STATUS)?;
    match unsafe { StartServiceW(service.0, None) } {
        Err(error) if error.code() != ERROR_SERVICE_ALREADY_RUNNING.to_hresult() => Err(error),
        _ => wait(&service, SERVICE_RUNNING),
    }
}

/// Answers which others had to stop as well.
fn stop(scm: &Scm, name: &str) -> Result<Vec<String>> {
    let service = open(scm, name, SERVICE_STOP | SERVICE_QUERY_STATUS | SERVICE_ENUMERATE_DEPENDENTS)?;
    let mut buffer = super::buffer(64 << 10);
    let first = buffer.as_mut_ptr().cast::<ENUM_SERVICE_STATUSW>();
    let mut count = 0;
    unsafe { EnumDependentServicesW(service.0, SERVICE_ACTIVE, Some(first), 64 << 10, &mut 0, &mut count) }?;
    let others: Vec<String> =
        (0..count as usize).map(|index| unsafe { wide_at((*first.add(index)).lpServiceName.0) }).collect();
    for name in &others {
        stop_one(&open(scm, name, SERVICE_STOP | SERVICE_QUERY_STATUS)?)?;
    }
    stop_one(&service)?;
    Ok(others)
}

fn stop_one(service: &Scm) -> Result<()> {
    let mut status = SERVICE_STATUS::default();
    match unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut status) } {
        Err(error) if error.code() != ERROR_SERVICE_NOT_ACTIVE.to_hresult() => Err(error),
        _ => wait(service, SERVICE_STOPPED),
    }
}

fn wait(service: &Scm, wanted: SERVICE_STATUS_CURRENT_STATE) -> Result<()> {
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        let mut status = SERVICE_STATUS::default();
        unsafe { QueryServiceStatus(service.0, &mut status) }?;
        if status.dwCurrentState == wanted {
            return Ok(());
        }
        // It tried to start and gave up.
        if wanted == SERVICE_RUNNING && status.dwCurrentState == SERVICE_STOPPED {
            let code = if status.dwWin32ExitCode == 0 { 1067 } else { status.dwWin32ExitCode };
            return Err(Error::from_hresult(windows::core::HRESULT::from_win32(code)));
        }
        if Instant::now() > until {
            // ERROR_SERVICE_REQUEST_TIMEOUT
            return Err(Error::from_hresult(windows::core::HRESULT::from_win32(1053)));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_of_service_hosts() {
        assert_eq!(group_of(r"C:\Windows\system32\svchost.exe -k netsvcs -p"), Some("netsvcs"));
        assert_eq!(group_of(r"C:\Windows\system32\spoolsv.exe"), None);
    }

    #[test]
    fn the_list_has_names() {
        let mut services = Services::default();
        let list = services.list();
        assert!(!list.is_empty());
        assert!(list.iter().all(|service| !service.name.is_empty()));
    }
}
