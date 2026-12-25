//! Nollie 8 (v2) addressable LED controller over USB HID.
//!
//! The protocol follows OpenRGB's Nollie controller
//! (`Controllers/NollieController`, GPL-2.0-or-later, by cnn1236661, Adam Honse
//! and the OpenRGB contributors, <https://gitlab.com/CalcProgrammer1/OpenRGB>).
//! No other source was used.
//!
//! Every report is 65 bytes, report ID 0 first. A colour report carries a
//! packet number (`packet + channel * 6`) and up to 21 LEDs in green, red,
//! blue order. A report numbered `0xFF` shows what was sent.

use wave_core::{ChannelDescriptor, DeviceDescriptor, Rgb};

use crate::drivers::{pad_shrunk, DeviceDriver, DiscoveredDevice, DriverKind, Spot, Transport};
use crate::hid::{self, HidDeviceInfo, HidHandle};

const CHANNELS: usize = 8;
const MAX_LEDS: usize = 126;
const REPORT: usize = 65;
const LEDS_PER_REPORT: usize = 21;
const REPORTS_PER_CHANNEL: usize = MAX_LEDS / LEDS_PER_REPORT;
const SHOW: u8 = 0xFF;

/// Whether this collection is the lighting interface of an 8-channel Nollie:
/// original firmware, NollieOS 2, or NollieOS 2.1 (which puts it on
/// interface 2).
fn matches(h: &HidDeviceInfo) -> bool {
    let known = match (h.vendor_id, h.product_id) {
        (0x16D2 | 0x16D5, 0x1F01) => true,
        (0x16D5, 0x2A08) => h.interface == Some(2),
        _ => false,
    };
    known && usize::from(h.output_len) == REPORT
}

fn describe(h: HidDeviceInfo, key: String) -> DiscoveredDevice {
    DiscoveredDevice {
        descriptor: DeviceDescriptor {
            key,
            name: "Nollie 8".into(),
            kind: "lightingcontroller".into(),
            channels: (1..=CHANNELS)
                .map(|n| ChannelDescriptor {
                    name: format!("Channel {n}"),
                    leds: 1,
                    max_leds: MAX_LEDS,
                })
                .collect(),
        },
        transport: Transport::Hid(h),
        kind: DriverKind::Nollie,
    }
}

pub fn discover() -> Vec<DiscoveredDevice> {
    let mut found: Vec<DiscoveredDevice> = Vec::new();
    for h in hid::enumerate(false).into_iter().filter(matches) {
        // The serial number keeps a controller's setup its own.
        let base = format!("nollie:{}", h.serial.as_deref().unwrap_or("8"));
        let mut key = base.clone();
        let mut n = 2;
        while found.iter().any(|d| d.descriptor.key == key) {
            key = format!("{base} {n}");
            n += 1;
        }
        found.push(describe(h, key));
    }
    found
}

/// The reports that put `colors` on the channels, each `lengths` LEDs long, one
/// after another in `colors`, and then show them.
fn frame_reports(lengths: &[usize], colors: &[Rgb]) -> Vec<[u8; REPORT]> {
    let mut reports = Vec::new();
    let mut rest = colors;
    for (channel, &length) in lengths.iter().take(CHANNELS).enumerate() {
        let (mine, after) = rest.split_at(length.min(rest.len()));
        rest = after;
        let leds = &mine[..mine.len().min(MAX_LEDS)];
        for (packet, chunk) in leds.chunks(LEDS_PER_REPORT).enumerate() {
            let mut report = [0u8; REPORT];
            report[1] = (packet + channel * REPORTS_PER_CHANNEL) as u8;
            for (slot, c) in report[2..].chunks_exact_mut(3).zip(chunk) {
                slot.copy_from_slice(&[c.g, c.r, c.b]);
            }
            reports.push(report);
        }
    }
    let mut show = [0u8; REPORT];
    show[1] = SHOW;
    reports.push(show);
    reports
}

pub struct NollieDriver {
    descriptor: DeviceDescriptor,
    handle: HidHandle,
    last: Vec<Rgb>,
    /// How far down each channel the controller may be lit.
    sent: Vec<usize>,
}

impl NollieDriver {
    pub fn open(d: &DiscoveredDevice) -> Result<Self, String> {
        let Transport::Hid(info) = &d.transport else {
            return Err("not a USB device".into());
        };
        Ok(Self {
            descriptor: d.descriptor.clone(),
            handle: HidHandle::open(info)?,
            last: Vec::new(),
            sent: Vec::new(),
        })
    }

    fn send(&self, lengths: &[usize], colors: &[Rgb]) -> Result<(), String> {
        for report in frame_reports(lengths, colors) {
            self.handle.write(&report)?;
        }
        Ok(())
    }
}

impl DeviceDriver for NollieDriver {
    fn descriptor(&self) -> &DeviceDescriptor {
        &self.descriptor
    }

    // The controller needs no setup: colour reports are all it takes.
    fn init(&mut self) -> Result<(), String> {
        self.last.clear();
        Ok(())
    }

    fn write_frame(&mut self, colors: &[Rgb]) -> Result<(), String> {
        if colors == self.last.as_slice() {
            return Ok(());
        }
        let lengths: Vec<usize> = self.descriptor.channels.iter().map(|c| c.leds).collect();
        let (wide, padded) = pad_shrunk(&lengths, &self.sent, colors);
        self.send(&wide, &padded)?;
        self.sent = lengths;
        self.last = colors.to_vec();
        Ok(())
    }

    // Every LED the controller can have is written: a channel may have nothing
    // added to it yet, and the rest has to go dark.
    fn identify(&mut self, spot: Spot, colour: Rgb) -> Result<(), String> {
        self.sent = vec![MAX_LEDS; CHANNELS];
        self.last.clear();
        let lengths = [MAX_LEDS; CHANNELS];
        self.send(&lengths, &spot.frame(&lengths, colour))
    }

    fn resize(&mut self, lengths: &[usize]) {
        for (c, &leds) in self.descriptor.channels.iter_mut().zip(lengths) {
            c.leds = leds;
        }
        self.last.clear();
    }

    fn shutdown(&mut self) {
        // Every LED, so that none stays lit after a strip was taken off.
        let _ = self.send(&[MAX_LEDS; CHANNELS], &[Rgb::BLACK; CHANNELS * MAX_LEDS]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(vendor_id: u16, product_id: u16, interface: Option<u8>) -> HidDeviceInfo {
        HidDeviceInfo {
            path: String::new(),
            vendor_id,
            product_id,
            version: 0,
            usage_page: 0,
            usage: 0,
            interface,
            collection: None,
            input_len: 0,
            output_len: 65,
            feature_len: 0,
            manufacturer: None,
            product: None,
            serial: None,
        }
    }

    #[test]
    fn only_the_lighting_interface_of_an_eight_channel_nollie_matches() {
        assert!(matches(&info(0x16D2, 0x1F01, None)));
        assert!(matches(&info(0x16D5, 0x1F01, None)));
        assert!(matches(&info(0x16D5, 0x2A08, Some(2))));
        assert!(!matches(&info(0x16D5, 0x2A08, Some(0))));
        assert!(!matches(&info(0x16D2, 0x1F11, None)));
        let mut short = info(0x16D2, 0x1F01, None);
        short.output_len = 0;
        assert!(!matches(&short));
    }

    #[test]
    fn colours_go_out_green_first_and_are_then_shown() {
        let reports = frame_reports(&[1, 0, 1], &[Rgb::new(1, 2, 3), Rgb::new(4, 5, 6)]);
        assert_eq!(reports.len(), 3);
        assert_eq!(reports[0][..6], [0, 0, 2, 1, 3, 0]);
        // The third channel starts at packet 12.
        assert_eq!(reports[1][..6], [0, 12, 5, 4, 6, 0]);
        assert_eq!(reports[2][..3], [0, 0xFF, 0]);
    }

    #[test]
    fn a_long_channel_is_split_into_reports_of_21() {
        let colors: Vec<Rgb> = (0..43).map(|n| Rgb::new(n, 0, 0)).collect();
        let reports = frame_reports(&[0, 43], &colors);
        let numbers: Vec<u8> = reports.iter().map(|r| r[1]).collect();
        assert_eq!(numbers, [6, 7, 8, 0xFF]);
        assert_eq!(reports[0][62..65], [0, 20, 0]);
        assert_eq!(reports[1][2..5], [0, 21, 0]);
        assert_eq!(reports[2][2..8], [0, 42, 0, 0, 0, 0]);
    }

    #[test]
    fn a_full_controller_fills_every_report() {
        let all = [Rgb::WHITE; CHANNELS * MAX_LEDS];
        let reports = frame_reports(&[MAX_LEDS; CHANNELS], &all);
        assert_eq!(reports.len(), CHANNELS * 6 + 1);
        assert_eq!(reports[47][1], 47);
    }

    #[test]
    fn identifying_one_fan_lights_its_leds_in_the_right_reports() {
        let lengths = [MAX_LEDS; CHANNELS];
        // The second of three 24-LED fans on the second channel.
        let colors = Spot::part(1, 24..48).frame(&lengths, Rgb::WHITE);
        let reports = frame_reports(&lengths, &colors);
        assert_eq!(reports.len(), CHANNELS * REPORTS_PER_CHANNEL + 1);
        let lit: Vec<(u8, usize)> = reports[..reports.len() - 1]
            .iter()
            .map(|r| (r[1], r[2..].iter().filter(|&&b| b == 255).count() / 3))
            .filter(|&(_, leds)| leds > 0)
            .collect();
        // LEDs 24 to 41 are in the channel's second report, 42 to 47 in its third.
        assert_eq!(lit, [(7, 18), (8, 6)]);
        assert_eq!(reports[7][2..11], [0; 9]);
        assert_eq!(reports[7][11], 255);
    }

    #[test]
    fn a_shortened_channel_has_its_lost_leds_turned_off() {
        let w = Rgb::WHITE;
        let (lengths, colors) = pad_shrunk(&[1, 2], &[3, 1], &[w; 3]);
        assert_eq!(lengths, [3, 2]);
        assert_eq!(colors, [w, Rgb::BLACK, Rgb::BLACK, w, w]);
    }

    #[test]
    fn every_channel_is_a_port() {
        let d = describe(info(0x16D2, 0x1F01, None), "nollie:x".into());
        assert_eq!(d.descriptor.channels.len(), 8);
        assert!(d.descriptor.channels.iter().all(|c| c.max_leds == 126));
        assert!(crate::drivers::opt_in(&d.descriptor.key));
    }
}
