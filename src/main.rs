#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod ui;

#[cfg(windows)]
fn main() {
    if let Err(error) = ui::run() {
        use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
        use windows::core::{HSTRING, w};
        let text = HSTRING::from(format!("Task Manager could not start: {}", error.message()));
        unsafe { MessageBoxW(None, &text, w!("Task Manager"), MB_ICONERROR) };
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("This program is for Windows. `cargo test` checks the parts that need no Windows.");
}
