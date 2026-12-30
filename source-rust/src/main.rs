//! PC Stats: shows what the hardware in this PC is doing.
#![windows_subsystem = "windows"]

#[macro_use]
mod sensors;
mod apps;
#[cfg(feature = "demo")]
mod demo;
mod gfx;
mod net;
mod specs;
mod view;
mod worker;

use sensors::wide;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use view::{Then, View};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Diagnostics::Debug::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Compared with rust-version.txt on the download page.
const VERSION: u32 = 5;
const DOWNLOAD: &str = "PCStats-Rust.exe";

const READINGS: u32 = WM_APP + 1;
const APPS: u32 = WM_APP + 2;
const NEWER: u32 = WM_APP + 3;
const PILL: u32 = WM_APP + 4;
const SPECS: u32 = WM_APP + 5;
const CHECKED: u32 = WM_APP + 6;
const FRAMES: usize = 1;
const APP_TIMER: usize = 2;
const COPY_TIMER: usize = 3;

pub fn log(place: &str, text: &str) {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    if COUNT.fetch_add(1, Relaxed) >= 200 { return } // keeps the file small if something repeats
    use std::io::Write;
    let mut t: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
    let Some(path) = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.join("PCStats-log.txt"))) else { return };
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{}-{:02}-{:02} {:02}:{:02}:{:02} rust {VERSION} [{place}] {text}\r", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
    }
}

// Without this, Windows closes a broken app without saying anything.
fn fail(text: &str) -> ! {
    log("stopped", text);
    unsafe {
        MessageBoxW(null_mut(), wide(&format!("PC Stats ran into a problem and has to close.\n\n{text}\n\nYou can get the latest version from github.com/BurBwastaken/pc-stats-downloads")).as_ptr(), wide("PC Stats").as_ptr(), MB_ICONERROR);
    }
    std::process::exit(1)
}

unsafe extern "system" fn crashed(info: *const EXCEPTION_POINTERS) -> i32 {
    let r = &*(*info).ExceptionRecord;
    let base = GetModuleHandleW(null()) as usize;
    fail(&format!("Error {:#x} at {:#x} (app at {base:#x})", r.ExceptionCode, r.ExceptionAddress as usize))
}

struct App {
    window: HWND, view: View, kit: gfx::Kit, icon: HICON, hand: HCURSOR, arrow: HCURSOR,
    picture: Option<(HDC, HBITMAP, i32, i32, *mut u32)>, size: (i32, i32), worker: Option<std::thread::JoinHandle<()>>,
    frames: u32, minimised: bool, tracking: bool, reading: bool,
}
static mut APP: *mut App = null_mut();

fn main() {
    std::panic::set_hook(Box::new(|p| log(std::thread::current().name().unwrap_or("background"), &p.to_string())));
    unsafe { SetUnhandledExceptionFilter(Some(crashed)) };
    #[cfg(feature = "demo")]
    if std::env::var("DUMP").is_ok() {
        let mut l = Vec::new();
        sensors::nvidia::find(&mut l);
        let mut o = String::new();
        for d in &mut l { d.update(); let h = d.hw(); o += &format!("# {}\n", h.name); for s in &h.sensors { o += &format!("{:?}|{}|{}\n", s.kind, s.name, s.value.map_or("none".into(), |v| format!("{v:.2}"))) } }
        let _ = std::fs::write(format!("rs-{}", std::env::var("NVLOG").unwrap()), o);
        return;
    }
    if let Err(e) = std::panic::catch_unwind(run) {
        fail(e.downcast_ref::<String>().map(String::as_str).or(e.downcast_ref::<&str>().copied()).unwrap_or("Unknown problem"))
    }
}

fn run() {
    unsafe {
        let module = GetModuleHandleW(null());
        let screen = GetDC(null_mut());
        let s = GetDeviceCaps(screen, LOGPIXELSX as i32) as f32 / 96.0;
        ReleaseDC(null_mut(), screen);
        let icon = |size: i32| LoadImageW(module, 1 as _, IMAGE_ICON, size, size, 0) as HICON;
        let class = wide("PCStatsWindow");
        let arrow = LoadCursorW(null_mut(), IDC_ARROW);
        let c = WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, style: 0, lpfnWndProc: Some(window), cbClsExtra: 0, cbWndExtra: 0, hInstance: module,
            hIcon: icon(GetSystemMetrics(SM_CXICON)), hCursor: null_mut(), hbrBackground: null_mut(), lpszMenuName: null(), lpszClassName: class.as_ptr(), hIconSm: icon(GetSystemMetrics(SM_CXSMICON)) };
        if RegisterClassExW(&c) == 0 { panic!("Could not make the window: {}", std::io::Error::last_os_error()) }
        let mut area: RECT = std::mem::zeroed();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut area as *mut RECT as _, 0);
        let (aw, ah) = (area.right - area.left, area.bottom - area.top);
        let (w, h) = (((860.0 * s) as i32).min(aw), ((780.0 * s) as i32).min(ah));
        let app = Box::new(App { window: null_mut(), view: View::new(s), kit: gfx::Kit::new(), icon: icon((32.0 * s) as i32), hand: LoadCursorW(null_mut(), IDC_HAND), arrow,
            picture: None, size: (0, 0), worker: None, frames: 0, minimised: false, tracking: false, reading: false });
        APP = Box::into_raw(app);
        let hwnd = CreateWindowExW(0, class.as_ptr(), wide("PC Stats").as_ptr(), WS_OVERLAPPEDWINDOW, area.left + (aw - w) / 2, area.top + (ah - h) / 2, w, h, null_mut(), null_mut(), module, null());
        if hwnd.is_null() { panic!("Could not open the window: {}", std::io::Error::last_os_error()) }

        // Asks Windows for a dark title bar. Windows 11 also takes the exact colours; older versions ignore what they don't know.
        let set = |what: u32, v: u32| DwmSetWindowAttribute(hwnd, what as _, &v as *const u32 as _, 4);
        if set(20, 1) != 0 { set(19, 1); }
        set(35, 0x170F0D);
        set(36, 0xFAF3F1);
        set(34, 0x3F2C26);

        let app = &mut *APP;
        app.window = hwnd;
        if !driver_installed() { app.view.reveal(0, false) }
        ShowWindow(hwnd, SW_SHOWNORMAL);
        UpdateWindow(hwnd);
        let target = hwnd as isize;
        app.worker = Some(worker::start(move |u| post(target, READINGS, 0, u)));
        check(target, false);
        in_background("tidy up", tidy_up);

        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 { DispatchMessageW(&m); }
        // Lets a reading that is under way finish, so no sensor is left half asked.
        if let Some(w) = app.worker.take() { worker::stop(w) }
        if let Some(exe) = NEXT.get() {
            // Opened the way a double-click does, so Windows can ask for admin rights if the new version needs them.
            let opened = ShellExecuteW(null_mut(), wide("open").as_ptr(), wide(&exe.display().to_string()).as_ptr(), null(), null(), SW_SHOWNORMAL) as usize;
            if opened <= 32 { log("update", &format!("could not open the new version ({opened})")) }
        }
    }
    std::process::exit(0)
}

/// Puts text on the clipboard. Another app can be holding it for a moment, so this tries a few times.
fn copy(window: HWND, text: &str) -> bool {
    use windows_sys::Win32::System::{DataExchange::*, Memory::*};
    let text = wide(text);
    unsafe {
        if !(0..5).any(|i| { if i > 0 { std::thread::sleep(std::time::Duration::from_millis(20)) } OpenClipboard(window) != 0 }) { return false }
        let mut done = false;
        let block = GlobalAlloc(GMEM_MOVEABLE, text.len() * 2);
        if !block.is_null() {
            let to = GlobalLock(block) as *mut u16;
            if !to.is_null() {
                std::ptr::copy_nonoverlapping(text.as_ptr(), to, text.len());
                GlobalUnlock(block);
                // From here Windows owns the text, unless it says no. 13 is plain text.
                done = EmptyClipboard() != 0 && !SetClipboardData(13, block as _).is_null();
            }
            if !done { GlobalFree(block); }
        }
        CloseClipboard();
        done
    }
}

fn in_background(name: &str, f: impl FnOnce() + Send + 'static) { let _ = std::thread::Builder::new().name(name.into()).stack_size(256 * 1024).spawn(f); }

/// Looks for a newer version. Finding one always shows the update button. `asked` also shows the answer when there is none.
fn check(window: isize, asked: bool) {
    in_background("update check", move || {
        let answer = net::get("rust-version.txt").and_then(|t| String::from_utf8_lossy(&t).trim().parse::<u32>().map_err(|_| "the version number made no sense".into()));
        if let Err(e) = &answer { log("update check", e) }
        match answer {
            Ok(v) if v > VERSION => post(window, NEWER, 0, ()),
            _ if !asked => {}
            Ok(_) => post(window, CHECKED, 0, format!("You have the latest version ({VERSION})")),
            Err(_) => post(window, CHECKED, 0, "Couldn't check. Try again".to_string()),
        }
    });
}

/// Hands something to the window from another thread.
fn post<T>(window: isize, message: u32, w: usize, what: T) {
    let p = Box::into_raw(Box::new(what));
    unsafe { if PostMessageW(window as _, message, w, p as _) == 0 { drop(Box::from_raw(p)) } }
}

fn driver_installed() -> bool {
    use windows_sys::Win32::System::Registry::*;
    let mut key = null_mut();
    unsafe {
        let ok = RegOpenKeyExW(HKEY_LOCAL_MACHINE, wide("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\PawnIO").as_ptr(), 0, KEY_READ | KEY_WOW64_64KEY, &mut key) == 0;
        if ok { RegCloseKey(key); }
        ok
    }
}

impl App {
    /// Draws whatever changed soon, together with anything else that changes until then.
    fn refresh(&mut self) {
        if self.minimised { return }
        if self.view.dirty() { unsafe { RedrawWindow(self.window, null(), null_mut(), RDW_INTERNALPAINT); } }
        self.keep_time();
    }
    fn keep_time(&mut self) {
        if self.view.running && self.frames == 0 && !self.minimised { self.frames = 15; unsafe { SetTimer(self.window, FRAMES, 15, None); } }
    }
    fn stop_time(&mut self) { if self.frames != 0 { self.frames = 0; unsafe { KillTimer(self.window, FRAMES); } } }

    fn picture(&mut self) -> gfx::Picture {
        let (w, h) = (self.size.0.max(1), self.size.1.max(1));
        if let Some(p) = &self.picture { if p.2 == w && p.3 == h { return gfx::Picture { dc: p.0 as _, pixels: p.4, w, h } } }
        self.drop_picture();
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER { biSize: 40, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..std::mem::zeroed() };
            let mut bits = null_mut();
            let b = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            SelectObject(dc, b);
            self.picture = Some((dc, b, w, h, bits as _));
            self.view.redraw();
            gfx::Picture { dc: dc as _, pixels: bits as _, w, h }
        }
    }
    fn drop_picture(&mut self) { if let Some((dc, b, ..)) = self.picture.take() { unsafe { DeleteDC(dc); DeleteObject(b); } } }

    fn paint(&mut self) {
        unsafe {
            let mut p: PAINTSTRUCT = std::mem::zeroed();
            let mut boxes = Vec::new();
            if !self.minimised {
                let to = self.picture();
                let dc = to.dc as HDC;
                let (icon, size) = (self.icon, (32.0 * self.view.s) as i32);
                boxes = self.view.paint(&self.kit, to,
                    |by, w, h| {
                        GdiFlush();
                        if by > 0 { BitBlt(dc, 0, 0, w, h - by, dc, 0, by, SRCCOPY); } else { BitBlt(dc, 0, -by, w, h + by, dc, 0, 0, SRCCOPY); }
                    },
                    |x, y| { DrawIconEx(dc, x, y, icon, size, size, 0, null_mut(), DI_NORMAL); });
            }
            let screen = BeginPaint(self.window, &mut p);
            if let Some((dc, ..)) = self.picture {
                let r = p.rcPaint;
                if r.right > r.left { BitBlt(screen, r.left, r.top, r.right - r.left, r.bottom - r.top, dc, r.left, r.top, SRCCOPY); }
                EndPaint(self.window, &p);
                let screen = GetDC(self.window);
                for b in boxes { BitBlt(screen, b.x as i32, b.y as i32, b.w.ceil() as i32, b.h.ceil() as i32, dc, b.x as i32, b.y as i32, SRCCOPY); }
                ReleaseDC(self.window, screen);
            } else { EndPaint(self.window, &p); }
        }
        self.keep_time();
    }

    fn act(&mut self, then: Then) {
        match then {
            Then::Nothing => {}
            Then::ReadApps => { unsafe { SetTimer(self.window, APP_TIMER, 1000, None); } self.read_apps() }
            Then::ReadSpecs => { let window = self.window as isize; in_background("specs", move || post(window, SPECS, 0, specs::read())) }
            Then::Copy(text) => {
                self.view.copied(Some(copy(self.window, &text)));
                unsafe { SetTimer(self.window, COPY_TIMER, 2000, None); }
            }
            Then::Check => check(self.window as isize, true),
            Then::Pill(0) => self.install_driver(),
            Then::Pill(_) => self.do_update(),
        }
    }

    fn read_apps(&mut self) {
        let Some(kind) = self.view.app_kind else { unsafe { KillTimer(self.window, APP_TIMER); } return };
        if self.reading || self.minimised { return }
        self.reading = true;
        let window = self.window as isize;
        in_background("apps", move || {
            let list = std::panic::catch_unwind(|| apps::read(kind)).unwrap_or_else(|_| Err("stopped".into()));
            if let Err(e) = &list { log("apps", e) }
            post(window, APPS, 0, (kind, list));
        });
    }

    fn install_driver(&mut self) {
        self.view.pill(0, false, "Installing PawnIO...");
        let window = self.window as isize;
        in_background("driver", move || {
            let _ = std::process::Command::new("winget").args(["install", "-e", "--id", "namazso.PawnIO", "--accept-source-agreements", "--accept-package-agreements"]).status();
            if driver_installed() {
                // Opens again by itself, now with every sensor.
                post(window, PILL, 0, (false, "Installed. Restarting..."));
                if let Ok(exe) = std::env::current_exe() { let _ = NEXT.set(exe); }
                unsafe { PostMessageW(window as _, WM_CLOSE, 0, 0); }
                return
            }
            post(window, PILL, 0, (true, "Couldn't install it automatically. Get it from pawnio.eu, then reopen."));
            unsafe { ShellExecuteW(null_mut(), wide("open").as_ptr(), wide("https://pawnio.eu").as_ptr(), null(), null(), SW_SHOWNORMAL); }
        });
    }

    fn do_update(&mut self) {
        self.view.pill(1, false, "Downloading the update...");
        let window = self.window as isize;
        in_background("update", move || match update() {
            Ok(()) => unsafe { PostMessageW(window as _, WM_CLOSE, 0, 0); },
            Err(e) => { log("update", &e); post(window, PILL, 1, (true, "The update didn't work. Click to try again.")) }
        });
    }
}

/// The app to open when this one has closed: after an update, and after the sensor driver was installed.
static NEXT: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

fn beside(exe: &std::path::Path, end: &str) -> std::path::PathBuf { let mut p = exe.as_os_str().to_owned(); p.push(end); p.into() }

/// Downloads the new version and swaps it with this one. Windows lets a running app be renamed, so no other program is needed.
fn update() -> Result<(), String> {
    let data = net::get(DOWNLOAD)?;
    if data.len() < 300_000 || !data.starts_with(b"MZ") { return Err("The download looks incomplete.".into()) }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let (fresh, old) = (beside(&exe, ".new"), beside(&exe, ".old"));
    std::fs::write(&fresh, data).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&exe, &old).map_err(|e| e.to_string())?;
    if let Err(e) = std::fs::rename(&fresh, &exe) {
        // Puts this version back, so there is always an app to open.
        let _ = std::fs::rename(&old, &exe);
        return Err(e.to_string())
    }
    let _ = NEXT.set(exe);
    Ok(())
}

/// Removes what an update left behind. The old version may need a moment to close first.
fn tidy_up() {
    let Ok(exe) = std::env::current_exe() else { return };
    let old = beside(&exe, ".old");
    for _ in 0..20 {
        if !old.exists() || std::fs::remove_file(&old).is_ok() { return }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

unsafe extern "system" fn window(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let handled = std::panic::catch_unwind(|| handle(hwnd, message, w, l)).unwrap_or(Some(0));
    handled.unwrap_or_else(|| DefWindowProcW(hwnd, message, w, l))
}

unsafe fn handle(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    if APP.is_null() { return None }
    let app = &mut *APP;
    let (x, y) = ((l & 0xFFFF) as i16 as f32, (l >> 16 & 0xFFFF) as i16 as f32);
    match message {
        WM_PAINT => { app.window = hwnd; app.paint(); return Some(0) }
        WM_ERASEBKGND => return Some(1),
        WM_SIZE => {
            app.window = hwnd;
            app.minimised = w == SIZE_MINIMIZED as usize;
            if app.minimised {
                // Nothing is drawn while minimised, and the picture is given back.
                worker::MINIMISED.store(true, Relaxed);
                app.stop_time();
                app.drop_picture();
            } else {
                worker::restored();
                app.size = ((l & 0xFFFF) as i32, (l >> 16 & 0xFFFF) as i32);
                app.view.resize(app.size.0 as f32, app.size.1 as f32);
                app.refresh();
            }
        }
        WM_GETMINMAXINFO => {
            let m = &mut *(l as *mut MINMAXINFO);
            m.ptMinTrackSize = POINT { x: (420.0 * app.view.s) as i32, y: (400.0 * app.view.s) as i32 };
        }
        WM_ACTIVATEAPP => app.view.rest(w == 0),
        WM_TIMER if w == FRAMES => {
            let next = app.view.frame();
            if !app.view.running { app.stop_time() } else if next != app.frames { app.frames = next; SetTimer(hwnd, FRAMES, next, None); }
            app.refresh();
        }
        WM_TIMER if w == COPY_TIMER => { KillTimer(hwnd, COPY_TIMER); app.view.copied(None); app.refresh() }
        WM_TIMER if w == APP_TIMER => app.read_apps(),
        READINGS => { app.view.update(*Box::from_raw(l as *mut worker::Update), app.minimised); app.refresh() }
        APPS => {
            let (kind, list) = *Box::from_raw(l as *mut (apps::Use, Result<Option<Vec<apps::App>>, String>));
            app.reading = false;
            if !app.view.set_apps(kind, list) { KillTimer(hwnd, APP_TIMER); } else if app.view.measured() { SetTimer(hwnd, APP_TIMER, 2000, None); }
            app.refresh();
        }
        SPECS => { app.view.set_specs(*Box::from_raw(l as *mut Vec<specs::Spec>)); app.refresh() }
        CHECKED => { app.view.checked(*Box::from_raw(l as *mut String)); app.refresh() }
        // Two checks can find the same update. The button must not come back while it is already downloading.
        NEWER if app.view.pills[1].shown => {}
        NEWER => { app.view.pill(1, true, "A new version is ready. Click here to update and restart."); app.view.reveal(1, true); app.refresh() }
        PILL => { let (on, text) = *Box::from_raw(l as *mut (bool, &str)); app.view.pill(w, on, text); app.refresh() }
        WM_DEVICECHANGE => if matches!(w, 7 | 0x8000 | 0x8004) { worker::plugged() },
        WM_MOUSEMOVE => {
            if !app.tracking {
                app.tracking = true;
                TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 });
            }
            app.view.moved(x, y);
            SetCursor(if app.view.hand() { app.hand } else { app.arrow });
            app.refresh();
        }
        WM_MOUSELEAVE => { app.tracking = false; app.view.left(); app.refresh() }
        WM_SETCURSOR if l & 0xFFFF == HTCLIENT as isize => { SetCursor(if app.view.hand() { app.hand } else { app.arrow }); return Some(1) }
        WM_LBUTTONDOWN => { if app.view.pressed(x, y) { SetCapture(hwnd); } app.refresh() }
        WM_LBUTTONUP => { ReleaseCapture(); let then = app.view.released(x, y); app.act(then); app.refresh() }
        WM_XBUTTONDOWN => { if w >> 16 & 1 != 0 { app.view.back() } app.refresh() }
        WM_MOUSEWHEEL => { app.view.wheel(-((w >> 16 & 0xFFFF) as i16 as f32) / 120.0); app.refresh() }
        #[cfg(feature = "demo")]
        WM_KEYDOWN if w == 0x52 => { app.view.redraw(); app.refresh() }
        WM_KEYDOWN => { app.view.key(w as u32); app.refresh() }
        WM_DESTROY => { app.window = null_mut(); app.minimised = true; PostQuitMessage(0) }
        _ => return None,
    }
    if message == WM_GETMINMAXINFO || message == WM_DEVICECHANGE { None } else { Some(0) }
}
