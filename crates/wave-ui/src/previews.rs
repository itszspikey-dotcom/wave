//! Colour strips shown next to effects.
//!
//! Effects are rendered once at startup where possible; otherwise a snapshot
//! is kept from the last run in
//! `%LOCALAPPDATA%\Wave\previews.json`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use wave_core::{FrameInfo, Rgb, SamplePoint, CANVAS_H, CANVAS_W};

use crate::runtime::{native_effect, NativeKind};

pub const PREVIEW_CELLS: usize = 24;
/// Frames in one hover animation: about two seconds.
const LOOP_FRAMES: usize = 30;
/// Time between animation frames, matching the live preview rate.
pub const FRAME_STEP: std::time::Duration = std::time::Duration::from_millis(66);
const PREVIEW_WARMUP: usize = 90;

/// The preview grid's colour for cells that no LED covers.
pub const EMPTY_CELL: Rgb = Rgb {
    r: 14,
    g: 14,
    b: 18,
};

pub type Strip = [[u8; 3]; PREVIEW_CELLS];

/// Renders a short strip of an effect's colours along the canvas centre line.
/// Which animation frame a hover that started at `since` is on.
pub fn tick_since(since: std::time::Instant) -> usize {
    (since.elapsed().as_millis() / FRAME_STEP.as_millis()) as usize
}

/// The effect is warmed up first, so stateful ones show a typical frame.
fn render_frames(kind: NativeKind, count: usize) -> Vec<Vec<Rgb>> {
    render_effect(native_effect(kind, None), count)
}

fn render_effect(mut effect: Box<dyn wave_core::NativeEffect>, count: usize) -> Vec<Vec<Rgb>> {
    let span = (CANVAS_W as usize).saturating_sub(1);
    let points: Vec<SamplePoint> = (0..PREVIEW_CELLS)
        .map(|i| SamplePoint {
            x: (i * span / (PREVIEW_CELLS - 1)) as u16,
            y: CANVAS_H / 2,
        })
        .collect();
    let mut out = vec![Rgb::new(0, 0, 0); PREVIEW_CELLS];
    let dt = FRAME_STEP.as_secs_f32();
    let mut frames = Vec::with_capacity(count);
    for step in 0..PREVIEW_WARMUP + count {
        let info = FrameInfo {
            sequence: step as u64,
            time: step as f32 * dt,
            dt,
        };
        effect.render(&info, &points, &mut out);
        if step >= PREVIEW_WARMUP {
            frames.push(out.clone());
        }
    }
    frames
}

/// Squeezes a running effect's preview grid into a strip, averaging each
/// column over the cells that have LEDs. `None` if there is nothing to show.
pub fn snapshot(grid: &[Rgb], width: usize) -> Option<Strip> {
    if width == 0 || grid.len() < width {
        return None;
    }
    let columns: Vec<Option<[u8; 3]>> = (0..width)
        .map(|x| {
            let mut sum = [0u32; 3];
            let mut n = 0;
            for c in grid.iter().skip(x).step_by(width) {
                if *c != EMPTY_CELL {
                    sum[0] += c.r as u32;
                    sum[1] += c.g as u32;
                    sum[2] += c.b as u32;
                    n += 1;
                }
            }
            (n > 0).then(|| sum.map(|v| (v / n) as u8))
        })
        .collect();

    let mut strip = [[0u8; 3]; PREVIEW_CELLS];
    for (i, cell) in strip.iter_mut().enumerate() {
        // A column without LEDs borrows the nearest one that has some.
        let at = i * (width - 1) / (PREVIEW_CELLS - 1);
        let nearest = (0..width)
            .filter(|&x| columns[x].is_some())
            .min_by_key(|&x| x.abs_diff(at))?;
        *cell = columns[nearest]?;
    }
    let lit = strip.iter().any(|c| c.iter().any(|&v| v > 24));
    lit.then_some(strip)
}

#[derive(Default)]
pub struct Previews {
    native: BTreeMap<String, Vec<Strip>>,
    saved: BTreeMap<String, Vec<Strip>>,
    /// The running effect's loop while it is being collected.
    recording: Option<(String, Vec<Strip>)>,
}

fn file() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(local).join("WaveOpen").join("previews.json"))
}

impl Previews {
    /// `native` lists the effects to render, as `(row key, kind)`.
    pub fn load(native: impl IntoIterator<Item = (&'static str, NativeKind)>) -> Self {
        let saved = file()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        let native = native
            .into_iter()
            .map(|(key, kind)| {
                let frames = render_frames(kind, LOOP_FRAMES)
                    .iter()
                    .filter_map(|colors| {
                        let cells: Vec<[u8; 3]> = colors.iter().map(|c| [c.r, c.g, c.b]).collect();
                        Strip::try_from(cells).ok()
                    })
                    .collect();
                (key.to_string(), frames)
            })
            .collect();
        Self {
            native,
            saved,
            recording: None,
        }
    }

    /// Renders the loop for an effect whose code is at hand.
    pub fn generate(&mut self, key: &str, effect: Box<dyn wave_core::NativeEffect>) {
        let frames = render_effect(effect, LOOP_FRAMES)
            .iter()
            .filter_map(|colors| {
                let cells: Vec<[u8; 3]> = colors.iter().map(|c| [c.r, c.g, c.b]).collect();
                Strip::try_from(cells).ok()
            })
            .collect();
        self.native.insert(key.to_string(), frames);
    }

    fn frames(&self, key: &str) -> Option<&Vec<Strip>> {
        self.native.get(key).or_else(|| self.saved.get(key))
    }

    /// The strip to draw: the still one for `tick` 0, then the loop played
    /// forwards and backwards so it never jumps.
    pub fn get(&self, key: &str, tick: usize) -> Option<&Strip> {
        let frames = self.frames(key)?;
        let span = (frames.len() * 2).saturating_sub(2).max(1);
        let t = tick % span;
        frames.get(t.min(span - t))
    }

    /// Collects the running effect's next frame. Returns `true` once the loop
    /// is complete and saved.
    pub fn record(&mut self, key: &str, strip: Strip) -> bool {
        if self.recording.as_ref().is_none_or(|(k, _)| k != key) {
            self.recording = Some((key.to_string(), Vec::new()));
        }
        let Some((_, frames)) = self.recording.as_mut() else {
            return false;
        };
        frames.push(strip);
        if frames.len() < LOOP_FRAMES {
            return false;
        }
        if let Some((key, frames)) = self.recording.take() {
            self.saved.insert(key, frames);
            self.save();
        }
        true
    }

    fn save(&self) {
        // Unit tests must not touch the user's file.
        if cfg!(test) {
            return;
        }
        let (Some(path), Ok(json)) = (file(), serde_json::to_string(&self.saved)) else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(path, json);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Rgb = Rgb { r: 200, g: 0, b: 0 };
    const BLUE: Rgb = Rgb { r: 0, g: 0, b: 200 };

    #[test]
    fn snapshot_keeps_left_to_right_order_and_ignores_empty_cells() {
        // 4 columns, 2 rows: red on the left, blue on the right, gaps below.
        let grid = [RED, EMPTY_CELL, BLUE, BLUE, EMPTY_CELL, EMPTY_CELL, BLUE, BLUE];
        let strip = snapshot(&grid, 4).unwrap();
        assert_eq!(strip[0], [200, 0, 0]);
        assert_eq!(strip[PREVIEW_CELLS - 1], [0, 0, 200]);
    }

    #[test]
    fn a_recorded_loop_plays_forwards_then_back() {
        let mut previews = Previews::default();
        let strip = |v: u8| [[v; 3]; PREVIEW_CELLS];
        for i in 0..LOOP_FRAMES - 1 {
            assert!(!previews.record("fx", strip(i as u8)));
        }
        assert!(previews.get("fx", 0).is_none());
        assert!(previews.record("fx", strip(29)));

        let at = |t| previews.get("fx", t).unwrap()[0][0];
        assert_eq!([at(0), at(1), at(29), at(30), at(57), at(58)], [0, 1, 29, 28, 1, 0]);
    }

    #[test]
    fn a_dark_or_empty_grid_gives_no_snapshot() {
        assert!(snapshot(&[Rgb::BLACK; 8], 4).is_none());
        assert!(snapshot(&[EMPTY_CELL; 8], 4).is_none());
        assert!(snapshot(&[], 4).is_none());
    }
}
