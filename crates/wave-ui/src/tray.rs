//! System tray icon for Wave (Win32 `Shell_NotifyIconW`).
//!
//! The icon lives on its own thread with a hidden window, so it costs nothing
//! while idle and keeps working while the main window is hidden. Clicks are
//! reported as `TrayCmd`s; the app draws the flyout panel (see `tray_panel.rs`).

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONEAREST};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, IsIconic, IsWindowVisible,
    GetCursorPos, GetForegroundWindow, GetSystemMetrics, LoadImageW, PostMessageW, PostQuitMessage, RegisterClassW, SetForegroundWindow, ShowWindow,
    TranslateMessage, IMAGE_ICON, LR_DEFAULTCOLOR, MSG, SM_CXSMICON, SM_CYSMICON, SW_HIDE, SW_SHOW, SW_RESTORE, WM_APP, WM_LBUTTONDBLCLK,
    WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSW, PBT_APMRESUMEAUTOMATIC, PBT_APMSUSPEND,
    WM_POWERBROADCAST,
};

/// Title of the main GPUI window (see `main.rs`).
const MAIN_WINDOW_TITLE: &str = "Wave";
const TRAY_CLASS: &str = "WaveTrayWindow";
const TRAY_TITLE: &str = "WaveTray";
const TRAY_ICON_ID: u32 = 1;

const WM_TRAY: u32 = WM_APP + 1;
const WM_REFRESH: u32 = WM_APP + 2;
const WM_SHUTDOWN: u32 = WM_APP + 3;

/// What the tray tooltip should currently show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrayMenu {
    /// Title of the effect that is running right now.
    pub running: Option<String>,
}

/// Something the user asked for from the tray.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayCmd {
    /// Single click: open or close the flyout panel.
    Panel,
    /// Double click: show the main window.
    Open,
}

struct Context {
    cmds: Mutex<Option<Sender<TrayCmd>>>,
    menu: Mutex<TrayMenu>,
    hwnd: AtomicIsize,
}

static CONTEXT: OnceLock<Context> = OnceLock::new();
static AVAILABLE: AtomicBool = AtomicBool::new(false);

fn context() -> &'static Context {
    CONTEXT.get_or_init(|| Context {
        cmds: Mutex::new(None),
        menu: Mutex::new(TrayMenu::default()),
        hwnd: AtomicIsize::new(0),
    })
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Owns the tray icon. Dropping it removes the icon.
pub struct Tray {
    hwnd: isize,
}

impl Tray {
    /// Creates the tray icon. Returns `None` if Windows refuses (the app then
    /// simply runs without a tray and closes normally).
    pub fn spawn() -> Option<(Tray, Receiver<TrayCmd>)> {
        let (tx, rx) = mpsc::channel::<TrayCmd>();
        *context().cmds.lock().ok()? = Some(tx);
        let (ready_tx, ready_rx) = mpsc::channel::<isize>();
        std::thread::Builder::new()
            .name("wave-tray".into())
            .spawn(move || tray_thread(ready_tx))
            .ok()?;
        let hwnd = ready_rx.recv().ok().filter(|h| *h != 0)?;
        AVAILABLE.store(true, Ordering::SeqCst);
        Some((Tray { hwnd }, rx))
    }

    /// Replaces the menu contents and refreshes the tooltip.
    pub fn set_menu(&self, menu: TrayMenu) {
        if let Ok(mut m) = context().menu.lock() {
            *m = menu;
        }
        unsafe {
            PostMessageW(self.hwnd as HWND, WM_REFRESH, 0, 0);
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        AVAILABLE.store(false, Ordering::SeqCst);
        unsafe {
            PostMessageW(self.hwnd as HWND, WM_SHUTDOWN, 0, 0);
        }
    }
}

/// True while the tray icon exists, i.e. closing the window should hide it.
pub fn available() -> bool {
    AVAILABLE.load(Ordering::SeqCst)
}

/// Handle of the main GPUI window, if it has been created. Looks at windows of
/// this program only (a second launch must find the first one's), so another
/// app titled "Wave" is never picked.
pub fn main_window() -> Option<HWND> {
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, GetWindowThreadProcessId,
    };

    unsafe extern "system" fn visit(h: HWND, lparam: LPARAM) -> i32 {
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        if pid != GetCurrentProcessId() && !is_this_program(pid) {
            return 1;
        }
        let mut buf = [0u16; 32];
        let n = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
        if String::from_utf16_lossy(&buf[..n]) == MAIN_WINDOW_TITLE {
            *(lparam as *mut HWND) = h;
            return 0;
        }
        1
    }

    let mut found: HWND = std::ptr::null_mut();
    unsafe {
        EnumWindows(Some(visit), &mut found as *mut HWND as LPARAM);
    }
    if found.is_null() {
        None
    } else {
        Some(found)
    }
}

/// Whether process `pid` runs the same file as this one.
fn is_this_program(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return false;
        }
        let ok = QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(process);
        ok != 0
    };
    ok && std::env::current_exe().is_ok_and(|exe| {
        exe.to_string_lossy()
            .eq_ignore_ascii_case(&String::from_utf16_lossy(&buf[..len as usize]))
    })
}

pub fn main_window_visible() -> bool {
    main_window().is_some_and(|h| unsafe { IsWindowVisible(h) != 0 })
}

pub fn show_main_window() {
    if let Some(h) = main_window() {
        unsafe {
            // SW_SHOW leaves a minimised window where it is.
            ShowWindow(h, if IsIconic(h) != 0 { SW_RESTORE } else { SW_SHOW });
            SetForegroundWindow(h);
        }
    }
}

pub fn hide_main_window() {
    if let Some(h) = main_window() {
        unsafe {
            ShowWindow(h, SW_HIDE);
        }
    }
}

fn send(cmd: TrayCmd) {
    if let Ok(guard) = context().cmds.lock() {
        if let Some(tx) = guard.as_ref() {
            let _ = tx.send(cmd);
        }
    }
}

/// Handle of the monitor the mouse is on, which GPUI uses as its display id.
pub fn cursor_monitor() -> Option<u64> {
    unsafe {
        let mut point = std::mem::zeroed();
        if GetCursorPos(&mut point) == 0 {
            return None;
        }
        Some(MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) as usize as u64)
    }
}

/// Puts `hwnd` in front of other programs. The tray click allows this.
pub fn take_foreground(hwnd: isize) {
    unsafe {
        SetForegroundWindow(hwnd as HWND);
    }
}

/// Whether `hwnd` is the window in front on the whole desktop. GPUI's
/// `is_window_active` only looks within Wave, so it misses other programs.
pub fn is_foreground(hwnd: isize) -> bool {
    unsafe { GetForegroundWindow() as isize == hwnd }
}

fn tray_thread(ready: Sender<isize>) {
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let class = wide(TRAY_CLASS);
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc);

        let title = wide(TRAY_TITLE);
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            eprintln!("[tray] CreateWindowExW failed");
            let _ = ready.send(0);
            return;
        }
        context().hwnd.store(hwnd as isize, Ordering::SeqCst);
        eprintln!("[tray] ready hwnd={:?}", hwnd);

        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = TRAY_ICON_ID;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        // Resource 1 is wave.ico, embedded by build.rs, at the tray's size.
        nid.hIcon = LoadImageW(
            GetModuleHandleW(std::ptr::null()),
            1 as *const u16,
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_DEFAULTCOLOR,
        );
        write_tip(&mut nid, "Wave RGB");
        if Shell_NotifyIconW(NIM_ADD, &nid) == 0 {
            eprintln!("[tray] Shell_NotifyIconW(NIM_ADD) failed");
            let _ = ready.send(0);
            DestroyWindow(hwnd);
            return;
        }
        let _ = ready.send(hwnd as isize);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn write_tip(nid: &mut NOTIFYICONDATAW, text: &str) {
    let units: Vec<u16> = text.encode_utf16().take(127).collect();
    nid.szTip = [0; 128];
    nid.szTip[..units.len()].copy_from_slice(&units);
}

fn tip_text(menu: &TrayMenu) -> String {
    match &menu.running {
        Some(name) => format!("Wave RGB · {name}"),
        None => crate::i18n::tr("Wave RGB · idle").to_string(),
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TRAY => {
            let event = (lparam as u32) & 0xFFFF;
            match event {
                WM_LBUTTONUP | WM_RBUTTONUP => send(TrayCmd::Panel),
                WM_LBUTTONDBLCLK => send(TrayCmd::Open),
                _ => {}
            }
            0
        }
        WM_POWERBROADCAST => {
            match wparam as u32 {
                PBT_APMSUSPEND => {
                    wave_io::manager::set_suspended(true);
                    // Windows waits for this handler, which gives the writers
                    // time to send black before the machine stops.
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
                PBT_APMRESUMEAUTOMATIC => wave_io::manager::set_suspended(false),
                _ => {}
            }
            1
        }
        WM_REFRESH => {
            let menu = context().menu.lock().map(|m| m.clone()).unwrap_or_default();
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = TRAY_ICON_ID;
            nid.uFlags = NIF_TIP;
            write_tip(&mut nid, &tip_text(&menu));
            Shell_NotifyIconW(NIM_MODIFY, &nid);
            0
        }
        WM_SHUTDOWN => {
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = TRAY_ICON_ID;
            Shell_NotifyIconW(NIM_DELETE, &nid);
            DestroyWindow(hwnd);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
