//! Places the items of a layout on the canvas, either by their type ("Auto
//! arrange") or by where the user says they sit in the case ("Guided setup").
//!
//! The canvas is the case seen through its side glass: rear on the left, front
//! on the right.

use crate::layout::{
    channel_config_key, ComponentPlacement, DeviceDescriptor, LayoutConfig, PlacementShape,
    CANVAS_H, CANVAS_W,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Top,
    Rear,
    Middle,
    Front,
    Bottom,
}

impl Zone {
    const ALL: [Zone; 5] = [
        Zone::Top,
        Zone::Rear,
        Zone::Middle,
        Zone::Front,
        Zone::Bottom,
    ];

    /// `(x, y, width, height)` of the zone on the canvas.
    fn region(self) -> (f32, f32, f32, f32) {
        let (w, h) = (CANVAS_W as f32, CANVAS_H as f32);
        let (edge_w, edge_h) = (70., 50.);
        match self {
            Zone::Top => (0., 0., w, edge_h),
            Zone::Bottom => (0., h - edge_h, w, edge_h),
            Zone::Rear => (0., edge_h, edge_w, h - 2. * edge_h),
            Zone::Front => (w - edge_w, edge_h, edge_w, h - 2. * edge_h),
            Zone::Middle => (edge_w, edge_h, w - 2. * edge_w, h - 2. * edge_h),
        }
    }

    /// Items in the side zones are stacked; elsewhere they sit side by side.
    fn stacks(self) -> bool {
        matches!(self, Zone::Rear | Zone::Front)
    }
}

/// Order matters: it is the top-to-bottom order of rows in the middle zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ItemKind {
    Ram,
    Gpu,
    Board,
    Ring,
    Strip,
}

/// One thing the user can point at: a fan, a strip, a RAM stick, a card.
#[derive(Clone, Debug)]
pub struct Item {
    pub name: String,
    pub kind: ItemKind,
    /// `(channel config key, index of the placement in that channel)`. A
    /// graphics card has one per zone, everything else exactly one.
    members: Vec<(String, usize)>,
    /// Indexes of its LEDs in a frame.
    pub slots: Vec<usize>,
}

/// Adds a placement for any channel that has none, so it can be arranged.
fn complete(config: &LayoutConfig, devices: &[DeviceDescriptor]) -> LayoutConfig {
    let mut out = config.clone();
    for device in devices {
        for channel in &device.channels {
            let list = out
                .components
                .entry(channel_config_key(&device.key, &channel.name))
                .or_default();
            if list.is_empty() {
                list.push(ComponentPlacement {
                    id: "auto".into(),
                    name: format!("{} {}", device.name, channel.name),
                    leds: channel.leds.max(1),
                    x: 0.,
                    y: 0.,
                    w: 60.,
                    h: 12.,
                    rotation: 0.,
                    shape: PlacementShape::Line,
                    reverse: false,
                    flip_x: false,
                    flip_y: false,
                    brightness: 100,
                    coords: Vec::new(),
                });
            }
        }
    }
    out
}

/// The items of the connected devices, in frame order.
pub fn items(config: &LayoutConfig, devices: &[DeviceDescriptor]) -> Vec<Item> {
    let config = complete(config, devices);
    let mut out: Vec<Item> = Vec::new();
    let mut slot = 0;
    for device in devices {
        let whole = device.kind.eq_ignore_ascii_case("gpu");
        let device_start = out.len();
        for channel in &device.channels {
            let key = channel_config_key(&device.key, &channel.name);
            let leds = channel.leds.max(1);
            let mut filled = 0;
            for (index, part) in config.components[&key].iter().enumerate() {
                let take = part.leds.max(1).min(leds - filled);
                if take == 0 {
                    break;
                }
                let slots = slot + filled..slot + filled + take;
                filled += take;
                if whole && out.len() > device_start {
                    let item = &mut out[device_start];
                    item.members.push((key.clone(), index));
                    item.slots.extend(slots);
                    continue;
                }
                let kind = match device.kind.to_ascii_lowercase().as_str() {
                    "ram" => ItemKind::Ram,
                    "gpu" => ItemKind::Gpu,
                    "motherboard" => ItemKind::Board,
                    _ if part.shape == PlacementShape::Ring => ItemKind::Ring,
                    _ => ItemKind::Strip,
                };
                out.push(Item {
                    name: part.name.clone(),
                    kind,
                    members: vec![(key.clone(), index)],
                    slots: slots.collect(),
                });
            }
            slot += leds;
        }
    }
    out
}

/// Where each item goes when nobody has said where it really is.
pub fn guess_zones(items: &[Item]) -> Vec<Option<Zone>> {
    const RINGS: [Zone; 11] = [
        Zone::Top,
        Zone::Top,
        Zone::Top,
        Zone::Top,
        Zone::Bottom,
        Zone::Bottom,
        Zone::Bottom,
        Zone::Front,
        Zone::Front,
        Zone::Rear,
        Zone::Rear,
    ];
    const STRIPS: [Zone; 3] = [Zone::Front, Zone::Rear, Zone::Bottom];
    let (mut rings, mut strips) = (0, 0);
    items
        .iter()
        .map(|item| {
            Some(match item.kind {
                ItemKind::Ram | ItemKind::Gpu | ItemKind::Board => Zone::Middle,
                ItemKind::Ring => {
                    rings += 1;
                    RINGS[(rings - 1) % RINGS.len()]
                }
                ItemKind::Strip => {
                    strips += 1;
                    STRIPS[(strips - 1) % STRIPS.len()]
                }
            })
        })
        .collect()
}

/// Moves a placement into the cell `(x, y, w, h)`.
fn fit(part: &mut ComponentPlacement, kind: ItemKind, stacked: bool, cell: (f32, f32, f32, f32)) {
    let (x, y, w, h) = cell;
    let (cx, cy) = (x + w / 2., y + h / 2.);
    // Ring and grid keep their shape; lines are turned to suit the cell.
    let upright = match kind {
        ItemKind::Ram => true,
        ItemKind::Strip => stacked,
        _ => false,
    };
    let (width, height) = match kind {
        ItemKind::Ring => {
            let side = w.min(h) - 4.;
            (side, side)
        }
        // For an upright line the width is its length.
        ItemKind::Ram | ItemKind::Strip if upright => ((h - 4.).min(2. * cx.min(320. - cx)), 12.),
        ItemKind::Ram | ItemKind::Strip => (w - 8., 12.),
        ItemKind::Gpu => (w - 8., 20.),
        ItemKind::Board => ((w - 8.).min(60.), 12.),
    };
    part.w = width;
    part.h = height;
    part.x = cx - width.max(12.) / 2.;
    part.y = cy - height.max(10.) / 2.;
    part.rotation = if upright { 90. } else { 0. };
    part.flip_x = false;
    part.flip_y = false;
    part.clamp_to_canvas();
}

/// A copy of `config` with each item moved into its zone. `zones` matches
/// [`items`] one for one; `None` leaves that item where it is.
pub fn arrange(
    config: &LayoutConfig,
    devices: &[DeviceDescriptor],
    zones: &[Option<Zone>],
) -> LayoutConfig {
    let mut out = complete(config, devices);
    let items = items(config, devices);
    for zone in Zone::ALL {
        let here: Vec<&Item> = items
            .iter()
            .zip(zones)
            .filter(|(_, z)| **z == Some(zone))
            .map(|(item, _)| item)
            .collect();
        if here.is_empty() {
            continue;
        }
        // The middle holds a row per type; other zones are a single run.
        let rows: Vec<Vec<&Item>> = if zone == Zone::Middle {
            let mut kinds: Vec<ItemKind> = here.iter().map(|i| i.kind).collect();
            kinds.sort();
            kinds.dedup();
            kinds
                .into_iter()
                .map(|k| here.iter().copied().filter(|i| i.kind == k).collect())
                .collect()
        } else {
            vec![here]
        };
        let (x, y, w, h) = zone.region();
        // RAM sticks stand upright, so their row gets the most height.
        let weight = |row: &Vec<&Item>| if row[0].kind == ItemKind::Ram { 2.5 } else { 1. };
        let total: f32 = rows.iter().map(weight).sum();
        let mut top = y;
        for row in &rows {
            let row_h = h * weight(row) / total;
            let n = row.len() as f32;
            for (i, item) in row.iter().enumerate() {
                let i = i as f32;
                let cell = if zone.stacks() {
                    (x, top + i * row_h / n, w, row_h / n)
                } else if item.kind == ItemKind::Ram {
                    // Sticks sit close together, as they do on the board.
                    let step = 18.;
                    (x + w / 2. + (i - n / 2.) * step, top, step, row_h)
                } else {
                    (x + i * w / n, top, w / n, row_h)
                };
                for (key, index) in &item.members {
                    if let Some(part) = out.components.get_mut(key).and_then(|l| l.get_mut(*index)) {
                        fit(part, item.kind, zone.stacks(), cell);
                    }
                }
            }
            top += row_h;
        }
    }
    out
}

/// A drag across the canvas, from its start to its end.
pub type Drag = ((f32, f32), (f32, f32));

/// A copy of `config` with each item drawn where it was dragged: rings from
/// the centre outwards, everything else from its first LED to its last.
/// `drags` matches [`items`] one for one; `None` leaves that item alone.
pub fn place(
    config: &LayoutConfig,
    devices: &[DeviceDescriptor],
    drags: &[Option<Drag>],
) -> LayoutConfig {
    let mut out = complete(config, devices);
    for (item, drag) in items(config, devices).iter().zip(drags) {
        let Some((from, to)) = *drag else {
            continue;
        };
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let length = dx.hypot(dy);
        // A card's zones share the line, one segment each.
        let parts = item.members.len() as f32;
        for (i, (key, index)) in item.members.iter().enumerate() {
            let Some(part) = out.components.get_mut(key).and_then(|l| l.get_mut(*index)) else {
                continue;
            };
            let (width, height, centre) = if item.kind == ItemKind::Ring {
                // A ring is drawn at 0.42 of its box from the centre.
                let side = length / 0.42;
                (side, side, from)
            } else {
                part.shape = PlacementShape::Line;
                part.coords.clear();
                let t = (i as f32 + 0.5) / parts;
                (length / parts, 12., (from.0 + dx * t, from.1 + dy * t))
            };
            part.rotation = if item.kind == ItemKind::Ring {
                0.
            } else {
                dy.atan2(dx).to_degrees()
            };
            part.w = width;
            part.h = height;
            part.x = centre.0 - width.clamp(12., CANVAS_W as f32) / 2.;
            part.y = centre.1 - height.clamp(10., CANVAS_H as f32) / 2.;
            part.reverse = false;
            part.flip_x = false;
            part.flip_y = false;
            part.clamp_to_canvas();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{ChannelDescriptor, Layout};

    fn device(key: &str, kind: &str, channels: &[(&str, usize)]) -> DeviceDescriptor {
        DeviceDescriptor {
            key: key.into(),
            name: key.into(),
            kind: kind.into(),
            channels: channels
                .iter()
                .map(|&(name, leds)| ChannelDescriptor {
                    name: name.into(),
                    leds, max_leds: 0
                })
                .collect(),
        }
    }

    fn rig() -> Vec<DeviceDescriptor> {
        vec![
            device("gpu", "gpu", &[("Fan", 1), ("Logo", 1)]),
            device("ram-a", "ram", &[("LEDs", 10)]),
            device("ram-b", "ram", &[("LEDs", 10)]),
            device("hub", "controller", &[("Channel 1", 24)]),
        ]
    }

    /// Mean sample position of an item's LEDs.
    fn centre(config: &LayoutConfig, devices: &[DeviceDescriptor], item: &Item) -> (f32, f32) {
        let layout = Layout::build_with_config(devices, config);
        let n = item.slots.len() as f32;
        let sum = item.slots.iter().fold((0., 0.), |(x, y), &s| {
            let p = layout.points[s];
            (x + p.x as f32, y + p.y as f32)
        });
        (sum.0 / n, sum.1 / n)
    }

    #[test]
    fn a_graphics_card_is_one_item_and_slots_follow_frame_order() {
        let got = items(&LayoutConfig::default(), &rig());
        let slots: Vec<_> = got.iter().map(|i| (i.kind, i.slots[0], i.slots.len())).collect();
        assert_eq!(
            slots,
            [
                (ItemKind::Gpu, 0, 2),
                (ItemKind::Ram, 2, 10),
                (ItemKind::Ram, 12, 10),
                (ItemKind::Strip, 22, 24),
            ]
        );
    }

    #[test]
    fn auto_arrange_stands_ram_above_the_card() {
        let devices = rig();
        let config = LayoutConfig::default();
        let list = items(&config, &devices);
        let out = arrange(&config, &devices, &guess_zones(&list));

        let gpu = centre(&out, &devices, &list[0]);
        let (a, b) = (
            centre(&out, &devices, &list[1]),
            centre(&out, &devices, &list[2]),
        );
        assert!(a.0 < b.0 && b.0 - a.0 < 25., "side by side: {a:?} {b:?}");
        assert!(a.1 < gpu.1, "RAM above the card: {a:?} {gpu:?}");
        let ram = &out.components["ram-a:LEDs"][0];
        assert_eq!((ram.rotation, ram.w >= 40.), (90., true));
    }

    #[test]
    fn a_drag_runs_a_strip_from_start_to_end_even_along_an_edge() {
        let devices = rig();
        let config = LayoutConfig::default();
        // An upright strip at the right edge, dragged from the bottom up.
        let drags = [None, None, None, Some(((310., 180.), (310., 20.)))];
        let out = place(&config, &devices, &drags);
        let layout = Layout::build_with_config(&devices, &out);
        let slots = &items(&config, &devices)[3].slots;
        let first = layout.points[slots[0]];
        let last = layout.points[slots[slots.len() - 1]];
        assert!(first.x.abs_diff(310) <= 1 && last.x.abs_diff(310) <= 1, "{first:?} {last:?}");
        assert!(first.y > 170 && last.y < 30, "{first:?} {last:?}");
    }

    #[test]
    fn a_drag_from_a_centre_sets_a_rings_place_and_size() {
        let devices = vec![device("hub", "controller", &[("Fan", 12)])];
        let mut config = complete(&LayoutConfig::default(), &devices);
        config.components.get_mut("hub:Fan").unwrap()[0].shape = PlacementShape::Ring;
        let out = place(&config, &devices, &[Some(((100., 80.), (130., 80.)))]);
        let layout = Layout::build_with_config(&devices, &out);
        for p in &layout.points {
            let r = (p.x as f32 - 100.).hypot(p.y as f32 - 80.);
            assert!((r - 30.).abs() < 1.5, "{p:?} is {r} from the centre");
        }
    }

    #[test]
    fn chosen_zones_are_respected_and_skipped_items_stay_put() {
        let devices = rig();
        let config = LayoutConfig::default();
        let list = items(&config, &devices);
        let zones = [Some(Zone::Bottom), Some(Zone::Rear), None, Some(Zone::Front)];
        let out = arrange(&config, &devices, &zones);

        assert!(centre(&out, &devices, &list[0]).1 > 150.);
        assert!(centre(&out, &devices, &list[1]).0 < 70.);
        assert!(centre(&out, &devices, &list[3]).0 > 250.);
        assert_eq!(
            out.components["ram-b:LEDs"],
            complete(&config, &devices).components["ram-b:LEDs"]
        );
    }
}
