//! The window: starting, messages and the native fields for text.

mod app;
mod dialogs;
mod draw;
mod grid;
mod menus;
mod options;
mod parts;
mod performance;
mod theme;
mod tray;

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use task_manager::settings::{Page, Settings};
use task_manager::sys::collector::{Collector, Focus, Want};
use task_manager::sys::{self, actions};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Controls::{EM_SETSEL, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use app::{App, Focused, Later};
use dialogs::Dialog;
use draw::Painter;
use parts::{Act, Command, Pointer};
use theme::Theme;

const CLASS: PCWSTR = w!("TaskManagerInRust");
const TITLE: PCWSTR = w!("Task Manager");
/// The collector has something.
const NEWS: u32 = WM_APP + 1;
/// Another start of the program: come to the front.
const COME: u32 = WM_APP + 2;
/// Something happened to the icon in the notification area.
pub const TRAY: u32 = WM_APP + 3;
/// A program with administrator rights takes over.
const LEAVE: u32 = WM_APP + 4;

pub const MOVE: usize = 1;
pub const REST: usize = 2;
pub const SAVE: usize = 3;

/// The smallest window, with all pages and with apps only.
const LEAST: (f32, f32) = (690.0, 420.0);
const LEAST_FEWER: (f32, f32) = (300.0, 220.0);

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static EDITS: RefCell<Edits> = RefCell::new(Edits::default());
    /// Colors of the fields for text: letters, ground, and a brush for it.
    static INK: Cell<(COLORREF, COLORREF, HBRUSH)> = const { Cell::new((COLORREF(0), COLORREF(0), HBRUSH(std::ptr::null_mut()))) };
    static SEARCHING: Cell<bool> = const { Cell::new(false) };
    static TASKBAR: Cell<u32> = const { Cell::new(0) };
}

#[derive(Default)]
struct Edits {
    search: HWND,
    fields: Vec<HWND>,
    font: HFONT,
}

/// What the program was started with.
#[derive(Default)]
struct Start {
    page: Option<Page>,
    select: Option<u32>,
    replace: bool,
    /// Where to write how long the start took, for the benchmark.
    times: Option<PathBuf>,
    /// Where to write what each part of the program costs, also for the benchmark.
    costs: Option<PathBuf>,
}

impl Start {
    fn read() -> Self {
        let mut start = Self::default();
        let mut arguments = std::env::args_os().skip(1);
        while let Some(argument) = arguments.next() {
            let mut next = || arguments.next().unwrap_or_default();
            match argument.to_string_lossy().as_ref() {
                "--page" => start.page = Page::named(&next().to_string_lossy()),
                "--select" => start.select = next().to_string_lossy().parse().ok(),
                "--replace" => start.replace = true,
                "--startup-times" => start.times = Some(next().into()),
                "--costs" => start.costs = Some(next().into()),
                // Windows opens the original with this from its own settings.
                text if text.eq_ignore_ascii_case("/startup") => start.page = Some(Page::Startup),
                _ => {}
            }
        }
        start
    }
}

fn settings_file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("TaskManager").join("settings.ini"))
}

/// Milliseconds since this process was created.
fn age() -> f64 {
    let (mut created, mut other) = (FILETIME::default(), [FILETIME::default(); 3]);
    let [a, b, c] = &mut other;
    if unsafe { GetProcessTimes(GetCurrentProcess(), &mut created, a, b, c) }.is_err() {
        return 0.0;
    }
    let created = u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime);
    sys::file_time().saturating_sub(created) as f64 / 10_000.0
}

pub fn run() -> windows::core::Result<()> {
    let mut steps = vec![("program", age())];
    let start = Start::read();
    if start.costs.is_some() {
        sys::costs::start();
    }
    let mutex = unsafe { CreateMutexW(None, false, w!(r"Local\TaskManagerInRust")) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS && !start.replace && call_other(start.page) {
        return Ok(());
    }
    // Like the original: it has to answer when something else takes all processors.
    let _ = unsafe { SetPriorityClass(GetCurrentProcess(), HIGH_PRIORITY_CLASS) };

    let mut settings: Settings = settings_file()
        .and_then(|file| std::fs::read_to_string(file).ok())
        .map(|text| Settings::read(&text))
        .unwrap_or_default();
    if start.page.is_some() {
        settings.first_page.clone_from(&start.page);
        settings.fewer = false;
    }
    let first_page = start.page.is_some().then(|| {
        let saved = settings_file().and_then(|file| std::fs::read_to_string(file).ok());
        saved.and_then(|text| Settings::read(&text).first_page)
    });

    // Looks at the processes while the window is still being made.
    let window_slot = std::sync::Arc::new(std::sync::atomic::AtomicIsize::new(0));
    let slot = window_slot.clone();
    let wake = move || {
        let window = slot.load(std::sync::atomic::Ordering::Acquire);
        if window != 0 {
            let _ = unsafe { PostMessageW(Some(HWND(window as _)), NEWS, WPARAM(0), LPARAM(0)) };
        }
    };
    let scale = unsafe { GetDpiForSystem() } as f32 / 96.0;
    let want = Want {
        page: settings.first_page.unwrap_or(settings.page),
        visible: true,
        fewer: settings.fewer,
        interval: settings.speed.interval(),
        focus: Focus::Other,
        ..Default::default()
    };
    let collector = Collector::start(want, (16.0 * scale).round() as u32, wake);
    let elevated = sys::elevated() || cfg!(feature = "demo") && std::env::var_os("DEMO_ADMIN").is_some();
    let mut app = App::new(settings, collector, elevated);
    if let Some(first) = first_page {
        // The page from the command line is for this time only.
        app.settings.first_page = first;
    }

    let instance: HINSTANCE = unsafe { GetModuleHandleW(None) }?.into();
    let icon = |size: SYSTEM_METRICS_INDEX| unsafe {
        let size = GetSystemMetrics(size);
        let icon = LoadImageW(Some(instance), PCWSTR(1 as _), IMAGE_ICON, size, size, LR_SHARED);
        HICON(icon.map_or(std::ptr::null_mut(), |icon| icon.0))
    };
    let class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: CS_DBLCLKS,
        lpfnWndProc: Some(procedure),
        hInstance: instance,
        hIcon: icon(SM_CXICON),
        hIconSm: icon(SM_CXSMICON),
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }?,
        lpszClassName: CLASS,
        ..Default::default()
    };
    unsafe { RegisterClassExW(&class) };
    theme::menus(app.theme.dark);

    let fewer = app.settings.fewer;
    let place = if fewer { app.settings.small_window } else { app.settings.window };
    let place = place.filter(|&place| on_screen(place));
    let size = if fewer { (380.0, 340.0) } else { (1000.0, 690.0) };
    // Not larger than a small screen.
    let mut screen = RECT { left: 0, top: 0, right: i32::MAX, bottom: i32::MAX };
    let _ = unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&raw mut screen).cast()), Default::default()) };
    let width = ((size.0 * scale) as i32).min(screen.right - screen.left);
    let height = ((size.1 * scale) as i32).min(screen.bottom - screen.top);
    let [x, y, width, height] = place.unwrap_or([CW_USEDEFAULT, CW_USEDEFAULT, width, height]);
    let style = if app.settings.topmost { WS_EX_TOPMOST } else { WINDOW_EX_STYLE(0) };
    let kind = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
    let window =
        unsafe { CreateWindowExW(style, CLASS, TITLE, kind, x, y, width, height, None, None, Some(instance), None) }?;
    unsafe {
        // Programs without administrator rights may ask one that has them to come to the front, and nothing else.
        let _ = ChangeWindowMessageFilterEx(window, COME, MSGFLT_ALLOW, None);
        let taskbar = RegisterWindowMessageW(w!("TaskbarCreated"));
        let _ = ChangeWindowMessageFilterEx(window, taskbar, MSGFLT_ALLOW, None);
        TASKBAR.set(taskbar);
    }
    steps.push(("window", age()));
    app.window = window;
    app.theme.title_bar(window);
    let scale = unsafe { GetDpiForWindow(window) } as f32 / 96.0;
    app.painter = Some(Painter::new(scale)?);
    steps.push(("drawing", age()));
    ink(&app.theme);
    make_search(window, scale);
    window_slot.store(window.0 as isize, std::sync::atomic::Ordering::Release);

    // The processes are not there yet, so there is time for this.
    let page = app.page;
    app.open_first(page);
    app.rehearse();
    steps.push(("rehearsal", age()));

    if let Some(pid) = start.select {
        app.goal = Some((app.page, pid, Instant::now()));
    }
    // A list that is there from the beginning looks better than one that jumps in. But nobody waits long for it.
    let since = Instant::now();
    while since.elapsed() < Duration::from_millis(60) && !app.receive() {
        std::thread::sleep(Duration::from_millis(2));
    }
    steps.push(("list", age()));
    if app.data.procs.len() > 1 {
        app.first_list = Some(Instant::now());
    }
    let maximized = app.settings.maximized && !fewer;
    APP.set(Some(app));
    unsafe {
        let _ = ShowWindow(window, if maximized { SW_SHOWMAXIMIZED } else { SW_SHOWNORMAL });
        let _ = UpdateWindow(window);
        let _ = SetForegroundWindow(window);
    }
    let shown = age();
    with(|app| app.show_tray());
    if let Some(file) = start.times {
        report(window, file, shown, &steps);
    }

    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.as_bool() {
        if !for_field(&message) {
            unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    drop(APP.take());
    drop(mutex);
    if let Some(file) = start.costs {
        let _ = std::fs::write(file, sys::costs::report());
    }
    // Everything is saved and closed. This does not wait for a drive or a DNS server that does not answer.
    let _ = unsafe { TerminateProcess(GetCurrentProcess(), 0) };
    Ok(())
}

/// Writes how long the start took, as soon as the list is filled and drawn.
fn report(window: HWND, file: PathBuf, shown: f64, steps: &[(&str, f64)]) {
    let mut message = MSG::default();
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        let ready = with(|app| app.first_list.is_some()).unwrap_or(false);
        if ready {
            let _ = unsafe { UpdateWindow(window) };
            break;
        }
        unsafe {
            if GetMessageW(&mut message, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    let steps: String = steps.iter().map(|(name, at)| format!("step_{name}={at:.1}\r\n")).collect();
    let _ = std::fs::write(file, format!("{steps}window_ms={shown:.1}\r\nlist_ms={:.1}\r\n", age()));
}

/// Shows the window that is there already. Answers `false` if there is none.
fn call_other(page: Option<Page>) -> bool {
    for _ in 0..50 {
        if let Ok(other) = unsafe { FindWindowW(CLASS, PCWSTR::null()) } {
            let number = page.and_then(|page| Page::TABS.iter().position(|&tab| tab == page)).map_or(0, |i| i + 1);
            unsafe {
                let mut pid = 0;
                GetWindowThreadProcessId(other, Some(&mut pid));
                let _ = AllowSetForegroundWindow(pid);
                return PostMessageW(Some(other), COME, WPARAM(number), LPARAM(0)).is_ok();
            }
        }
        // It may have been started a moment ago.
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

/// Whether enough of a remembered window would be on a screen that is there now.
fn on_screen([x, y, width, _]: [i32; 4]) -> bool {
    let title = RECT { left: x + 40, top: y + 4, right: x + width - 40, bottom: y + 30 };
    !unsafe { MonitorFromRect(&title, MONITOR_DEFAULTTONULL) }.is_invalid()
}

/// Ends the program from another thread, when one with more rights has started.
pub fn close_from_elsewhere(window: isize) {
    let _ = unsafe { PostMessageW(Some(HWND(window as _)), LEAVE, WPARAM(0), LPARAM(0)) };
}

/// Works with the app, if nothing else does right now, and then does what had to wait.
fn with<T>(work: impl FnOnce(&mut App) -> T) -> Option<T> {
    let answer = APP.with(|app| app.try_borrow_mut().ok()?.as_mut().map(work));
    if answer.is_some() {
        settle();
    }
    answer
}

fn settle() {
    loop {
        let next = APP.with(|app| {
            let mut app = app.try_borrow_mut().ok()?;
            let app = app.as_mut()?;
            (!app.later.is_empty()).then(|| (app.window, app.later.remove(0)))
        });
        let Some((window, later)) = next else { return };
        unsafe {
            match later {
                Later::Menu(entries, at, right) => {
                    let command = menus::show(window, &entries, at, right);
                    APP.with(|app| {
                        if let Some(app) = app.borrow_mut().as_mut() {
                            app.hover = None;
                            if let Some(command) = command {
                                app.run(command);
                            }
                            app.repaint();
                        }
                    });
                }
                Later::Show(how) => {
                    let _ = ShowWindow(window, how);
                    if how == SW_SHOWNORMAL {
                        if IsIconic(window).as_bool() {
                            let _ = ShowWindow(window, SW_RESTORE);
                        }
                        let _ = SetForegroundWindow(window);
                    }
                }
                Later::Place([x, y, width, height]) => {
                    let _ = SetWindowPos(window, None, x, y, width, height, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                Later::Topmost(on) => {
                    let after = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
                    let _ = SetWindowPos(window, Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
                Later::Focus(focused) => focus(window, focused),
                Later::Properties(path) => {
                    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                    if let Err(error) = actions::properties(&path) {
                        APP.with(|app| {
                            if let Some(app) = app.borrow_mut().as_mut() {
                                app.say("The properties could not be shown", &error.message());
                            }
                        });
                    }
                }
                Later::Browse => browse(window),
                Later::Close => {
                    let _ = DestroyWindow(window);
                }
            }
        }
    }
}

// ---- Fields for text: the native ones, for input methods, the clipboard menu and everything else people expect ----

fn make_edit(window: HWND, scale: f32, more: i32) -> HWND {
    let kind = WS_CHILD | WINDOW_STYLE((ES_AUTOHSCROLL | more) as u32);
    let edit = unsafe {
        let instance = GetModuleHandleW(None).map(HINSTANCE::from).ok();
        CreateWindowExW(WINDOW_EX_STYLE(0), w!("EDIT"), None, kind, 0, 0, 10, 10, Some(window), None, instance, None)
    };
    let edit = edit.unwrap_or_default();
    set_font(edit, scale);
    edit
}

fn set_font(edit: HWND, scale: f32) {
    let font = EDITS.with(|edits| {
        let mut edits = edits.borrow_mut();
        if edits.font.is_invalid() {
            let height = -(12.0 * scale).round() as i32;
            edits.font = unsafe {
                CreateFontW(
                    height,
                    0,
                    0,
                    0,
                    FW_NORMAL.0 as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY,
                    0,
                    w!("Segoe UI"),
                )
            };
        }
        edits.font
    });
    unsafe { SendMessageW(edit, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1))) };
}

fn make_search(window: HWND, scale: f32) {
    let edit = make_edit(window, scale, 0);
    EDITS.with(|edits| edits.borrow_mut().search = edit);
}

fn make_fields(window: HWND, scale: f32, dialog: &Dialog) {
    let secret = matches!(dialog, Dialog::Connect { .. });
    let fields = (0..dialog.fields()).map(|_| make_edit(window, scale, if secret { ES_PASSWORD } else { 0 })).collect();
    let old = EDITS.with(|edits| std::mem::replace(&mut edits.borrow_mut().fields, fields));
    destroy(old);
}

fn drop_fields() {
    destroy(EDITS.with(|edits| std::mem::take(&mut edits.borrow_mut().fields)));
}

fn destroy(edits: Vec<HWND>) {
    for edit in edits {
        let _ = unsafe { DestroyWindow(edit) };
    }
}

fn text_of(edit: HWND) -> String {
    let mut text = vec![0u16; unsafe { GetWindowTextLengthW(edit) } as usize + 1];
    let length = unsafe { GetWindowTextW(edit, &mut text) } as usize;
    String::from_utf16_lossy(&text[..length])
}

fn field_texts() -> Vec<String> {
    EDITS.with(|edits| edits.borrow().fields.clone()).into_iter().map(text_of).collect()
}

fn clear_search() {
    let search = EDITS.with(|edits| edits.borrow().search);
    let _ = unsafe { SetWindowTextW(search, PCWSTR::null()) };
}

fn searching() -> bool {
    SEARCHING.get()
}

fn focus(window: HWND, focused: Focused) {
    let (search, fields) = EDITS.with(|edits| (edits.borrow().search, edits.borrow().fields.clone()));
    let to = match focused {
        Focused::Window => window,
        Focused::Search => {
            SEARCHING.set(true);
            unsafe {
                let _ = ShowWindow(search, SW_SHOW);
                SendMessageW(search, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
            }
            search
        }
        Focused::Field(i) => match fields.get(i) {
            Some(&field) => field,
            None => window,
        },
    };
    let _ = unsafe { SetFocus(Some(to)) };
}

/// Puts the fields where they were drawn.
fn place_edits() {
    let state = APP.with(|app| {
        let app = app.try_borrow().ok()?;
        let app = app.as_ref()?;
        let shown = app.dialog.is_none() && !app.settings.fewer;
        let shown = shown && (searching() || !app.options.search.is_empty()) && app.search_field.w > 0.0;
        Some((app.scale(), app.search_field, shown, app.fields.clone()))
    });
    let Some((scale, search_field, shown, places)) = state else { return };
    let (search, fields) = EDITS.with(|edits| (edits.borrow().search, edits.borrow().fields.clone()));
    let place = |edit: HWND, area: draw::Rect| unsafe {
        let pixels = |value: f32| (value * scale).round() as i32;
        let (x, y, w, h) = (pixels(area.x), pixels(area.y), pixels(area.w), pixels(area.h));
        let mut now = RECT::default();
        let _ = GetWindowRect(edit, &mut now);
        let mut corner = POINT { x: now.left, y: now.top };
        let _ = ScreenToClient(GetParent(edit).unwrap_or_default(), &mut corner);
        if (corner.x, corner.y, now.right - now.left, now.bottom - now.top) != (x, y, w, h) {
            let _ = SetWindowPos(edit, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        if !IsWindowVisible(edit).as_bool() {
            let _ = ShowWindow(edit, SW_SHOWNA);
        }
    };
    if shown {
        place(search, search_field);
    } else if unsafe { IsWindowVisible(search) }.as_bool() {
        let _ = unsafe { ShowWindow(search, SW_HIDE) };
    }
    for (&field, (area, _)) in fields.iter().zip(places) {
        place(field, area);
    }
}

fn which(edit: HWND) -> Focused {
    EDITS.with(|edits| {
        let Ok(edits) = edits.try_borrow() else { return Focused::Window };
        if edit == edits.search {
            return Focused::Search;
        }
        edits.fields.iter().position(|&field| field == edit).map_or(Focused::Window, Focused::Field)
    })
}

/// Keys that mean something for the whole window while somebody types in a field.
fn for_field(message: &MSG) -> bool {
    if message.message != WM_KEYDOWN {
        return false;
    }
    let from = which(message.hwnd);
    if from == Focused::Window {
        return false;
    }
    let key = VIRTUAL_KEY(message.wParam.0 as u16);
    let (control, _) = app::keys();
    let ours = matches!(key, VK_ESCAPE | VK_RETURN | VK_TAB | VK_F5)
        || from == Focused::Search && key == VK_DOWN
        || control && matches!(key.0, 0x31..=0x39 | 0x46 | 0x4e);
    ours && with(|app| app.key(key, from)).unwrap_or(false)
}

fn browse(window: HWND) {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
    use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let Ok(dialog) = CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) else {
            return;
        };
        if dialog.Show(Some(window)).is_err() {
            return;
        }
        let Ok(path) = dialog.GetResult().and_then(|item| item.GetDisplayName(SIGDN_FILESYSPATH)) else { return };
        let text = format!("\"{}\"", path.to_string().unwrap_or_default());
        CoTaskMemFree(Some(path.0.cast()));
        if let Some(&field) = EDITS.with(|edits| edits.borrow().fields.clone()).first() {
            let _ = SetWindowTextW(field, &windows::core::HSTRING::from(text));
            let _ = SetFocus(Some(field));
        }
    }
}

fn set_clipboard(window: HWND, text: &str) -> bool {
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        // Another program may have it open for a moment.
        if !(0..5).any(|i| {
            if i > 0 {
                std::thread::sleep(Duration::from_millis(10));
            }
            OpenClipboard(Some(window)).is_ok()
        }) {
            return false;
        }
        let done = (|| {
            EmptyClipboard()?;
            let memory = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2)?;
            let to = GlobalLock(memory).cast::<u16>();
            if to.is_null() {
                return Err(windows::core::Error::from_thread());
            }
            std::ptr::copy_nonoverlapping(units.as_ptr(), to, units.len());
            let _ = GlobalUnlock(memory);
            SetClipboardData(CF_UNICODETEXT.0.into(), Some(HANDLE(memory.0)))
        })();
        let _ = CloseClipboard();
        done.is_ok()
    }
}

fn ink(theme: &Theme) {
    let old = INK.get().2;
    let ground = theme.field.gdi();
    INK.set((theme.text.gdi(), ground, unsafe { CreateSolidBrush(ground) }));
    if !old.is_invalid() {
        let _ = unsafe { DeleteObject(old.into()) };
    }
}

// ---- The window as a whole ----

impl App {
    /// The first page, before there is anything to see.
    fn open_first(&mut self, page: Page) {
        let fewer = self.settings.fewer;
        self.open(page);
        if fewer {
            self.settings.fewer = true;
            self.sync();
        }
    }

    /// Remembers where the window is, for the view that it shows now.
    fn keep_place(&mut self) {
        let mut place = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        if unsafe { GetWindowPlacement(self.window, &mut place) }.is_err() {
            return;
        }
        let area = place.rcNormalPosition;
        // It is measured from the corner of the screen without the taskbar.
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = unsafe { GetMonitorInfoW(MonitorFromWindow(self.window, MONITOR_DEFAULTTONEAREST), &mut info) };
        let (dx, dy) = (info.rcWork.left - info.rcMonitor.left, info.rcWork.top - info.rcMonitor.top);
        let place_now = [area.left + dx, area.top + dy, area.right - area.left, area.bottom - area.top];
        if self.shown_fewer {
            self.settings.small_window = Some(place_now);
        } else {
            self.settings.window = Some(place_now);
            self.settings.maximized = unsafe { IsZoomed(self.window) }.as_bool()
                || place.flags.contains(WPF_RESTORETOMAXIMIZED) && self.minimized;
        }
    }

    /// Between "Fewer details" and "More details". Each has its own size.
    pub fn resize_for_view(&mut self) {
        let fewer = self.settings.fewer;
        self.keep_place();
        self.shown_fewer = fewer;
        let scale = self.scale();
        let mut now = RECT::default();
        let _ = unsafe { GetWindowRect(self.window, &mut now) };
        let known = if fewer { self.settings.small_window } else { self.settings.window };
        let size = if fewer { (380.0, 340.0) } else { (1000.0, 690.0) };
        let (width, height) = known.map_or(((size.0 * scale) as i32, (size.1 * scale) as i32), |[_, _, w, h]| (w, h));
        // The corner stays where it is.
        if unsafe { IsZoomed(self.window) }.as_bool() {
            self.later.push(Later::Show(SW_RESTORE));
        }
        self.later.push(Later::Place([now.left, now.top, width, height]));
        self.focus = Act::List;
        self.hover = None;
    }

    pub fn save(&mut self) {
        self.keep_place();
        for (page, table) in &self.tables {
            self.settings.columns.insert(page.id().into(), table.look.write(table.columns));
        }
        let Some(file) = settings_file() else { return };
        let _ = file.parent().map(std::fs::create_dir_all);
        // First beside it, so that a full disk does not leave half a file.
        let new = file.with_extension("new");
        if std::fs::write(&new, self.settings.write()).is_ok() {
            let _ = std::fs::rename(&new, &file);
        }
    }

    fn new_theme(&mut self) {
        let theme = Theme::now();
        self.animations = theme::animations();
        if theme != self.theme {
            self.theme = theme;
            theme.title_bar(self.window);
            theme::menus(theme.dark);
            ink(&theme);
            self.repaint();
        }
    }
}

fn low(value: isize) -> i32 {
    i32::from(value as u16 as i16)
}
fn high(value: isize) -> i32 {
    i32::from((value >> 16) as u16 as i16)
}

extern "system" fn procedure(window: HWND, message: u32, wide: WPARAM, long: LPARAM) -> LRESULT {
    let done = LRESULT(0);
    let point = || (low(long.0), high(long.0));
    match message {
        WM_PAINT => {
            if with(App::paint).is_some() {
                place_edits();
                return done;
            }
        }
        WM_ERASEBKGND => return LRESULT(1),
        NEWS => {
            with(|app| {
                let filled = sys::costs::part("lists", || app.receive());
                if filled && app.first_list.is_none() && app.data.procs.len() > 1 {
                    app.first_list = Some(Instant::now());
                }
                sys::costs::part("tray icon", || app.update_tray());
                app.track();
            });
            return done;
        }
        COME => {
            with(|app| {
                if let Some(&page) = wide.0.checked_sub(1).and_then(|i| Page::TABS.get(i)) {
                    app.open(page);
                }
                app.run(Command::Show);
            });
            return done;
        }
        LEAVE => {
            with(|app| app.later.push(Later::Close));
            return done;
        }
        TRAY => {
            match long.0 as u32 {
                WM_LBUTTONDBLCLK | WM_LBUTTONUP => drop(with(|app| app.run(Command::Show))),
                WM_RBUTTONUP => {
                    // Without this, the menu would not close when somebody clicks beside it.
                    let _ = unsafe { SetForegroundWindow(window) };
                    with(App::tray_menu);
                }
                _ => {}
            }
            return done;
        }
        _ if message != 0 && message == TASKBAR.get() => {
            with(App::show_tray);
            return done;
        }
        WM_TIMER => {
            match wide.0 {
                MOVE => drop(with(App::step)),
                REST => drop(with(App::rest)),
                SAVE => {
                    let _ = unsafe { KillTimer(Some(window), SAVE) };
                    with(App::save);
                }
                _ => {}
            }
            return done;
        }
        WM_MOUSEMOVE => {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: window,
                dwHoverTime: 0,
            };
            let _ = unsafe { TrackMouseEvent(&mut track) };
            let (x, y) = point();
            with(|app| {
                let (x, y) = app.point(x, y);
                app.mouse_move(x, y);
            });
            return done;
        }
        WM_MOUSELEAVE => {
            with(App::mouse_leave);
            return done;
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            unsafe { SetCapture(window) };
            let (x, y) = point();
            with(|app| {
                let (x, y) = app.point(x, y);
                app.mouse_down(x, y, message == WM_LBUTTONDBLCLK);
            });
            return done;
        }
        WM_LBUTTONUP => {
            // Letting go of the mouse tells the window so at once, which would forget what was pressed.
            let press = with(|app| app.press.take()).flatten();
            let _ = unsafe { ReleaseCapture() };
            let (x, y) = point();
            with(|app| {
                let (x, y) = app.point(x, y);
                app.mouse_up(x, y, press);
            });
            return done;
        }
        WM_CAPTURECHANGED => {
            with(|app| {
                if app.press.take().is_some() {
                    if let Some(table) = app.table() {
                        table.drag = None;
                    }
                    app.repaint();
                }
            });
            return done;
        }
        WM_RBUTTONUP => {
            let (x, y) = point();
            with(|app| {
                let (x, y) = app.point(x, y);
                app.right_up(x, y);
            });
            return done;
        }
        // The key for menus, or Shift+F10.
        WM_CONTEXTMENU if long.0 == -1 => {
            with(App::key_menu);
            return done;
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let notches = high(wide.0 as isize) as f32 / WHEEL_DELTA as f32;
            let across = message == WM_MOUSEHWHEEL;
            let shift = app::keys().1;
            with(|app| app.wheel(if across { -notches } else { notches }, across || shift));
            return done;
        }
        WM_KEYDOWN => {
            if with(|app| app.key(VIRTUAL_KEY(wide.0 as u16), Focused::Window)) == Some(true) {
                return done;
            }
        }
        WM_CHAR => {
            if let Some(letter) = char::from_u32(wide.0 as u32) {
                with(|app| app.typed(letter));
            }
            return done;
        }
        WM_SYSCHAR => {
            let letter = (wide.0 as u8).to_ascii_uppercase();
            if with(|app| app.alt(letter)) == Some(true) {
                return done;
            }
        }
        WM_COMMAND if long.0 != 0 => {
            let edit = HWND(long.0 as _);
            if which(edit) == Focused::Search {
                match (wide.0 >> 16) as u32 {
                    EN_CHANGE => {
                        let text = text_of(edit);
                        with(|app| app.set_search(&text));
                    }
                    EN_KILLFOCUS => {
                        SEARCHING.set(false);
                        with(|app| app.repaint());
                    }
                    EN_SETFOCUS => {
                        SEARCHING.set(true);
                        with(|app| app.repaint());
                    }
                    _ => {}
                }
            } else if (wide.0 >> 16) as u32 == EN_SETFOCUS {
                if let Focused::Field(i) = which(edit) {
                    with(|app| {
                        app.focus = Act::Field(i);
                        app.repaint();
                    });
                }
            }
            return done;
        }
        WM_CTLCOLOREDIT => {
            let (text, ground, brush) = INK.get();
            let on = HDC(wide.0 as _);
            unsafe {
                SetTextColor(on, text);
                SetBkColor(on, ground);
            }
            return LRESULT(brush.0 as isize);
        }
        WM_SETCURSOR if low(long.0) as u32 == HTCLIENT => {
            let pointer = APP.with(|app| {
                let app = app.try_borrow().ok()?;
                let app = app.as_ref()?;
                let act = app.press.as_ref().or(app.hover.as_ref())?;
                app.areas.iter().rev().find(|area| area.act == *act).map(|area| area.pointer)
            });
            let shape = match pointer.unwrap_or_default() {
                Pointer::Arrow => IDC_ARROW,
                Pointer::Hand => IDC_HAND,
                Pointer::Resize => IDC_SIZEWE,
                Pointer::Text => IDC_IBEAM,
            };
            if wide.0 == window.0 as usize {
                if let Ok(cursor) = unsafe { LoadCursorW(None, shape) } {
                    unsafe { SetCursor(Some(cursor)) };
                    return LRESULT(1);
                }
            }
        }
        WM_SIZE => {
            let minimized = wide.0 as u32 == SIZE_MINIMIZED;
            with(|app| {
                if app.minimized != minimized {
                    app.minimized = minimized;
                    if minimized {
                        if let Some(painter) = &mut app.painter {
                            painter.rest();
                        }
                        if app.settings.hide_minimized && app.settings.tray {
                            app.later.push(Later::Show(SW_HIDE));
                        }
                    }
                    app.ask();
                }
                if !minimized {
                    app.fill();
                }
                app.repaint();
            });
            return done;
        }
        WM_GETMINMAXINFO => {
            let least = APP.with(|app| {
                let app = app.try_borrow().ok()?;
                let app = app.as_ref()?;
                let least = if app.settings.fewer { LEAST_FEWER } else { LEAST };
                Some((least.0 * app.scale(), least.1 * app.scale()))
            });
            if let Some((width, height)) = least {
                let info = unsafe { &mut *(long.0 as *mut MINMAXINFO) };
                info.ptMinTrackSize = POINT { x: width as i32, y: height as i32 };
                return done;
            }
        }
        WM_DPICHANGED => {
            let scale = (wide.0 & 0xffff) as f32 / 96.0;
            let area = unsafe { *(long.0 as *const RECT) };
            let edits = EDITS.with(|edits| {
                let mut edits = edits.borrow_mut();
                let _ = unsafe { DeleteObject(edits.font.into()) };
                edits.font = HFONT::default();
                edits.fields.iter().copied().chain([edits.search]).collect::<Vec<_>>()
            });
            for edit in edits {
                set_font(edit, scale);
            }
            with(|app| {
                if let Some(painter) = &mut app.painter {
                    painter.set_scale(scale);
                }
                app.later.push(Later::Place([area.left, area.top, area.right - area.left, area.bottom - area.top]));
                app.repaint();
            });
            return done;
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED => {
            with(App::new_theme);
        }
        WM_CLOSE => {
            with(App::save);
            let _ = unsafe { DestroyWindow(window) };
            return done;
        }
        // Windows shuts down or somebody signs off.
        WM_ENDSESSION if wide.0 != 0 => {
            with(App::save);
            return done;
        }
        WM_DESTROY => {
            APP.with(|app| {
                if let Some(app) = app.borrow_mut().as_mut() {
                    app.save();
                    app.remove_tray();
                    app.collector.stop();
                }
            });
            unsafe { PostQuitMessage(0) };
            return done;
        }
        _ => {}
    }
    unsafe { DefWindowProcW(window, message, wide, long) }
}

impl App {
    fn tray_menu(&mut self) {
        let entries = menus::tray_entries(&self.settings);
        let mut at = POINT::default();
        let _ = unsafe { GetCursorPos(&mut at) };
        self.later.push(Later::Menu(entries, (at.x, at.y), false));
    }

    /// Opens the menu of the row that the keyboard is at.
    fn key_menu(&mut self) {
        if self.dialog.is_some() {
            return;
        }
        if self.page == Page::Performance && !self.settings.fewer {
            self.mouse = (240.0, 80.0);
            return self.performance_menu();
        }
        let Some(table) = self.table() else { return };
        let row =
            table.chosen().next().is_some().then(|| table.list.focus.and_then(|key| table.list.place(key))).flatten();
        let Some(row) = row else { return };
        let y = table.view.y + (row as f32 + 1.0) * grid::ROW - table.list.scroll;
        let at = (table.view.x + 60.0, y.clamp(table.view.y, table.view.bottom()));
        self.row_menu(None, Some(at));
    }
}
