//! Built-in effects written in Rust: they never touch a browser, so they are
//! the baseline for performance and the daily-driver zero-overhead path.

use std::time::{Duration, Instant};

use wave_core::{
    Frame, FrameInfo, FrameSource, NativeEffect, Rgb, SamplePoint, CANVAS_H, CANVAS_W,
};

pub mod ambience;
pub mod effects;
pub mod studio;

pub use ambience::Ambience;
pub use effects::{
    Aurora, Breathing, Cyberwave, Fire, Flow, Gradient, Meteor, Plasma, Rainbow, Scanner, Solid,
    Starlight,
};

const GRID_W: usize = 32;
const GRID_H: usize = 20;

/// Drives a [`NativeEffect`] and paces it to a target rate.
pub struct NativeSource {
    effect: Box<dyn NativeEffect>,
    points: Vec<SamplePoint>,
    target_fps: u32,
    start: Instant,
    last: Instant,
    last_grid: Instant,
    seq: u64,
    buf: Vec<Rgb>,
    grid_buf: Vec<Rgb>,
}

impl NativeSource {
    pub fn new(effect: Box<dyn NativeEffect>, points: Vec<SamplePoint>, target_fps: u32) -> Self {
        let now = Instant::now();
        let len = points.len();
        Self {
            effect,
            points,
            target_fps,
            start: now,
            last: now,
            last_grid: now - Duration::from_secs(1),
            seq: 0,
            buf: vec![Rgb::BLACK; len],
            grid_buf: vec![Rgb::BLACK; GRID_W * GRID_H],
        }
    }
}

impl FrameSource for NativeSource {
    fn next_frame(&mut self, _timeout: Duration) -> Result<Option<Frame>, String> {
        if self.target_fps > 0 {
            let period = Duration::from_secs_f64(1.0 / self.target_fps as f64);
            let deadline = self.start + period * self.seq as u32;
            let now = Instant::now();
            if deadline > now {
                std::thread::sleep(deadline - now);
            }
        }

        let now = Instant::now();
        let info = FrameInfo {
            sequence: self.seq,
            time: (now - self.start).as_secs_f32(),
            dt: (now - self.last).as_secs_f32(),
        };
        self.last = now;

        let r0 = Instant::now();
        self.effect.render(&info, &self.points, &mut self.buf);
        let render_time = r0.elapsed();

        let grid = if self.last_grid.elapsed() >= Duration::from_millis(66) {
            self.last_grid = Instant::now();
            self.effect
                .render_grid(&info, GRID_W, GRID_H, &mut self.grid_buf);
            Some(self.grid_buf.clone())
        } else {
            None
        };

        let frame = Frame {
            sequence: self.seq,
            colors: self.buf.clone(),
            grid,
            render_time,
            host_time: Duration::ZERO,
        };
        self.seq += 1;
        Ok(Some(frame))
    }

    fn set_points(&mut self, points: Vec<SamplePoint>) {
        self.buf.resize(points.len(), Rgb::BLACK);
        self.points = points;
    }

    fn label(&self) -> String {
        format!("native:{}", self.effect.name())
    }
}

#[inline]
pub(crate) fn normalized(p: SamplePoint) -> (f32, f32) {
    (
        (p.x as f32 + 0.5) / CANVAS_W as f32,
        (p.y as f32 + 0.5) / CANVAS_H as f32,
    )
}
