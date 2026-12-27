//! Device drivers and discovery.
//!
//! Motherboards, memory and graphics cards through `frugalrgb-core`, and the
//! Nollie 8 LED controller over USB.

use std::ops::Range;
use std::time::Duration;

use wave_core::{DeviceDescriptor, Rgb};

use crate::hid::HidDeviceInfo;

/// The LEDs to light so the user can see where they are: a whole channel, or
/// one device on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spot {
    channel: usize,
    start: usize,
    end: usize,
}

impl Spot {
    /// All of a channel, however long it is.
    pub fn channel(channel: usize) -> Self {
        Self::part(channel, 0..usize::MAX)
    }

    /// Only these LEDs of a channel.
    pub fn part(channel: usize, leds: Range<usize>) -> Self {
        Self {
            channel,
            start: leds.start,
            end: leds.end,
        }
    }

    /// A frame for channels of these lengths with only this spot lit.
    pub fn frame(self, lengths: &[usize], colour: Rgb) -> Vec<Rgb> {
        let mut colors = Vec::with_capacity(lengths.iter().sum());
        for (channel, &length) in lengths.iter().enumerate() {
            colors.extend((0..length).map(|led| {
                if channel == self.channel && (self.start..self.end).contains(&led) {
                    colour
                } else {
                    Rgb::BLACK
                }
            }));
        }
        colors
    }

    /// The channel's length raised to all the LEDs it can have, as it may have
    /// nothing added to it yet. The other channels keep theirs.
    pub fn lengths(self, d: &DeviceDescriptor) -> Vec<usize> {
        let lit = |i| i == self.channel;
        d.channels
            .iter()
            .enumerate()
            .map(|(i, c)| if lit(i) { c.leds.max(c.max_leds) } else { c.leds })
            .collect()
    }
}

/// A driver consumes exactly `descriptor.channels` worth of colors (one `Rgb`
/// per LED, channels concatenated in descriptor order).
pub trait DeviceDriver: Send {
    fn descriptor(&self) -> &DeviceDescriptor;
    fn init(&mut self) -> Result<(), String>;
    fn write_frame(&mut self, colors: &[Rgb]) -> Result<(), String>;
    /// Lights one spot in `colour` and everything else dark, so the user can
    /// see what it is.
    fn identify(&mut self, spot: Spot, colour: Rgb) -> Result<(), String> {
        let lengths: Vec<usize> = self.descriptor().channels.iter().map(|c| c.leds).collect();
        self.write_frame(&spot.frame(&lengths, colour))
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
    /// Anything the user's OpenRGB has, over its local server.
    OpenRgb,
}

impl DriverKind {
    pub fn label(self) -> &'static str {
        match self {
            DriverKind::Frugal => "frugal",
            DriverKind::Nollie => "nollie",
            DriverKind::OpenRgb => "openrgb",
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
    /// A device held by an OpenRGB server.
    OpenRgb(std::net::SocketAddr),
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
            Transport::OpenRgb(_) => "OpenRGB".into(),
        }
    }
}

/// Devices that stay off until the user switches them on. Switching one off
/// releases it.
pub fn opt_in(key: &str) -> bool {
    // Lightly tested hardware support waits for the user too.
    key.starts_with("frugal:") || key.starts_with("nollie:")
        || key.starts_with(crate::openrgb::PREFIX)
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
        DriverKind::OpenRgb => Ok(Box::new(crate::openrgb::OpenRgbDriver::open(d)?)),
    }
}

#[cfg(test)]
mod spot_tests {
    use super::*;

    const W: Rgb = Rgb::WHITE;
    const B: Rgb = Rgb::BLACK;

    #[test]
    fn a_channel_spot_lights_all_of_it_and_nothing_else() {
        assert_eq!(Spot::channel(1).frame(&[2, 3, 1], W), [B, B, W, W, W, B]);
    }

    #[test]
    fn a_part_lights_only_its_own_leds() {
        assert_eq!(Spot::part(1, 1..3).frame(&[2, 4], W), [B, B, B, W, W, B]);
        // A part that reaches past the end stays on its own channel.
        assert_eq!(Spot::part(0, 1..9).frame(&[2, 2], W), [B, W, B, B]);
    }
}
