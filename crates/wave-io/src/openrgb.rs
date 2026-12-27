//! The bridge to the user's own OpenRGB: a blocking client for its SDK server.
//!
//! Written from OpenRGB's `Documentation/OpenRGBSDK.md`
//! (<https://gitlab.com/CalcProgrammer1/OpenRGB>, GPL-2.0-or-later). Wave asks
//! for protocol 1, which every release since 0.5 speaks and which has all that
//! is needed here.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use wave_core::{ChannelDescriptor, DeviceDescriptor, Rgb};

use crate::drivers::{DeviceDriver, DiscoveredDevice, DriverKind, Transport};

pub const PREFIX: &str = "openrgb:";

const PROTOCOL: u32 = 1;
const COUNT: u32 = 0;
const DATA: u32 = 1;
const VERSION: u32 = 40;
const CLIENT_NAME: u32 = 50;
const LIST_UPDATED: u32 = 100;
const UPDATE_LEDS: u32 = 1050;
const CUSTOM_MODE: u32 = 1100;

/// The largest packet taken from the server, far above any real device.
const MAX_PACKET: usize = 4 << 20;

/// Where OpenRGB listens unless the user changed it.
pub fn local() -> SocketAddr {
    (Ipv4Addr::LOCALHOST, 6742).into()
}

struct Link(TcpStream);

impl Link {
    fn connect(addr: SocketAddr) -> Result<Self, String> {
        let timeout = Duration::from_secs(2);
        let stream = TcpStream::connect_timeout(&addr, Duration::from_millis(500))
            .map_err(|e| format!("OpenRGB is not answering: {e}"))?;
        stream.set_read_timeout(Some(timeout)).map_err(lost)?;
        stream.set_write_timeout(Some(timeout)).map_err(lost)?;
        stream.set_nodelay(true).map_err(lost)?;
        let mut link = Self(stream);
        link.send(0, CLIENT_NAME, b"Wave\0")?;
        link.send(0, VERSION, &PROTOCOL.to_le_bytes())?;
        // A server older than protocol 1 stays silent, and the read times out.
        link.receive(VERSION)?;
        Ok(link)
    }

    fn send(&mut self, device: u32, id: u32, data: &[u8]) -> Result<(), String> {
        let mut packet = Vec::with_capacity(16 + data.len());
        packet.extend_from_slice(b"ORGB");
        for field in [device, id, data.len() as u32] {
            packet.extend_from_slice(&field.to_le_bytes());
        }
        packet.extend_from_slice(data);
        self.0.write_all(&packet).map_err(lost)
    }

    /// The next packet's ID and data.
    fn packet(&mut self) -> Result<(u32, Vec<u8>), String> {
        let mut header = [0u8; 16];
        self.0.read_exact(&mut header).map_err(lost)?;
        let field = |at: usize| u32::from_le_bytes(header[at..at + 4].try_into().unwrap());
        let (id, size) = (field(8), field(12) as usize);
        if &header[..4] != b"ORGB" || size > MAX_PACKET {
            return Err("OpenRGB sent something unexpected".into());
        }
        let mut data = vec![0; size];
        self.0.read_exact(&mut data).map_err(lost)?;
        Ok((id, data))
    }

    /// Reads until a packet of this kind, passing over notices.
    fn receive(&mut self, wanted: u32) -> Result<Vec<u8>, String> {
        loop {
            let (id, data) = self.packet()?;
            if id == wanted {
                return Ok(data);
            }
        }
    }

    /// Whether the server has said its device list changed since last asked.
    fn list_changed(&mut self) -> Result<bool, String> {
        let mut changed = false;
        loop {
            self.0.set_nonblocking(true).map_err(lost)?;
            let waiting = self.0.peek(&mut [0]);
            self.0.set_nonblocking(false).map_err(lost)?;
            match waiting {
                Ok(0) => return Err("OpenRGB closed the connection".into()),
                Ok(_) => changed |= self.packet()?.0 == LIST_UPDATED,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Ok(changed),
                Err(e) => return Err(lost(e)),
            }
        }
    }

    fn devices(&mut self) -> Result<Vec<Device>, String> {
        self.send(0, COUNT, &[])?;
        let count = Reader(&self.receive(COUNT)?).u32()?.min(256);
        let mut devices: Vec<Device> = Vec::new();
        for index in 0..count {
            self.send(index, DATA, &PROTOCOL.to_le_bytes())?;
            let mut device = parse(&self.receive(DATA)?)?;
            device.index = index;
            let base = device.key.clone();
            let mut n = 1;
            while devices.iter().any(|d| d.key == device.key) {
                n += 1;
                device.key = format!("{base}#{n}");
            }
            devices.push(device);
        }
        Ok(devices)
    }
}

fn lost(e: std::io::Error) -> String {
    format!("OpenRGB connection: {e}")
}

/// Takes fields off the front of a packet.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        if n > self.0.len() {
            return Err("OpenRGB sent a short packet".into());
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }

    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn string(&mut self) -> Result<String, String> {
        let length = self.u16()?;
        let bytes = self.take(length.into())?;
        Ok(String::from_utf8_lossy(bytes).trim_end_matches('\0').to_string())
    }
}

struct Device {
    index: u32,
    key: String,
    name: String,
    kind: &'static str,
    /// Name and LED count of each zone that has LEDs.
    zones: Vec<(String, usize)>,
}

fn parse(data: &[u8]) -> Result<Device, String> {
    let mut r = Reader(data);
    r.u32()?; // Size of the block.
    let kind = match r.u32()? {
        0 => "motherboard",
        1 => "ram",
        2 => "gpu",
        3 => "cooler",
        4 => "ledstrip",
        5 => "keyboard",
        6 => "mouse",
        _ => "other",
    };
    let name = r.string()?;
    for _vendor_description_version in 0..3 {
        r.string()?;
    }
    let serial = r.string()?;
    let location = r.string()?;
    let modes = r.u16()?;
    r.u32()?; // Active mode.
    for _ in 0..modes {
        r.string()?;
        r.take(9 * 4)?;
        let colours = r.u16()?;
        r.take(usize::from(colours) * 4)?;
    }
    let mut zones: Vec<(String, usize)> = Vec::new();
    for _ in 0..r.u16()? {
        let mut zone = r.string()?;
        r.take(3 * 4)?; // Type, fewest and most LEDs.
        let leds = r.u32()? as usize;
        let matrix = r.u16()?;
        r.take(matrix.into())?;
        if leds == 0 {
            continue;
        }
        // Channel names tell the channels apart in the saved layout.
        while zones.iter().any(|(other, _)| *other == zone) {
            zone.push('+');
        }
        zones.push((zone, leds));
    }
    let id = if serial.is_empty() { &location } else { &serial };
    Ok(Device {
        index: 0,
        key: format!("{PREFIX}{name}|{id}"),
        name,
        kind,
        zones,
    })
}

fn describe(addr: SocketAddr, device: &Device) -> DiscoveredDevice {
    DiscoveredDevice {
        transport: Transport::OpenRgb(addr),
        kind: DriverKind::OpenRgb,
        descriptor: DeviceDescriptor {
            key: device.key.clone(),
            name: device.name.clone(),
            kind: device.kind.into(),
            channels: device
                .zones
                .iter()
                .map(|(name, leds)| ChannelDescriptor {
                    name: name.clone(),
                    leds: *leds,
                    max_leds: 0,
                })
                .collect(),
        },
    }
}

/// The devices the server has. Those without LEDs are left out.
pub fn discover(addr: SocketAddr) -> Result<Vec<DiscoveredDevice>, String> {
    Ok(Link::connect(addr)?
        .devices()?
        .iter()
        .filter(|d| !d.zones.is_empty())
        .map(|d| describe(addr, d))
        .collect())
}

/// Leaves out what Wave has its own driver for, so two writers never share hardware.
pub fn without_native(
    found: Vec<DiscoveredDevice>,
    native: &[DiscoveredDevice],
) -> Vec<DiscoveredDevice> {
    let nollie = native.iter().any(|d| d.kind == DriverKind::Nollie);
    found
        .into_iter()
        .filter(|d| {
            let kind = d.descriptor.kind.as_str();
            let same_kind = matches!(kind, "motherboard" | "ram" | "gpu")
                && native
                    .iter()
                    .any(|n| n.kind == DriverKind::Frugal && n.descriptor.kind == kind);
            !same_kind && !(nollie && d.descriptor.name.contains("Nollie"))
        })
        .collect()
}

/// `OpenRGB.exe`: the one the user picked, or one in the usual folders.
pub fn find_exe(chosen: Option<&Path>) -> Option<PathBuf> {
    if let Some(path) = chosen.filter(|p| p.is_file()) {
        return Some(path.into());
    }
    ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
        .iter()
        .filter_map(std::env::var_os)
        .flat_map(|root| {
            let root = PathBuf::from(root);
            [root.join("OpenRGB"), root.join("Programs").join("OpenRGB")]
        })
        .map(|dir| dir.join("OpenRGB.exe"))
        .find(|p| p.is_file())
}

/// Starts only OpenRGB's server: no window, tray icon or first-run questions.
pub fn launch(exe: &Path) -> Result<Child, String> {
    let mut command = Command::new(exe);
    command.arg("--server");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    if let Some(dir) = exe.parent() {
        command.current_dir(dir);
    }
    command
        .spawn()
        .map_err(|e| format!("could not start OpenRGB: {e}"))
}

/// Installs OpenRGB with winget, then gives its service time to start.
pub fn install() -> Result<(), String> {
    let mut command = Command::new("winget");
    command.args([
        "install",
        "--id",
        "OpenRGB.OpenRGB",
        "--exact",
        "--source",
        "winget",
        "--silent",
        "--accept-source-agreements",
        "--disable-interactivity",
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let status = command
        .status()
        .map_err(|e| format!("winget could not be run: {e}"))?;
    // winget also fails when it is installed already.
    if !status.success() && find_exe(None).is_none() {
        return Err("winget did not finish the install".into());
    }
    let _ = wait_ready(local(), Duration::from_secs(20));
    Ok(())
}

/// Waits for the server to answer and finish finding devices: their number
/// has to stay the same for a few seconds.
pub fn wait_ready(addr: SocketAddr, limit: Duration) -> Result<(), String> {
    let start = Instant::now();
    let mut last = (0, Instant::now());
    loop {
        let count = Link::connect(addr).and_then(|mut link| {
            link.send(0, COUNT, &[])?;
            Reader(&link.receive(COUNT)?).u32()
        });
        match &count {
            Ok(n) if *n != last.0 => last = (*n, Instant::now()),
            Ok(n) if *n > 0 && last.1.elapsed() >= Duration::from_secs(3) => return Ok(()),
            _ => {}
        }
        if start.elapsed() >= limit {
            return count.map(|_| ());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// One device, over its own connection.
pub struct OpenRgbDriver {
    descriptor: DeviceDescriptor,
    link: Link,
    index: u32,
}

impl OpenRgbDriver {
    pub fn open(d: &DiscoveredDevice) -> Result<Self, String> {
        let Transport::OpenRgb(addr) = d.transport else {
            return Err("not an OpenRGB device".into());
        };
        let mut link = Link::connect(addr)?;
        // Found again by name, as its place in the list can move.
        let index = link
            .devices()?
            .iter()
            .find(|found| found.key == d.descriptor.key)
            .ok_or("OpenRGB no longer has this device")?
            .index;
        Ok(Self {
            descriptor: d.descriptor.clone(),
            link,
            index,
        })
    }
}

/// The data of an `UpdateLEDs` packet.
fn led_data(colors: &[Rgb]) -> Vec<u8> {
    let size = 6 + colors.len() * 4;
    let mut data = Vec::with_capacity(size);
    data.extend_from_slice(&(size as u32).to_le_bytes());
    data.extend_from_slice(&(colors.len() as u16).to_le_bytes());
    for c in colors {
        data.extend_from_slice(&[c.r, c.g, c.b, 0]);
    }
    data
}

impl DeviceDriver for OpenRgbDriver {
    fn descriptor(&self) -> &DeviceDescriptor {
        &self.descriptor
    }

    fn init(&mut self) -> Result<(), String> {
        self.link.send(self.index, CUSTOM_MODE, &[])
    }

    fn write_frame(&mut self, colors: &[Rgb]) -> Result<(), String> {
        // The writer opens the device again after a few failures.
        if self.link.list_changed()? {
            self.index = u32::MAX;
        }
        if self.index == u32::MAX {
            return Err("OpenRGB's device list changed".into());
        }
        self.link.send(self.index, UPDATE_LEDS, &led_data(colors))
    }

    fn shutdown(&mut self) {}

    fn min_frame_interval(&self) -> Duration {
        Duration::from_millis(33)
    }

    fn low_cpu_interval(&self) -> Duration {
        Duration::from_millis(66)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::mpsc;

    fn string(out: &mut Vec<u8>, s: &str) {
        out.extend_from_slice(&(s.len() as u16 + 1).to_le_bytes());
        out.extend_from_slice(s.as_bytes());
        out.push(0);
    }

    /// A protocol 1 block: one mode, then zones of 2, 0 and 1 LEDs.
    fn block(kind: u32, name: &str) -> Vec<u8> {
        let mut out = vec![0; 4];
        out.extend_from_slice(&kind.to_le_bytes());
        for s in [name, "vendor", "about", "1.0", "", "HID: here"] {
            string(&mut out, s);
        }
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        string(&mut out, "Direct");
        out.extend_from_slice(&[0; 36]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&3u16.to_le_bytes());
        for leds in [2u32, 0, 1] {
            string(&mut out, "Zone");
            out.extend_from_slice(&[0; 12]);
            out.extend_from_slice(&leds.to_le_bytes());
            out.extend_from_slice(&4u16.to_le_bytes());
            out.extend_from_slice(&[0; 4]);
        }
        out
    }

    /// A server with one keyboard. Reports what else it was sent.
    fn server() -> (SocketAddr, mpsc::Receiver<(u32, Vec<u8>)>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut link = Link(stream.unwrap());
                let tx = tx.clone();
                std::thread::spawn(move || {
                    while let Ok((id, data)) = link.packet() {
                        let reply = match id {
                            VERSION => 4u32.to_le_bytes().to_vec(),
                            COUNT => 1u32.to_le_bytes().to_vec(),
                            DATA => block(5, "Keys"),
                            CLIENT_NAME => continue,
                            _ => {
                                tx.send((id, data)).unwrap();
                                continue;
                            }
                        };
                        link.send(0, id, &reply).unwrap();
                    }
                });
            }
        });
        (addr, rx)
    }

    #[test]
    fn devices_are_read_from_the_server() {
        let (addr, _sent) = server();
        let found = discover(addr).unwrap();
        let d = &found[0].descriptor;
        assert_eq!(d.key, "openrgb:Keys|HID: here");
        assert_eq!((d.name.as_str(), d.kind.as_str()), ("Keys", "keyboard"));
        let zones: Vec<_> = d.channels.iter().map(|c| (c.name.as_str(), c.leds)).collect();
        assert_eq!(zones, [("Zone", 2), ("Zone+", 1)]);
    }

    #[test]
    fn a_frame_is_sent_as_one_led_update() {
        let (addr, sent) = server();
        let mut driver = OpenRgbDriver::open(&discover(addr).unwrap()[0]).unwrap();
        driver.init().unwrap();
        driver
            .write_frame(&[Rgb { r: 1, g: 2, b: 3 }, Rgb::BLACK])
            .unwrap();
        let wait = Duration::from_secs(2);
        assert_eq!(sent.recv_timeout(wait).unwrap(), (CUSTOM_MODE, vec![]));
        assert_eq!(
            sent.recv_timeout(wait).unwrap(),
            (UPDATE_LEDS, vec![14, 0, 0, 0, 2, 0, 1, 2, 3, 0, 0, 0, 0, 0])
        );
    }

    #[test]
    fn a_cut_off_block_is_an_error() {
        let whole = block(0, "Board");
        assert!(parse(&whole[..whole.len() - 1]).is_err());
    }

    #[test]
    fn what_wave_drives_itself_is_left_out() {
        let device = |kind: DriverKind, what: &str, name: &str| {
            let mut d = describe(
                local(),
                &parse(&block(0, name)).unwrap(),
            );
            d.kind = kind;
            d.descriptor.kind = what.into();
            d
        };
        let bridged = || {
            vec![
                device(DriverKind::OpenRgb, "motherboard", "Board"),
                device(DriverKind::OpenRgb, "ram", "Sticks"),
                device(DriverKind::OpenRgb, "other", "Nollie 8"),
            ]
        };
        let native = [
            device(DriverKind::Frugal, "motherboard", "Board"),
            device(DriverKind::Nollie, "lightingcontroller", "Nollie 8"),
        ];
        let left: Vec<_> = without_native(bridged(), &native)
            .into_iter()
            .map(|d| d.descriptor.name)
            .collect();
        assert_eq!(left, ["Sticks"]);
        assert_eq!(without_native(bridged(), &[]).len(), 3);
    }
}
