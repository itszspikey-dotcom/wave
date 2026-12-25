//! Frame sources and the native effect contract.

use std::time::Duration;

use crate::{Rgb, SamplePoint};

#[derive(Clone, Copy, Debug)]
pub struct FrameInfo {
    pub sequence: u64,
    /// Seconds since the source started.
    pub time: f32,
    /// Seconds since the previous frame.
    pub dt: f32,
}

/// One rendered frame: one color per layout slot.
#[derive(Clone, Debug)]
pub struct Frame {
    pub sequence: u64,
    pub colors: Vec<Rgb>,
    /// Optional downscaled full-canvas preview (32×20) for the Layout editor.
    pub grid: Option<Vec<Rgb>>,
    /// Time spent inside the effect (render + readback for web effects).
    pub render_time: Duration,
    /// Time spent in the host (sampling / IPC / decoding).
    pub host_time: Duration,
}

/// Anything that can produce a stream of slot-colored frames.
pub trait FrameSource: Send {
    /// Blocks until the next frame is ready, or `timeout` elapses.
    /// `Ok(None)` means no frame arrived in time (not an error).
    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>, String>;
    /// Carries on over a new set of LEDs without starting again.
    fn set_points(&mut self, points: Vec<SamplePoint>);
    /// Short label for stats output ("native:plasma", "web:Liquid").
    fn label(&self) -> String;
}

/// A Rust effect: fills `out` (same length as `points`) for one frame.
pub trait NativeEffect: Send {
    fn name(&self) -> String;
    fn render(&mut self, info: &FrameInfo, points: &[SamplePoint], out: &mut [Rgb]);
    /// Optional full-canvas preview renderer on a `gw × gh` grid.
    fn render_grid(&mut self, info: &FrameInfo, gw: usize, gh: usize, out: &mut [Rgb]) {
        let mut pts = Vec::with_capacity(gw * gh);
        for y in 0..gh {
            let py = (((y as f32 + 0.5) / gh as f32) * crate::CANVAS_H as f32) as u16;
            for x in 0..gw {
                let px = (((x as f32 + 0.5) / gw as f32) * crate::CANVAS_W as f32) as u16;
                pts.push(SamplePoint {
                    x: px.min(crate::CANVAS_W - 1),
                    y: py.min(crate::CANVAS_H - 1),
                });
            }
        }
        self.render(info, &pts, out);
    }
}
