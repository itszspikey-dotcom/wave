//! Thin wrapper around RustyFiles' MIT-licensed `rf-glass` crate (HyperGlass).
//!
//! Attaches a DirectComposition glass target (`topmost = false`) directly to
//! Wave's own GPUI `HWND` behind GPUI's `topmost = true` target:
//! - Zero second popup window -> zero Alt+Tab Z-order issues, zero startup flash
//! - Uses `Windows.Graphics.Capture` session exclusion on Windows 11 24H2 so
//!   Wave stays visible in screenshots, Snipping Tool, OBS, and Discord
//! - Real Jimenez 13-tap mip-chain blur + Catmull-Rom bicubic sampling + SDF
//!   rounded-rect edge refraction + chromatic aberration (`glass.hlsl`)

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

pub struct HyperGlassHandle {
    hwnd: Arc<AtomicIsize>,
    running: Arc<AtomicBool>,
    enabled: Arc<AtomicBool>,
    is_light: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

/// RustyFiles' glass values when it says so, else the usual ones.
fn params() -> rf_glass::LookParams {
    match crate::look::get(|l| l.glass) {
        Some(g) => rf_glass::LookParams {
            frost: g.frost,
            tint: g.tint,
            refraction: g.refraction,
            saturation: g.saturation,
        },
        None => rf_glass::LookParams::DEFAULT,
    }
}

impl HyperGlassHandle {
    /// Applies glass values that changed while running.
    pub fn refresh(&self) {
        rf_glass::set_look(params());
    }

    /// Asks rf-glass for a fresh frame after the window was hidden and shown again.
    pub fn shown(&self) {
        let h = self.hwnd.load(Ordering::Relaxed);
        if h != 0 {
            rf_glass::shown(h);
        }
    }

    pub fn spawn(initial_enabled: bool, initial_light: bool) -> Self {
        let hwnd = Arc::new(AtomicIsize::new(0));
        let running = Arc::new(AtomicBool::new(true));
        let enabled = Arc::new(AtomicBool::new(initial_enabled));
        let is_light = Arc::new(AtomicBool::new(initial_light));

        let h = hwnd.clone();
        let r = running.clone();
        let e = enabled.clone();
        let l = is_light.clone();
        let join = std::thread::Builder::new()
            .name("wave-glass-attach".into())
            .spawn(move || {
                #[cfg(windows)]
                win_impl::attach_loop(h, r, e, l);
                #[cfg(not(windows))]
                {
                    let _ = (h, r, e, l);
                }
            })
            .ok();

        Self {
            hwnd,
            running,
            enabled,
            is_light,
            join,
        }
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::Relaxed);
        #[cfg(windows)]
        {
            let h = self.hwnd.load(Ordering::Relaxed);
            if h != 0 {
                if on {
                    rf_glass::set_look(params());
                    let _ = rf_glass::attach(h, !self.is_light.load(Ordering::Relaxed));
                    rf_glass::shown(h);
                } else {
                    rf_glass::detach(h);
                }
            }
        }
    }

    pub fn set_light(&self, light: bool) {
        self.is_light.store(light, Ordering::Relaxed);
        #[cfg(windows)]
        {
            let h = self.hwnd.load(Ordering::Relaxed);
            if h != 0 && self.enabled.load(Ordering::Relaxed) {
                rf_glass::set_dark(h, !light);
            }
        }
    }

    pub fn status_text(&self) -> String {
        #[cfg(windows)]
        {
            let h = self.hwnd.load(Ordering::Relaxed);
            if h == 0 {
                return crate::i18n::tr("Waiting for window handle...").to_string();
            }
            let mode = match rf_glass::capture_mode() {
                rf_glass::CaptureMode::Session => crate::i18n::tr("WGC Session (screenshot-safe)"),
                rf_glass::CaptureMode::Affinity => crate::i18n::tr("DXGI Affinity (excluded from capture)"),
                _ => crate::i18n::tr("Initializing"),
            };
            match rf_glass::state(h) {
                rf_glass::GlassState::Off => crate::i18n::tr("Off").to_string(),
                rf_glass::GlassState::Starting => format!("Starting · {mode}"),
                rf_glass::GlassState::Running => format!("Running · {mode}"),
                rf_glass::GlassState::Failed(why) => localized_format!("Failed: {why}", "실패: {why}"),
            }
        }
        #[cfg(not(windows))]
        {
            crate::i18n::tr("Unsupported on this OS").to_string()
        }
    }
}

impl Drop for HyperGlassHandle {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
        #[cfg(windows)]
        {
            let h = self.hwnd.load(Ordering::Relaxed);
            if h != 0 {
                rf_glass::detach(h);
            }
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

#[cfg(windows)]
mod win_impl {
    use super::*;
    pub fn attach_loop(
        hwnd_out: Arc<AtomicIsize>,
        running: Arc<AtomicBool>,
        enabled: Arc<AtomicBool>,
        is_light: Arc<AtomicBool>,
    ) {
        while running.load(Ordering::Relaxed) {
            if let Some(found) = crate::tray::main_window() {
                let raw = found as isize;
                hwnd_out.store(raw, Ordering::Relaxed);
                if enabled.load(Ordering::Relaxed) {
                    rf_glass::set_look(super::params());
                    let _ = rf_glass::attach(raw, !is_light.load(Ordering::Relaxed));
                    rf_glass::shown(raw);
                }
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}
