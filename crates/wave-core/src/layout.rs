//! Layout: how physical LEDs are placed on the effect canvas.
//!
//! Effects render onto a 320x200 canvas,
//! and every physical LED samples one pixel of that canvas.
//! Each device channel can hold one or more ordered `ComponentPlacement`
//! sub-devices (for example one channel = a pump ring and three fan rings).

use std::collections::BTreeMap;
use std::ops::Range;

use serde::{Deserialize, Serialize};

pub const CANVAS_W: u16 = 320;
pub const CANVAS_H: u16 = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SamplePoint {
    pub x: u16,
    pub y: u16,
}

/// Geometry used to distribute a component's LEDs inside its placement box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlacementShape {
    #[default]
    Line,
    Ring,
    Grid,
}

impl PlacementShape {
    pub fn label(self) -> &'static str {
        match self {
            PlacementShape::Line => "Line",
            PlacementShape::Ring => "Ring",
            PlacementShape::Grid => "Grid",
        }
    }
}

fn default_brightness() -> u8 {
    100
}

/// One physical sub-device / strip / fan placed on the 320×200 canvas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ComponentPlacement {
    pub id: String,
    pub name: String,
    pub leds: usize,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    #[serde(default)]
    pub rotation: f32,
    #[serde(default)]
    pub shape: PlacementShape,
    #[serde(default)]
    pub reverse: bool,
    #[serde(default)]
    pub flip_x: bool,
    #[serde(default)]
    pub flip_y: bool,
    #[serde(default = "default_brightness")]
    pub brightness: u8,
    /// Optional normalized `[0.0..=1.0, 0.0..=1.0]` LED coordinates imported
    /// from a component definition (overrides `shape` when non-empty).
    #[serde(default)]
    pub coords: Vec<[f32; 2]>,
}

impl ComponentPlacement {
    pub fn clamp_to_canvas(&mut self) {
        self.w = self.w.clamp(12.0, CANVAS_W as f32);
        self.h = self.h.clamp(10.0, CANVAS_H as f32);
        self.rotation = self.rotation.rem_euclid(360.0);
        // A turned box may reach an edge its unturned box cannot, such as an
        // upright strip at the side. Anything valid unturned stays valid.
        let (ex, ey) = self.half_extent();
        let keep = |pos: f32, len: f32, extent: f32, canvas: f32| {
            let half = len * 0.5;
            let low = half.min(extent);
            let high = (canvas - half).max(canvas - extent).max(low);
            (pos + half).clamp(low, high) - half
        };
        self.x = keep(self.x, self.w, ex, CANVAS_W as f32);
        self.y = keep(self.y, self.h, ey, CANVAS_H as f32);
        self.brightness = self.brightness.min(100);
        self.leds = self.leds.max(1);
    }

    /// Half the size of the box around this placement once rotated.
    fn half_extent(&self) -> (f32, f32) {
        let (sin, cos) = self.rotation.to_radians().sin_cos();
        let (w, h) = (self.w * 0.5, self.h * 0.5);
        (
            (w * cos).abs() + (h * sin).abs(),
            (w * sin).abs() + (h * cos).abs(),
        )
    }

    /// `(x, y, width, height)` of what is seen on the canvas, rotation included.
    pub fn visible_box(&self) -> (f32, f32, f32, f32) {
        let (ex, ey) = self.half_extent();
        let (cx, cy) = (self.x + self.w * 0.5, self.y + self.h * 0.5);
        (cx - ex, cy - ey, ex * 2.0, ey * 2.0)
    }

    pub fn sample_points(&self, max_leds: usize) -> Vec<SamplePoint> {
        let n = max_leds.max(1);
        let cx = self.x + self.w * 0.5;
        let cy = self.y + self.h * 0.5;
        let rad = self.rotation.to_radians();
        let (sin_r, cos_r) = rad.sin_cos();

        let rotate = |mut lx: f32, mut ly: f32| -> SamplePoint {
            if self.flip_x {
                lx = -lx;
            }
            if self.flip_y {
                ly = -ly;
            }
            let rx = cx + lx * cos_r - ly * sin_r;
            let ry = cy + lx * sin_r + ly * cos_r;
            SamplePoint {
                x: (rx.round() as i32).clamp(0, CANVAS_W as i32 - 1) as u16,
                y: (ry.round() as i32).clamp(0, CANVAS_H as i32 - 1) as u16,
            }
        };

        let mut pts = Vec::with_capacity(n);
        if !self.coords.is_empty() {
            for i in 0..n {
                let c = self.coords[i % self.coords.len()];
                let lx = (c[0].clamp(0.0, 1.0) - 0.5) * self.w;
                let ly = (c[1].clamp(0.0, 1.0) - 0.5) * self.h;
                pts.push(rotate(lx, ly));
            }
            if self.reverse {
                pts.reverse();
            }
            return pts;
        }
        match self.shape {
            PlacementShape::Line => {
                for i in 0..n {
                    let t = if n == 1 {
                        0.5
                    } else {
                        (i as f32 + 0.5) / n as f32
                    };
                    let lx = (t - 0.5) * self.w;
                    pts.push(rotate(lx, 0.0));
                }
            }
            PlacementShape::Ring => {
                let rx = (self.w * 0.42).max(2.0);
                let ry = (self.h * 0.42).max(2.0);
                for i in 0..n {
                    let angle =
                        (i as f32 / n as f32) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
                    pts.push(rotate(rx * angle.cos(), ry * angle.sin()));
                }
            }
            PlacementShape::Grid => {
                let cols =
                    ((n as f32 * (self.w / self.h.max(1.0))).sqrt().ceil() as usize).clamp(1, n);
                let rows = (n + cols - 1) / cols;
                for i in 0..n {
                    let c = i % cols;
                    let r = i / cols;
                    let tx = if cols == 1 {
                        0.5
                    } else {
                        (c as f32 + 0.5) / cols as f32
                    };
                    let ty = if rows == 1 {
                        0.5
                    } else {
                        (r as f32 + 0.5) / rows as f32
                    };
                    pts.push(rotate((tx - 0.5) * self.w, (ty - 0.5) * self.h));
                }
            }
        }

        if self.reverse {
            pts.reverse();
        }
        pts
    }
}

/// Stable key for a device channel inside `LayoutConfig`.
pub fn channel_config_key(device_key: &str, channel_name: &str) -> String {
    format!("{device_key}:{channel_name}")
}

/// One saved layout configuration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayoutConfig {
    /// Ordered sub-device components per channel (`"{dev_key}:{ch_name}"`).
    #[serde(default)]
    pub components: BTreeMap<String, Vec<ComponentPlacement>>,
    /// Global layout brightness (`0..=100`).
    #[serde(default = "default_brightness")]
    pub brightness: u8,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            components: BTreeMap::new(),
            brightness: 100,
        }
    }
}

/// The one-LED stand-in a port carries while nothing is added to it.
pub fn is_placeholder(list: &[ComponentPlacement]) -> bool {
    matches!(list, [only] if only.leds == 1 && only.id.starts_with("ch-"))
}

impl LayoutConfig {
    /// What the user has added to a port.
    pub fn port_devices(&self, key: &str) -> &[ComponentPlacement] {
        match self.components.get(key) {
            Some(list) if !is_placeholder(list) => list,
            _ => &[],
        }
    }

    /// Where an added device's LEDs are on its port, in the order added.
    pub fn port_device_range(&self, key: &str, id: &str) -> Option<Range<usize>> {
        let mut start = 0;
        for c in self.port_devices(key) {
            let end = start + c.leds.max(1);
            if c.id == id {
                return Some(start..end);
            }
            start = end;
        }
        None
    }

    /// Gives every port as many LEDs as the devices added to it.
    pub fn fit_ports(&self, devices: &mut [DeviceDescriptor]) {
        for dev in devices {
            for ch in dev.channels.iter_mut().filter(|c| c.max_leds > 0) {
                let key = channel_config_key(&dev.key, &ch.name);
                let added: usize = self.port_devices(&key).iter().map(|c| c.leds).sum();
                ch.leds = added.clamp(1, ch.max_leds);
            }
        }
    }

    /// Adds a device to the end of a port's chain.
    pub fn add_port_device(&mut self, key: &str, name: &str, leds: usize, shape: PlacementShape) {
        let list = self.components.entry(key.into()).or_default();
        if is_placeholder(list) {
            list.clear();
        }
        let n = (1..)
            .find(|n| list.iter().all(|c| c.id != format!("added-{n}")))
            .unwrap_or(1);
        let (w, h) = match shape {
            PlacementShape::Line => (80.0, 18.0),
            PlacementShape::Ring => (48.0, 48.0),
            PlacementShape::Grid => (48.0, 48.0),
        };
        let mut added = ComponentPlacement {
            id: format!("added-{n}"),
            name: format!("{name} {n}"),
            leds: leds.max(1),
            x: 24.0 + (n as f32 * 14.0) % 150.0,
            y: 24.0 + (n as f32 * 11.0) % 120.0,
            w,
            h,
            rotation: 0.0,
            shape,
            reverse: false,
            flip_x: false,
            flip_y: false,
            brightness: 100,
            coords: Vec::new(),
        };
        added.clamp_to_canvas();
        list.push(added);
    }

    /// Moves an added device into the place of `onto` on port `to`, or to the
    /// end of that port's chain. Nothing moves if `to` has no room for it, up
    /// to `max` LEDs. Returns the id it has on `to` if it moved.
    pub fn move_port_device(
        &mut self,
        from: &str,
        id: &str,
        to: &str,
        onto: Option<&str>,
        max: usize,
    ) -> Option<String> {
        let index = |list: &[ComponentPlacement], id: &str| list.iter().position(|c| c.id == id);
        let at = index(self.port_devices(from), id)?;
        let leds = self.port_devices(from)[at].leds;
        let used: usize = self.port_devices(to).iter().map(|c| c.leds).sum();
        if from != to && used + leds > max {
            return None;
        }
        let target = onto.and_then(|onto| index(self.port_devices(to), onto));
        let source = self.components.get_mut(from)?;
        let mut moved = source.remove(at);
        if source.is_empty() {
            self.components.remove(from);
        }
        let list = self.components.entry(to.into()).or_default();
        if is_placeholder(list) {
            list.clear();
        }
        if list.iter().any(|c| c.id == moved.id) {
            let n = (1..)
                .find(|n| list.iter().all(|c| c.id != format!("added-{n}")))
                .unwrap_or(1);
            moved.id = format!("added-{n}");
        }
        let end = list.len();
        let id = moved.id.clone();
        list.insert(target.unwrap_or(end).min(end), moved);
        Some(id)
    }

    /// Renames an added device. A blank name is not taken.
    pub fn rename_port_device(&mut self, key: &str, id: &str, name: &str) {
        if name.trim().is_empty() {
            return;
        }
        let list = self.components.get_mut(key);
        if let Some(c) = list.and_then(|l| l.iter_mut().find(|c| c.id == id)) {
            c.name = name.into();
        }
    }

    /// Changes an added device's LED count.
    pub fn resize_port_device(&mut self, key: &str, id: &str, change: isize, max: usize) {
        let Some(list) = self.components.get_mut(key) else {
            return;
        };
        let others: usize = list.iter().filter(|c| c.id != id).map(|c| c.leds).sum();
        if let Some(c) = list.iter_mut().find(|c| c.id == id) {
            let room = max.saturating_sub(others).max(1);
            c.leds = c.leds.saturating_add_signed(change).clamp(1, room);
        }
    }

    pub fn remove_port_device(&mut self, key: &str, id: &str) {
        let Some(list) = self.components.get_mut(key) else {
            return;
        };
        list.retain(|c| c.id != id);
        if list.is_empty() {
            self.components.remove(key);
        }
    }

    pub fn clamp_all(&mut self) {
        self.brightness = self.brightness.min(100);
        for list in self.components.values_mut() {
            for c in list.iter_mut() {
                c.clamp_to_canvas();
            }
        }
    }

    /// Generates a sensible starting layout for every discovered device/channel.
    pub fn default_for(devices: &[DeviceDescriptor]) -> Self {
        let mut components = BTreeMap::new();
        let mut fallback_row = 0usize;

        for dev in devices {
            let is_ram = dev.kind.eq_ignore_ascii_case("ram");
            let is_gpu = dev.kind.eq_ignore_ascii_case("gpu");

            for ch in &dev.channels {
                let key = channel_config_key(&dev.key, &ch.name);
                let n = ch.leds.max(1);

                if is_ram {
                    let offset = if dev.key.contains("1b") || dev.name.contains("1b") {
                        18.0
                    } else {
                        0.0
                    };
                    components.insert(
                        key,
                        vec![ComponentPlacement {
                            id: format!("ram-{fallback_row}"),
                            name: dev.name.clone(),
                            leds: n,
                            x: 112.0 + offset,
                            y: 42.0,
                            w: 16.0,
                            h: 72.0,
                            rotation: 90.0,
                            shape: PlacementShape::Line,
                            reverse: false,
                            flip_x: false,
                            flip_y: false,
                            brightness: 100,
                            coords: Vec::new(),
                        }],
                    );
                    fallback_row += 1;
                } else if is_gpu {
                    components.insert(
                        key,
                        vec![ComponentPlacement {
                            id: "gpu-main".into(),
                            name: dev.name.clone(),
                            leds: n,
                            x: 18.0,
                            y: 72.0,
                            w: 126.0,
                            h: 20.0,
                            rotation: 0.0,
                            shape: PlacementShape::Line,
                            reverse: false,
                            flip_x: false,
                            flip_y: false,
                            brightness: 100,
                            coords: Vec::new(),
                        }],
                    );
                } else {
                    let y = (16.0 + fallback_row as f32 * 24.0).min(CANVAS_H as f32 - 22.0);
                    components.insert(
                        key,
                        vec![ComponentPlacement {
                            id: format!("ch-{fallback_row}"),
                            name: ch.name.clone(),
                            leds: n,
                            x: 20.0,
                            y,
                            w: 200.0,
                            h: 18.0,
                            rotation: 0.0,
                            shape: PlacementShape::Line,
                            reverse: false,
                            flip_x: false,
                            flip_y: false,
                            brightness: 100,
                            coords: Vec::new(),
                        }],
                    );
                    fallback_row += 1;
                }
            }
        }

        Self {
            components,
            brightness: 100,
        }
    }

    /// Computes exact per-LED brightness multipliers (0.0..=1.0) in global slot order.
    pub fn per_led_brightness(&self, devices: &[DeviceDescriptor]) -> Vec<f32> {
        let global = (self.brightness.min(100) as f32) / 100.0;
        let mut out = Vec::new();
        for dev in devices {
            for ch in &dev.channels {
                let n = ch.leds.max(1);
                let key = channel_config_key(&dev.key, &ch.name);
                if let Some(comps) = self.components.get(&key).filter(|v| !v.is_empty()) {
                    let mut filled = 0usize;
                    for comp in comps {
                        if filled >= n {
                            break;
                        }
                        let take = comp.leds.max(1).min(n - filled);
                        let b = global * (comp.brightness.min(100) as f32 / 100.0);
                        out.extend(std::iter::repeat(b).take(take));
                        filled += take;
                    }
                    if filled < n {
                        let last_b = out.last().copied().unwrap_or(global);
                        out.extend(std::iter::repeat(last_b).take(n - filled));
                    }
                } else {
                    out.extend(std::iter::repeat(global).take(n));
                }
            }
        }
        out
    }
}

/// Named layout presets persisted to `%LOCALAPPDATA%\Wave\layouts.json`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LayoutPresetStore {
    pub active: String,
    pub presets: BTreeMap<String, LayoutConfig>,
}

impl LayoutPresetStore {
    pub fn default_for(devices: &[DeviceDescriptor]) -> Self {
        let mut presets = BTreeMap::new();
        presets.insert("Default".to_string(), LayoutConfig::default_for(devices));
        Self {
            active: "Default".to_string(),
            presets,
        }
    }

    /// Hands everything set up on one device's channels to another, in every
    /// preset. What the other already has on a channel stays.
    pub fn move_device(&mut self, from: &str, to: &str) {
        let prefix = format!("{from}:");
        for cfg in self.presets.values_mut() {
            let keys: Vec<String> = cfg
                .components
                .keys()
                .filter(|k| k.starts_with(&prefix))
                .cloned()
                .collect();
            for key in keys {
                let Some(list) = cfg.components.remove(&key) else {
                    continue;
                };
                let target = channel_config_key(to, &key[prefix.len()..]);
                if !is_placeholder(&list) && cfg.port_devices(&target).is_empty() {
                    cfg.components.insert(target, list);
                }
            }
        }
    }

    pub fn active_config(&self) -> LayoutConfig {
        self.presets
            .get(&self.active)
            .cloned()
            .or_else(|| self.presets.values().next().cloned())
            .unwrap_or_default()
    }
}

/// One addressable LED strip / zone / virtual LED on a device.
#[derive(Clone, Debug)]
pub struct ChannelDescriptor {
    pub name: String,
    pub leds: usize,
    /// Above 0 the channel is a port: the user says what is plugged into it,
    /// up to this many LEDs. 0 means its LEDs are fixed.
    pub max_leds: usize,
}

/// What a driver contributes to the layout before placement.
#[derive(Clone, Debug)]
pub struct DeviceDescriptor {
    /// Stable identifier, e.g. `hid:1234:5678`.
    pub key: String,
    pub name: String,
    /// `keyboard`, `motherboard`, `ram`, `aio`, `gpu`, ...
    pub kind: String,
    pub channels: Vec<ChannelDescriptor>,
}

/// A single LED slot in the global layout.
#[derive(Clone, Debug)]
pub struct LedSlot {
    pub device: usize,
    pub channel: usize,
    pub led: usize,
    pub point: SamplePoint,
}

#[derive(Clone, Debug)]
pub struct ChannelLayout {
    pub name: String,
    pub leds: usize,
    /// Index range into `Layout::points`.
    pub slots: Range<usize>,
    pub points: Vec<SamplePoint>,
}

#[derive(Clone, Debug)]
pub struct DeviceLayout {
    pub key: String,
    pub name: String,
    pub kind: String,
    /// Index range into `Layout::points` covering every channel of the device.
    pub range: Range<usize>,
    pub channels: Vec<ChannelLayout>,
}

#[derive(Clone, Debug)]
pub struct Layout {
    pub devices: Vec<DeviceLayout>,
    /// One sample point per LED slot; `points.len()` is the frame length.
    pub points: Vec<SamplePoint>,
    pub slots: Vec<LedSlot>,
}

impl Layout {
    pub fn total_leds(&self) -> usize {
        self.points.len()
    }

    /// Places every channel as a horizontal band across the canvas.
    pub fn build(devices: &[DeviceDescriptor]) -> Self {
        Self::build_with_config(devices, &LayoutConfig::default())
    }

    /// Places every channel according to `config` (supporting multiple ordered
    /// components per channel), falling back to horizontal bands for any
    /// unconfigured channel.
    pub fn build_with_config(devices: &[DeviceDescriptor], config: &LayoutConfig) -> Self {
        let row_count: usize = devices
            .iter()
            .map(|d| d.channels.len())
            .sum::<usize>()
            .max(1);

        let mut points = Vec::new();
        let mut slots = Vec::new();
        let mut device_layouts = Vec::with_capacity(devices.len());
        let mut row = 0usize;

        let band_h = CANVAS_H as f32 / row_count as f32;

        for (device_idx, dev) in devices.iter().enumerate() {
            let dev_start = points.len();
            let mut channels = Vec::with_capacity(dev.channels.len());

            for (channel_idx, ch) in dev.channels.iter().enumerate() {
                let ch_start = points.len();
                let n = ch.leds.max(1);
                let cfg_key = channel_config_key(&dev.key, &ch.name);

                let ch_points = if let Some(comps) =
                    config.components.get(&cfg_key).filter(|v| !v.is_empty())
                {
                    let mut out = Vec::with_capacity(n);
                    for comp in comps {
                        if out.len() >= n {
                            break;
                        }
                        let take = comp.leds.max(1).min(n - out.len());
                        out.extend(comp.sample_points(take));
                    }
                    while out.len() < n {
                        let fallback = out.last().copied().unwrap_or(SamplePoint { x: 0, y: 0 });
                        out.push(fallback);
                    }
                    out
                } else {
                    let y = (((row as f32 + 0.5) * band_h).floor() as i32)
                        .clamp(0, CANVAS_H as i32 - 1) as u16;
                    (0..n)
                        .map(|led| {
                            let x = if n == 1 {
                                CANVAS_W / 2
                            } else {
                                let fx = (led as f32 + 0.5) / n as f32 * CANVAS_W as f32;
                                (fx.floor() as i32).clamp(0, CANVAS_W as i32 - 1) as u16
                            };
                            SamplePoint { x, y }
                        })
                        .collect()
                };

                for (led, &point) in ch_points.iter().enumerate() {
                    points.push(point);
                    slots.push(LedSlot {
                        device: device_idx,
                        channel: channel_idx,
                        led,
                        point,
                    });
                }

                channels.push(ChannelLayout {
                    name: ch.name.clone(),
                    leds: n,
                    slots: ch_start..points.len(),
                    points: ch_points,
                });
                row += 1;
            }

            device_layouts.push(DeviceLayout {
                key: dev.key.clone(),
                name: dev.name.clone(),
                kind: dev.kind.clone(),
                range: dev_start..points.len(),
                channels,
            });
        }

        Self {
            devices: device_layouts,
            points,
            slots,
        }
    }

    /// Raw pixel coordinates for the sampler script: `[x0, y0, x1, y1, ...]`.
    pub fn packed_points(&self) -> Vec<u16> {
        let mut out = Vec::with_capacity(self.points.len() * 2);
        for p in &self.points {
            out.push(p.x);
            out.push(p.y);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desc(key: &str, channels: &[(&str, usize)]) -> DeviceDescriptor {
        DeviceDescriptor {
            key: key.into(),
            name: key.into(),
            kind: "test".into(),
            channels: channels
                .iter()
                .map(|(n, l)| ChannelDescriptor {
                    name: (*n).into(),
                    leds: *l, max_leds: 0
                })
                .collect(),
        }
    }

    #[test]
    fn every_led_gets_a_unique_in_bounds_point() {
        let devices = vec![
            desc("keyboard", &[("Keyboard", 1)]),
            desc("board", &[("ARGB 1", 60), ("ARGB 2", 60), ("ARGB 3", 60)]),
        ];
        let layout = Layout::build(&devices);
        assert_eq!(layout.total_leds(), 181);
        assert_eq!(layout.points.len(), layout.slots.len());
        for p in &layout.points {
            assert!(p.x < CANVAS_W, "x out of bounds: {p:?}");
            assert!(p.y < CANVAS_H, "y out of bounds: {p:?}");
        }
        assert_eq!(layout.devices[0].range, 0..1);
        assert_eq!(layout.devices[1].range, 1..181);
        assert_eq!(layout.devices[1].channels[0].slots, 1..61);
        assert_eq!(layout.devices[1].channels[2].slots, 121..181);
    }

    #[test]
    fn single_led_samples_canvas_centre_x() {
        let layout = Layout::build(&[desc("kb", &[("Keyboard", 1)])]);
        assert_eq!(layout.points[0].x, CANVAS_W / 2);
    }

}

#[cfg(test)]
mod port_tests {
    use super::*;

    #[test]
    fn a_port_is_as_long_as_what_is_added_to_it() {
        let mut devices = vec![DeviceDescriptor {
            key: "k".into(),
            name: "Board".into(),
            kind: "motherboard".into(),
            channels: vec![ChannelDescriptor { name: "P".into(), leds: 1, max_leds: 40 }],
        }];
        let key = channel_config_key("k", "P");
        let mut cfg = LayoutConfig::default_for(&devices);
        assert!(cfg.port_devices(&key).is_empty());

        cfg.add_port_device(&key, "Fan", 16, PlacementShape::Ring);
        cfg.add_port_device(&key, "Strip", 30, PlacementShape::Line);
        assert_eq!(cfg.port_devices(&key).len(), 2);
        cfg.fit_ports(&mut devices);
        assert_eq!(devices[0].channels[0].leds, 40);

        cfg.resize_port_device(&key, "added-2", 100, 40);
        assert_eq!(cfg.port_devices(&key)[1].leds, 24);
        cfg.remove_port_device(&key, "added-1");
        cfg.remove_port_device(&key, "added-2");
        cfg.fit_ports(&mut devices);
        assert_eq!(devices[0].channels[0].leds, 1);
    }

    #[test]
    fn an_added_device_starts_where_the_one_before_it_ends() {
        let mut cfg = LayoutConfig::default();
        for leds in [24, 30, 12] {
            cfg.add_port_device("k", "Fan", leds, PlacementShape::Ring);
        }
        assert_eq!(cfg.port_device_range("k", "added-1"), Some(0..24));
        assert_eq!(cfg.port_device_range("k", "added-3"), Some(54..66));
        cfg.remove_port_device("k", "added-1");
        assert_eq!(cfg.port_device_range("k", "added-3"), Some(30..42));
        assert_eq!(cfg.port_device_range("k", "added-1"), None);
        assert_eq!(cfg.port_device_range("other", "added-3"), None);
    }

    #[test]
    fn added_devices_can_be_reordered_and_moved_to_another_port() {
        let mut cfg = LayoutConfig::default();
        for leds in [10, 11, 12] {
            cfg.add_port_device("a", "Fan", leds, PlacementShape::Ring);
        }
        cfg.add_port_device("b", "Fan", 20, PlacementShape::Ring);
        let leds = |cfg: &LayoutConfig, key: &str| -> Vec<usize> {
            cfg.port_devices(key).iter().map(|c| c.leds).collect()
        };
        cfg.move_port_device("a", "added-1", "a", Some("added-3"), 126);
        assert_eq!(leds(&cfg, "a"), [11, 12, 10]);
        cfg.move_port_device("a", "added-1", "a", Some("added-2"), 126);
        assert_eq!(leds(&cfg, "a"), [10, 11, 12]);
        // No room: nothing moves.
        cfg.move_port_device("a", "added-1", "b", None, 29);
        assert_eq!(leds(&cfg, "b"), [20]);
        cfg.move_port_device("a", "added-1", "b", Some("added-1"), 126);
        assert_eq!(leds(&cfg, "a"), [11, 12]);
        assert_eq!(leds(&cfg, "b"), [10, 20]);
        let ids: Vec<&str> = cfg.port_devices("b").iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["added-2", "added-1"]);
    }

    #[test]
    fn an_added_device_can_be_renamed_but_not_blanked() {
        let mut cfg = LayoutConfig::default();
        cfg.add_port_device("k", "Fan", 16, PlacementShape::Ring);
        cfg.rename_port_device("k", "added-1", "Top fan");
        cfg.rename_port_device("k", "added-1", "  ");
        assert_eq!(cfg.port_devices("k")[0].name, "Top fan");
    }

    #[test]
    fn a_moved_device_keeps_its_strips() {
        let mut cfg = LayoutConfig::default();
        cfg.add_port_device("added:1:Channel 2", "Fan", 16, PlacementShape::Ring);
        cfg.add_port_device("added:10:Channel 1", "Fan", 8, PlacementShape::Ring);
        let mut store = LayoutPresetStore {
            active: "Default".into(),
            presets: BTreeMap::from([("Default".to_string(), cfg)]),
        };
        store.move_device("added:1", "nollie:a");
        let cfg = store.active_config();
        assert_eq!(cfg.port_devices("nollie:a:Channel 2")[0].leds, 16);
        assert!(cfg.port_devices("added:1:Channel 2").is_empty());
        assert_eq!(cfg.port_devices("added:10:Channel 1")[0].leds, 8);
    }
}
