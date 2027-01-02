//! The user's Studio effects, one JSON file each in `%LOCALAPPDATA%\Wave\studio`.

use std::path::PathBuf;

use wave_native::studio::StudioEffect;

fn folder() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("WaveOpen")
            .join("studio"),
    )
}

/// The file name for an effect: its name with anything Windows dislikes replaced.
fn file_name(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_'()".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    // The prefix keeps names such as `CON` from being reserved.
    format!("fx {}.json", safe.trim())
}

/// Every saved effect, by name.
pub fn list() -> Vec<StudioEffect> {
    let Some(folder) = folder() else {
        return Vec::new();
    };
    let mut out: Vec<StudioEffect> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| serde_json::from_str(&std::fs::read_to_string(e.path()).ok()?).ok())
        .collect();
    out.sort_by_key(|e| e.name.to_lowercase());
    out
}

/// Whether two names would share a file.
pub fn same_file(a: &str, b: &str) -> bool {
    file_name(a).to_lowercase() == file_name(b).to_lowercase()
}

/// Writes the effect. `previous` is the name it was saved under before, whose
/// file is removed if the name changed.
pub fn save(effect: &StudioEffect, previous: Option<&str>) -> Result<(), String> {
    let folder = folder().ok_or("LOCALAPPDATA is not set")?;
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let text = serde_json::to_string_pretty(effect).map_err(|e| e.to_string())?;
    std::fs::write(folder.join(file_name(&effect.name)), text).map_err(|e| e.to_string())?;
    if let Some(old) = previous.filter(|old| !same_file(old, &effect.name)) {
        delete(old);
    }
    Ok(())
}

pub fn delete(name: &str) {
    if let Some(folder) = folder() {
        let _ = std::fs::remove_file(folder.join(file_name(name)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_cannot_escape_the_folder() {
        assert_eq!(file_name("..\\..\\evil/x"), "fx ______evil_x.json");
        assert_eq!(file_name("Night rain"), "fx Night rain.json");
        assert_eq!(file_name("내 효과 1"), "fx 내 효과 1.json");
        assert!(!same_file("내 효과 1", "내 효과 2"));
        assert!(same_file("Night", "night"));
    }
}
