//! Lightweight, one-shot detection of other RGB apps that commonly fight over
//! the same USB HID / SMBus / NvAPI buses.

const CONFLICTING_PROCESSES: &[&str] = &[
    "SignalRgb.exe",
    "iCUE.exe",
    "GCC.exe",
    "LightingService.exe",
    "L-Connect 3.exe",
    "ArmouryCrate.Service.exe",
];

/// Whether another lighting app is open. Its background service does not count.
pub fn other_rgb_app_running() -> bool {
    detect_conflicts().iter().any(|p| p == CONFLICTING_PROCESSES[0])
}

pub fn detect_conflicts() -> Vec<String> {
    running(CONFLICTING_PROCESSES)
}

/// Which of these programs are open.
#[cfg(windows)]
pub fn running(targets: &[&str]) -> Vec<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let mut found = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() {
            return found;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;

        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                for &target in targets {
                    if name.eq_ignore_ascii_case(target)
                        && !found
                            .iter()
                            .any(|f: &String| f.eq_ignore_ascii_case(target))
                    {
                        found.push(target.to_string());
                    }
                }
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    found
}

#[cfg(not(windows))]
pub fn running(_targets: &[&str]) -> Vec<String> {
    Vec::new()
}
