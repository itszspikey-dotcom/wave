//! "Start with Windows" as a scheduled task with highest privileges.
//!
//! RAM lighting goes through PawnIO, which needs administrator rights. An
//! HKCU Run entry cannot grant them; a logon task can, without a UAC prompt.
//! Creating or deleting such a task needs Wave itself to be elevated.

use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Output};

const TASK_NAME: &str = "Wave";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn is_autostart_enabled() -> bool {
    schtasks(&["/Query", "/TN", TASK_NAME]).is_ok_and(|o| o.status.success())
}

pub fn set_autostart(enable: bool) -> Result<(), String> {
    if !enable {
        if !is_autostart_enabled() {
            return Ok(());
        }
        return run(&["/Delete", "/TN", TASK_NAME, "/F"]).or_else(|_| delete_elevated());
    }

    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let user = format!(
        "{}\\{}",
        std::env::var("USERDOMAIN").map_err(|_| "USERDOMAIN is not set")?,
        std::env::var("USERNAME").map_err(|_| "USERNAME is not set")?
    );
    // schtasks reads the definition from a UTF-16 file.
    let xml = std::env::temp_dir().join("wave-autostart.xml");
    let bytes: Vec<u8> = std::iter::once(0xFEFF)
        .chain(task_xml(&exe, &user).encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    std::fs::write(&xml, bytes).map_err(|e| format!("write task file: {e}"))?;
    let path = xml.to_string_lossy();
    let result = run(&["/Create", "/TN", TASK_NAME, "/XML", &path, "/F"]);
    let _ = std::fs::remove_file(&xml);
    result
}

/// Deleting the task needs administrator rights: ask for them for just that.
fn delete_elevated() -> Result<(), String> {
    let delete = format!(
        "Start-Process schtasks.exe -Verb RunAs -Wait -WindowStyle Hidden \
         -ArgumentList '/Delete /TN \"{TASK_NAME}\" /F'"
    );
    Command::new("powershell.exe")
        .args(["-NoProfile", "-Command", &delete])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("powershell: {e}"))?;
    if is_autostart_enabled() {
        return Err("the startup task could not be removed".into());
    }
    Ok(())
}

/// The defaults of `schtasks` stop a task after 72 hours and skip it on
/// battery, so the definition is spelled out.
fn task_xml(exe: &Path, user: &str) -> String {
    let exe = escape(&exe.to_string_lossy());
    let user = escape(user);
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers>
    <LogonTrigger>
      <UserId>{user}</UserId>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{exe}</Command>
      <Arguments>--hidden</Arguments>
    </Exec>
  </Actions>
</Task>
"#
    )
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn schtasks(args: &[&str]) -> std::io::Result<Output> {
    Command::new("schtasks.exe")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
}

fn run(args: &[&str]) -> Result<(), String> {
    let out = schtasks(args).map_err(|e| format!("schtasks: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let why = String::from_utf8_lossy(&out.stderr);
        Err(format!("{} (run Wave as administrator)", why.trim()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_runs_elevated_without_a_time_limit() {
        let xml = task_xml(Path::new(r"C:\A & B\wave-gui.exe"), r"PC\me");
        assert!(xml.contains("<Command>C:\\A &amp; B\\wave-gui.exe</Command>"));
        assert!(xml.contains("<Arguments>--hidden</Arguments>"));
        assert!(xml.contains("<RunLevel>HighestAvailable</RunLevel>"));
        assert!(xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
    }
}
