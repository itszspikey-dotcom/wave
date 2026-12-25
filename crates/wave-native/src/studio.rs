//! Effects built in the Studio: a stack of simple layers, painted bottom to top.

use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use wave_core::{FrameInfo, NativeEffect, Rgb, SamplePoint, CANVAS_H, CANVAS_W};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayerKind {
    Solid,
    Gradient,
    Wave,
    Sparks,
    Breathing,
    Comet,
    Radar,
    Sonar,
    Targets,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shape {
    #[default]
    Dot,
    Triangle,
}

impl LayerKind {
    pub const ALL: [LayerKind; 9] = [
        LayerKind::Solid,
        LayerKind::Gradient,
        LayerKind::Wave,
        LayerKind::Sparks,
        LayerKind::Breathing,
        LayerKind::Comet,
        LayerKind::Radar,
        LayerKind::Sonar,
        LayerKind::Targets,
    ];

    pub fn label(self) -> &'static str {
        match self {
            LayerKind::Solid => "Solid colour",
            LayerKind::Gradient => "Colour blend",
            LayerKind::Wave => "Wave",
            LayerKind::Sparks => "Sparks",
            LayerKind::Breathing => "Breathing",
            LayerKind::Comet => "Comet",
            LayerKind::Radar => "Radar",
            LayerKind::Sonar => "Sonar",
            LayerKind::Targets => "Targets",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            LayerKind::Solid => "One colour over everything",
            LayerKind::Gradient => "Two colours that slide into each other",
            LayerKind::Wave => "Bands of light that roll across your PC",
            LayerKind::Sparks => "Little flashes, like twinkling stars",
            LayerKind::Breathing => "A colour that slowly fades in and out",
            LayerKind::Comet => "A streak of light that crosses your PC",
            LayerKind::Radar => "An arm that sweeps round, like a radar screen",
            LayerKind::Sonar => "Rings that spread from the middle, like a sonar ping",
            LayerKind::Targets => "A few spots that appear here and there, like radar contacts",
        }
    }

    /// What the size setting means for this kind.
    pub fn size_label(self) -> &'static str {
        match self {
            LayerKind::Wave => "HOW WIDE EACH WAVE IS",
            LayerKind::Sparks => "HOW BIG EACH SPARK IS",
            LayerKind::Comet => "HOW LONG THE TAIL IS",
            LayerKind::Radar => "HOW LONG THE TRAIL IS",
            LayerKind::Sonar => "HOW FAR APART THE RINGS ARE",
            LayerKind::Targets => "HOW BIG EACH TARGET IS",
            _ => "SIZE",
        }
    }

    // Which settings change what this kind looks like.
    pub fn has_speed(self) -> bool {
        self != LayerKind::Solid
    }

    pub fn has_size(self) -> bool {
        matches!(
            self,
            LayerKind::Wave
                | LayerKind::Sparks
                | LayerKind::Comet
                | LayerKind::Radar
                | LayerKind::Sonar
                | LayerKind::Targets
        )
    }

    pub fn has_direction(self) -> bool {
        matches!(self, LayerKind::Gradient | LayerKind::Wave | LayerKind::Comet)
    }

    pub fn has_second_colour(self) -> bool {
        self == LayerKind::Gradient
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Direction {
    Right,
    Left,
    Up,
    Down,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub kind: LayerKind,
    pub colour: [u8; 3],
    pub second: [u8; 3],
    /// `0..=100`
    pub speed: u8,
    /// `0..=100`
    pub size: u8,
    pub direction: Direction,
    pub visible: bool,
    /// Targets: how many at once, `0..=100`.
    #[serde(default = "half")]
    pub amount: u8,
    /// Targets: how much the timing and number vary, `0..=100`.
    #[serde(default = "half")]
    pub randomness: u8,
    #[serde(default)]
    pub shape: Shape,
    /// Targets: stay hidden until a radar arm passes over them.
    #[serde(default)]
    pub reveal: bool,
    /// Comet: turn back at the edges instead of starting again.
    #[serde(default)]
    pub bounce: bool,
    /// Comet: how soft the front and the tail are, `0..=100`.
    #[serde(default)]
    pub blur: u8,
    /// Comet: draw the tail in `second`.
    #[serde(default)]
    pub own_trail: bool,
}

fn half() -> u8 {
    50
}

impl Layer {
    pub fn new(kind: LayerKind) -> Self {
        let colour = match kind {
            LayerKind::Solid => [0, 40, 200],
            LayerKind::Sparks | LayerKind::Targets => [255, 255, 255],
            LayerKind::Comet => [255, 120, 0],
            LayerKind::Radar | LayerKind::Sonar => [0, 255, 70],
            _ => [0, 200, 255],
        };
        Self {
            kind,
            colour,
            second: [200, 0, 255],
            speed: 40,
            size: 40,
            direction: Direction::Right,
            visible: true,
            amount: 30,
            randomness: 50,
            shape: Shape::Dot,
            reveal: false,
            bounce: false,
            blur: 0,
            own_trail: false,
        }
    }

    /// The streak at `along`, a position `0..=1` in the direction of travel.
    fn comet(&self, time: f32, along: f32, speed: f32, size: f32) -> ([u8; 3], f32) {
        let tail = 0.1 + size * 0.6;
        let blur = self.blur.min(100) as f32 / 100.0;
        // How far the head goes before it is back where it began.
        let period = if self.bounce { 2.0 } else { 1.0 + tail };
        let head = (time * (0.1 + speed)).rem_euclid(period);
        // A bouncing head passes each place once going and once coming back.
        let visits = [along, if self.bounce { 2.0 - along } else { along }];
        let nearest = |distance: fn(f32, f32) -> f32| {
            visits
                .into_iter()
                .map(|at| distance(head, at).rem_euclid(period))
                .fold(period, f32::min)
        };
        let behind = if self.bounce {
            nearest(|head, at| head - at)
        } else if head >= along {
            head - along
        } else {
            period
        };
        let mut alpha = if behind < tail {
            (1.0 - behind / tail).powf(1.0 + blur * 1.5)
        } else {
            0.0
        };
        let soft = blur * 0.15;
        let ahead = nearest(|head, at| at - head);
        if ahead < soft {
            alpha = alpha.max(1.0 - ahead / soft);
        }
        let colour = if self.own_trail && behind < tail && ahead >= soft {
            mix(self.colour, self.second, (behind / (tail * 0.3)).min(1.0))
        } else {
            self.colour
        };
        (colour, alpha)
    }

    /// Turns a radar arm makes each second.
    fn sweep_rate(&self) -> f32 {
        0.05 + self.speed.min(100) as f32 / 100.0 * 0.8
    }

    /// How strongly one of the targets covers `p`. `radar` is the sweep that
    /// reveals them, in turns per second.
    fn targets_at(&self, time: f32, p: SamplePoint, radar: Option<f32>) -> f32 {
        let speed = self.speed.min(100) as f32 / 100.0;
        let radius = 4.0 + self.size.min(100) as f32 / 100.0 * 20.0;
        let random = self.randomness.min(100) as f32 / 100.0;
        let count = 1 + u32::from(self.amount.min(100)) * 11 / 100;
        let mut strongest = 0.0f32;
        for i in 0..count {
            let seed = i.wrapping_mul(0x9E37_79B9) ^ 0x5151;
            let place = |round: u32| {
                let n = seed ^ round.wrapping_mul(2_654_435_761);
                (
                    20.0 + hash(n) * (CANVAS_W as f32 - 40.0),
                    20.0 + hash(n ^ 0xA5A5) * (CANVAS_H as f32 - 40.0),
                    // Randomness also leaves some rounds empty.
                    hash(n ^ 0x3C3C) >= random * 0.5,
                )
            };
            let (x, y, shown, strength) = match radar {
                Some(rate) => {
                    let turns = time * rate;
                    // A target moves every few sweeps.
                    let stays = 1 + u32::from(100 - self.speed.min(100)) / 34;
                    let at_sweep = |sweep: u32| {
                        let (x, y, shown) = place(sweep / stays);
                        let angle = (from_middle_of(x, y).1.atan2(from_middle_of(x, y).0)
                            / std::f32::consts::TAU)
                            .rem_euclid(1.0);
                        (x, y, shown, angle)
                    };
                    let sweep = turns as u32;
                    let mut found = at_sweep(sweep);
                    // Not reached yet this time round: it shows where it was.
                    if turns.fract() < found.3 {
                        if sweep == 0 {
                            continue;
                        }
                        found = at_sweep(sweep - 1);
                    }
                    let since = (turns.fract() - found.3).rem_euclid(1.0);
                    (found.0, found.1, found.2, 1.0 - since / 0.8)
                }
                None => {
                    let base = 6.0 - speed * 5.0;
                    let period = base * (1.0 + random * (hash(seed ^ 7) - 0.5));
                    let beat = time / period + random * hash(seed ^ 11);
                    let (x, y, shown) = place(beat as u32);
                    (x, y, shown, 1.0 - beat.fract())
                }
            };
            if !shown || strength <= strongest {
                continue;
            }
            let (dx, dy) = (p.x as f32 - x, p.y as f32 - y);
            let inside = match self.shape {
                Shape::Dot => dx.hypot(dy) <= radius,
                Shape::Triangle => dy.abs() <= radius && dx.abs() <= (dy + radius) * 0.6,
            };
            if inside {
                strongest = strength;
            }
        }
        strongest
    }

    /// Colour and opacity of this layer at `p`.
    fn sample(&self, time: f32, p: SamplePoint, radar: Option<f32>) -> ([u8; 3], f32) {
        let (x, y) = (
            p.x as f32 / CANVAS_W as f32,
            p.y as f32 / CANVAS_H as f32,
        );
        // How far along the direction of travel, `0..1`.
        let along = match self.direction {
            Direction::Right => x,
            Direction::Left => 1.0 - x,
            Direction::Down => y,
            Direction::Up => 1.0 - y,
        };
        let speed = self.speed.min(100) as f32 / 100.0;
        let size = self.size.min(100) as f32 / 100.0;
        match self.kind {
            LayerKind::Solid => (self.colour, 1.0),
            LayerKind::Gradient => {
                // There and back, so it never shows a hard edge.
                let t = (along * 0.5 - time * speed * 0.5).rem_euclid(1.0);
                let t = 1.0 - (2.0 * t - 1.0).abs();
                (mix(self.colour, self.second, t), 1.0)
            }
            LayerKind::Wave => {
                let length = 0.2 + size * 0.8;
                let phase = (along - time * speed) / length;
                let crest = 0.5 + 0.5 * (phase * std::f32::consts::TAU).cos();
                (self.colour, crest * crest)
            }
            LayerKind::Sparks => {
                // Each cell of the canvas flashes now and then.
                let cell = 8.0 + size * 24.0;
                let id = (p.x as f32 / cell) as u32 * 7919 + (p.y as f32 / cell) as u32;
                let beat = time * (1.0 + speed * 9.0) + hash(id) * 10.0;
                let lit = hash(id ^ (beat as u32).wrapping_mul(2_654_435_761)) < 0.12;
                let fade = 1.0 - beat.fract();
                (self.colour, if lit { fade } else { 0.0 })
            }
            LayerKind::Breathing => {
                let phase = time * (0.1 + speed) * std::f32::consts::TAU * 0.5;
                (self.colour, 0.5 - 0.5 * phase.cos())
            }
            LayerKind::Comet => self.comet(time, along, speed, size),
            LayerKind::Radar => {
                let (dx, dy) = from_middle(p);
                let angle = (dy.atan2(dx) / std::f32::consts::TAU).rem_euclid(1.0);
                let behind = (time * self.sweep_rate() - angle).rem_euclid(1.0);
                let tail = 0.1 + size * 0.6;
                (self.colour, (1.0 - behind / tail).max(0.0))
            }
            LayerKind::Sonar => {
                let (dx, dy) = from_middle(p);
                let apart = 40.0 + size * 100.0;
                let behind = ((time * (10.0 + speed * 150.0) - dx.hypot(dy)) / apart)
                    .rem_euclid(1.0);
                let fade = (1.0 - behind / 0.6).max(0.0);
                (self.colour, fade * fade)
            }
            LayerKind::Targets => {
                let radar = radar.filter(|_| self.reveal);
                (self.colour, self.targets_at(time, p, radar))
            }
        }
    }
}

/// Where `p` is from the middle of the canvas, in canvas units.
fn from_middle(p: SamplePoint) -> (f32, f32) {
    from_middle_of(p.x as f32, p.y as f32)
}

fn from_middle_of(x: f32, y: f32) -> (f32, f32) {
    (x - CANVAS_W as f32 / 2.0, y - CANVAS_H as f32 / 2.0)
}

fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    std::array::from_fn(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8)
}

/// Hue `0..360`, saturation and value `0..1`.
pub fn hsv_to_rgb([h, s, v]: [f32; 3]) -> [u8; 3] {
    let h = h.rem_euclid(360.0) / 60.0;
    let c = v * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u8 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [r, g, b].map(|part| ((part + v - c) * 255.0).round() as u8)
}

pub fn rgb_to_hsv(colour: [u8; 3]) -> [f32; 3] {
    let [r, g, b] = colour.map(|part| f32::from(part) / 255.0);
    let max = r.max(g).max(b);
    let spread = max - r.min(g).min(b);
    let hue = if spread == 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / spread).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / spread + 2.0)
    } else {
        60.0 * ((r - g) / spread + 4.0)
    };
    let saturation = if max == 0.0 { 0.0 } else { spread / max };
    [hue, saturation, max]
}

/// A repeatable number in `0..1`.
fn hash(n: u32) -> f32 {
    let mut h = n.wrapping_mul(0x9E37_79B1);
    h ^= h >> 15;
    h = h.wrapping_mul(0x85EB_CA77);
    h ^= h >> 13;
    (h & 0xFFFF) as f32 / 65536.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StudioEffect {
    pub name: String,
    /// Bottom layer first.
    pub layers: Vec<Layer>,
    /// Where the running effect has got to, so a preview can stay in step.
    #[serde(skip)]
    pub clock: f32,
}

impl StudioEffect {
    pub fn colour_at(&self, time: f32, p: SamplePoint) -> Rgb {
        let mut out = [0u8; 3];
        let radar = self
            .layers
            .iter()
            .find(|l| l.visible && l.kind == LayerKind::Radar)
            .map(Layer::sweep_rate);
        for layer in self.layers.iter().filter(|l| l.visible) {
            let (colour, alpha) = layer.sample(time, p, radar);
            out = mix(out, colour, alpha);
        }
        Rgb::new(out[0], out[1], out[2])
    }
}

/// A ready-made starting point.
pub struct Look {
    pub name: &'static str,
    pub description: &'static str,
    pub layers: Vec<Layer>,
}

/// Ready-made looks. Each sits on a lit background, so no light is left dark.
pub fn looks() -> Vec<Look> {
    let layer = |kind, colour, speed, size| Layer {
        colour,
        speed,
        size,
        ..Layer::new(kind)
    };
    let blend = |colour, second, speed| Layer {
        second,
        ..layer(LayerKind::Gradient, colour, speed, 40)
    };
    vec![
        Look {
            name: "Ocean",
            description: "Blue water with bright waves",
            layers: vec![
                blend([0, 30, 180], [0, 160, 160], 20),
                layer(LayerKind::Wave, [120, 230, 255], 30, 50),
            ],
        },
        Look {
            name: "Starry night",
            description: "Twinkling stars on deep blue",
            layers: vec![
                layer(LayerKind::Solid, [6, 8, 60], 0, 40),
                layer(LayerKind::Sparks, [255, 255, 255], 20, 10),
            ],
        },
        Look {
            name: "Fire comet",
            description: "An orange streak over glowing red",
            layers: vec![
                layer(LayerKind::Solid, [90, 8, 0], 0, 40),
                layer(LayerKind::Comet, [255, 170, 0], 40, 60),
            ],
        },
        Look {
            name: "Calm breathing",
            description: "Purple that gently swells",
            layers: vec![
                layer(LayerKind::Solid, [30, 0, 70], 0, 40),
                layer(LayerKind::Breathing, [190, 60, 255], 15, 40),
            ],
        },
        Look {
            name: "Submarine radar",
            description: "A sweeping arm that finds targets",
            layers: vec![
                layer(LayerKind::Solid, [0, 24, 6], 0, 40),
                layer(LayerKind::Radar, [60, 255, 90], 35, 50),
                Layer {
                    reveal: true,
                    ..layer(LayerKind::Targets, [255, 255, 255], 30, 30)
                },
            ],
        },
        Look {
            name: "Christmas",
            description: "Red and green with snowy sparkles",
            layers: vec![
                layer(LayerKind::Solid, [200, 0, 0], 0, 40),
                layer(LayerKind::Wave, [0, 190, 40], 15, 45),
                layer(LayerKind::Sparks, [255, 255, 255], 12, 10),
            ],
        },
        Look {
            name: "Plain colour",
            description: "Start simple and add your own",
            layers: vec![layer(LayerKind::Solid, [0, 40, 200], 0, 40)],
        },
    ]
}

/// The effect being edited, shared with the thread that draws it so changes
/// show without restarting.
pub type SharedEffect = Arc<Mutex<StudioEffect>>;

pub struct Studio(pub SharedEffect);

impl NativeEffect for Studio {
    fn name(&self) -> String {
        "studio".into()
    }

    fn render(&mut self, info: &FrameInfo, points: &[SamplePoint], out: &mut [Rgb]) {
        let mut effect = self.0.lock().unwrap_or_else(|e| e.into_inner());
        effect.clock = info.time;
        for (p, c) in points.iter().zip(out.iter_mut()) {
            *c = effect.colour_at(info.time, *p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(layers: Vec<Layer>, time: f32, x: u16) -> Rgb {
        let effect = StudioEffect {
            name: "t".into(),
            layers,
            clock: 0.0,
        };
        effect.colour_at(time, SamplePoint { x, y: 100 })
    }

    fn solid(colour: [u8; 3]) -> Layer {
        Layer {
            colour,
            ..Layer::new(LayerKind::Solid)
        }
    }

    #[test]
    fn the_top_visible_layer_wins_and_hidden_ones_do_not() {
        let mut top = solid([0, 255, 0]);
        assert_eq!(at(vec![solid([255, 0, 0]), top.clone()], 0.0, 0), Rgb::new(0, 255, 0));
        top.visible = false;
        assert_eq!(at(vec![solid([255, 0, 0]), top], 0.0, 0), Rgb::new(255, 0, 0));
        assert_eq!(at(vec![], 0.0, 0), Rgb::BLACK);
    }

    #[test]
    fn a_comet_leaves_the_layer_below_showing_elsewhere() {
        let comet = Layer {
            speed: 40,
            ..Layer::new(LayerKind::Comet)
        };
        // At one second the head is half way; the far end is still untouched.
        let layers = vec![solid([0, 0, 255]), comet];
        assert_eq!(at(layers.clone(), 1.0, 319), Rgb::new(0, 0, 255));
        assert_ne!(at(layers, 1.0, 155), Rgb::new(0, 0, 255));
    }

    #[test]
    fn a_wave_travels_the_way_it_points() {
        let mut wave = Layer::new(LayerKind::Wave);
        wave.speed = 25;
        let here = at(vec![wave.clone()], 0.0, 0);
        // A quarter of the width later, after one second.
        assert_eq!(at(vec![wave], 1.0, 80), here);
    }

    #[test]
    fn ready_made_looks_never_leave_a_light_dark() {
        for look in looks() {
            for time in [0.0, 0.7, 3.1] {
                for x in [0, 90, 200, 319] {
                    assert_ne!(at(look.layers.clone(), time, x), Rgb::BLACK, "{}", look.name);
                }
            }
        }
    }

    #[test]
    fn colours_survive_the_picker() {
        for colour in [[255, 0, 0], [0, 40, 200], [130, 0, 255], [255, 255, 255], [0, 0, 0]] {
            assert_eq!(hsv_to_rgb(rgb_to_hsv(colour)), colour);
        }
        assert_eq!(hsv_to_rgb([120.0, 1.0, 1.0]), [0, 255, 0]);
    }

    #[test]
    fn sonar_rings_look_the_same_all_round_and_move_outwards() {
        let ping = Layer {
            speed: 0,
            ..Layer::new(LayerKind::Sonar)
        };
        // Speed 0 moves 10 units a second.
        let at_time = |t, x| at(vec![ping.clone()], t, x);
        assert_eq!(at_time(8.0, 110), at_time(8.0, 210));
        assert_eq!(at_time(8.0, 210), at_time(9.0, 220));
    }

    #[test]
    fn targets_show_in_places_and_wait_for_the_radar() {
        let targets = Layer {
            randomness: 0,
            amount: 100,
            size: 100,
            ..Layer::new(LayerKind::Targets)
        };
        let lit = |layer: &Layer, radar, time| {
            (0..320u16)
                .step_by(4)
                .flat_map(|x| (0..200u16).step_by(4).map(move |y| SamplePoint { x, y }))
                .filter(|p| layer.sample(time, *p, radar).1 > 0.0)
                .count()
        };
        let some = lit(&targets, None, 0.5);
        assert!(some > 0 && some < 4000);
        let hidden = Layer {
            reveal: true,
            ..targets
        };
        // The arm has not moved yet, so nothing has been found.
        assert_eq!(lit(&hidden, Some(0.3), 0.0), 0);
        assert!(lit(&hidden, Some(0.3), 3.0) > 0);
    }

    #[test]
    fn effects_saved_before_targets_still_load() {
        let old = r#"{"kind":"Wave","colour":[1,2,3],"second":[4,5,6],"speed":1,"size":2,"direction":"Up","visible":true}"#;
        assert_eq!(serde_json::from_str::<Layer>(old).unwrap().amount, 50);
    }

    #[test]
    fn a_bouncing_comet_turns_round_and_drags_its_tail_behind() {
        let comet = Layer {
            bounce: true,
            own_trail: true,
            second: [0, 0, 255],
            colour: [255, 0, 0],
            speed: 90,
            size: 50,
            ..Layer::new(LayerKind::Comet)
        };
        // speed 90 moves the head one width a second.
        let alpha = |layer: &Layer, time, along| layer.comet(time, along, 0.9, 0.5).1;
        // Going right, the tail is on the left of the head.
        assert!(alpha(&comet, 0.5, 0.4) > 0.0 && alpha(&comet, 0.5, 0.6) == 0.0);
        // Coming back, it is on the right.
        assert!(alpha(&comet, 1.5, 0.6) > 0.0 && alpha(&comet, 1.5, 0.4) == 0.0);
        assert_eq!(comet.comet(0.5, 0.2, 0.9, 0.5).0, [0, 0, 255]);
        // Blur lights the space just ahead.
        let soft = Layer { blur: 100, ..comet };
        assert!(alpha(&soft, 0.5, 0.55) > 0.0);
    }

    #[test]
    fn saved_effects_read_back_the_same() {
        let effect = StudioEffect {
            name: "Night".into(),
            layers: LayerKind::ALL.map(Layer::new).to_vec(),
            clock: 0.0,
        };
        let text = serde_json::to_string(&effect).unwrap();
        assert_eq!(serde_json::from_str::<StudioEffect>(&text).unwrap(), effect);
    }
}
