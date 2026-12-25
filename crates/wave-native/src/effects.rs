use wave_core::{FrameInfo, NativeEffect, Rgb, SamplePoint};

use crate::normalized;

/// Fills every LED with one color.
pub struct Solid {
    pub color: Rgb,
}

impl Solid {
    pub fn new(color: Rgb) -> Self {
        Self { color }
    }
}

impl NativeEffect for Solid {
    fn name(&self) -> String {
        "solid".into()
    }

    fn render(&mut self, _info: &FrameInfo, _points: &[SamplePoint], out: &mut [Rgb]) {
        out.fill(self.color);
    }
}

/// Flowing hue gradient across the layout.
pub struct Flow {
    pub speed: f32,
    pub cycles: f32,
    pub saturation: f32,
    pub value: f32,
}

impl Default for Flow {
    fn default() -> Self {
        Self {
            speed: 1.0,
            cycles: 1.0,
            saturation: 0.9,
            value: 1.0,
        }
    }
}

impl NativeEffect for Flow {
    fn name(&self) -> String {
        "flow".into()
    }

    fn render(&mut self, info: &FrameInfo, points: &[SamplePoint], out: &mut [Rgb]) {
        let shift = info.time * self.speed * 360.0;
        for (p, slot) in points.iter().zip(out.iter_mut()) {
            let (x, y) = normalized(*p);
            let hue = (x + y * 0.35) * 360.0 * self.cycles + shift;
            *slot = Rgb::from_hsv(hue, self.saturation, self.value);
        }
    }
}

/// Classic four-wave plasma.
pub struct Plasma {
    pub speed: f32,
    pub scale: f32,
}

impl Default for Plasma {
    fn default() -> Self {
        Self {
            speed: 1.0,
            scale: 6.0,
        }
    }
}

impl NativeEffect for Plasma {
    fn name(&self) -> String {
        "plasma".into()
    }

    fn render(&mut self, info: &FrameInfo, points: &[SamplePoint], out: &mut [Rgb]) {
        let t = info.time * self.speed;
        let s = self.scale;
        for (p, slot) in points.iter().zip(out.iter_mut()) {
            let (x, y) = normalized(*p);
            let v = (x * s + t).sin()
                + (y * s * 1.3 + t * 1.1).sin()
                + ((x + y) * s * 0.7 + t * 0.7).sin()
                + (((x - 0.5).powi(2) + (y - 0.5).powi(2)).sqrt() * s * 4.0 - t * 1.5).sin();
            let n = (v / 4.0) * 0.5 + 0.5;
            let hue = n * 360.0 + t * 20.0;
            *slot = Rgb::from_hsv(hue, 0.85, 0.35 + 0.65 * n);
        }
    }
}

/// Crisp diagonal rainbow wave.
pub struct Rainbow {
    pub speed: f32,
}

impl Default for Rainbow {
    fn default() -> Self {
        Self { speed: 0.45 }
    }
}

impl NativeEffect for Rainbow {
    fn name(&self) -> String {
        "rainbow".into()
    }

    fn render(&mut self, info: &FrameInfo, points: &[SamplePoint], out: &mut [Rgb]) {
        let t = info.time * self.speed * 360.0;
        for (p, slot) in points.iter().zip(out.iter_mut()) {
            let (x, y) = normalized(*p);
            let hue = (x * 0.75 + y * 0.25) * 360.0 - t;
            *slot = Rgb::from_hsv(hue, 0.92, 1.0);
        }
    }
}

/// Procedural rising fire gradient (black -> deep crimson -> orange -> gold).
pub struct Fire {
    pub speed: f32,
}

impl Default for Fire {
    fn default() -> Self {
        Self { speed: 1.0 }
    }
}

impl NativeEffect for Fire {
    fn name(&self) -> String {
        "fire".into()
    }

    fn render(&mut self, info: &FrameInfo, points: &[SamplePoint], out: &mut [Rgb]) {
        let t = info.time * self.speed * 3.8;
        for (p, slot) in points.iter().zip(out.iter_mut()) {
            let (x, y) = normalized(*p);
            // Bottom of canvas = hottest (1.0), top = coolest (0.0).
            let height = 1.0 - y;
            let flicker = ((x * 14.0 + t * 0.8).sin() * 0.5 + 0.5) * 0.35
                + ((x * 27.0 - t * 1.9 + y * 6.0).sin() * 0.5 + 0.5) * 0.25
                + (((x + y) * 9.0 + t * 1.3).cos() * 0.5 + 0.5) * 0.2;
            let heat = (1.0 - height * 1.15 + flicker * 0.85).clamp(0.0, 1.0);
            let (r, g, b) = if heat < 0.35 {
                let k = heat / 0.35;
                ((k * 180.0) as u8, 0, 0)
            } else if heat < 0.7 {
                let k = (heat - 0.35) / 0.35;
                ((180.0 + k * 75.0) as u8, (k * 115.0) as u8, 0)
            } else {
                let k = (heat - 0.7) / 0.3;
                (255, (115.0 + k * 125.0) as u8, (k * 90.0) as u8)
            };
            *slot = Rgb::new(r, g, b);
        }
    }
}

/// Smooth breathing pulse slowly shifting through calm hues.
pub struct Breathing {
    pub speed: f32,
}

impl Default for Breathing {
    fn default() -> Self {
        Self { speed: 1.0 }
    }
}

impl NativeEffect for Breathing {
    fn name(&self) -> String {
        "breathing".into()
    }

    fn render(&mut self, info: &FrameInfo, points: &[SamplePoint], out: &mut [Rgb]) {
        let t = info.time * self.speed;
        let pulse = (t * 1.4).cos() * -0.45 + 0.55; // 0.1..1.0
        let base_hue = (t * 18.0).rem_euclid(360.0);
        for (p, slot) in points.iter().zip(out.iter_mut()) {
            let (x, _y) = normalized(*p);
            *slot = Rgb::from_hsv(base_hue + x * 24.0, 0.88, pulse);
        }
    }
}

/// Synthwave magenta / violet / cyan horizontal scan sweep.
pub struct Cyberwave {
    pub speed: f32,
}

impl Default for Cyberwave {
    fn default() -> Self {
        Self { speed: 1.0 }
    }
}

impl NativeEffect for Cyberwave {
    fn name(&self) -> String {
        "cyberwave".into()
    }

    fn render(&mut self, info: &FrameInfo, points: &[SamplePoint], out: &mut [Rgb]) {
        let t = info.time * self.speed;
        for (p, slot) in points.iter().zip(out.iter_mut()) {
            let (x, y) = normalized(*p);
            let wave = ((x * 5.0 - t * 2.2).sin() + (y * 3.0 + t * 1.3).cos()) * 0.25 + 0.5;
            let hue = 185.0 + wave * 145.0; // cyan (185) -> violet -> magenta (330)
            let scan = ((y * 10.0 + t * 3.2).sin() * 0.5 + 0.5).powf(3.0) * 0.35;
            let val = (0.55 + scan).clamp(0.0, 1.0);
            *slot = Rgb::from_hsv(hue, 0.9, val);
        }
    }
}

/// Deep midnight blue sky with twinkling cool stars.
pub struct Starlight {
    pub speed: f32,
}

impl Default for Starlight {
    fn default() -> Self {
        Self { speed: 1.0 }
    }
}

impl NativeEffect for Starlight {
    fn name(&self) -> String {
        "starlight".into()
    }

    fn render(&mut self, info: &FrameInfo, points: &[SamplePoint], out: &mut [Rgb]) {
        let t = info.time * self.speed;
        for (p, slot) in points.iter().zip(out.iter_mut()) {
            let h = hash2(p.x as u32, p.y as u32);
            let phase = (h & 0xFFFF) as f32 / 65535.0 * std::f32::consts::TAU;
            let freq = 1.2 + ((h >> 16) & 0xFF) as f32 / 255.0 * 3.4;
            let sparkle = (t * freq + phase).sin().max(0.0).powf(10.0);
            let base_r = 8u8;
            let base_g = 14u8;
            let base_b = 34u8;
            let r = (base_r as f32 + sparkle * 230.0).min(255.0) as u8;
            let g = (base_g as f32 + sparkle * 238.0).min(255.0) as u8;
            let b = (base_b as f32 + sparkle * 255.0).min(255.0) as u8;
            *slot = Rgb::new(r, g, b);
        }
    }
}

/// Layered northern-lights curtains (teal, emerald, violet).
pub struct Aurora {
    pub speed: f32,
}

impl Default for Aurora {
    fn default() -> Self {
        Self { speed: 1.0 }
    }
}

impl NativeEffect for Aurora {
    fn name(&self) -> String {
        "aurora".into()
    }

    fn render(&mut self, info: &FrameInfo, points: &[SamplePoint], out: &mut [Rgb]) {
        let t = info.time * self.speed;
        for (p, slot) in points.iter().zip(out.iter_mut()) {
            let (x, y) = normalized(*p);
            let curtain = ((x * 5.0 + t * 0.45).sin() * 0.5 + 0.5)
                * ((x * 2.7 - t * 0.3 + y * 2.2).cos() * 0.5 + 0.5);
            let band =
                (1.0 - (y - (0.35 + (x * 3.5 + t * 0.4).sin() * 0.22)).abs() * 2.4).clamp(0.0, 1.0);
            let intensity = (0.12 + curtain * 0.55 + band * 0.65).clamp(0.0, 1.0);
            let hue = 148.0 + (x * 95.0 + t * 14.0).sin() * 58.0 + y * 55.0; // emerald -> teal -> violet
            *slot = Rgb::from_hsv(hue, 0.85, intensity);
        }
    }
}

/// Decaying glowing comet trail sweeping smoothly across the canvas.
pub struct Meteor {
    pub speed: f32,
}

impl Default for Meteor {
    fn default() -> Self {
        Self { speed: 0.7 }
    }
}

impl NativeEffect for Meteor {
    fn name(&self) -> String {
        "meteor".into()
    }

    fn render(&mut self, info: &FrameInfo, points: &[SamplePoint], out: &mut [Rgb]) {
        let head = (info.time * self.speed).fract();
        for (p, slot) in points.iter().zip(out.iter_mut()) {
            let (x, y) = normalized(*p);
            let pos = (x * 0.85 + y * 0.15).fract();
            let dist = (head - pos).rem_euclid(1.0);
            let tail = if dist < 0.42 {
                (1.0 - dist / 0.42).powf(2.4)
            } else {
                0.0
            };
            let hue = 196.0 + (1.0 - tail) * 42.0;
            let sat = 0.25 + (1.0 - tail) * 0.7;
            *slot = Rgb::from_hsv(hue, sat, (0.04 + tail * 0.96).min(1.0));
        }
    }
}

/// Smooth ping-pong scanner bar with soft crimson/coral falloff.
pub struct Scanner {
    pub speed: f32,
}

impl Default for Scanner {
    fn default() -> Self {
        Self { speed: 1.0 }
    }
}

impl NativeEffect for Scanner {
    fn name(&self) -> String {
        "scanner".into()
    }

    fn render(&mut self, info: &FrameInfo, points: &[SamplePoint], out: &mut [Rgb]) {
        let center = (info.time * self.speed * 1.6).sin() * 0.46 + 0.5;
        for (p, slot) in points.iter().zip(out.iter_mut()) {
            let (x, _y) = normalized(*p);
            let d = (x - center).abs();
            let glow = (1.0 - d * 5.2).clamp(0.0, 1.0).powf(2.0);
            *slot = Rgb::new(
                (14.0 + glow * 241.0) as u8,
                (4.0 + glow * 54.0) as u8,
                (6.0 + glow * 42.0) as u8,
            );
        }
    }
}

/// Clean dual-tone slowly rotating sunset/cyber gradient.
pub struct Gradient {
    pub speed: f32,
}

impl Default for Gradient {
    fn default() -> Self {
        Self { speed: 0.35 }
    }
}

impl NativeEffect for Gradient {
    fn name(&self) -> String {
        "gradient".into()
    }

    fn render(&mut self, info: &FrameInfo, points: &[SamplePoint], out: &mut [Rgb]) {
        let angle = info.time * self.speed;
        let (sa, ca) = angle.sin_cos();
        let a = Rgb::new(56, 189, 248); // sky cyan
        let b = Rgb::new(168, 85, 247); // soft violet
        let c = Rgb::new(244, 114, 182); // warm rose
        for (p, slot) in points.iter().zip(out.iter_mut()) {
            let (x, y) = normalized(*p);
            let t = ((x - 0.5) * ca + (y - 0.5) * sa + 0.5).clamp(0.0, 1.0);
            *slot = if t < 0.5 {
                Rgb::lerp(a, b, t * 2.0)
            } else {
                Rgb::lerp(b, c, (t - 0.5) * 2.0)
            };
        }
    }
}

#[inline]
fn hash2(x: u32, y: u32) -> u32 {
    let mut h = x
        .wrapping_mul(374761393)
        .wrapping_add(y.wrapping_mul(668265263));
    h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    h ^ (h >> 16)
}
