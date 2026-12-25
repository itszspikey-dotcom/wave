//! RustyFiles' look (`look.json`), followed when Wave runs as one of its
//! add-ons. Without the file Wave keeps its own themes.
//! Text size and languages other than English are not followed.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{PoisonError, RwLock};
use std::time::SystemTime;

use gpui::Rgba;
use serde::Deserialize;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Look {
    pub theme: String,
    pub accent: String,
    pub font: String,
    pub material: String,
    pub glass: Option<Glass>,
    colors: HashMap<String, String>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(default)]
pub struct Glass {
    pub frost: f32,
    pub tint: f32,
    pub refraction: f32,
    pub saturation: f32,
}

impl Default for Glass {
    fn default() -> Self {
        Self {
            frost: 50.0,
            tint: 50.0,
            refraction: 50.0,
            saturation: 50.0,
        }
    }
}

impl Look {
    pub fn colour(&self, name: &str) -> Option<Rgba> {
        parse_colour(self.colors.get(name)?)
    }

    pub fn is_light(&self) -> bool {
        self.theme == "light"
    }
}

fn parse(text: &str) -> Option<Look> {
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

/// `#RRGGBB` or `#RRGGBBAA`.
fn parse_colour(text: &str) -> Option<Rgba> {
    let hex = text.strip_prefix('#')?;
    let n = u32::from_str_radix(hex, 16).ok()?;
    match hex.len() {
        6 => Some(gpui::rgb(n)),
        8 => Some(gpui::rgba(n)),
        _ => None,
    }
}

static LOOK: RwLock<Option<Look>> = RwLock::new(None);
static SEEN: RwLock<Option<SystemTime>> = RwLock::new(None);
static OVERRIDDEN: AtomicBool = AtomicBool::new(false);

/// The look in force, if any.
pub fn get<T>(read: impl FnOnce(&Look) -> Option<T>) -> Option<T> {
    LOOK.read()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(read)
}

pub fn colour(name: &str) -> Option<Rgba> {
    get(|look| look.colour(name))
}

/// The user picked a theme in Wave: theirs wins until the next start.
pub fn override_by_user() {
    OVERRIDDEN.store(true, Ordering::Relaxed);
    *LOOK.write().unwrap_or_else(PoisonError::into_inner) = None;
}

fn path() -> Option<PathBuf> {
    if let Some(set) = std::env::var_os("RUSTYFILES_LOOK") {
        return Some(set.into());
    }
    // <add-ons folder>\look.json, two folders above the program's folder.
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.parent()?.parent()?.join("look.json"))
}

/// Reads the file again if it changed. True when there is a new look.
pub fn reload() -> bool {
    if OVERRIDDEN.load(Ordering::Relaxed) {
        return false;
    }
    let Some(path) = path() else { return false };
    let Ok(modified) = std::fs::metadata(&path).and_then(|m| m.modified()) else {
        return false;
    };
    let mut seen = SEEN.write().unwrap_or_else(PoisonError::into_inner);
    if *seen == Some(modified) {
        return false;
    }
    let Some(look) = std::fs::read_to_string(&path).ok().and_then(|t| parse(&t)) else {
        return false;
    };
    *seen = Some(modified);
    *LOOK.write().unwrap_or_else(PoisonError::into_inner) = Some(look);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_file_reads_and_unknown_fields_are_ignored() {
        let look = parse(
            "\u{feff}{\"version\":1,\"theme\":\"light\",\"accent\":\"#29F7FF\",\"glass\":null,\
             \"new\":3,\"colors\":{\"window\":\"#20202066\",\"card\":\"#2C2C2C\",\"text\":\"red\"}}",
        )
        .unwrap();
        assert!(look.is_light());
        assert_eq!(look.colour("window"), Some(gpui::rgba(0x20202066)));
        assert_eq!(look.colour("card"), Some(gpui::rgb(0x2C2C2C)));
        assert_eq!(look.colour("text"), None);
    }
}
