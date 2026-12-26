//! "Start with Windows" as a Run entry, so Wave starts without administrator
//! rights. Wave can sit in a folder any program of the user can write to (as a
//! RustyFiles add-on it does), so nothing may start it elevated by itself:
//! whatever replaced the file would get those rights without a prompt.
//!
//! Versions up to 0.1.2 used a scheduled task with highest privileges. It is
//! removed as soon as Wave has the rights to.

use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Output};

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "Wave";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn is_autostart_enabled() -> bool {
    entry(NAME).is_some() || old_task_exists()
}

pub fn set_autostart(enable: bool) -> Result<(), String> {
    if enable {
        set_entry(NAME, &current_command()?)?;
    } else {
        delete_entry(NAME)?;
    }
    if old_task_exists() {
        delete_old_task().or_else(|_| delete_old_task_elevated())?;
    }
    Ok(())
}

/// Runs at every start. An add-on update puts Wave in a new folder, so the
/// stored path is written again when it differs; the old task is replaced.
/// Returns what the user has to be told.
pub fn refresh() -> Option<String> {
    let result = if old_task_exists() {
        if delete_old_task().is_err() {
            return Some(
                "An older startup task still starts Wave as administrator. \
                 Turn Start with Windows off and on again in Settings to replace it."
                    .into(),
            );
        }
        current_command().and_then(|command| set_entry(NAME, &command))
    } else {
        match entry(NAME) {
            Some(stored) => current_command().and_then(|command| {
                if stored == command {
                    Ok(())
                } else {
                    set_entry(NAME, &command)
                }
            }),
            None => Ok(()),
        }
    };
    result.err().map(|why| format!("Start with Windows: {why}"))
}

fn current_command() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    Ok(command_line(&exe))
}

fn command_line(exe: &Path) -> String {
    format!("\"{}\" --hidden", exe.display())
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn entry(name: &str) -> Option<String> {
    let (key, name) = (wide(RUN_KEY), wide(name));
    let mut buffer = [0u16; 2048];
    let mut bytes = std::mem::size_of_val(&buffer) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let text = &buffer[..bytes as usize / 2];
    Some(String::from_utf16_lossy(text).trim_end_matches('\0').to_string())
}

fn set_entry(name: &str, command: &str) -> Result<(), String> {
    let (key, name, data) = (wide(RUN_KEY), wide(name), wide(command));
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            REG_SZ,
            data.as_ptr().cast(),
            (data.len() * 2) as u32,
        )
    };
    match status {
        ERROR_SUCCESS => Ok(()),
        code => Err(format!("the startup entry could not be written ({code})")),
    }
}

fn delete_entry(name: &str) -> Result<(), String> {
    let (key, name) = (wide(RUN_KEY), wide(name));
    match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) } {
        ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
        code => Err(format!("the startup entry could not be removed ({code})")),
    }
}

fn old_task_exists() -> bool {
    schtasks(&["/Query", "/TN", NAME]).is_ok_and(|o| o.status.success())
}

fn delete_old_task() -> Result<(), String> {
    let out = schtasks(&["/Delete", "/TN", NAME, "/F"]).map_err(|e| format!("schtasks: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Deleting the task needs administrator rights: ask for them for just that.
fn delete_old_task_elevated() -> Result<(), String> {
    let delete = format!(
        "Start-Process schtasks.exe -Verb RunAs -Wait -WindowStyle Hidden \
         -ArgumentList '/Delete /TN \"{NAME}\" /F'"
    );
    Command::new("powershell.exe")
        .args(["-NoProfile", "-Command", &delete])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("powershell: {e}"))?;
    if old_task_exists() {
        return Err("the old startup task could not be removed".into());
    }
    Ok(())
}

fn schtasks(args: &[&str]) -> std::io::Result<Output> {
    Command::new("schtasks.exe")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_path_is_quoted_and_starts_hidden() {
        let command = command_line(Path::new(r"C:\A & B\wave.exe"));
        assert_eq!(command, r#""C:\A & B\wave.exe" --hidden"#);
    }

    #[test]
    fn a_run_entry_is_written_read_and_removed() {
        // Its own name, so a real "Start with Windows" entry is left alone.
        let name = format!("WaveTest{}", std::process::id());
        assert_eq!(entry(&name), None);
        set_entry(&name, "\"C:\\ü\\wave.exe\" --hidden").unwrap();
        let stored = entry(&name);
        delete_entry(&name).unwrap();
        assert_eq!(stored.as_deref(), Some("\"C:\\ü\\wave.exe\" --hidden"));
        assert_eq!(entry(&name), None);
        delete_entry(&name).unwrap();
    }
}
