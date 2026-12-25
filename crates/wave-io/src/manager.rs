//! Runs one writer thread per device and fans the latest frame out to them.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use wave_core::{Latest, Layout, Rgb, WaitOutcome};

use crate::drivers::{discover, open_driver, total_leds, DeviceDriver, DiscoveredDevice, Spot};

/// Lock-free per-device writer counters (zero contention on the hot path).
#[derive(Default)]
pub struct WriterCounters {
    pub writes: AtomicU64,
    pub last_write_us: AtomicU64,
    pub errors: AtomicU32,
}

/// Snapshot of one device writer's counters.
#[derive(Clone, Debug)]
pub struct DeviceWriteSnapshot {
    pub key: String,
    pub writes: u64,
    pub last_write_ms: f32,
    pub errors: u32,
}

/// A device that has been opened, initialised, and given a writer thread.
pub struct ManagedDevice {
    pub key: String,
    pub name: String,
    pub kind: String,
    /// Range into the global slot-colored frame.
    pub range: Range<usize>,
    latest: Arc<Latest<Vec<Rgb>>>,
    counters: Arc<WriterCounters>,
    control: Arc<Control>,
    thread: Option<JoinHandle<()>>,
}

pub struct DeviceManager {
    pub devices: Vec<ManagedDevice>,
    /// Descriptors in the same order as the layout was built.
    pub descriptors: Vec<wave_core::DeviceDescriptor>,
    log: Vec<String>,
    failed: Vec<FailedDevice>,
}

impl DeviceManager {
    /// Opens and initialises every discovered device, then starts writers.
    /// A device that fails to open is skipped and listed in [`Self::failed`].
    /// Devices whose key is in `disabled` start switched off.
    pub fn start(
        discovered: &[DiscoveredDevice],
        layout: &Layout,
        disabled: &HashSet<String>,
    ) -> Result<Self, String> {
        Self::start_with(discovered, layout, disabled, open_driver)
    }

    pub fn set_enabled(&self, key: &str, on: bool) {
        if let Some(d) = self.devices.iter().find(|d| d.key == key) {
            d.control.set_enabled(on);
        }
    }

    /// Takes on new port lengths while the devices keep running.
    pub fn resize(&mut self, descriptors: &[wave_core::DeviceDescriptor], layout: &Layout) {
        for d in &mut self.devices {
            let Some(new) = descriptors.iter().find(|n| n.key == d.key) else {
                continue;
            };
            if let Some(dl) = layout.devices.iter().find(|dl| dl.key == d.key) {
                d.range = dl.range.clone();
            }
            *d.control.lengths.lock().unwrap() =
                Some(new.channels.iter().map(|c| c.leds).collect());
            if let Some(old) = self.descriptors.iter_mut().find(|o| o.key == d.key) {
                *old = new.clone();
            }
        }
    }

    /// Blinks one device white for a few seconds so it can be located.
    pub fn flash(&self, key: &str) {
        if let Some(d) = self.devices.iter().find(|d| d.key == key) {
            d.control.flash(None, FLASH_STEP * 8);
        }
    }

    /// Blinks one channel of a device, or one fan or strip on it, so the user
    /// can see which it is.
    pub fn flash_spot(&self, key: &str, spot: Spot) {
        if let Some(d) = self.devices.iter().find(|d| d.key == key) {
            d.control.flash(Some(spot), FLASH_STEP * 8);
        }
    }

    fn start_with(
        discovered: &[DiscoveredDevice],
        layout: &Layout,
        disabled: &HashSet<String>,
        open: impl Fn(&DiscoveredDevice) -> Result<Box<dyn DeviceDriver>, String>
            + Clone
            + Send
            + 'static,
    ) -> Result<Self, String> {
        let mut devices = Vec::new();
        let mut descriptors = Vec::new();
        let mut log = Vec::new();

        let mut failed = Vec::new();

        for d in discovered {
            // While paused, init would write to hardware someone else is
            // driving; the writer initialises it when the pause ends.
            let opened = open(d).and_then(|mut driver| {
                if PAUSED.load(Ordering::Relaxed) {
                    return Ok(driver);
                }
                driver.init().map(|()| driver)
            });
            let driver = match opened {
                Ok(driver) => driver,
                Err(e) => {
                    eprintln!("[devices] skipped {}: {e}", d.descriptor.name);
                    failed.push(FailedDevice {
                        key: d.descriptor.key.clone(),
                        name: d.descriptor.name.clone(),
                        reason: e,
                    });
                    continue;
                }
            };
            let expected = total_leds(driver.descriptor());
            let range = layout
                .devices
                .iter()
                .find(|dl| dl.key == d.descriptor.key)
                .map(|dl| dl.range.clone())
                .ok_or_else(|| format!("device {} missing from layout", d.descriptor.key))?;
            if range.len() != expected {
                return Err(format!(
                    "layout/driver mismatch for {}: layout has {}, driver expects {}",
                    d.descriptor.key,
                    range.len(),
                    expected
                ));
            }

            let latest = Arc::new(Latest::<Vec<Rgb>>::new());
            let counters = Arc::new(WriterCounters::default());
            let latest_thread = latest.clone();
            let counters_thread = counters.clone();
            let name = driver.descriptor().name.clone();
            let kind = driver.descriptor().kind.clone();
            let key = driver.descriptor().key.clone();
            let control = Arc::new(Control::default());
            control.set_enabled(!disabled.contains(&key));
            let thread = std::thread::Builder::new()
                .name(format!("wave-writer-{key}"))
                .spawn({
                    let control = control.clone();
                    let (open, device) = (open.clone(), d.clone());
                    let reopen = move || {
                        let mut driver = open(&device)?;
                        driver.init()?;
                        Ok(driver)
                    };
                    move || {
                        writer_loop(
                            driver,
                            latest_thread,
                            counters_thread,
                            control,
                            reopen,
                            Recovery::default(),
                        )
                    }
                })
                .map_err(|e| format!("failed to spawn writer: {e}"))?;

            log.push(format!(
                "{name} ({kind}): {} LEDs on {}",
                expected,
                d.source()
            ));
            descriptors.push(d.descriptor.clone());
            devices.push(ManagedDevice {
                key,
                name,
                kind,
                range,
                latest,
                counters,
                control,
                thread: Some(thread),
            });
        }

        Ok(Self {
            devices,
            descriptors,
            log,
            failed,
        })
    }

    pub fn log(&self) -> &[String] {
        &self.log
    }

    /// Devices that were found but could not be started.
    pub fn failed(&self) -> &[FailedDevice] {
        &self.failed
    }

    /// Reads lock-free write counters for every managed device.
    pub fn snapshot_stats(&self) -> Vec<DeviceWriteSnapshot> {
        self.devices
            .iter()
            .map(|d| DeviceWriteSnapshot {
                key: d.key.clone(),
                writes: d.counters.writes.load(Ordering::Relaxed),
                last_write_ms: d.counters.last_write_us.load(Ordering::Relaxed) as f32 / 1000.0,
                errors: d.counters.errors.load(Ordering::Relaxed),
            })
            .collect()
    }

    /// Hands the newest frame to every device. Never blocks.
    pub fn dispatch(&self, colors: &[Rgb]) {
        for dev in &self.devices {
            self.dispatch_one(dev, colors);
        }
    }

    /// Hands the newest frame to one device (used by tests / selective modes).
    pub fn dispatch_one(&self, dev: &ManagedDevice, colors: &[Rgb]) {
        let Some(slice) = colors.get(dev.range.clone()) else {
            return;
        };
        dev.latest.publish(slice.to_vec());
    }

    /// Signals all writers to stop, flushes a black frame, and joins them.
    pub fn stop(&mut self) {
        for dev in &mut self.devices {
            dev.latest.close();
            if let Some(t) = dev.thread.take() {
                let _ = t.join();
            }
        }
    }
}

impl Drop for DeviceManager {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Set between the suspend and resume notifications from Windows.
static SUSPENDED: AtomicBool = AtomicBool::new(false);

/// While set, every writer sends one black frame and then stays quiet. RAM
/// keeps power during sleep, so it would otherwise stay lit.
pub fn set_suspended(on: bool) {
    SUSPENDED.store(on, Ordering::Relaxed);
}

/// Half of one blink while a device is being flashed.
const FLASH_STEP: Duration = Duration::from_millis(400);

/// What the user has asked of one device, shared with its writer thread.
#[derive(Default)]
struct Control {
    disabled: AtomicBool,
    /// Port lengths, once they have changed since the device was opened.
    lengths: Mutex<Option<Vec<usize>>>,
    /// Start, length and spot (`None` is all) of the current flash.
    flash: Mutex<Option<(Instant, Duration, Option<Spot>)>>,
}

impl Control {
    fn set_enabled(&self, on: bool) {
        self.disabled.store(!on, Ordering::Relaxed);
    }

    fn flash(&self, spot: Option<Spot>, length: Duration) {
        *self.flash.lock().unwrap() = Some((Instant::now(), length, spot));
    }

    /// The spot and colour of the current blink, if a flash is running.
    fn blink(&self) -> Option<(Option<Spot>, Rgb)> {
        let (start, length, spot) = (*self.flash.lock().unwrap())?;
        let at = start.elapsed();
        (at < length).then(|| {
            let on = (at.as_millis() / FLASH_STEP.as_millis()) % 2 == 0;
            (spot, if on { Rgb::WHITE } else { Rgb::BLACK })
        })
    }
}

/// A device that was found but could not be started.
#[derive(Clone, Debug)]
pub struct FailedDevice {
    pub key: String,
    pub name: String,
    pub reason: String,
}

static PAUSED: AtomicBool = AtomicBool::new(false);

/// While set, writers leave the hardware alone because another program is
/// driving it. Releasing it opens and initialises each device again.
pub fn set_paused(on: bool) {
    PAUSED.store(on, Ordering::Relaxed);
}

static LOW_CPU: AtomicBool = AtomicBool::new(false);

/// Writers whose bus is costly update less often while this is set.
pub fn set_low_cpu(on: bool) {
    LOW_CPU.store(on, Ordering::Relaxed);
}

/// Consecutive failed writes before the device is reopened.
const ERRORS_BEFORE_REOPEN: u32 = 3;

/// When a writer gives up on its handle and opens the device again.
#[derive(Clone, Copy)]
struct Recovery {
    /// Wait between attempts to reopen.
    retry: Duration,
    /// The loop wakes several times a second, so a longer silence means the
    /// machine slept. Controllers can lose software mode without any error.
    resume_gap: Duration,
    suspended: &'static AtomicBool,
    low_cpu: &'static AtomicBool,
    paused: &'static AtomicBool,
}

impl Default for Recovery {
    fn default() -> Self {
        Self {
            retry: Duration::from_secs(2),
            resume_gap: Duration::from_secs(5),
            suspended: &SUSPENDED,
            low_cpu: &LOW_CPU,
            paused: &PAUSED,
        }
    }
}

fn writer_loop(
    driver: Box<dyn DeviceDriver>,
    latest: Arc<Latest<Vec<Rgb>>>,
    counters: Arc<WriterCounters>,
    control: Arc<Control>,
    reopen: impl Fn() -> Result<Box<dyn DeviceDriver>, String>,
    recovery: Recovery,
) {
    let name = driver.descriptor().name.clone();
    // `None` while the device is waiting to be reopened.
    let mut driver = Some(driver);
    let mut last_version = 0u64;
    let mut errors = 0u32;
    let mut last_try = Instant::now();
    // The newest frame from the engine, and the colour currently held over
    // it (sleep, switched off, or flashing).
    let mut last_frame: Vec<Rgb> = Vec::new();
    let mut held: Option<(Option<Spot>, Rgb)> = None;
    let mut was_paused = false;
    // Set after a reopen that follows a pause: nothing new may arrive.
    let mut restore = false;
    // Wall clock: it keeps counting while the machine is suspended.
    let mut last_wake = SystemTime::now();
    loop {
        if recovery.paused.load(Ordering::Relaxed) {
            was_paused = true;
            last_wake = SystemTime::now();
            match latest.wait_take(last_version, Duration::from_millis(100)) {
                WaitOutcome::Value(colors, version) => {
                    last_version = version;
                    last_frame = colors;
                    // Frames arrive constantly; do not spin on them.
                    std::thread::sleep(Duration::from_millis(100));
                }
                WaitOutcome::Timeout => {}
                WaitOutcome::Closed => break,
            }
            continue;
        }
        if was_paused {
            // The other program left the controller in its own state.
            was_paused = false;
            restore = true;
            driver = None;
            last_try = Instant::now() - recovery.retry;
        }
        if last_wake.elapsed().unwrap_or_default() > recovery.resume_gap && driver.is_some() {
            eprintln!("[{name}] reopening after a pause");
            driver = None;
            last_try = Instant::now() - recovery.retry;
        }
        if driver.is_none() && last_try.elapsed() >= recovery.retry {
            last_try = Instant::now();
            if let Ok(d) = reopen() {
                eprintln!("[{name}] reconnected");
                driver = Some(d);
                held = None;
                errors = 0;
                counters.errors.store(0, Ordering::Relaxed);
            }
        }
        last_wake = SystemTime::now();

        let flash = control.blink();
        let wait = if flash.is_some() {
            Duration::from_millis(50)
        } else {
            Duration::from_millis(250).min(recovery.retry)
        };
        let fresh = match latest.wait_take(last_version, wait) {
            WaitOutcome::Value(colors, version) => {
                last_version = version;
                last_frame = colors;
                true
            }
            WaitOutcome::Timeout => false,
            WaitOutcome::Closed => break,
        };

        let Some(active) = driver.as_mut() else {
            if fresh {
                // Disconnected: pause before looking again.
                std::thread::sleep(Duration::from_millis(20));
            }
            continue;
        };

        let dark = recovery.suspended.load(Ordering::Relaxed)
            || control.disabled.load(Ordering::Relaxed);
        let hold = if dark {
            Some((None, Rgb::BLACK))
        } else {
            control.blink()
        };
        let lengths = control.lengths.lock().unwrap().clone();
        if let Some(lengths) = &lengths {
            let now = active.descriptor().channels.iter().map(|c| c.leds);
            if !now.eq(lengths.iter().copied()) {
                active.resize(lengths);
            }
        }
        let leds = total_leds(active.descriptor());
        // A frame made for the old lengths would land on the wrong LEDs.
        if lengths.is_some() && hold.is_none() && last_frame.len() != leds {
            continue;
        }
        let colors = match hold {
            // One spot is written by `identify`, not as a frame.
            Some((Some(_), _)) if held != hold => Vec::new(),
            Some((_, c)) if held != hold => vec![c; leds],
            Some(_) => continue,
            // Just released: put back what the engine last sent.
            None if held.is_some() && last_frame.len() != leds => vec![Rgb::BLACK; leds],
            None if restore && last_frame.len() != leds => vec![Rgb::BLACK; leds],
            None if held.is_some() || fresh || restore => last_frame.clone(),
            None => continue,
        };
        held = hold;
        restore = false;

        let t0 = Instant::now();
        let written = match hold {
            Some((Some(spot), colour)) => active.identify(spot, colour),
            _ => active.write_frame(&colors),
        };
        if let Err(e) = written {
            errors += 1;
            counters.errors.store(errors, Ordering::Relaxed);
            if errors <= ERRORS_BEFORE_REOPEN {
                eprintln!("[{name}] write failed: {e}");
            }
        } else {
            errors = 0;
            counters.errors.store(0, Ordering::Relaxed);
            counters
                .last_write_us
                .store(t0.elapsed().as_micros() as u64, Ordering::Relaxed);
            counters.writes.fetch_add(1, Ordering::Relaxed);
        }
        let interval = if recovery.low_cpu.load(Ordering::Relaxed) {
            active.low_cpu_interval()
        } else {
            active.min_frame_interval()
        };
        if let Some(rest) = interval.checked_sub(t0.elapsed()) {
            std::thread::sleep(rest);
        }
        if errors >= ERRORS_BEFORE_REOPEN {
            driver = None;
            last_try = Instant::now();
        }
    }
    // Shutting down sends black, which a paused writer must not do.
    let paused = was_paused || recovery.paused.load(Ordering::Relaxed);
    if let Some(mut d) = driver.filter(|_| !paused) {
        d.shutdown();
    }
}

/// Convenience for callers that only have descriptors.
pub fn discover_descriptors() -> Vec<DiscoveredDevice> {
    discover()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::{DriverKind, Transport};
    use wave_core::DeviceDescriptor;

    struct Counting {
        descriptor: DeviceDescriptor,
        writes: Arc<AtomicU32>,
    }

    impl DeviceDriver for Counting {
        fn descriptor(&self) -> &DeviceDescriptor {
            &self.descriptor
        }
        fn init(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn write_frame(&mut self, _colors: &[Rgb]) -> Result<(), String> {
            self.writes.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }
        fn shutdown(&mut self) {}
        fn min_frame_interval(&self) -> Duration {
            Duration::from_millis(100)
        }
        fn low_cpu_interval(&self) -> Duration {
            Duration::from_millis(300)
        }
    }

    #[test]
    fn a_device_that_fails_to_open_does_not_stop_the_others() {
        let found: Vec<DiscoveredDevice> = ["bad", "good"]
            .iter()
            .map(|key| DiscoveredDevice {
                transport: Transport::Frugal { key: (*key).into() },
                kind: DriverKind::Frugal,
                descriptor: DeviceDescriptor {
                    key: (*key).into(),
                    name: (*key).into(),
                    kind: "test".into(),
                    channels: Vec::new(),
                },
            })
            .collect();
        let descriptors: Vec<_> = found.iter().map(|d| d.descriptor.clone()).collect();
        let layout = Layout::build(&descriptors);

        let manager = DeviceManager::start_with(&found, &layout, &HashSet::new(), |d| {
            if d.descriptor.key == "bad" {
                return Err("unplugged".into());
            }
            Ok(Box::new(Counting {
                descriptor: d.descriptor.clone(),
                writes: Default::default(),
            }) as Box<dyn DeviceDriver>)
        })
        .unwrap();

        assert_eq!(manager.devices.len(), 1);
        assert_eq!(manager.devices[0].key, "good");
        assert_eq!(manager.failed().len(), 1);
        assert_eq!(manager.failed()[0].key, "bad");
        assert_eq!(manager.failed()[0].reason, "unplugged");
    }

    /// Fails, or stalls once as if the machine had slept.
    struct Broken {
        descriptor: DeviceDescriptor,
        stall: Option<Duration>,
    }

    impl DeviceDriver for Broken {
        fn descriptor(&self) -> &DeviceDescriptor {
            &self.descriptor
        }
        fn init(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn write_frame(&mut self, _colors: &[Rgb]) -> Result<(), String> {
            match &mut self.stall {
                // Stalls once, then keeps succeeding without doing anything.
                Some(d) => {
                    std::thread::sleep(std::mem::take(d));
                    Ok(())
                }
                None => Err("gone".into()),
            }
        }
        fn shutdown(&mut self) {}
    }

    fn descriptor() -> DeviceDescriptor {
        DeviceDescriptor {
            key: "test".into(),
            name: "test".into(),
            kind: "test".into(),
            channels: Vec::new(),
        }
    }

    /// Feeds `first` frames and returns how many reached the reopened driver.
    fn writes_after_reopen(first: Broken, failed_reopens: u32) -> u32 {
        let writes = Arc::new(AtomicU32::new(0));
        let reopened = writes.clone();
        let attempts = AtomicU32::new(0);
        let reopen = move || {
            if attempts.fetch_add(1, Ordering::Relaxed) < failed_reopens {
                return Err("not back yet".to_string());
            }
            Ok(Box::new(Counting {
                descriptor: descriptor(),
                writes: reopened.clone(),
            }) as Box<dyn DeviceDriver>)
        };
        let timing = Recovery {
            retry: Duration::from_millis(20),
            resume_gap: Duration::from_millis(600),
            suspended: &AWAKE,
            low_cpu: &AWAKE,
            paused: &AWAKE,
        };
        let latest = Arc::new(Latest::<Vec<Rgb>>::new());
        let feed = latest.clone();
        let thread = std::thread::spawn(move || {
            writer_loop(
                Box::new(first),
                feed,
                Default::default(),
                Default::default(),
                reopen,
                timing,
            )
        });
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(1200) {
            latest.publish(vec![Rgb::BLACK]);
            std::thread::sleep(Duration::from_millis(5));
        }
        latest.close();
        thread.join().unwrap();
        writes.load(Ordering::Relaxed)
    }

    #[test]
    fn writer_reopens_a_device_that_keeps_failing() {
        let first = Broken {
            descriptor: descriptor(),
            stall: None,
        };
        assert!(writes_after_reopen(first, 3) > 0);
    }

    #[test]
    fn writer_reopens_the_device_after_a_sleep_sized_gap() {
        let first = Broken {
            descriptor: descriptor(),
            stall: Some(Duration::from_millis(700)),
        };
        // It never errors, so only the gap check can replace it.
        assert!(writes_after_reopen(first, 0) > 0);
    }

    static AWAKE: AtomicBool = AtomicBool::new(false);

    /// Records the first colour of every write.
    struct Recording {
        descriptor: DeviceDescriptor,
        seen: Arc<std::sync::Mutex<Vec<Rgb>>>,
    }

    impl DeviceDriver for Recording {
        fn descriptor(&self) -> &DeviceDescriptor {
            &self.descriptor
        }
        fn init(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn write_frame(&mut self, colors: &[Rgb]) -> Result<(), String> {
            self.seen.lock().unwrap().push(colors[0]);
            Ok(())
        }
        fn shutdown(&mut self) {}
    }

    #[test]
    fn writer_goes_dark_while_the_machine_is_suspended() {
        static ASLEEP: AtomicBool = AtomicBool::new(false);
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut described = descriptor();
        described.channels.push(wave_core::ChannelDescriptor {
            name: "LEDs".into(),
            leds: 2,
            max_leds: 0,
        });
        let driver = Box::new(Recording {
            descriptor: described,
            seen: seen.clone(),
        });
        let timing = Recovery {
            suspended: &ASLEEP,
            ..Default::default()
        };
        let latest = Arc::new(Latest::<Vec<Rgb>>::new());
        let feed = latest.clone();
        let thread = std::thread::spawn(move || {
            let no_reopen = || Err("not expected".to_string());
            writer_loop(
                driver,
                feed,
                Default::default(),
                Default::default(),
                no_reopen,
                timing,
            )
        });
        let publish_for = |ms| {
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(ms) {
                latest.publish(vec![Rgb::WHITE; 2]);
                std::thread::sleep(Duration::from_millis(5));
            }
        };

        publish_for(100);
        ASLEEP.store(true, Ordering::Relaxed);
        publish_for(400);
        let asleep = seen.lock().unwrap().clone();
        ASLEEP.store(false, Ordering::Relaxed);
        publish_for(100);
        latest.close();
        thread.join().unwrap();

        assert_eq!(asleep.last(), Some(&Rgb::BLACK));
        assert_eq!(asleep.iter().filter(|c| **c == Rgb::BLACK).count(), 1);
        assert_eq!(seen.lock().unwrap().last(), Some(&Rgb::WHITE));
    }

    type Seen = Arc<std::sync::Mutex<Vec<Rgb>>>;

    fn recording_writer(
        control: Arc<Control>,
    ) -> (Arc<Latest<Vec<Rgb>>>, Seen, JoinHandle<()>) {
        let seen = Seen::default();
        let mut described = descriptor();
        described.channels.push(wave_core::ChannelDescriptor {
            name: "LEDs".into(),
            leds: 2,
            max_leds: 0,
        });
        let driver = Box::new(Recording {
            descriptor: described,
            seen: seen.clone(),
        });
        let latest = Arc::new(Latest::<Vec<Rgb>>::new());
        let feed = latest.clone();
        let timing = Recovery {
            suspended: &AWAKE,
            ..Default::default()
        };
        let thread = std::thread::spawn(move || {
            let no_reopen = || Err("not expected".to_string());
            writer_loop(driver, feed, Default::default(), control, no_reopen, timing)
        });
        (latest, seen, thread)
    }

    fn pause(ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }

    const RED: Rgb = Rgb { r: 255, g: 0, b: 0 };

    #[test]
    fn a_disabled_device_goes_dark_and_comes_back() {
        let control = Arc::new(Control::default());
        let (latest, seen, thread) = recording_writer(control.clone());
        latest.publish(vec![RED; 2]);
        pause(100);
        control.set_enabled(false);
        pause(400);
        latest.publish(vec![RED; 2]);
        pause(100);
        assert_eq!(*seen.lock().unwrap(), [RED, Rgb::BLACK]);

        // Nothing new is published: the last frame has to be restored.
        control.set_enabled(true);
        pause(400);
        assert_eq!(*seen.lock().unwrap(), [RED, Rgb::BLACK, RED]);
        latest.close();
        thread.join().unwrap();
    }

    #[test]
    fn flashing_blinks_white_then_restores_the_last_frame() {
        let control = Arc::new(Control::default());
        let (latest, seen, thread) = recording_writer(control.clone());
        latest.publish(vec![RED; 2]);
        pause(100);
        control.flash(None, Duration::from_millis(900));
        pause(1400);
        latest.close();
        thread.join().unwrap();

        let seen = seen.lock().unwrap();
        assert_eq!(seen.first(), Some(&RED));
        assert_eq!(seen[1], Rgb::WHITE);
        assert_eq!(seen[2], Rgb::BLACK);
        assert_eq!(seen.last(), Some(&RED));
    }

    #[test]
    fn flashing_a_channel_blinks_then_restores_the_last_frame() {
        let control = Arc::new(Control::default());
        let (latest, seen, thread) = recording_writer(control.clone());
        latest.publish(vec![RED; 2]);
        pause(100);
        control.flash(Some(Spot::channel(0)), Duration::from_millis(900));
        pause(1400);
        latest.close();
        thread.join().unwrap();

        let seen = seen.lock().unwrap();
        assert_eq!(seen[..3], [RED, Rgb::WHITE, Rgb::BLACK]);
        assert_eq!(seen.last(), Some(&RED));
    }

    /// Records whole frames.
    struct Frames {
        descriptor: DeviceDescriptor,
        seen: Arc<Mutex<Vec<Vec<Rgb>>>>,
    }

    impl DeviceDriver for Frames {
        fn descriptor(&self) -> &DeviceDescriptor {
            &self.descriptor
        }
        fn init(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn write_frame(&mut self, colors: &[Rgb]) -> Result<(), String> {
            self.seen.lock().unwrap().push(colors.to_vec());
            Ok(())
        }
        fn shutdown(&mut self) {}
    }

    #[test]
    fn flashing_one_fan_leaves_the_rest_dark_then_restores_the_last_frame() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let mut described = descriptor();
        for leds in [2, 4] {
            described.channels.push(wave_core::ChannelDescriptor {
                name: "LEDs".into(),
                leds,
                max_leds: 0,
            });
        }
        let driver = Box::new(Frames {
            descriptor: described,
            seen: seen.clone(),
        });
        let timing = Recovery {
            suspended: &AWAKE,
            low_cpu: &AWAKE,
            paused: &AWAKE,
            ..Default::default()
        };
        let control = Arc::new(Control::default());
        let latest = Arc::new(Latest::<Vec<Rgb>>::new());
        let (feed, asked) = (latest.clone(), control.clone());
        let thread = std::thread::spawn(move || {
            let no_reopen = || Err("not expected".to_string());
            writer_loop(driver, feed, Default::default(), asked, no_reopen, timing)
        });
        latest.publish(vec![RED; 6]);
        pause(100);
        // The second device on the second channel, two LEDs in.
        control.flash(Some(Spot::part(1, 2..4)), Duration::from_millis(900));
        pause(1400);
        latest.close();
        thread.join().unwrap();

        let (w, b) = (Rgb::WHITE, Rgb::BLACK);
        let seen = seen.lock().unwrap();
        assert_eq!(seen[0], [RED; 6]);
        assert_eq!(seen[1], [b, b, b, b, w, w]);
        assert_eq!(seen[2], [b; 6]);
        assert_eq!(seen.last().unwrap(), &[RED; 6]);
    }

    #[test]
    fn low_cpu_mode_uses_the_slower_interval() {
        static SAVING: AtomicBool = AtomicBool::new(true);
        let writes = Arc::new(AtomicU32::new(0));
        let driver = Box::new(Counting {
            descriptor: descriptor(),
            writes: writes.clone(),
        });
        let latest = Arc::new(Latest::<Vec<Rgb>>::new());
        let feed = latest.clone();
        let timing = Recovery {
            low_cpu: &SAVING,
            suspended: &AWAKE,
            paused: &AWAKE,
            ..Default::default()
        };
        let thread = std::thread::spawn(move || {
            let no_reopen = || Err("not expected".to_string());
            writer_loop(
                driver,
                feed,
                Default::default(),
                Default::default(),
                no_reopen,
                timing,
            )
        });
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(550) {
            latest.publish(vec![Rgb::BLACK]);
            std::thread::sleep(Duration::from_millis(5));
        }
        latest.close();
        thread.join().unwrap();

        // Counting asks for 100 ms normally and 300 ms when saving.
        let n = writes.load(Ordering::Relaxed);
        assert!((2..=3).contains(&n), "expected about 2 writes, got {n}");
    }

    #[test]
    fn a_paused_writer_writes_nothing_then_reopens_and_restores() {
        static PAUSE: AtomicBool = AtomicBool::new(false);
        let seen = Seen::default();
        let reopened = Seen::default();
        let mut described = descriptor();
        described.channels.push(wave_core::ChannelDescriptor {
            name: "LEDs".into(),
            leds: 2,
            max_leds: 0,
        });
        let driver = Box::new(Recording {
            descriptor: described.clone(),
            seen: seen.clone(),
        });
        let next = reopened.clone();
        let reopen = move || {
            Ok(Box::new(Recording {
                descriptor: described.clone(),
                seen: next.clone(),
            }) as Box<dyn DeviceDriver>)
        };
        let timing = Recovery {
            paused: &PAUSE,
            suspended: &AWAKE,
            ..Default::default()
        };
        let latest = Arc::new(Latest::<Vec<Rgb>>::new());
        let feed = latest.clone();
        let thread = std::thread::spawn(move || {
            writer_loop(
                driver,
                feed,
                Default::default(),
                Default::default(),
                reopen,
                timing,
            )
        });

        latest.publish(vec![RED; 2]);
        pause(100);
        PAUSE.store(true, Ordering::Relaxed);
        pause(400);
        latest.publish(vec![Rgb::WHITE; 2]);
        pause(100);
        assert_eq!(*seen.lock().unwrap(), [RED]);
        assert!(reopened.lock().unwrap().is_empty());

        PAUSE.store(false, Ordering::Relaxed);
        pause(500);
        assert_eq!(*reopened.lock().unwrap(), [Rgb::WHITE]);
        latest.close();
        thread.join().unwrap();
    }

    #[test]
    fn writer_honours_the_drivers_minimum_interval() {
        let writes = Arc::new(AtomicU32::new(0));
        let driver = Box::new(Counting {
            descriptor: DeviceDescriptor {
                key: "test".into(),
                name: "test".into(),
                kind: "test".into(),
                channels: Vec::new(),
            },
            writes: writes.clone(),
        });
        let latest = Arc::new(Latest::<Vec<Rgb>>::new());
        let feed = latest.clone();
        let no_reopen = || Err("not expected".to_string());
        let thread = std::thread::spawn(move || {
            writer_loop(
                driver,
                feed,
                Default::default(),
                Default::default(),
                no_reopen,
                Recovery::default(),
            )
        });

        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(350) {
            latest.publish(vec![Rgb::BLACK]);
            std::thread::sleep(Duration::from_millis(5));
        }
        latest.close();
        thread.join().unwrap();

        let n = writes.load(Ordering::Relaxed);
        assert!((2..=6).contains(&n), "expected about 4 writes, got {n}");
    }
}
