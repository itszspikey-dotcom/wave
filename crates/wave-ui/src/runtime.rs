//! Background runtime for the GUI: owns the devices, layout preset store,
//! and currently running effect, and talks to the UI through channels.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use wave_core::{
    channel_config_key, DeviceDescriptor, Frame, FrameSource, Layout, LayoutConfig,
    LayoutPresetStore, Rgb, SamplePoint, CANVAS_H, CANVAS_W,
};
use wave_io::drivers::{discover, total_leds, Spot};
use wave_io::manager::DeviceManager;
use wave_native::{
    Ambience, Aurora, Breathing, Cyberwave, Fire, Flow, Gradient, Meteor, NativeSource, Plasma,
    Rainbow, Scanner, Solid, Starlight,
};

pub const PREVIEW_GRID_W: usize = 32;
pub const PREVIEW_GRID_H: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeKind {
    Solid,
    Flow,
    Plasma,
    Rainbow,
    Fire,
    Breathing,
    Cyberwave,
    Starlight,
    Aurora,
    Meteor,
    Scanner,
    Gradient,
    Ambience,
}

impl NativeKind {
    pub fn key(self) -> &'static str {
        match self {
            NativeKind::Solid => "solid",
            NativeKind::Flow => "flow",
            NativeKind::Plasma => "plasma",
            NativeKind::Rainbow => "rainbow",
            NativeKind::Fire => "fire",
            NativeKind::Breathing => "breathing",
            NativeKind::Cyberwave => "cyberwave",
            NativeKind::Starlight => "starlight",
            NativeKind::Aurora => "aurora",
            NativeKind::Meteor => "meteor",
            NativeKind::Scanner => "scanner",
            NativeKind::Gradient => "gradient",
            NativeKind::Ambience => "ambience",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            NativeKind::Solid => "Solid Color",
            NativeKind::Flow => "Flow",
            NativeKind::Plasma => "Plasma",
            NativeKind::Rainbow => "Rainbow",
            NativeKind::Fire => "Fire",
            NativeKind::Breathing => "Breathing",
            NativeKind::Cyberwave => "Cyberwave",
            NativeKind::Starlight => "Starlight",
            NativeKind::Aurora => "Aurora",
            NativeKind::Meteor => "Meteor",
            NativeKind::Scanner => "Scanner",
            NativeKind::Gradient => "Gradient",
            NativeKind::Ambience => "Screen Ambience",
        }
    }
}

#[derive(Clone, Debug)]
pub struct RunningInfo {
    pub key: String,
    pub title: String,
    #[allow(dead_code)]
    pub subtitle: String,
    #[allow(dead_code)]
    pub tag: String,
}

#[derive(Clone, Debug)]
pub struct ChannelItem {
    pub config_key: String,
    #[allow(dead_code)]
    pub device_key: String,
    pub device_name: String,
    pub channel_name: String,
    #[allow(dead_code)]
    pub device_kind: String,
    pub leds: usize,
    /// Above 0 for a port the user adds devices to.
    pub max_leds: usize,
    pub slot_start: usize,
}

#[derive(Clone, Debug)]
pub struct DeviceInfo {
    pub key: String,
    pub name: String,
    pub kind: String,
    pub leds: usize,
    pub source: String,
    /// Why the device could not be started, if it could not.
    pub failed: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct DeviceTelemetry {
    pub hz: f32,
    pub write_ms: f32,
    pub errors: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub fps: f32,
    pub sample_ms: f32,
    pub leds: usize,
    pub device_stats: Vec<(String, DeviceTelemetry)>,
}

#[derive(Clone, Debug)]
pub struct PreviewFrame {
    pub strip: Vec<Rgb>,
    pub leds: Vec<Rgb>,
    pub grid: Vec<Rgb>,
}

#[derive(Clone, Debug)]
pub enum Event {
    Devices(Vec<DeviceInfo>),
    LayoutLoaded {
        store: LayoutPresetStore,
        channels: Vec<ChannelItem>,
    },
    Running(Option<RunningInfo>),
    /// Ports changed length while running.
    PortsResized(Vec<ChannelItem>),
    Stats(Stats),
    Preview(Option<PreviewFrame>),
    Conflicts(Vec<String>),
    /// These hand-added controllers were detected for real and are now gone.
    Adopted(Vec<String>),
    /// Lighting is paused because another RGB app is open.
    Paused(bool),
    /// What the OpenRGB bridge is doing, for Settings.
    OpenRgb(String),
    Error(String),
}

#[derive(Clone, Debug)]
pub struct Lit {
    pub leds: Vec<usize>,
    pub green: usize,
}

#[derive(Clone, Debug)]
pub enum Command {
    /// The controllers the user added by hand changed.
    SetAdded(Vec<DeviceDescriptor>),
    RunStudio {
        effect: wave_native::studio::SharedEffect,
        fps: u32,
    },
    RunNative {
        kind: NativeKind,
        color: Option<Rgb>,
        fps: u32,
    },
    UpdateLayoutStore(LayoutPresetStore),
    SetGamma(bool),
    ScanConflicts,
    SetDeviceEnabled { key: String, on: bool },
    FlashDevice(String),
    /// Blink one channel of a device, or one fan or strip on it.
    FlashSpot { key: String, spot: Spot },
    /// Light only these LEDs, for Guided setup: the first `green` of them
    /// green so the user knows where to start, the rest white.
    Highlight(Option<Lit>),
    Rescan,
    /// Switches the OpenRGB bridge; `exe` is the user's choice of program.
    SetOpenRgb { on: bool, exe: Option<PathBuf> },
    /// The OpenRGB that Wave started has answered, or never did.
    OpenRgbReady(Result<(), String>),
    Stop,
    Shutdown,
}

pub struct Runtime {
    pub tx: Sender<Command>,
    join: Option<JoinHandle<()>>,
}

impl Runtime {
    /// Devices whose key is in `disabled` start switched off. Opt-in devices
    /// are the other way round: only those in `opted_in` are touched.
    pub fn spawn(
        disabled: HashSet<String>,
        opted_in: HashSet<String>,
        added: Vec<DeviceDescriptor>,
    ) -> (Self, Receiver<Event>) {
        let (tx, cmd_rx) = mpsc::channel::<Command>();
        let (ev_tx, rx) = mpsc::channel::<Event>();
        let own_tx = tx.clone();
        let join = std::thread::Builder::new()
            .name("wave-runtime".into())
            .spawn(move || runtime_main(cmd_rx, own_tx, ev_tx, disabled, opted_in, added))
            .expect("spawn wave runtime");
        (
            Self {
                tx,
                join: Some(join),
            },
            rx,
        )
    }

    pub fn send(&self, cmd: Command) {
        let _ = self.tx.send(cmd);
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Shutdown);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

struct RunningSession {
    source: Box<dyn FrameSource>,
    stats: StatsWindow,
}

struct StatsWindow {
    leds: usize,
    window_start: Instant,
    window_frames: u64,
    window_sample_s: f64,
}

impl StatsWindow {
    fn new(leds: usize) -> Self {
        Self {
            leds,
            window_start: Instant::now(),
            window_frames: 0,
            window_sample_s: 0.0,
        }
    }

    fn record(&mut self, frame: &Frame) {
        self.window_frames += 1;
        self.window_sample_s += frame.render_time.as_secs_f64();
    }

    fn ready(&self) -> bool {
        self.window_start.elapsed() >= Duration::from_millis(250)
    }

    fn snapshot(&mut self, dev_snaps: &[(String, f32, f32, u32)]) -> Stats {
        let elapsed = self.window_start.elapsed().as_secs_f64().max(0.001);
        let n = self.window_frames.max(1) as f64;
        let stats = Stats {
            fps: (self.window_frames as f64 / elapsed) as f32,
            sample_ms: (self.window_sample_s / n * 1000.0) as f32,
            leds: self.leds,
            device_stats: dev_snaps
                .iter()
                .map(|(k, hz, ms, errs)| {
                    (
                        k.clone(),
                        DeviceTelemetry {
                            hz: *hz,
                            write_ms: *ms,
                            errors: *errs,
                        },
                    )
                })
                .collect(),
        };
        self.window_start = Instant::now();
        self.window_frames = 0;
        self.window_sample_s = 0.0;
        stats
    }
}

fn layout_store_path() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(local).join("WaveOpen").join("layouts.json"))
}

fn load_layout_store(descriptors: &[DeviceDescriptor]) -> LayoutPresetStore {
    let fallback = LayoutPresetStore::default_for(descriptors);
    let Some(path) = layout_store_path() else {
        return fallback;
    };
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return fallback;
    };
    let Ok(mut store) = serde_json::from_str::<LayoutPresetStore>(&raw) else {
        return fallback;
    };
    if store.presets.is_empty() {
        return fallback;
    }
    for cfg in store.presets.values_mut() {
        cfg.clamp_all();
    }
    if !store.presets.contains_key(&store.active) {
        if let Some(first) = store.presets.keys().next().cloned() {
            store.active = first;
        }
    }
    store
}

fn save_layout_store(store: &LayoutPresetStore) -> Result<(), String> {
    let Some(path) = layout_store_path() else {
        return Err("LOCALAPPDATA is not set".into());
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create config dir: {e}"))?;
    }
    let json =
        serde_json::to_string_pretty(store).map_err(|e| format!("serialize layouts: {e}"))?;
    std::fs::write(&path, json).map_err(|e| format!("write layouts.json: {e}"))
}

fn build_channel_items(descriptors: &[DeviceDescriptor]) -> Vec<ChannelItem> {
    let mut items = Vec::new();
    let mut slot = 0usize;
    for dev in descriptors {
        for ch in &dev.channels {
            let n = ch.leds.max(1);
            items.push(ChannelItem {
                config_key: channel_config_key(&dev.key, &ch.name),
                device_key: dev.key.clone(),
                device_name: dev.name.clone(),
                channel_name: ch.name.clone(),
                device_kind: dev.kind.clone(),
                leds: n,
                max_leds: ch.max_leds,
                slot_start: slot,
            });
            slot += n;
        }
    }
    items
}

/// Pauses lighting while another RGB app is open, so the two never write at once.
fn watch_other_apps(ev_tx: Sender<Event>) {
    let apply = move |open: bool, ev_tx: &Sender<Event>| {
        wave_io::manager::set_paused(open);
        ev_tx.send(Event::Paused(open)).is_ok()
    };
    let mut open = wave_io::conflicts::other_rgb_app_running();
    apply(open, &ev_tx);
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(1));
        let now = wave_io::conflicts::other_rgb_app_running();
        if now != open {
            open = now;
            // The UI is gone once the send fails.
            if !apply(open, &ev_tx) {
                break;
            }
        }
    });
}

/// Everything that depends on which devices are plugged in.
struct Rig {
    manager: Option<DeviceManager>,
    descriptors: Vec<DeviceDescriptor>,
}

/// Removes from `added` one hand-added Nollie 8 for each detected one, and
/// returns the pairs of old and new device keys.
fn take_adopted(
    found: &[wave_io::drivers::DiscoveredDevice],
    added: &mut Vec<DeviceDescriptor>,
) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for real in found
        .iter()
        .filter(|d| d.kind == wave_io::drivers::DriverKind::Nollie)
    {
        // Hand-added names are "<model> #<number>".
        if let Some(i) = added.iter().position(|a| a.name.starts_with("Nollie 8 #")) {
            pairs.push((added.remove(i).key, real.descriptor.key.clone()));
        }
    }
    pairs
}

/// Discovers and starts the devices, and tells the UI about them.
fn start_rig(
    store: Option<LayoutPresetStore>,
    disabled: &HashSet<String>,
    opted_in: &HashSet<String>,
    added: &mut Vec<DeviceDescriptor>,
    openrgb: bool,
    ev_tx: &Sender<Event>,
) -> (Rig, LayoutPresetStore) {
    let mut all = discover();
    all.extend(wave_io::frugal::discover());
    // Hand-added controllers that turn out to be the detected ones.
    let adopted = take_adopted(&all, added);
    // An opt-in device that is off is only listed: nothing opens or writes it.
    let (mut found, off): (Vec<_>, Vec<_>) = all.into_iter().partition(|d| {
        let key = &d.descriptor.key;
        !wave_io::drivers::opt_in(key) || opted_in.contains(key)
    });
    let mut off = off;
    if openrgb {
        match wave_io::openrgb::discover(wave_io::openrgb::local()) {
            Ok(list) => {
                // Wave's own drivers come first, switched on or not, so
                // nothing is listed twice.
                let native = [found.as_slice(), off.as_slice()].concat();
                for d in wave_io::openrgb::without_native(list, &native) {
                    if opted_in.contains(&d.descriptor.key) {
                        found.push(d);
                    } else {
                        off.push(d);
                    }
                }
                let _ = ev_tx.send(Event::OpenRgb(
                    "Connected. Switch its devices on in Devices.".into(),
                ));
            }
            Err(e) => {
                let _ = ev_tx.send(Event::OpenRgb(e));
            }
        }
    }
    let mut descriptors: Vec<DeviceDescriptor> =
        found.iter().map(|d| d.descriptor.clone()).collect();
    // Added ones come after: they have a place in the layout but no driver.
    descriptors.extend_from_slice(added);
    let mut store = store.unwrap_or_else(|| load_layout_store(&descriptors));
    if !adopted.is_empty() {
        for (old, new) in &adopted {
            store.move_device(old, new);
        }
        if let Err(e) = save_layout_store(&store) {
            let _ = ev_tx.send(Event::Error(format!("layout: {e}")));
        }
        let keys = adopted.into_iter().map(|(old, _)| old).collect();
        let _ = ev_tx.send(Event::Adopted(keys));
    }
    // Ports are as long as what the user added to them.
    store.active_config().fit_ports(&mut descriptors);
    for (d, fitted) in found.iter_mut().zip(&descriptors) {
        d.descriptor = fitted.clone();
    }
    let layout = Layout::build_with_config(&descriptors, &store.active_config());

    let manager = DeviceManager::start(&found, &layout, disabled);
    let failed = manager.as_ref().map(|m| m.failed().to_vec()).unwrap_or_default();
    let mut device_infos: Vec<DeviceInfo> = found
        .iter()
        .chain(&off)
        .map(|d| DeviceInfo {
            key: d.descriptor.key.clone(),
            name: d.descriptor.name.clone(),
            kind: d.descriptor.kind.clone(),
            leds: total_leds(&d.descriptor),
            source: match &d.transport {
                wave_io::drivers::Transport::Hid(h) => {
                    format!("USB HID · {:04x}:{:04x}", h.vendor_id, h.product_id)
                }
                wave_io::drivers::Transport::Frugal { .. } => "frugalRGB".into(),
                wave_io::drivers::Transport::OpenRgb(_) => "OpenRGB".into(),
            },
            failed: failed
                .iter()
                .find(|f| f.key == d.descriptor.key)
                .map(|f| f.reason.clone()),
        })
        .collect();
    // The added ones, with their fitted lengths.
    for d in &descriptors[found.len()..] {
        device_infos.push(DeviceInfo {
            key: d.key.clone(),
            name: d.name.clone(),
            kind: d.kind.clone(),
            leds: d.channels.iter().map(|c| c.leds).sum(),
            source: "Added by you · no driver yet".into(),
            failed: None,
        });
    }
    let _ = ev_tx.send(Event::Devices(device_infos));

    if !failed.is_empty() {
        let list: Vec<String> = failed
            .iter()
            .map(|f| format!("{}: {}", f.name, f.reason))
            .collect();
        let _ = ev_tx.send(Event::Error(format!("skipped {}", list.join("; "))));
    }
    let manager = manager
        .map_err(|e| {
            let _ = ev_tx.send(Event::Error(format!("devices: {e}")));
        })
        .ok();
    let _ = ev_tx.send(Event::LayoutLoaded {
        store: store.clone(),
        channels: build_channel_items(&descriptors),
    });
    (
        Rig {
            manager,
            descriptors,
        },
        store,
    )
}

fn runtime_main(
    cmd_rx: Receiver<Command>,
    cmd_tx: Sender<Command>,
    ev_tx: Sender<Event>,
    mut disabled: HashSet<String>,
    mut opted_in: HashSet<String>,
    mut added: Vec<DeviceDescriptor>,
) {
    // Checked before any device is touched.
    watch_other_apps(ev_tx.clone());
    let (rig, mut store) = start_rig(None, &disabled, &opted_in, &mut added, false, &ev_tx);
    let mut bridge = Bridge::default();
    let Rig {
        mut manager,
        mut descriptors,
    } = rig;
    let mut layout_cfg: LayoutConfig = store.active_config();
    let mut layout = Layout::build_with_config(&descriptors, &layout_cfg);
    let mut points = layout.points.clone();
    let mut brightness = layout_cfg.per_led_brightness(&descriptors);
    let mut led_count = layout.total_leds();

    let conflicts = wave_io::conflicts::detect_conflicts();
    if !conflicts.is_empty() {
        let _ = ev_tx.send(Event::Conflicts(conflicts));
    }

    let mut black = vec![Rgb::BLACK; led_count];
    let mut scaled_buf = vec![Rgb::BLACK; led_count];
    let mut gamma_enabled = false;
    let mut session: Option<RunningSession> = None;
    let mut pending: Option<Command> = None;
    let mut highlight: Option<Lit> = None;
    let mut last_cmd: Option<Command> = None;
    let mut last_preview = Instant::now() - Duration::from_secs(1);
    let mut prev_writes: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    let mut prev_stat_at = Instant::now();

    'outer: loop {
        loop {
            let cmd = match pending.take() {
                Some(c) => c,
                None => {
                    if session.is_some() {
                        match cmd_rx.try_recv() {
                            Ok(c) => c,
                            Err(_) => break,
                        }
                    } else {
                        match cmd_rx.recv() {
                            Ok(c) => c,
                            Err(_) => break 'outer,
                        }
                    }
                }
            };

            match cmd {
                Command::Shutdown => break 'outer,
                Command::Stop => {
                    last_cmd = None;
                    if let Some(s) = session.take() {
                        drop(s);
                        if let Some(m) = &manager {
                            m.dispatch(&black);
                        }
                    }
                    let _ = ev_tx.send(Event::Running(None));
                    let _ = ev_tx.send(Event::Preview(None));
                }
                Command::SetGamma(on) => {
                    gamma_enabled = on;
                }
                Command::SetDeviceEnabled { key, on } if wave_io::drivers::opt_in(&key) => {
                    if on {
                        opted_in.insert(key);
                    } else {
                        opted_in.remove(&key);
                    }
                    // Opens or releases it, and updates the layout.
                    pending = Some(Command::Rescan);
                }
                Command::SetDeviceEnabled { key, on } => {
                    if on {
                        disabled.remove(&key);
                    } else {
                        disabled.insert(key.clone());
                    }
                    if let Some(m) = &manager {
                        m.set_enabled(&key, on);
                    }
                }
                Command::FlashDevice(key) => {
                    if let Some(m) = &manager {
                        m.flash(&key);
                    }
                }
                Command::FlashSpot { key, spot } => {
                    if let Some(m) = &manager {
                        m.flash_spot(&key, spot);
                    }
                }
                Command::Highlight(lit) => {
                    highlight = lit;
                    // A running effect resumes by itself with its next frame.
                    if let Some(m) = &manager {
                        match &highlight {
                            Some(lit) => m.dispatch(&highlight_frame(led_count, lit)),
                            None if session.is_none() => m.dispatch(&black),
                            None => {}
                        }
                    }
                }
                Command::SetAdded(list) => {
                    added = list;
                    pending = Some(Command::Rescan);
                }
                Command::SetOpenRgb { on: true, exe } => {
                    bridge.on = true;
                    if wave_io::openrgb::discover(wave_io::openrgb::local()).is_ok() {
                        pending = Some(Command::Rescan);
                    } else if let Err(e) = bridge.start(exe.as_deref(), &cmd_tx) {
                        let _ = ev_tx.send(Event::OpenRgb(e));
                    } else {
                        let _ = ev_tx.send(Event::OpenRgb("Starting OpenRGB…".into()));
                    }
                }
                Command::SetOpenRgb { on: false, .. } => {
                    bridge.on = false;
                    // Its devices are released before OpenRGB goes.
                    drop(manager.take());
                    bridge.stop();
                    let _ = ev_tx.send(Event::OpenRgb(String::new()));
                    pending = Some(Command::Rescan);
                }
                Command::OpenRgbReady(result) if bridge.on => match result {
                    Ok(()) => pending = Some(Command::Rescan),
                    Err(e) => {
                        let _ = ev_tx.send(Event::OpenRgb(e));
                    }
                },
                Command::OpenRgbReady(_) => {}
                Command::Rescan => {
                    highlight = None;
                    // The effect was built for the old LED list: stop it, then
                    // start it again on the new one.
                    session = None;
                    // Dropping the manager releases every device handle first.
                    drop(manager.take());
                    let (rig, new_store) = start_rig(
                        Some(store),
                        &disabled,
                        &opted_in,
                        &mut added,
                        bridge.on,
                        &ev_tx,
                    );
                    store = new_store;
                    manager = rig.manager;
                    descriptors = rig.descriptors;
                    layout_cfg = store.active_config();
                    // A port that changed length needs its driver restarted.
                    let mut fitted = descriptors.clone();
                    layout_cfg.fit_ports(&mut fitted);
                    if sizes(&fitted) != sizes(&descriptors) {
                        pending = Some(Command::Rescan);
                        continue;
                    }
                    layout = Layout::build_with_config(&descriptors, &layout_cfg);
                    points = layout.points.clone();
                    brightness = layout_cfg.per_led_brightness(&descriptors);
                    led_count = layout.total_leds();
                    black = vec![Rgb::BLACK; led_count];
                    prev_writes.clear();
                    pending = last_cmd.clone();
                }
                Command::ScanConflicts => {
                    let list = wave_io::conflicts::detect_conflicts();
                    let _ = ev_tx.send(Event::Conflicts(list));
                }
                Command::UpdateLayoutStore(mut new_store) => {
                    for cfg in new_store.presets.values_mut() {
                        cfg.clamp_all();
                    }
                    store = new_store;
                    if let Err(e) = save_layout_store(&store) {
                        let _ = ev_tx.send(Event::Error(format!("layout: {e}")));
                    }
                    layout_cfg = store.active_config();
                    // Ports take their new lengths while everything keeps running.
                    let before = sizes(&descriptors);
                    layout_cfg.fit_ports(&mut descriptors);
                    layout = Layout::build_with_config(&descriptors, &layout_cfg);
                    points = layout.points.clone();
                    brightness = layout_cfg.per_led_brightness(&descriptors);
                    if sizes(&descriptors) != before {
                        led_count = layout.total_leds();
                        black = vec![Rgb::BLACK; led_count];
                        if let Some(m) = &mut manager {
                            m.resize(&descriptors, &layout);
                            if session.is_none() {
                                m.dispatch(&black);
                            }
                        }
                        let _ = ev_tx.send(Event::PortsResized(build_channel_items(&descriptors)));
                    }
                    if let Some(s) = session.as_mut() {
                        s.source.set_points(points.clone());
                        s.stats.leds = led_count;
                    }
                }
                Command::RunStudio { effect, fps } => {
                    last_cmd = Some(Command::RunStudio {
                        effect: effect.clone(),
                        fps,
                    });
                    stop_session(&mut session, manager.as_ref(), &black);
                    let name = effect.lock().unwrap_or_else(|e| e.into_inner()).name.clone();
                    let studio = Box::new(wave_native::studio::Studio(effect));
                    let source = NativeSource::new(studio, points.clone(), fps.max(1));
                    let info = RunningInfo {
                        key: format!("studio:{name}"),
                        title: name,
                        subtitle: "Made in Studio".into(),
                        tag: "Studio".into(),
                    };
                    let _ = ev_tx.send(Event::Running(Some(info)));
                    session = Some(RunningSession {
                        source: Box::new(source),
                        stats: StatsWindow::new(led_count),
                    });
                }
                Command::RunNative { kind, color, fps } => {
                    last_cmd = Some(Command::RunNative { kind, color, fps });
                    stop_session(&mut session, manager.as_ref(), &black);
                    let effect = native_effect(kind, color);
                    let source = NativeSource::new(effect, points.clone(), fps.max(1));
                    let info = RunningInfo {
                        key: format!("native:{}", kind.key()),
                        title: kind.title().to_string(),
                        subtitle: "Native Rust effect".into(),
                        tag: "Native".into(),
                    };
                    let _ = ev_tx.send(Event::Running(Some(info)));
                    session = Some(RunningSession {
                        source: Box::new(source),
                        stats: StatsWindow::new(led_count),
                    });
                }
            }
        }

        if let Some(sess) = session.as_mut() {
            match sess.source.next_frame(Duration::from_millis(150)) {
                Ok(Some(frame)) => {
                    apply_brightness(&frame.colors, &brightness, gamma_enabled, &mut scaled_buf);
                    if let Some(lit) = &highlight {
                        scaled_buf = highlight_frame(led_count, lit);
                    }
                    if let Some(m) = &manager {
                        m.dispatch(&scaled_buf);
                    }
                    sess.stats.record(&frame);
                    if sess.stats.ready() {
                        let dt = prev_stat_at.elapsed().as_secs_f32().max(0.001);
                        prev_stat_at = Instant::now();
                        let mut dev_snaps = Vec::new();
                        if let Some(m) = &manager {
                            for s in m.snapshot_stats() {
                                let prev = prev_writes
                                    .insert(s.key.clone(), s.writes)
                                    .unwrap_or(s.writes);
                                let hz = s.writes.saturating_sub(prev) as f32 / dt;
                                dev_snaps.push((s.key, hz, s.last_write_ms, s.errors));
                            }
                        }
                        let _ = ev_tx.send(Event::Stats(sess.stats.snapshot(&dev_snaps)));
                    }
                    if let Some(exact_grid) = frame.grid {
                        last_preview = Instant::now();
                        let strip = downsample_colors(&scaled_buf, 32);
                        let _ = ev_tx.send(Event::Preview(Some(PreviewFrame {
                            strip,
                            leds: scaled_buf.clone(),
                            grid: exact_grid,
                        })));
                    } else if last_preview.elapsed() >= Duration::from_millis(66) {
                        last_preview = Instant::now();
                        let strip = downsample_colors(&scaled_buf, 32);
                        let grid =
                            splat_color_grid(&scaled_buf, &points, PREVIEW_GRID_W, PREVIEW_GRID_H);
                        let _ = ev_tx.send(Event::Preview(Some(PreviewFrame {
                            strip,
                            leds: scaled_buf.clone(),
                            grid,
                        })));
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    let _ = ev_tx.send(Event::Error(format!("effect: {e}")));
                    stop_session(&mut session, manager.as_ref(), &black);
                    let _ = ev_tx.send(Event::Running(None));
                    let _ = ev_tx.send(Event::Preview(None));
                }
            }
        }
    }

    stop_session(&mut session, manager.as_ref(), &black);
    if let Some(m) = &mut manager {
        m.stop();
    }
    bridge.stop();
}

/// The OpenRGB bridge, and the OpenRGB it started, if it did.
#[derive(Default)]
struct Bridge {
    on: bool,
    child: Option<std::process::Child>,
}

impl Bridge {
    /// Starts OpenRGB and reports back once it answers.
    fn start(
        &mut self,
        exe: Option<&std::path::Path>,
        tx: &Sender<Command>,
    ) -> Result<(), String> {
        // One still starting is left to finish.
        let running = self.child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)));
        if !running {
            // A second copy would drive the same hardware as the first.
            if !wave_io::conflicts::running(&["OpenRGB.exe"]).is_empty() {
                return Err("OpenRGB is open without its server. Quit it and switch this on \
                            again, or press Start Server in its SDK Server tab."
                    .into());
            }
            let exe = wave_io::openrgb::find_exe(exe)
                .ok_or("OpenRGB was not found. Choose OpenRGB.exe, or get it from openrgb.org.")?;
            self.child = Some(wave_io::openrgb::launch(&exe)?);
        }
        let tx = tx.clone();
        std::thread::spawn(move || {
            let ready = wave_io::openrgb::wait_ready(
                wave_io::openrgb::local(),
                Duration::from_secs(60),
            );
            let _ = tx.send(Command::OpenRgbReady(ready));
        });
        Ok(())
    }

    /// Closes OpenRGB only if Wave started it.
    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// The length of every channel, in order.
fn sizes(list: &[DeviceDescriptor]) -> Vec<usize> {
    list.iter()
        .flat_map(|d| d.channels.iter().map(|c| c.leds))
        .collect()
}

fn highlight_frame(len: usize, lit: &Lit) -> Vec<Rgb> {
    let mut frame = vec![Rgb::BLACK; len];
    for (n, &i) in lit.leds.iter().enumerate() {
        if let Some(c) = frame.get_mut(i) {
            *c = if n < lit.green {
                Rgb::new(0, 255, 0)
            } else {
                Rgb::WHITE
            };
        }
    }
    frame
}

fn apply_brightness(src: &[Rgb], mults: &[f32], gamma: bool, dst: &mut Vec<Rgb>) {
    dst.resize(src.len(), Rgb::BLACK);
    for (i, c) in src.iter().enumerate() {
        let m = mults.get(i).copied().unwrap_or(1.0);
        let scaled = if (m - 1.0).abs() < 0.001 {
            *c
        } else {
            Rgb::new(
                (c.r as f32 * m).round() as u8,
                (c.g as f32 * m).round() as u8,
                (c.b as f32 * m).round() as u8,
            )
        };
        dst[i] = if gamma { scaled.gamma_22() } else { scaled };
    }
}

fn downsample_colors(colors: &[Rgb], buckets: usize) -> Vec<Rgb> {
    if colors.is_empty() || buckets == 0 {
        return Vec::new();
    }
    let n = buckets.min(colors.len());
    (0..n)
        .map(|i| {
            let start = i * colors.len() / n;
            let end = ((i + 1) * colors.len() / n)
                .max(start + 1)
                .min(colors.len());
            let mut r = 0u32;
            let mut g = 0u32;
            let mut b = 0u32;
            let count = (end - start) as u32;
            for c in &colors[start..end] {
                r += c.r as u32;
                g += c.g as u32;
                b += c.b as u32;
            }
            Rgb::new((r / count) as u8, (g / count) as u8, (b / count) as u8)
        })
        .collect()
}

/// Builds a smooth `gw × gh` preview color field from the running effect's LEDs
/// at their exact canvas sample coordinates (works for both native and web effects).
fn splat_color_grid(colors: &[Rgb], points: &[SamplePoint], gw: usize, gh: usize) -> Vec<Rgb> {
    let total = gw * gh;
    let mut r = vec![0.0f32; total];
    let mut g = vec![0.0f32; total];
    let mut b = vec![0.0f32; total];
    let mut w = vec![0.0f32; total];

    let step = if colors.len() > 160 { 3 } else { 1 };
    for (c, p) in colors.iter().zip(points.iter()).step_by(step) {
        let gx = (p.x as f32 / CANVAS_W as f32) * gw as f32;
        let gy = (p.y as f32 / CANVAS_H as f32) * gh as f32;
        let ix = gx.floor() as isize;
        let iy = gy.floor() as isize;
        for dy in -2..=2 {
            let ny = iy + dy;
            if ny < 0 || ny >= gh as isize {
                continue;
            }
            for dx in -2..=2 {
                let nx = ix + dx;
                if nx < 0 || nx >= gw as isize {
                    continue;
                }
                let d2 = (dx * dx + dy * dy) as f32;
                let weight = (-d2 / 3.2).exp();
                let idx = ny as usize * gw + nx as usize;
                r[idx] += c.r as f32 * weight;
                g[idx] += c.g as f32 * weight;
                b[idx] += c.b as f32 * weight;
                w[idx] += weight;
            }
        }
    }

    (0..total)
        .map(|i| {
            if w[i] > 0.01 {
                Rgb::new(
                    (r[i] / w[i]).clamp(0.0, 255.0) as u8,
                    (g[i] / w[i]).clamp(0.0, 255.0) as u8,
                    (b[i] / w[i]).clamp(0.0, 255.0) as u8,
                )
            } else {
                crate::previews::EMPTY_CELL
            }
        })
        .collect()
}

fn stop_session(
    session: &mut Option<RunningSession>,
    manager: Option<&DeviceManager>,
    black: &[Rgb],
) {
    if let Some(sess) = session.take() {
        drop(sess);
        if let Some(m) = manager {
            m.dispatch(black);
        }
    }
}

/// The Rust effect for a native kind. color only matters for Solid.
pub fn native_effect(kind: NativeKind, color: Option<Rgb>) -> Box<dyn wave_core::NativeEffect> {
    match kind {
        NativeKind::Solid => Box::new(Solid::new(color.unwrap_or(Rgb::WHITE))),
        NativeKind::Flow => Box::new(Flow::default()),
        NativeKind::Plasma => Box::new(Plasma::default()),
        NativeKind::Rainbow => Box::new(Rainbow::default()),
        NativeKind::Fire => Box::new(Fire::default()),
        NativeKind::Breathing => Box::new(Breathing::default()),
        NativeKind::Cyberwave => Box::new(Cyberwave::default()),
        NativeKind::Starlight => Box::new(Starlight::default()),
        NativeKind::Aurora => Box::new(Aurora::default()),
        NativeKind::Meteor => Box::new(Meteor::default()),
        NativeKind::Scanner => Box::new(Scanner::default()),
        NativeKind::Gradient => Box::new(Gradient::default()),
        NativeKind::Ambience => Box::new(Ambience::default()),
    }
}
