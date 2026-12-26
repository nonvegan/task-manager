//! Names, publishers and icons of programs. Reading them from the files takes long, so threads of their own do it.

use std::collections::HashSet;
use std::ffi::c_void;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::Shell::SHDefExtractIconW;
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};
use windows::core::{BOOL, HSTRING, PCWSTR};

use super::{apps, late};
use crate::model::{APP, FileInfo, Picture, Text};

late! { "version.dll":
    fn GetFileVersionInfoSizeW(file: PCWSTR, zero: *mut u32) -> u32;
    fn GetFileVersionInfoW(file: PCWSTR, zero: u32, size: u32, data: *mut c_void) -> BOOL;
    fn VerQueryValueW(data: *const c_void, path: PCWSTR, value: *mut *mut c_void, length: *mut u32) -> BOOL;
}

/// Reads files in the background and hands each result to `done`.
pub struct Loader {
    queue: Sender<Text>,
    asked: HashSet<Text>,
}

impl Loader {
    /// Icons are made `size` pixels large.
    pub fn new(size: u32, done: impl Fn(Text, FileInfo) + Send + Sync + 'static) -> Self {
        let (queue, waiting) = channel();
        let waiting: Arc<Mutex<Receiver<Text>>> = Arc::new(Mutex::new(waiting));
        let done = Arc::new(done);
        for _ in 0..3 {
            let (waiting, done) = (waiting.clone(), done.clone());
            let work = move || {
                let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                loop {
                    let next = waiting.lock().map(|waiting| waiting.recv());
                    let Ok(Ok(file)) = next else { return };
                    let info = read(&file, size);
                    done(file, info);
                }
            };
            let _ = std::thread::Builder::new().name("names and icons".into()).spawn(work);
        }
        Self { queue, asked: HashSet::new() }
    }

    /// Asks for a file, unless it was asked for before.
    pub fn want(&mut self, file: &Text) {
        if self.asked.insert(file.clone()) {
            let _ = self.queue.send(file.clone());
        }
    }
}

fn read(file: &str, size: u32) -> FileInfo {
    if let Some(app) = file.strip_prefix(APP) {
        return apps::read(app, size);
    }
    let (description, publisher) = version(file);
    FileInfo { description, publisher, icon: icon(file, size).map(Arc::new) }
}

/// Description and publisher.
pub fn version(path: &str) -> (Option<Text>, Option<Text>) {
    let path = HSTRING::from(path);
    let path = PCWSTR(path.as_ptr());
    let size = unsafe { GetFileVersionInfoSizeW(path, &mut 0) }.unwrap_or(0);
    if size == 0 {
        return (None, None);
    }
    let mut data = super::buffer(size as usize);
    let start = data.as_mut_ptr().cast::<c_void>();
    if !unsafe { GetFileVersionInfoW(path, 0, size, start) }.is_some_and(BOOL::as_bool) {
        return (None, None);
    }
    let query = |path: &str| {
        let path = HSTRING::from(path);
        let mut value = std::ptr::null_mut();
        let mut length = 0;
        let found = unsafe { VerQueryValueW(start, PCWSTR(path.as_ptr()), &mut value, &mut length) };
        (found.is_some_and(BOOL::as_bool) && !value.is_null() && length > 0).then_some((value, length as usize))
    };
    // The languages that the file has texts for, then the usual ones for files that do not say.
    let mut languages = Vec::new();
    if let Some((value, bytes)) = query(r"\VarFileInfo\Translation") {
        let list = unsafe { std::slice::from_raw_parts(value.cast::<u16>(), bytes / 2) };
        languages.extend(list.chunks_exact(2).map(|pair| format!("{:04x}{:04x}", pair[0], pair[1])));
    }
    languages.extend(["040904b0", "040904e4", "04090000", "000004b0"].map(String::from));
    let text = |name: &str| {
        languages.iter().find_map(|language| {
            let (value, length) = query(&format!(r"\StringFileInfo\{language}\{name}"))?;
            let text = super::wide(unsafe { std::slice::from_raw_parts(value.cast::<u16>(), length) });
            let text = text.trim();
            (!text.is_empty()).then(|| text.into())
        })
    };
    (text("FileDescription"), text("CompanyName"))
}

fn icon(path: &str, size: u32) -> Option<Picture> {
    let mut icon = HICON::default();
    let answer = unsafe { SHDefExtractIconW(&HSTRING::from(path), 0, 0, Some(&mut icon), None, size) };
    if answer.is_err() || icon.is_invalid() {
        return None;
    }
    let picture = icon_picture(icon);
    let _ = unsafe { DestroyIcon(icon) };
    picture
}

pub fn icon_picture(icon: HICON) -> Option<Picture> {
    let mut parts = ICONINFO::default();
    unsafe { GetIconInfo(icon, &mut parts) }.ok()?;
    let picture = bitmap_picture(parts.hbmColor, Some(parts.hbmMask));
    for bitmap in [parts.hbmColor, parts.hbmMask] {
        let _ = unsafe { DeleteObject(bitmap.into()) };
    }
    picture
}

/// Copies the pixels. `mask` says what can be seen, for old icons without alpha.
pub fn bitmap_picture(bitmap: HBITMAP, mask: Option<HBITMAP>) -> Option<Picture> {
    let mut size = BITMAP::default();
    let into = Some((&raw mut size).cast());
    if unsafe { GetObjectW(bitmap.into(), size_of::<BITMAP>() as i32, into) } == 0 {
        return None;
    }
    let (width, height) = (size.bmWidth, size.bmHeight);
    if !(1..=256).contains(&width) || !(1..=256).contains(&height) {
        return None;
    }
    let read = |bitmap: HBITMAP| {
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width;
        // From top to bottom.
        info.bmiHeader.biHeight = -height;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let into = Some(pixels.as_mut_ptr().cast());
        unsafe {
            let screen = GetDC(None);
            let lines = GetDIBits(screen, bitmap, 0, height as u32, into, &mut info, DIB_RGB_COLORS);
            ReleaseDC(None, screen);
            (lines == height).then_some(pixels)
        }
    };
    let mut pixels = read(bitmap)?;
    if pixels.chunks_exact(4).all(|pixel| pixel[3] == 0) {
        let mask = mask.and_then(read);
        for (index, pixel) in pixels.chunks_exact_mut(4).enumerate() {
            let hidden = mask.as_ref().is_some_and(|mask| mask[index * 4] != 0);
            if hidden { pixel.fill(0) } else { pixel[3] = 255 }
        }
    } else if mask.is_some() {
        // Icons are not multiplied with alpha yet, bitmaps from the shell are.
        for pixel in pixels.chunks_exact_mut(4) {
            let alpha = u32::from(pixel[3]);
            for color in &mut pixel[..3] {
                *color = ((u32::from(*color) * alpha + 127) / 255) as u8;
            }
        }
    }
    Some(Picture { width: width as u32, height: height as u32, pixels })
}
