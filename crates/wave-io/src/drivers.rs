//! Device drivers and discovery.
//!
//! Motherboards, memory and graphics cards through `frugalrgb-core`, and the
//! Nollie 8 LED controller over USB.

use std::time::Duration;

use wave_core::{DeviceDescriptor, Rgb};

use crate::hid::HidDeviceInfo;

/// A driver consumes exactly `descriptor.channels` worth of colors (one `Rgb`
/// per LED, channels concatenated in descriptor order).
pub trait DeviceDriver: Send {
    fn descriptor(&self) -> &DeviceDescriptor;
    fn init(&mut self) -> Result<(), String>;
    fn write_frame(&mut self, colors: &[Rgb]) -> Result<(), String>;
    /// Lights one channel in `colour` and the rest dark, so the user can see
    /// what is plugged into it. A port is lit over all the LEDs it can have,
    /// as it may have nothing added to it yet.
    fn identify(&mut self, channel: usize, colour: Rgb) -> Result<(), String> {
        let mut colors = Vec::new();
        for (i, c) in self.descriptor().channels.iter().enumerate() {
            let c_colour = if i == channel { colour } else { Rgb::BLACK };
            colors.extend(std::iter::repeat(c_colour).take(c.leds));
        }
        self.write_frame(&colors)
    }
    /// The ports are now this many LEDs long, in channel order.
    fn resize(&mut self, _lengths: &[usize]) {}
    /// Called once when the writer thread stops (clean exit, Ctrl+C, ...).
    fn shutdown(&mut self);
    /// Shortest time between two frame writes. Buses whose writes cost CPU
    /// time set this; newer frames replace older ones
    /// while the writer waits.
    fn min_frame_interval(&self) -> Duration {
        Duration::ZERO
    }
    /// The same limit in Low CPU mode.
    fn low_cpu_interval(&self) -> Duration {
        self.min_frame_interval()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriverKind {
    /// Driven by `frugalrgb-core`.
    Frugal,
    /// Nollie 8 over USB HID.
    Nollie,
}

impl DriverKind {
    pub fn label(self) -> &'static str {
        match self {
            DriverKind::Frugal => "frugal",
            DriverKind::Nollie => "nollie",
        }
    }
}

/// How a discovered device is reached.
#[derive(Clone, Debug)]
pub enum Transport {
    /// HID collection.
    Hid(HidDeviceInfo),
    /// A device held by the `frugal` scan.
    Frugal { key: String },
}

/// A device that matches a driver we know how to talk to.
#[derive(Clone, Debug)]
pub struct DiscoveredDevice {
    pub transport: Transport,
    pub kind: DriverKind,
    pub descriptor: DeviceDescriptor,
}

impl DiscoveredDevice {
    pub fn source(&self) -> String {
        match &self.transport {
            Transport::Hid(h) => h.short_id(),
            Transport::Frugal { .. } => "frugalRGB".into(),
        }
    }
}

/// Devices that stay off until the user switches them on. Switching one off
/// releases it.
pub fn opt_in(key: &str) -> bool {
    // Lightly tested hardware support waits for the user too.
    key.starts_with("frugal:") || key.starts_with("nollie:")
}

/// A channel that got shorter since `sent` is padded with black up to what it
/// was, so the LEDs it lost go out.
pub fn pad_shrunk(lengths: &[usize], sent: &[usize], colors: &[Rgb]) -> (Vec<usize>, Vec<Rgb>) {
    let mut rest = colors;
    let mut padded = Vec::new();
    let wide = lengths
        .iter()
        .enumerate()
        .map(|(i, &length)| {
            let (mine, after) = rest.split_at(length.min(rest.len()));
            rest = after;
            let wide = length.max(sent.get(i).copied().unwrap_or(0));
            padded.extend_from_slice(mine);
            padded.extend(std::iter::repeat(Rgb::BLACK).take(wide - mine.len()));
            wide
        })
        .collect();
    (wide, padded)
}

pub fn total_leds(d: &DeviceDescriptor) -> usize {
    d.channels.iter().map(|c| c.leds).sum()
}

/// Devices driven over USB or a system bus. The `frugal` scan lists its own.
pub fn discover() -> Vec<DiscoveredDevice> {
    crate::nollie::discover()
}

pub fn open_driver(d: &DiscoveredDevice) -> Result<Box<dyn DeviceDriver>, String> {
    match d.kind {
        DriverKind::Frugal => Ok(Box::new(crate::frugal::FrugalDriver::open(d)?)),
        DriverKind::Nollie => Ok(Box::new(crate::nollie::NollieDriver::open(d)?)),
    }
}
