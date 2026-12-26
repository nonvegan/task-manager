//! Colors, from what Windows is set to.

use task_manager::sys::registry::Key;
use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows::Win32::Graphics::Dwm::{DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWINDOWATTRIBUTE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

pub fn rgb(hex: u32) -> Color {
    let part = |shift: u32| (hex >> shift & 0xff) as f32 / 255.0;
    Color { r: part(16), g: part(8), b: part(0), a: 1.0 }
}

impl Color {
    pub const fn alpha(self, a: f32) -> Color {
        Color { a, ..self }
    }
    /// This color, with `part` of another one.
    pub fn mix(self, other: Color, part: f32) -> Color {
        let mix = |a: f32, b: f32| a + (b - a) * part;
        Color { r: mix(self.r, other.r), g: mix(self.g, other.g), b: mix(self.b, other.b), a: 1.0 }
    }
    pub fn gdi(self) -> COLORREF {
        let part = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u32;
        COLORREF(part(self.b) << 16 | part(self.g) << 8 | part(self.r))
    }
    fn light(self) -> f32 {
        0.2126 * self.r + 0.7152 * self.g + 0.0722 * self.b
    }
}

fn system(index: SYS_COLOR_INDEX) -> Color {
    let color = unsafe { GetSysColor(index) };
    rgb((color & 0xff) << 16 | color & 0xff00 | color >> 16 & 0xff)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub dark: bool,
    pub contrast: bool,
    pub back: Color,
    /// Bars at the top and the bottom, menus of the program, tips.
    pub bar: Color,
    pub line: Color,
    pub text: Color,
    pub dim: Color,
    pub off: Color,
    pub hover: Color,
    pub press: Color,
    pub select: Color,
    /// For small things: the line under a tab, a checked box, a focused field.
    pub accent: Color,
    pub on_accent: Color,
    pub link: Color,
    pub button: Color,
    pub button_line: Color,
    pub field: Color,
    /// Busy cells.
    pub heat: Color,
    pub new: Color,
    pub gone: Color,
    pub cpu: Color,
    pub memory: Color,
    pub disk: Color,
    pub network: Color,
    pub gpu: Color,
}

impl Theme {
    pub fn now() -> Theme {
        if high_contrast() {
            return Self::contrast();
        }
        let personal = Key::open(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
        let dark = personal.and_then(|key| key.number("AppsUseLightTheme")) == Some(0);
        let accent = Key::open(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\DWM")
            .and_then(|key| key.number("AccentColor"))
            .map_or(rgb(0x0078d7), |abgr| rgb((abgr & 0xff) << 16 | abgr & 0xff00 | abgr >> 16 & 0xff));
        if dark { Self::dark(accent) } else { Self::light(accent) }
    }

    fn light(accent: Color) -> Theme {
        let black = rgb(0);
        // A very light accent would be lost on white.
        let accent = if accent.light() > 0.55 { accent.mix(black, 0.4) } else { accent };
        Theme {
            dark: false,
            contrast: false,
            back: rgb(0xffffff),
            bar: rgb(0xf7f7f7),
            line: rgb(0xe3e3e3),
            text: rgb(0x1b1b1b),
            dim: rgb(0x606060),
            off: rgb(0xa0a0a0),
            hover: black.alpha(0.045),
            press: black.alpha(0.09),
            select: accent.alpha(0.17),
            accent,
            on_accent: rgb(0xffffff),
            link: rgb(0x0063b1),
            button: rgb(0xffffff),
            button_line: rgb(0xb8b8b8),
            field: rgb(0xffffff),
            heat: rgb(0xf5a623),
            new: rgb(0x2e9e4f).alpha(0.16),
            gone: rgb(0xd13438).alpha(0.14),
            cpu: rgb(0x0f6cbd),
            memory: rgb(0x8b3fb5),
            disk: rgb(0x3f8a1e),
            network: rgb(0xa85a08),
            gpu: rgb(0x0f6cbd),
        }
    }

    fn dark(accent: Color) -> Theme {
        let white = rgb(0xffffff);
        let accent = if accent.light() < 0.5 { accent.mix(white, 0.3) } else { accent };
        Theme {
            dark: true,
            contrast: false,
            back: rgb(0x1f1f1f),
            bar: rgb(0x292929),
            line: rgb(0x3a3a3a),
            text: rgb(0xf0f0f0),
            dim: rgb(0xa8a8a8),
            off: rgb(0x6e6e6e),
            hover: white.alpha(0.055),
            press: white.alpha(0.1),
            select: accent.alpha(0.3),
            accent,
            on_accent: if accent.light() > 0.4 { rgb(0x101010) } else { white },
            link: rgb(0x6cb8f6),
            button: rgb(0x333333),
            button_line: rgb(0x555555),
            field: rgb(0x2b2b2b),
            heat: rgb(0xd9902f),
            new: rgb(0x4cc26e).alpha(0.2),
            gone: rgb(0xf0605f).alpha(0.2),
            cpu: rgb(0x4a9be8),
            memory: rgb(0xb57ae0),
            disk: rgb(0x68b04a),
            network: rgb(0xd08a3c),
            gpu: rgb(0x4a9be8),
        }
    }

    /// Only the colors that somebody chose to be able to read.
    fn contrast() -> Theme {
        let (back, text) = (system(COLOR_WINDOW), system(COLOR_WINDOWTEXT));
        let (select, on_select) = (system(COLOR_HIGHLIGHT), system(COLOR_HIGHLIGHTTEXT));
        let off = system(COLOR_GRAYTEXT);
        Theme {
            dark: back.light() < 0.5,
            contrast: true,
            back,
            bar: back,
            line: text,
            text,
            dim: text,
            off,
            hover: select.alpha(0.25),
            press: select.alpha(0.4),
            select: select.alpha(0.55),
            accent: select,
            on_accent: on_select,
            link: system(COLOR_HOTLIGHT),
            button: back,
            button_line: text,
            field: back,
            heat: back,
            new: select.alpha(0.2),
            gone: off.alpha(0.3),
            cpu: select,
            memory: select,
            disk: select,
            network: select,
            gpu: select,
        }
    }

    /// Over the window while a question waits for its answer.
    pub fn veil(&self) -> Color {
        rgb(0).alpha(if self.dark { 0.45 } else { 0.25 })
    }

    /// Makes the title bar match.
    pub fn title_bar(&self, window: HWND) {
        let dark = windows::core::BOOL::from(self.dark);
        let set = |attribute: DWMWINDOWATTRIBUTE, value: *const core::ffi::c_void| unsafe {
            DwmSetWindowAttribute(window, attribute, value, 4)
        };
        // It had another number before version 2004.
        const EARLIER: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(19);
        if set(DWMWA_USE_IMMERSIVE_DARK_MODE, (&raw const dark).cast()).is_err() {
            let _ = set(EARLIER, (&raw const dark).cast());
        }
        // Mica, where there is some: Windows 11.
        let mica = 2i32;
        let _ = set(DWMWA_SYSTEMBACKDROP_TYPE, (&raw const mica).cast());
    }
}

fn high_contrast() -> bool {
    let mut state = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
    let into = Some((&raw mut state).cast());
    let none = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
    let asked = unsafe { SystemParametersInfoW(SPI_GETHIGHCONTRAST, state.cbSize, into, none) };
    asked.is_ok() && state.dwFlags.contains(HCF_HIGHCONTRASTON)
}

/// Whether Windows is set to show animations.
pub fn animations() -> bool {
    let mut on = windows::core::BOOL::from(true);
    let none = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
    let _ = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut on).cast()), none) };
    on.as_bool()
}

/// Dark menus. Windows 10 can do it since version 1903, but only says so to its own programs.
pub fn menus(dark: bool) {
    const FORCE_DARK: i32 = 2;
    const FORCE_LIGHT: i32 = 3;
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    use windows::core::{PCSTR, w};
    if build() < 18362 {
        return;
    }
    unsafe {
        let Ok(library) = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else { return };
        let at = |number: usize| GetProcAddress(library, PCSTR(number as *const u8));
        if let (Some(mode), Some(flush)) = (at(135), at(136)) {
            let mode: extern "system" fn(i32) -> i32 = std::mem::transmute(mode);
            let flush: extern "system" fn() = std::mem::transmute(flush);
            mode(if dark { FORCE_DARK } else { FORCE_LIGHT });
            flush();
        }
    }
}

/// The build of Windows: 19045 is Windows 10 22H2, 22000 the first Windows 11.
pub fn build() -> u32 {
    use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    static BUILD: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *BUILD.get_or_init(|| {
        Key::open(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
            .and_then(|key| key.text("CurrentBuildNumber"))
            .and_then(|text| text.parse().ok())
            .unwrap_or(0)
    })
}
