// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[macro_use]
mod i18n;
mod app;
mod autostart;
mod hyperglass;
mod look;
mod previews;
mod studio_store;
mod ai;
mod runtime;
mod state;
mod theme;
mod tray;
mod tray_panel;
mod usage;

use gpui::prelude::*;
use gpui::{
    px, size, App, Bounds, TitlebarOptions, WindowBackgroundAppearance, WindowBounds, WindowOptions,
};
use gpui_platform::application;

use app::WaveApp;

/// Holds a process-wide named mutex so launching `wave-gui.exe` twice never
/// creates two engines competing for the same USB HID / SMBus hardware.
#[cfg(windows)]
fn acquire_single_instance() -> Option<windows_sys::Win32::Foundation::HANDLE> {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;

    let name: Vec<u16> = "Local\\WaveOpenSingleInstance\0".encode_utf16().collect();
    unsafe {
        let handle = CreateMutexW(std::ptr::null(), 1, name.as_ptr());
        if handle.is_null() {
            return None;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            windows_sys::Win32::Foundation::CloseHandle(handle);
            return None;
        }
        Some(handle)
    }
}

fn main() {
    // RustyFiles runs this before removing the add-on.
    if std::env::args().any(|a| a == "--uninstall") {
        if let Err(why) = autostart::set_autostart(false) {
            eprintln!("{why}");
            std::process::exit(1);
        }
        return;
    }

    #[cfg(windows)]
    let _instance_guard = match acquire_single_instance() {
        Some(h) => h,
        None => {
            // Second launch (e.g. from the Start menu): bring the running app up.
            tray::show_main_window();
            return;
        }
    };

    crate::i18n::initialize(std::env::args());
    let start_hidden = std::env::args().any(|a| a == "--hidden");

    application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1240.), px(780.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Wave".into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                window_background: WindowBackgroundAppearance::Transparent,
                window_min_size: Some(size(px(980.), px(640.))),
                show: !start_hidden,
                ..Default::default()
            },
            |window, cx| {
                // Alt+F4 / system close hides to the tray while the tray exists.
                window.on_window_should_close(cx, |_window, _cx| {
                    if tray::available() {
                        tray::hide_main_window();
                        false
                    } else {
                        true
                    }
                });
                cx.new(WaveApp::new)
            },
        )
        .detach_and_log_err(cx);
        cx.on_window_closed(|cx, _window_id| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        if !start_hidden {
            cx.activate(true);
        }
    });
}
