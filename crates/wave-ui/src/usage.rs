//! CPU and memory used by Wave and the processes it starts (the WebView2
//! effect browser). Sampled only while the Performance page is open.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};

#[derive(Clone, Copy, Debug, Default)]
pub struct Usage {
    /// Share of the whole processor, as Task Manager shows it.
    pub cpu_percent: f32,
    /// Private working set of Wave and its child processes.
    pub memory_mb: f32,
    /// The part of `memory_mb` that belongs to child processes.
    pub browser_mb: f32,
}

/// Busy time per process, in 100 ns ticks. A process seen for the first time
/// counts from the next sample.
fn cpu_percent(
    before: &HashMap<u32, u64>,
    now: &HashMap<u32, u64>,
    elapsed: Duration,
    cpus: usize,
) -> f32 {
    let busy: u64 = now
        .iter()
        .filter_map(|(pid, t)| before.get(pid).map(|b| t.saturating_sub(*b)))
        .sum();
    let available = elapsed.as_secs_f64() * 1e7 * cpus.max(1) as f64;
    if available <= 0.0 {
        return 0.0;
    }
    (busy as f64 / available * 100.0) as f32
}

struct Process {
    started: u64,
    busy: u64,
    private_bytes: usize,
}

fn ticks(t: FILETIME) -> u64 {
    (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64
}

fn read(pid: u32) -> Option<Process> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut times: [FILETIME; 4] = std::mem::zeroed();
        let [created, exited, kernel, user] = &mut times;
        let timed = GetProcessTimes(handle, created, exited, kernel, user) != 0;
        let mut memory: PROCESS_MEMORY_COUNTERS_EX2 = std::mem::zeroed();
        let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
        memory.cb = size;
        let measured = K32GetProcessMemoryInfo(
            handle,
            (&mut memory as *mut PROCESS_MEMORY_COUNTERS_EX2).cast::<PROCESS_MEMORY_COUNTERS>(),
            size,
        ) != 0;
        CloseHandle(handle);
        (timed && measured).then(|| Process {
            started: ticks(times[0]),
            busy: ticks(times[2]) + ticks(times[3]),
            private_bytes: memory.PrivateWorkingSetSize,
        })
    }
}

/// `(pid, parent pid)` of every process.
fn all_processes() -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry) != 0;
        while more {
            out.push((entry.th32ProcessID, entry.th32ParentProcessID));
            more = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    out
}

pub struct Sampler {
    before: HashMap<u32, u64>,
    at: Instant,
    cpus: usize,
}

impl Sampler {
    pub fn new() -> Self {
        let mut sampler = Self {
            before: HashMap::new(),
            at: Instant::now(),
            cpus: std::thread::available_parallelism().map_or(1, |n| n.get()),
        };
        sampler.sample();
        sampler
    }

    /// Usage since the previous call.
    pub fn sample(&mut self) -> Usage {
        let me = unsafe { GetCurrentProcessId() };
        let list = all_processes();
        let mut tree = vec![(me, read(me))];
        let mut next = 0;
        while next < tree.len() {
            let (parent, started) = (tree[next].0, tree[next].1.as_ref().map(|p| p.started));
            next += 1;
            for &(pid, ppid) in &list {
                if ppid != parent || tree.iter().any(|(seen, _)| *seen == pid) {
                    continue;
                }
                let child = read(pid);
                // Windows reuses ids: a real child is younger than its parent.
                if child.as_ref().map(|c| c.started) >= started {
                    tree.push((pid, child));
                }
            }
        }

        let now = Instant::now();
        let busy: HashMap<u32, u64> = tree
            .iter()
            .filter_map(|(pid, p)| Some((*pid, p.as_ref()?.busy)))
            .collect();
        let mb = |p: &Option<Process>| {
            p.as_ref().map_or(0.0, |p| p.private_bytes as f32 / 1_048_576.0)
        };
        let usage = Usage {
            cpu_percent: cpu_percent(&self.before, &busy, now - self.at, self.cpus),
            memory_mb: tree.iter().map(|(_, p)| mb(p)).sum(),
            browser_mb: tree.iter().skip(1).map(|(_, p)| mb(p)).sum(),
        };
        self.before = busy;
        self.at = now;
        usage
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_is_a_share_of_all_processors_and_skips_new_processes() {
        let before = HashMap::from([(1, 0)]);
        // Half a second of one core in one second on four cores.
        let now = HashMap::from([(1, 5_000_000), (2, 9_000_000)]);
        let got = cpu_percent(&before, &now, Duration::from_secs(1), 4);
        assert!((got - 12.5).abs() < 0.01, "{got}");
    }

    #[test]
    fn sampling_this_process_reports_memory() {
        let usage = Sampler::new().sample();
        assert!(usage.memory_mb > 0.0);
    }
}
