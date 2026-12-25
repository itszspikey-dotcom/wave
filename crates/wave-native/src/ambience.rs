//! Pure-Rust Screen Ambience effect (lazy, zero-overhead when inactive).
//!
//! Captures the primary monitor downscaled directly to a `28×20` grid (matching
//! a coarse colour grid) at ~30 Hz using Win32 GDI `StretchBlt`, with
//! temporal EMA smoothing to eliminate flicker. Releases all GDI resources
//! automatically on drop.

use std::time::{Duration, Instant};

use wave_core::{FrameInfo, NativeEffect, Rgb, SamplePoint};

use crate::normalized;

pub const ZONE_W: usize = 28;
pub const ZONE_H: usize = 20;

pub struct Ambience {
    /// Smoothing factor `0.0..=1.0` (higher = snappier, lower = smoother).
    pub smoothing: f32,
    /// Optional saturation boost multiplier (`1.0` = neutral).
    pub saturation_boost: f32,
    /// Pre-allocated smoothed float RGB grid (`ZONE_W * ZONE_H`).
    grid: Vec<[f32; 3]>,
    /// Pre-allocated raw BGRA capture buffer (`ZONE_W * ZONE_H * 4`).
    raw_bgra: Vec<u8>,
    last_capture: Instant,
    capture_interval: Duration,
}

impl Default for Ambience {
    fn default() -> Self {
        Self {
            smoothing: 0.28,
            saturation_boost: 1.25,
            grid: vec![[0.0; 3]; ZONE_W * ZONE_H],
            raw_bgra: vec![0u8; ZONE_W * ZONE_H * 4],
            last_capture: Instant::now() - Duration::from_secs(1),
            capture_interval: Duration::from_millis(33), // ~30 Hz capture
        }
    }
}

impl Ambience {
    fn maybe_capture(&mut self) {
        if self.last_capture.elapsed() < self.capture_interval {
            return;
        }
        self.last_capture = Instant::now();
        if capture_primary_monitor_bgra(&mut self.raw_bgra, ZONE_W, ZONE_H) {
            let a = self.smoothing.clamp(0.05, 1.0);
            let inv = 1.0 - a;
            let boost = self.saturation_boost.max(0.5);
            for (i, px) in self.grid.iter_mut().enumerate() {
                let b = self.raw_bgra[i * 4] as f32;
                let g = self.raw_bgra[i * 4 + 1] as f32;
                let r = self.raw_bgra[i * 4 + 2] as f32;
                let (sr, sg, sb) = boost_saturation(r, g, b, boost);
                px[0] = px[0] * inv + sr * a;
                px[1] = px[1] * inv + sg * a;
                px[2] = px[2] * inv + sb * a;
            }
        }
    }

    #[inline]
    fn sample_bilinear(&self, nx: f32, ny: f32) -> Rgb {
        let fx = (nx.clamp(0.0, 1.0) * (ZONE_W - 1) as f32).clamp(0.0, (ZONE_W - 1) as f32);
        let fy = (ny.clamp(0.0, 1.0) * (ZONE_H - 1) as f32).clamp(0.0, (ZONE_H - 1) as f32);
        let x0 = fx.floor() as usize;
        let y0 = fy.floor() as usize;
        let x1 = (x0 + 1).min(ZONE_W - 1);
        let y1 = (y0 + 1).min(ZONE_H - 1);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;

        let c00 = self.grid[y0 * ZONE_W + x0];
        let c10 = self.grid[y0 * ZONE_W + x1];
        let c01 = self.grid[y1 * ZONE_W + x0];
        let c11 = self.grid[y1 * ZONE_W + x1];

        let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let r = lerp(lerp(c00[0], c10[0], tx), lerp(c01[0], c11[0], tx), ty);
        let g = lerp(lerp(c00[1], c10[1], tx), lerp(c01[1], c11[1], tx), ty);
        let b = lerp(lerp(c00[2], c10[2], tx), lerp(c01[2], c11[2], tx), ty);
        Rgb::new(
            r.round().clamp(0.0, 255.0) as u8,
            g.round().clamp(0.0, 255.0) as u8,
            b.round().clamp(0.0, 255.0) as u8,
        )
    }
}

impl NativeEffect for Ambience {
    fn name(&self) -> String {
        "ambience".into()
    }

    fn render(&mut self, _info: &FrameInfo, points: &[SamplePoint], out: &mut [Rgb]) {
        self.maybe_capture();
        for (p, slot) in points.iter().zip(out.iter_mut()) {
            let (nx, ny) = normalized(*p);
            *slot = self.sample_bilinear(nx, ny);
        }
    }

    fn render_grid(&mut self, _info: &FrameInfo, gw: usize, gh: usize, out: &mut [Rgb]) {
        self.maybe_capture();
        for y in 0..gh {
            let ny = (y as f32 + 0.5) / gh.max(1) as f32;
            for x in 0..gw {
                let nx = (x as f32 + 0.5) / gw.max(1) as f32;
                out[y * gw + x] = self.sample_bilinear(nx, ny);
            }
        }
    }
}

#[inline]
fn boost_saturation(r: f32, g: f32, b: f32, boost: f32) -> (f32, f32, f32) {
    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    (
        (luma + (r - luma) * boost).clamp(0.0, 255.0),
        (luma + (g - luma) * boost).clamp(0.0, 255.0),
        (luma + (b - luma) * boost).clamp(0.0, 255.0),
    )
}

#[cfg(windows)]
fn capture_primary_monitor_bgra(out: &mut [u8], dst_w: usize, dst_h: usize) -> bool {
    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
        ReleaseDC, SelectObject, SetStretchBltMode, StretchBlt, BITMAPINFO, BITMAPINFOHEADER,
        BI_RGB, DIB_RGB_COLORS, HALFTONE, SRCCOPY,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

    unsafe {
        let src_w = GetSystemMetrics(SM_CXSCREEN);
        let src_h = GetSystemMetrics(SM_CYSCREEN);
        if src_w <= 0 || src_h <= 0 {
            return false;
        }
        let screen_dc = GetDC(std::ptr::null_mut());
        if screen_dc.is_null() {
            return false;
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_null() {
            ReleaseDC(std::ptr::null_mut(), screen_dc);
            return false;
        }
        let bmp = CreateCompatibleBitmap(screen_dc, dst_w as i32, dst_h as i32);
        if bmp.is_null() {
            DeleteDC(mem_dc);
            ReleaseDC(std::ptr::null_mut(), screen_dc);
            return false;
        }

        let old = SelectObject(mem_dc, bmp);
        SetStretchBltMode(mem_dc, HALFTONE);
        let ok = StretchBlt(
            mem_dc,
            0,
            0,
            dst_w as i32,
            dst_h as i32,
            screen_dc,
            0,
            0,
            src_w,
            src_h,
            SRCCOPY,
        ) != 0;

        if ok {
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = dst_w as i32;
            bi.bmiHeader.biHeight = -(dst_h as i32); // top-down
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            bi.bmiHeader.biCompression = BI_RGB;
            GetDIBits(
                mem_dc,
                bmp,
                0,
                dst_h as u32,
                out.as_mut_ptr() as *mut _,
                &mut bi,
                DIB_RGB_COLORS,
            );
        }

        SelectObject(mem_dc, old);
        DeleteObject(bmp);
        DeleteDC(mem_dc);
        ReleaseDC(std::ptr::null_mut(), screen_dc);
        ok
    }
}

#[cfg(not(windows))]
fn capture_primary_monitor_bgra(_out: &mut [u8], _dst_w: usize, _dst_h: usize) -> bool {
    false
}
