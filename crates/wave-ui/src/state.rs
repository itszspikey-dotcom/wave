//! Persistent UI state saved to `%LOCALAPPDATA%\Wave\state.json`.

use std::collections::BTreeSet;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use wave_core::Rgb;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SavedEffect {
    Native { key: String, color: Option<[u8; 3]> },
    Studio { name: String },
}

impl SavedEffect {
    pub fn color_rgb(c: Option<[u8; 3]>) -> Option<Rgb> {
        c.map(|[r, g, b]| Rgb::new(r, g, b))
    }
}

fn default_see_through() -> u8 {
    30
}

fn default_fps() -> u32 {
    60
}

fn default_true() -> bool {
    true
}

fn default_false() -> bool {
    false
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppState {
    #[serde(default = "default_fps")]
    pub fps_cap: u32,
    #[serde(default = "default_true")]
    pub show_inspector: bool,
    #[serde(default)]
    pub favorites: BTreeSet<String>,
    /// Keys of devices the user switched off.
    #[serde(default)]
    pub disabled_devices: BTreeSet<String>,
    #[serde(default)]
    pub last_effect: Option<SavedEffect>,
    #[serde(default)]
    pub snap_grid: u16,
    #[serde(default = "default_true")]
    pub auto_resume: bool,
    #[serde(default)]
    pub gamma_correction: bool,
    /// Update RAM and graphics card lighting less often.
    #[serde(default)]
    pub low_cpu: bool,
    /// How much of the desktop shows through the window, `0..=100`.
    #[serde(default = "default_see_through")]
    pub see_through: u8,
    /// Opt-in devices the user has switched on.
    #[serde(default)]
    pub enabled_devices: std::collections::BTreeSet<String>,
    /// Photo of the PC shown behind the layout, a copy in Wave's own folder.
    #[serde(default)]
    pub case_photo: Option<std::path::PathBuf>,
    #[serde(default = "default_false")]
    pub light_theme: bool,
    #[serde(default = "default_true")]
    pub hyperglass: bool,
    /// Christmas colours, fairy lights and falling snow.
    #[serde(default)]
    pub christmas: bool,
    /// Controllers the user added by hand.
    #[serde(default)]
    pub added: Vec<AddedDevice>,
    /// Also light what the user's OpenRGB finds.
    #[serde(default)]
    pub openrgb: bool,
    /// The offer to use OpenRGB has been answered.
    #[serde(default)]
    pub bridge_tip_seen: bool,
    /// `OpenRGB.exe`, when it is not in a usual folder.
    #[serde(default)]
    pub openrgb_path: Option<std::path::PathBuf>,
    /// Controllers and channels folded shut on the Devices page.
    #[serde(default)]
    pub collapsed: BTreeSet<String>,
}

/// A lighting controller the user added. Wave has no driver for it, so it
/// takes part in Layout and previews but nothing is sent to it.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AddedDevice {
    pub id: u32,
    pub model: String,
    pub channels: usize,
}

/// The models offered, each with how many channels it has.
pub const MODELS: [(&str, usize); 2] = [("Nollie 8", 8), ("Other controller", 16)];

impl AddedDevice {
    pub fn key(&self) -> String {
        format!("added:{}", self.id)
    }

    pub fn max_channels(&self) -> usize {
        MODELS
            .iter()
            .find(|(model, _)| *model == self.model)
            .map_or(16, |&(_, n)| n)
    }

    pub fn descriptor(&self) -> wave_core::DeviceDescriptor {
        wave_core::DeviceDescriptor {
            key: self.key(),
            name: format!("{} #{}", self.model, self.id),
            kind: "lightingcontroller".into(),
            channels: (1..=self.channels)
                .map(|n| wave_core::ChannelDescriptor {
                    name: format!("Channel {n}"),
                    leds: 1,
                    max_leds: 256,
                })
                .collect(),
        }
    }
}

impl AppState {
    pub fn added_descriptors(&self) -> Vec<wave_core::DeviceDescriptor> {
        self.added.iter().map(AddedDevice::descriptor).collect()
    }

    pub fn add_device(&mut self, model: &str) {
        let id = self.added.iter().map(|d| d.id).max().unwrap_or(0) + 1;
        self.added.push(AddedDevice {
            id,
            model: model.into(),
            channels: 0,
        });
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            fps_cap: 60,
            show_inspector: true,
            favorites: BTreeSet::new(),
            disabled_devices: BTreeSet::new(),
            last_effect: None,
            snap_grid: 0,
            auto_resume: true,
            gamma_correction: false,
            low_cpu: false,
            openrgb: false,
            bridge_tip_seen: false,
            openrgb_path: None,
            see_through: default_see_through(),
            enabled_devices: Default::default(),
            case_photo: None,
            light_theme: false,
            hyperglass: true,
            christmas: false,
            added: Vec::new(),
            collapsed: BTreeSet::new(),
        }
    }
}

fn state_path() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(local).join("WaveOpen").join("state.json"))
}

impl AppState {
    /// Opt-in devices are off until switched on; the rest are on until
    /// switched off.
    pub fn is_off(&self, key: &str) -> bool {
        if wave_io::drivers::opt_in(key) {
            !self.enabled_devices.contains(key)
        } else {
            self.disabled_devices.contains(key)
        }
    }

    pub fn set_on(&mut self, key: &str, on: bool) {
        if wave_io::drivers::opt_in(key) {
            if on {
                self.enabled_devices.insert(key.into());
            } else {
                self.enabled_devices.remove(key);
            }
        } else if on {
            self.disabled_devices.remove(key);
        } else {
            self.disabled_devices.insert(key.into());
        }
    }

    pub fn load() -> Self {
        let Some(path) = state_path() else {
            return Self::default();
        };
        let Ok(raw) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        serde_json::from_str::<Self>(&raw).unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = state_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, json);
        }
    }

    pub fn toggle_favorite(&mut self, key: &str) -> bool {
        let added = if self.favorites.contains(key) {
            self.favorites.remove(key);
            false
        } else {
            self.favorites.insert(key.to_string());
            true
        };
        self.save();
        added
    }

    pub fn is_favorite(&self, key: &str) -> bool {
        self.favorites.contains(key)
    }
}

#[cfg(test)]
mod opt_in_tests {
    use super::*;

    #[test]
    fn opt_in_devices_start_off_and_others_start_on() {
        let mut state = AppState::default();
        assert!(state.is_off("frugal:a") && !state.is_off("hid:0001:0002"));
        state.set_on("frugal:a", true);
        state.set_on("hid:0001:0002", false);
        assert!(!state.is_off("frugal:a") && state.is_off("hid:0001:0002"));
    }
}

#[cfg(test)]
mod added_tests {
    use super::*;

    #[test]
    fn an_added_controller_gets_the_channels_the_user_gives_it() {
        let mut state = AppState::default();
        state.add_device("Nollie 8");
        state.add_device("Other controller");
        assert_eq!(state.added[1].key(), "added:2");
        assert_eq!(state.added[0].max_channels(), 8);
        assert!(state.added_descriptors()[0].channels.is_empty());
        state.added[0].channels = 2;
        let channels = &state.added_descriptors()[0].channels;
        assert_eq!(channels[1].name, "Channel 2");
        assert_eq!(channels[1].max_leds, 256);
    }
}
