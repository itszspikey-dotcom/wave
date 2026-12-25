//! Motherboards, memory and graphics cards driven by `frugalrgb-core`
//! (AGPL-3.0, https://github.com/liuwang97/frugalRGB).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use frugalrgb_core::{Controller, LedWrite, Mode, ZoneWrite};
use wave_core::{ChannelDescriptor, DeviceDescriptor, Rgb};

use crate::drivers::{pad_shrunk, DeviceDriver, DiscoveredDevice, DriverKind, Spot, Transport};

type Shared = Arc<Mutex<Box<dyn Controller>>>;

/// What the last scan found. A driver that is reopened, for example after
/// sleep, takes the same controller again.
static FOUND: Mutex<BTreeMap<String, Shared>> = Mutex::new(BTreeMap::new());

/// The zones to colour one by one: the real ones, or the "all" zone of a
/// device that has no other. A motherboard keeps its "all" zone too, first,
/// as some have lights that no single zone reaches; the others then paint
/// over it.
/// Each with its name and how many LEDs it can colour one by one.
fn zones(controller: &dyn Controller) -> Vec<(u8, String, u16)> {
    let all = controller.zones();
    let name = controller.name();
    let board = !name.contains("DRAM") && !name.contains("DDR") && !name.contains("GPU");
    let keep_all = board || all.iter().all(|z| z.is_all);
    all.iter()
        .filter(|z| keep_all || !z.is_all)
        .map(|z| (z.id, z.name.clone(), if z.strip || z.is_all { 0 } else { z.leds }))
        .collect()
}

fn describe(key: &str, controller: &dyn Controller) -> DiscoveredDevice {
    let name = controller.name().to_string();
    let kind = if name.contains("DRAM") || name.contains("DDR") {
        "ram"
    } else if name.contains("GPU") || name.contains("RTX") {
        "gpu"
    } else {
        "motherboard"
    };
    DiscoveredDevice {
        transport: Transport::Frugal { key: key.into() },
        kind: DriverKind::Frugal,
        descriptor: DeviceDescriptor {
            key: key.into(),
            name,
            kind: kind.into(),
            channels: zones(controller)
                .into_iter()
                .map(|(_, name, max)| ChannelDescriptor {
                    name,
                    leds: 1,
                    max_leds: max.into(),
                })
                .collect(),
        },
    }
}

/// Scans for hardware. Nothing is lit until a device is switched on.
pub fn discover() -> Vec<DiscoveredDevice> {
    let mut found = FOUND.lock().unwrap_or_else(PoisonError::into_inner);
    // Let go of the old handles before opening the devices again.
    found.clear();
    let mut devices = Vec::new();
    for controller in frugalrgb_core::detect::detect_all() {
        let name = controller.name().to_string();
        let mut key = format!("frugal:{name}");
        let mut n = 2;
        while found.contains_key(&key) {
            key = format!("frugal:{name} {n}");
            n += 1;
        }
        devices.push(describe(&key, controller.as_ref()));
        found.insert(key, Arc::new(Mutex::new(controller)));
    }
    devices
}

pub struct FrugalDriver {
    descriptor: DeviceDescriptor,
    controller: Shared,
    zones: Vec<u8>,
    last: Vec<Rgb>,
    /// How far down each channel the device may be lit.
    sent: Vec<usize>,
}

impl FrugalDriver {
    pub fn open(d: &DiscoveredDevice) -> Result<Self, String> {
        let controller = FOUND
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&d.descriptor.key)
            .cloned()
            .ok_or_else(|| "device is gone; scan again".to_string())?;
        Ok(Self::new(d.descriptor.clone(), controller))
    }

    fn new(descriptor: DeviceDescriptor, controller: Shared) -> Self {
        let zones = zones(controller.lock().unwrap_or_else(PoisonError::into_inner).as_ref())
            .into_iter()
            .map(|(id, _, _)| id)
            .collect();
        Self {
            descriptor,
            controller,
            zones,
            last: Vec::new(),
            sent: Vec::new(),
        }
    }

    fn write(&self, writes: &[ZoneWrite]) -> Result<(), String> {
        self.controller
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .write_zones(writes)
            .map_err(|e| e.to_string())
    }
}

impl DeviceDriver for FrugalDriver {
    fn descriptor(&self) -> &DeviceDescriptor {
        &self.descriptor
    }

    fn init(&mut self) -> Result<(), String> {
        self.last.clear();
        self.controller
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .set_mode(Mode::Static, 0)
            .map_err(|e| e.to_string())
    }

    fn write_frame(&mut self, colors: &[Rgb]) -> Result<(), String> {
        if colors == self.last.as_slice() {
            return Ok(());
        }
        let mut whole = Vec::new();
        let mut each = Vec::new();
        let lengths: Vec<usize> = self.descriptor.channels.iter().map(|c| c.leds).collect();
        let (wide, padded) = pad_shrunk(&lengths, &self.sent, colors);
        let mut rest = padded.as_slice();
        for (&zone, &leds) in self.zones.iter().zip(&wide) {
            let (mine, after) = rest.split_at(leds.min(rest.len()));
            rest = after;
            match mine {
                [] => {}
                [c] => whole.push(ZoneWrite::lit(zone, [c.r, c.g, c.b])),
                many => each.push(LedWrite {
                    zone,
                    leds: many.iter().map(|c| [c.r, c.g, c.b]).collect(),
                }),
            }
        }
        let mut controller = self.controller.lock().unwrap_or_else(PoisonError::into_inner);
        if each.is_empty() {
            controller.write_zones(&whole)
        } else {
            controller.write_leds(&whole, &each)
        }
        .map_err(|e| e.to_string())?;
        drop(controller);
        self.sent = lengths;
        self.last = colors.to_vec();
        Ok(())
    }

    fn identify(&mut self, spot: Spot, colour: Rgb) -> Result<(), String> {
        let kept: Vec<usize> = self.descriptor.channels.iter().map(|c| c.leds).collect();
        let lengths = spot.lengths(&self.descriptor);
        self.resize(&lengths);
        let result = self.write_frame(&spot.frame(&lengths, colour));
        self.resize(&kept);
        result
    }

    // The next frame is written even if it matches the one before this.
    fn resize(&mut self, lengths: &[usize]) {
        for (c, &leds) in self.descriptor.channels.iter_mut().zip(lengths) {
            c.leds = leds;
        }
        self.last.clear();
    }

    fn shutdown(&mut self) {
        let dark: Vec<ZoneWrite> = self.zones.iter().map(|&z| ZoneWrite::off(z)).collect();
        let _ = self.write(&dark);
    }

    // Memory and board buses are slow.
    fn min_frame_interval(&self) -> Duration {
        Duration::from_millis(66)
    }

    fn low_cpu_interval(&self) -> Duration {
        Duration::from_millis(250)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frugalrgb_core::{Correction, Zone};

    struct Fake {
        zones: Vec<Zone>,
        sent: Arc<Mutex<Vec<ZoneWrite>>>,
    }

    impl Controller for Fake {
        fn name(&self) -> &str {
            "Fake DDR5"
        }
        fn zones(&self) -> &[Zone] {
            &self.zones
        }
        fn supported_modes(&self) -> &'static [Mode] {
            &[Mode::Static]
        }
        fn hardware_animates(&self, _: Mode) -> bool {
            false
        }
        fn set_correction(&mut self, _: Correction) {}
        fn set_mode(&mut self, _: Mode, _: u8) -> frugalrgb_core::Result<()> {
            Ok(())
        }
        fn write_zones(&mut self, zones: &[ZoneWrite]) -> frugalrgb_core::Result<()> {
            self.sent.lock().unwrap().extend_from_slice(zones);
            Ok(())
        }
    }

    #[test]
    fn each_real_zone_gets_its_own_colour_and_goes_dark_on_exit() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let fake: Box<dyn Controller> = Box::new(Fake {
            zones: vec![Zone::all(0, "All"), Zone::new(1, "A"), Zone::new(2, "B")],
            sent: sent.clone(),
        });
        let device = describe("frugal:x", fake.as_ref());
        assert_eq!(device.descriptor.kind, "ram");
        assert_eq!(device.descriptor.channels.len(), 2);
        let mut driver = FrugalDriver::new(device.descriptor, Arc::new(Mutex::new(fake)));
        let (red, blue) = (Rgb::new(255, 0, 0), Rgb::new(0, 0, 255));
        driver.write_frame(&[red, blue]).unwrap();
        driver.write_frame(&[red, blue]).unwrap();
        driver.shutdown();
        assert_eq!(
            *sent.lock().unwrap(),
            [
                ZoneWrite::lit(1, [255, 0, 0]),
                ZoneWrite::lit(2, [0, 0, 255]),
                ZoneWrite::off(1),
                ZoneWrite::off(2),
            ]
        );
    }

    #[test]
    fn a_port_with_several_leds_is_coloured_one_by_one() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let strips = Arc::new(Mutex::new(Vec::new()));
        let fake: Box<dyn Controller> = Box::new(Ports {
            zones: vec![Zone::new(5, "D_LED1").addressable(256)],
            whole: sent.clone(),
            each: strips.clone(),
        });
        let mut device = describe("frugal:y", fake.as_ref());
        assert_eq!(device.descriptor.channels[0].max_leds, 256);
        device.descriptor.channels[0].leds = 2;
        let mut driver = FrugalDriver::new(device.descriptor, Arc::new(Mutex::new(fake)));
        driver
            .write_frame(&[Rgb::new(1, 2, 3), Rgb::new(4, 5, 6)])
            .unwrap();
        assert!(sent.lock().unwrap().is_empty());
        assert_eq!(strips.lock().unwrap()[0].leds, [[1, 2, 3], [4, 5, 6]]);
    }

    #[test]
    fn identifying_one_strip_lights_only_its_leds_and_the_port_keeps_its_length() {
        let strips = Arc::new(Mutex::new(Vec::new()));
        let fake: Box<dyn Controller> = Box::new(Ports {
            zones: vec![Zone::new(5, "D_LED1").addressable(256)],
            whole: Default::default(),
            each: strips.clone(),
        });
        let mut device = describe("frugal:z", fake.as_ref());
        device.descriptor.channels[0].leds = 8;
        let mut driver = FrugalDriver::new(device.descriptor, Arc::new(Mutex::new(fake)));
        driver.identify(Spot::part(0, 3..5), Rgb::WHITE).unwrap();
        let leds = strips.lock().unwrap()[0].leds.clone();
        assert_eq!(leds.len(), 256);
        let lit: Vec<usize> = (0..256).filter(|&i| leds[i] == [255; 3]).collect();
        assert_eq!(lit, [3, 4]);
        assert_eq!(driver.descriptor().channels[0].leds, 8);
    }

    struct Ports {
        zones: Vec<Zone>,
        whole: Arc<Mutex<Vec<ZoneWrite>>>,
        each: Arc<Mutex<Vec<LedWrite>>>,
    }

    impl Controller for Ports {
        fn name(&self) -> &str {
            "Board"
        }
        fn zones(&self) -> &[Zone] {
            &self.zones
        }
        fn supported_modes(&self) -> &'static [Mode] {
            &[Mode::Static]
        }
        fn hardware_animates(&self, _: Mode) -> bool {
            false
        }
        fn set_correction(&mut self, _: Correction) {}
        fn set_mode(&mut self, _: Mode, _: u8) -> frugalrgb_core::Result<()> {
            Ok(())
        }
        fn write_zones(&mut self, zones: &[ZoneWrite]) -> frugalrgb_core::Result<()> {
            self.whole.lock().unwrap().extend_from_slice(zones);
            Ok(())
        }
        fn write_leds(&mut self, _: &[ZoneWrite], leds: &[LedWrite]) -> frugalrgb_core::Result<()> {
            self.each.lock().unwrap().extend_from_slice(leds);
            Ok(())
        }
    }
}
