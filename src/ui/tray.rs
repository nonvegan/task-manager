//! The icon in the notification area: how busy the processors are.

use task_manager::text;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::app::App;

const ID: u32 = 1;
/// Steps of the bar in the icon.
const LEVELS: u32 = 12;

fn data(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: window, uID: ID, ..Default::default() }
}

/// A frame with a bar in it. `level` goes up to `LEVELS`.
fn picture(size: i32, level: u32) -> windows::core::Result<HICON> {
    let count = (size * size) as usize;
    let mut pixels = vec![0u32; count];
    let edge = (size / 16).max(1);
    let filled = (size - 2 * edge) * level as i32 / LEVELS as i32;
    for y in 0..size {
        for x in 0..size {
            let frame = x < edge || y < edge || x >= size - edge || y >= size - edge;
            // The same green for all, which can be seen on a light and on a dark taskbar.
            pixels[(y * size + x) as usize] = if frame {
                0xff7d_8590
            } else if size - edge - y <= filled {
                0xff2f_b344
            } else {
                0xff1c_2126
            };
        }
    }
    unsafe {
        let mask = vec![0u8; count.div_ceil(8) * 2];
        let color = CreateBitmap(size, size, 1, 32, Some(pixels.as_ptr().cast()));
        let mask = CreateBitmap(size, size, 1, 1, Some(mask.as_ptr().cast()));
        let info = ICONINFO { fIcon: true.into(), hbmMask: mask, hbmColor: color, ..Default::default() };
        let icon = CreateIconIndirect(&info);
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        icon
    }
}

impl App {
    /// Shows or removes the icon, as the settings say.
    pub fn show_tray(&mut self) {
        if self.settings.tray {
            self.tray_level = None;
            self.update_tray();
        } else {
            self.remove_tray();
        }
    }

    pub fn remove_tray(&mut self) {
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &data(self.window)) };
        self.tray_level = None;
    }

    pub fn update_tray(&mut self) {
        let Some(load) = self.performance.totals.cpu.total.map(|load| load.all).filter(|_| self.settings.tray) else {
            return;
        };
        let level = (load / 100.0 * LEVELS as f32).round().min(LEVELS as f32) as u32;
        let percent = load.round() as u32;
        // Only what can be seen is worth a message to the taskbar.
        let state = level * 1000 + percent;
        if self.tray_level == Some(state) {
            return;
        }
        let totals = &self.performance.totals;
        let mut tip = format!("CPU {percent}%\nMemory {}", text::whole_percent(totals.memory.percent()));
        for (name, value) in [("Disk", totals.disk()), ("Network", totals.network())] {
            if let Some(value) = value {
                tip += &format!("\n{name} {}", text::whole_percent(value));
            }
        }
        let new = self.tray_level.is_none();
        let mut data = data(self.window);
        data.uFlags = NIF_TIP | NIF_SHOWTIP;
        for (to, from) in data.szTip.iter_mut().zip(tip.encode_utf16().take(127)) {
            *to = from;
        }
        let mut icon = HICON::default();
        if new || self.tray_level.is_some_and(|old| old / 1000 != level) {
            let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64);
            icon = picture(size, level).unwrap_or_default();
            data.hIcon = icon;
            data.uFlags |= NIF_ICON;
        }
        data.uFlags |= NIF_MESSAGE;
        data.uCallbackMessage = super::TRAY;
        unsafe {
            if !new || !Shell_NotifyIconW(NIM_ADD, &data).as_bool() {
                let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
            }
            if !icon.is_invalid() {
                let _ = DestroyIcon(icon);
            }
        }
        self.tray_level = Some(state);
    }
}
