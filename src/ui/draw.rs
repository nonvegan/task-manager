//! Drawing with Direct2D and DirectWrite.
//!
//! Direct2D draws with the processor here, into a bitmap of ours, and only the part that changed is copied to the
//! window. That starts faster and needs far less memory than a graphics device, and the window still works when the
//! graphics processor is busy or its driver hangs, which is when people open a task manager.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use task_manager::model::Picture;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::core::{Result, w};
use windows_numerics::Vector2;

use super::theme::Color;

/// In units of 1/96 inch, as everything here except for the bitmap.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub const fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

impl Rect {
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    pub fn meets(&self, other: &Rect) -> bool {
        self.x < other.right() && other.x < self.right() && self.y < other.bottom() && other.y < self.bottom()
    }
    /// Smaller on each side.
    pub fn inside(&self, x: f32, y: f32) -> Rect {
        rect(self.x + x, self.y + y, (self.w - 2.0 * x).max(0.0), (self.h - 2.0 * y).max(0.0))
    }
    /// The part of it that is also in the other one.
    pub fn cut(&self, other: &Rect) -> Rect {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        let (r, b) = (self.right().min(other.right()), self.bottom().min(other.bottom()));
        rect(x, y, (r - x).max(0.0), (b - y).max(0.0))
    }
    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.right(), bottom: self.bottom() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Font {
    Body,
    Strong,
    Small,
    Tab,
    Title,
    Big,
    /// Symbols of Windows 10.
    Icon,
    SmallIcon,
    MiddleIcon,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Align {
    Left,
    Right,
    Middle,
}

/// Symbols in "Segoe MDL2 Assets", which every Windows 10 has.
pub mod icon {
    pub const MORE: &str = "\u{e712}";
    pub const SETTINGS: &str = "\u{e713}";
    pub const SEARCH: &str = "\u{e721}";
    pub const CLOSE: &str = "\u{e711}";
    pub const CHECK: &str = "\u{e73e}";
    pub const DOWN: &str = "\u{e70d}";
    pub const UP: &str = "\u{e70e}";
    pub const RIGHT: &str = "\u{e76c}";
    pub const LEAF: &str = "\u{ec0a}";
    pub const SHIELD: &str = "\u{ea18}";
    pub const SERVICE: &str = "\u{e912}";
    pub const WINDOW: &str = "\u{e737}";
    pub const PERSON: &str = "\u{e77b}";
    pub const UP_CIRCLE: &str = "\u{e971}";
    pub const DOWN_CIRCLE: &str = "\u{e972}";
}

struct Layout {
    layout: IDWriteTextLayout,
    used: u64,
}

/// A bitmap of ours, and the drawing into it.
pub struct Painter {
    factory: ID2D1Factory,
    write: IDWriteFactory,
    target: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    formats: HashMap<(Font, Align, bool), IDWriteTextFormat>,
    layouts: HashMap<u64, Layout>,
    pictures: HashMap<usize, (Arc<Picture>, ID2D1Bitmap)>,
    dashes: ID2D1StrokeStyle,
    memory: HDC,
    bitmap: HBITMAP,
    before: HGDIOBJ,
    /// Pixels.
    size: (i32, i32),
    pub scale: f32,
    frame: u64,
    clips: Vec<Rect>,
}

impl Painter {
    pub fn new(scale: f32) -> Result<Self> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let format = D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE };
            let target = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: format,
                dpiX: 96.0 * scale,
                dpiY: 96.0 * scale,
                ..Default::default()
            })?;
            let brush = target.CreateSolidColorBrush(&D2D1_COLOR_F::default(), None)?;
            let dashes = D2D1_STROKE_STYLE_PROPERTIES { dashStyle: D2D1_DASH_STYLE_CUSTOM, ..Default::default() };
            let dashes = factory.CreateStrokeStyle(&dashes, Some(&[3.0, 3.0]))?;
            Ok(Self {
                factory,
                write,
                target,
                brush,
                formats: HashMap::new(),
                layouts: HashMap::new(),
                pictures: HashMap::new(),
                dashes,
                memory: CreateCompatibleDC(None),
                bitmap: HBITMAP::default(),
                before: HGDIOBJ::default(),
                size: (0, 0),
                scale,
                frame: 0,
                clips: Vec::new(),
            })
        }
    }

    pub fn set_scale(&mut self, scale: f32) {
        self.scale = scale;
        self.layouts.clear();
        self.pictures.clear();
        unsafe { self.target.SetDpi(96.0 * scale, 96.0 * scale) };
    }

    /// Makes the bitmap as large as the window. Answers whether it is a new one, which is empty.
    fn fit(&mut self, width: i32, height: i32) -> bool {
        if self.size == (width, height) && !self.bitmap.is_invalid() {
            return false;
        }
        unsafe {
            self.release();
            let mut info = BITMAPINFO::default();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = width.max(1);
            info.bmiHeader.biHeight = -height.max(1);
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0);
            self.bitmap = bitmap.unwrap_or_default();
            self.before = SelectObject(self.memory, self.bitmap.into());
        }
        self.size = (width, height);
        true
    }

    fn release(&mut self) {
        if !self.bitmap.is_invalid() {
            unsafe {
                SelectObject(self.memory, self.before);
                let _ = DeleteObject(self.bitmap.into());
            }
            self.bitmap = HBITMAP::default();
        }
    }

    /// Gives the memory back while nobody sees the window.
    pub fn rest(&mut self) {
        self.release();
        self.size = (0, 0);
        self.layouts.clear();
    }

    /// Draws the part `dirty` into the bitmap.
    fn render(&mut self, client: RECT, dirty: RECT, back: Color, draw: impl FnOnce(&mut Self, Rect)) {
        unsafe {
            if self.target.BindDC(self.memory, &client).is_ok() {
                let scale = self.scale;
                let part = rect(
                    dirty.left as f32 / scale,
                    dirty.top as f32 / scale,
                    (dirty.right - dirty.left) as f32 / scale,
                    (dirty.bottom - dirty.top) as f32 / scale,
                );
                self.frame += 1;
                self.target.BeginDraw();
                self.clip(part);
                self.target.Clear(Some(&self::color(back)));
                draw(self, rect(0.0, 0.0, client.right as f32 / scale, client.bottom as f32 / scale));
                self.unclip();
                if self.target.EndDraw(None, None).is_err() {
                    self.pictures.clear();
                }
            }
        }
    }

    /// Draws everything, but not into the window.
    pub fn rehearse(&mut self, window: HWND, back: Color, draw: impl FnOnce(&mut Self, Rect)) {
        let mut client = RECT::default();
        let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::GetClientRect(window, &mut client) };
        if client.right > 0 && client.bottom > 0 {
            self.fit(client.right, client.bottom);
            self.render(client, client, back, draw);
        }
    }

    /// Answers a WM_PAINT: draws what is missing in the window, with `draw`.
    pub fn paint(&mut self, window: HWND, back: Color, draw: impl FnOnce(&mut Self, Rect)) {
        unsafe {
            let mut client = RECT::default();
            let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(window, &mut client);
            let (width, height) = (client.right, client.bottom);
            let mut paint = PAINTSTRUCT::default();
            let screen = BeginPaint(window, &mut paint);
            if width > 0 && height > 0 {
                let new = self.fit(width, height);
                let dirty = if new { client } else { paint.rcPaint };
                self.render(client, dirty, back, draw);
                let (w, h) = (dirty.right - dirty.left, dirty.bottom - dirty.top);
                let _ = BitBlt(screen, dirty.left, dirty.top, w, h, Some(self.memory), dirty.left, dirty.top, SRCCOPY);
            }
            let _ = EndPaint(window, &paint);
        }
        // Texts that are gone for a while make room.
        if self.layouts.len() > 1500 {
            let frame = self.frame;
            self.layouts.retain(|_, layout| layout.used + 2 > frame);
        }
    }

    /// The nearest place where a line is sharp.
    pub fn snap(&self, value: f32) -> f32 {
        (value * self.scale).round() / self.scale
    }
    /// One pixel, or more on dense screens.
    pub fn hair(&self) -> f32 {
        self.scale.floor().max(1.0) / self.scale
    }

    pub fn clip(&mut self, area: Rect) {
        let area = self.clips.last().map_or(area, |last| area.cut(last));
        self.clips.push(area);
        unsafe { self.target.PushAxisAlignedClip(&area.d2d(), D2D1_ANTIALIAS_MODE_ALIASED) };
    }
    pub fn unclip(&mut self) {
        self.clips.pop();
        unsafe { self.target.PopAxisAlignedClip() };
    }
    /// Whether anything in this place would be seen. Leaving out the rest is what makes small changes cheap.
    pub fn sees(&self, area: &Rect) -> bool {
        self.clips.last().is_none_or(|clip| clip.meets(area))
    }

    fn ink(&self, color: Color) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&self::color(color)) };
        &self.brush
    }

    pub fn fill(&mut self, area: Rect, color: Color) {
        if color.a > 0.0 && self.sees(&area) {
            let (x, y) = (self.snap(area.x), self.snap(area.y));
            let area = rect(x, y, self.snap(area.right()) - x, self.snap(area.bottom()) - y);
            unsafe { self.target.FillRectangle(&area.d2d(), self.ink(color)) };
        }
    }

    /// With round corners.
    pub fn round(&mut self, area: Rect, radius: f32, color: Color) {
        if color.a > 0.0 && self.sees(&area) {
            let shape = D2D1_ROUNDED_RECT { rect: area.d2d(), radiusX: radius, radiusY: radius };
            unsafe { self.target.FillRoundedRectangle(&shape, self.ink(color)) };
        }
    }

    /// An outline of one pixel, inside of `area`.
    pub fn outline(&mut self, area: Rect, radius: f32, color: Color) {
        if !self.sees(&area) {
            return;
        }
        let hair = self.hair();
        let (x, y) = (self.snap(area.x), self.snap(area.y));
        let area = rect(x, y, self.snap(area.right()) - x, self.snap(area.bottom()) - y).inside(hair / 2.0, hair / 2.0);
        let shape = D2D1_ROUNDED_RECT { rect: area.d2d(), radiusX: radius, radiusY: radius };
        unsafe { self.target.DrawRoundedRectangle(&shape, self.ink(color), hair, None) };
    }

    /// A line of one pixel, to the right or down.
    pub fn line(&mut self, x: f32, y: f32, length: f32, down: bool, color: Color) {
        let hair = self.hair();
        let (x, y) = (self.snap(x), self.snap(y));
        self.fill(if down { rect(x, y, hair, length) } else { rect(x, y, length, hair) }, color);
    }

    /// The area under the points, and a line along them.
    pub fn graph(&mut self, points: &[(f32, f32)], bottom: f32, fill: Option<Color>, line: Color, dashed: bool) {
        let ([first, .., last], true) = (points, points.len() > 1) else { return };
        let point = |(x, y): (f32, f32)| Vector2 { X: x, Y: y };
        let shape = |closed: bool| -> Result<ID2D1PathGeometry> {
            unsafe {
                let shape = self.factory.CreatePathGeometry()?;
                let sink = shape.Open()?;
                let begin = if closed { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW };
                sink.BeginFigure(if closed { point((first.0, bottom)) } else { point(*first) }, begin);
                let all: Vec<Vector2> = points.iter().copied().map(point).collect();
                sink.AddLines(&all);
                if closed {
                    sink.AddLine(point((last.0, bottom)));
                }
                sink.EndFigure(if closed { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
                sink.Close()?;
                Ok(shape)
            }
        };
        if let (Some(color), Ok(shape)) = (fill, shape(true)) {
            unsafe { self.target.FillGeometry(&shape, self.ink(color), None) };
        }
        if let Ok(shape) = shape(false) {
            let style = dashed.then_some(&self.dashes);
            unsafe { self.target.DrawGeometry(&shape, self.ink(line), 1.25, style) };
        }
    }

    fn format(&mut self, font: Font, align: Align, wrap: bool) -> Option<IDWriteTextFormat> {
        if let Some(format) = self.formats.get(&(font, align, wrap)) {
            return Some(format.clone());
        }
        let (family, weight, size) = match font {
            Font::Body => (w!("Segoe UI"), DWRITE_FONT_WEIGHT_NORMAL, 12.0),
            Font::Strong => (w!("Segoe UI"), DWRITE_FONT_WEIGHT_SEMI_BOLD, 12.0),
            Font::Small => (w!("Segoe UI"), DWRITE_FONT_WEIGHT_NORMAL, 11.0),
            Font::Tab => (w!("Segoe UI"), DWRITE_FONT_WEIGHT_NORMAL, 13.0),
            Font::Title => (w!("Segoe UI"), DWRITE_FONT_WEIGHT_NORMAL, 24.0),
            Font::Big => (w!("Segoe UI"), DWRITE_FONT_WEIGHT_NORMAL, 17.0),
            Font::Icon => (w!("Segoe MDL2 Assets"), DWRITE_FONT_WEIGHT_NORMAL, 14.0),
            Font::MiddleIcon => (w!("Segoe MDL2 Assets"), DWRITE_FONT_WEIGHT_NORMAL, 12.0),
            Font::SmallIcon => (w!("Segoe MDL2 Assets"), DWRITE_FONT_WEIGHT_NORMAL, 9.0),
        };
        let normal = (DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL);
        let format = unsafe {
            let format =
                self.write.CreateTextFormat(family, None, weight, normal.0, normal.1, size, w!("en-us")).ok()?;
            let _ = format.SetTextAlignment(match align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
                Align::Middle => DWRITE_TEXT_ALIGNMENT_CENTER,
            });
            if wrap {
                let _ = format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            } else {
                let _ = format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                if let Ok(dots) = self.write.CreateEllipsisTrimmingSign(&format) {
                    let end =
                        DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
                    let _ = format.SetTrimming(&end, &dots);
                }
            }
            format
        };
        self.formats.insert((font, align, wrap), format.clone());
        Some(format)
    }

    fn layout(
        &mut self,
        text: &str,
        font: Font,
        align: Align,
        wrap: bool,
        w: f32,
        h: f32,
    ) -> Option<IDWriteTextLayout> {
        let mut hasher = DefaultHasher::new();
        (text, font, align, wrap, w.to_bits(), h.to_bits()).hash(&mut hasher);
        let key = hasher.finish();
        if let Some(found) = self.layouts.get_mut(&key) {
            found.used = self.frame;
            return Some(found.layout.clone());
        }
        let format = self.format(font, align, wrap)?;
        let units: Vec<u16> = text.encode_utf16().collect();
        let layout = unsafe { self.write.CreateTextLayout(&units, &format, w, h) }.ok()?;
        self.layouts.insert(key, Layout { layout: layout.clone(), used: self.frame });
        Some(layout)
    }

    /// One line of text, in the middle of the height, with dots at the end if it is too long.
    pub fn text(&mut self, text: &str, area: Rect, font: Font, align: Align, color: Color) {
        if text.is_empty() || area.w <= 0.0 || !self.sees(&area) {
            return;
        }
        // Sharp letters need whole pixels.
        let origin = Vector2 { X: self.snap(area.x), Y: self.snap(area.y) };
        let (w, h) = (self.snap(area.w), self.snap(area.h));
        if let Some(layout) = self.layout(text, font, align, false, w, h) {
            let options = D2D1_DRAW_TEXT_OPTIONS_CLIP;
            unsafe { self.target.DrawTextLayout(origin, &layout, self.ink(color), options) };
        }
    }

    /// Text over several lines.
    pub fn paragraph(&mut self, text: &str, area: Rect, font: Font, color: Color) {
        let origin = Vector2 { X: self.snap(area.x), Y: self.snap(area.y) };
        if let Some(layout) = self.layout(text, font, Align::Left, true, area.w, 10_000.0) {
            unsafe { self.target.DrawTextLayout(origin, &layout, self.ink(color), D2D1_DRAW_TEXT_OPTIONS_NONE) };
        }
    }

    pub fn height(&mut self, text: &str, font: Font, width: f32) -> f32 {
        let layout = self.layout(text, font, Align::Left, true, width, 10_000.0);
        let mut size = DWRITE_TEXT_METRICS::default();
        layout.map_or(0.0, |layout| match unsafe { layout.GetMetrics(&mut size) } {
            Ok(()) => size.height.ceil(),
            Err(_) => 0.0,
        })
    }

    pub fn width(&mut self, text: &str, font: Font) -> f32 {
        let layout = self.layout(text, font, Align::Left, false, 10_000.0, 100.0);
        let mut size = DWRITE_TEXT_METRICS::default();
        layout.map_or(0.0, |layout| match unsafe { layout.GetMetrics(&mut size) } {
            Ok(()) => size.widthIncludingTrailingWhitespace.ceil(),
            Err(_) => 0.0,
        })
    }

    pub fn picture(&mut self, picture: &Arc<Picture>, area: Rect, opacity: f32) {
        if !self.sees(&area) {
            return;
        }
        let key = Arc::as_ptr(picture) as usize;
        if !self.pictures.contains_key(&key) {
            let format =
                D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED };
            let properties = D2D1_BITMAP_PROPERTIES { pixelFormat: format, dpiX: 96.0, dpiY: 96.0 };
            let size = D2D_SIZE_U { width: picture.width, height: picture.height };
            let pixels = Some(picture.pixels.as_ptr().cast());
            let bitmap = unsafe { self.target.CreateBitmap(size, pixels, picture.width * 4, &properties) };
            let Ok(bitmap) = bitmap else { return };
            // Holding on to the picture keeps its address from being used for another one.
            self.pictures.insert(key, (picture.clone(), bitmap));
        }
        let place = rect(self.snap(area.x), self.snap(area.y), area.w, area.h).d2d();
        let how = D2D1_BITMAP_INTERPOLATION_MODE_LINEAR;
        unsafe { self.target.DrawBitmap(&self.pictures[&key].1, Some(&place), opacity, how, None) };
    }
}

impl Drop for Painter {
    fn drop(&mut self) {
        self.release();
        let _ = unsafe { DeleteDC(self.memory) };
    }
}

fn color(color: Color) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: color.r, g: color.g, b: color.b, a: color.a }
}
