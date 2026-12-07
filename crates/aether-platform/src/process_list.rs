//! The process table, as the task manager sees it.
//!
//! One snapshot per call: pid, parent, name, thread count, resident memory and
//! CPU share. CPU is a delta between samples, so the first call reports zero for
//! every process rather than inventing a value.

use aether_processes::{ProcessInfo, Snapshot};

/// Samples the process table and the machine totals.
pub fn snapshot(self_pid: u32) -> Snapshot {
    imp::snapshot(self_pid)
}

/// Ends a process. The task manager's two-step confirmation decides *whether*
/// to call this; the platform decides how.
pub fn terminate(pid: u32) -> std::io::Result<()> {
    imp::terminate(pid)
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};

    static PREV: OnceLock<Mutex<HashMap<u32, u64>>> = OnceLock::new();
    static TOTAL: OnceLock<Mutex<u64>> = OnceLock::new();

    fn cpu_total() -> u64 {
        std::fs::read_to_string("/proc/stat")
            .ok()
            .and_then(|text| {
                let line = text.lines().next()?.to_string();
                let total: u64 = line
                    .strip_prefix("cpu ")?
                    .split_whitespace()
                    .filter_map(|f| f.parse::<u64>().ok())
                    .sum();
                Some(total)
            })
            .unwrap_or(0)
    }

    fn memory_totals() -> (u64, u64) {
        let text = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
        let mut total = 0u64;
        let mut available = 0u64;
        for line in text.lines() {
            let mut parts = line.split_whitespace();
            match parts.next() {
                Some("MemTotal:") => {
                    total = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0) * 1024
                }
                Some("MemAvailable:") => {
                    available = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0) * 1024
                }
                _ => {}
            }
        }
        (total.saturating_sub(available), total)
    }

    fn process_ticks(pid: u32) -> Option<u64> {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let close = stat.rfind(')')?;
        let rest: Vec<&str> = stat[close + 2..].split_whitespace().collect();
        let user = rest.get(11)?.parse::<u64>().ok()?;
        let kernel = rest.get(12)?.parse::<u64>().ok()?;
        Some(user + kernel)
    }

    fn read_process(
        pid: u32,
        previous: &HashMap<u32, u64>,
        total_delta: u64,
    ) -> Option<ProcessInfo> {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let open = stat.find('(')?;
        let close = stat.rfind(')')?;
        let name = stat[open + 1..close].to_string();
        let rest: Vec<&str> = stat[close + 2..].split_whitespace().collect();
        // After the comm field: state(0) ppid(1) ... utime(11) stime(12) ... threads(17)
        let parent = rest.get(1)?.parse().ok()?;
        let ticks = process_ticks(pid)?;
        let threads = rest.get(17).and_then(|v| v.parse().ok()).unwrap_or(0);
        let memory_bytes = std::fs::read_to_string(format!("/proc/{pid}/status"))
            .ok()
            .and_then(|status| {
                status
                    .lines()
                    .find(|l| l.starts_with("VmRSS:"))
                    .and_then(|l| l.split_whitespace().nth(1))
                    .and_then(|v| v.parse::<u64>().ok())
            })
            .map(|kb| kb * 1024)
            .unwrap_or(0);
        let cpu_percent = match previous.get(&pid) {
            Some(before) if total_delta > 0 => {
                (ticks.saturating_sub(*before) as f64 / total_delta as f64 * 100.0) as f32
            }
            _ => 0.0,
        };
        Some(ProcessInfo {
            pid,
            parent,
            name,
            cpu_percent,
            memory_bytes,
            threads,
        })
    }

    pub fn terminate(pid: u32) -> std::io::Result<()> {
        // No libc dependency here: SIGTERM through the system `kill`.
        let status = std::process::Command::new("kill")
            .arg("-TERM")
            .arg(pid.to_string())
            .status()?;
        if status.success() {
            Ok(())
        } else {
            Err(std::io::Error::other(format!("kill -TERM {pid} failed")))
        }
    }

    pub fn snapshot(_self_pid: u32) -> Snapshot {
        let total_now = cpu_total();
        let total_slot = TOTAL.get_or_init(|| Mutex::new(0));
        let mut last_total = total_slot.lock().unwrap_or_else(|e| e.into_inner());
        let total_delta = total_now.saturating_sub(*last_total);
        *last_total = total_now;

        let slot = PREV.get_or_init(|| Mutex::new(HashMap::new()));
        let mut previous = slot.lock().unwrap_or_else(|e| e.into_inner());

        let mut processes = Vec::new();
        let mut current = HashMap::new();
        if let Ok(entries) = std::fs::read_dir("/proc") {
            for entry in entries.flatten() {
                let Some(pid) = entry.file_name().to_string_lossy().parse::<u32>().ok() else {
                    continue;
                };
                if let Some(info) = read_process(pid, &previous, total_delta) {
                    if let Some(ticks) = process_ticks(pid) {
                        current.insert(pid, ticks);
                    }
                    processes.push(info);
                }
            }
        }
        *previous = current;
        let (used_memory_bytes, total_memory_bytes) = memory_totals();
        let cpu_percent = busy_share().unwrap_or_else(|| {
            processes
                .iter()
                .map(|p| p.cpu_percent)
                .sum::<f32>()
                .clamp(0.0, 100.0)
        });
        Snapshot {
            processes,
            cpu_percent,
            used_memory_bytes,
            total_memory_bytes,
        }
    }

    /// `/proc/stat` busy share, computed here so this crate does not depend on
    /// the widget engine.
    fn busy_share() -> Option<f32> {
        let text = std::fs::read_to_string("/proc/stat").ok()?;
        let fields: Vec<u64> = text
            .lines()
            .next()?
            .strip_prefix("cpu ")?
            .split_whitespace()
            .filter_map(|f| f.parse().ok())
            .collect();
        if fields.len() < 5 {
            return None;
        }
        let idle = fields[3] + fields[4];
        let total: u64 = fields.iter().sum();
        Some(((1.0 - idle as f32 / total as f32) * 100.0).clamp(0.0, 100.0))
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use std::time::Instant;
    use windows::Win32::Foundation::{CloseHandle, FILETIME};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
    };

    /// Last CPU ticks per process, with when they were taken.
    static PREV: OnceLock<Mutex<HashMap<u32, (u64, Instant)>>> = OnceLock::new();

    fn filetime_to_u64(ft: FILETIME) -> u64 {
        ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
    }

    fn process_times(pid: u32) -> Option<u64> {
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let (mut created, mut exited, mut kernel, mut user) = (
                FILETIME::default(),
                FILETIME::default(),
                FILETIME::default(),
                FILETIME::default(),
            );
            let ok = GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user);
            let _ = CloseHandle(handle);
            if ok.is_err() {
                return None;
            }
            Some(filetime_to_u64(kernel) + filetime_to_u64(user))
        }
    }

    fn memory(pid: u32) -> u64 {
        unsafe {
            let Ok(handle) = OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ,
                false,
                pid,
            ) else {
                return 0;
            };
            let mut counters = PROCESS_MEMORY_COUNTERS::default();
            let ok = GetProcessMemoryInfo(
                handle,
                &mut counters,
                std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            );
            let _ = CloseHandle(handle);
            if ok.is_err() {
                0
            } else {
                counters.WorkingSetSize as u64
            }
        }
    }

    pub fn terminate(pid: u32) -> std::io::Result<()> {
        use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
        unsafe {
            let handle = OpenProcess(PROCESS_TERMINATE, false, pid)
                .map_err(|e| std::io::Error::other(e.message()))?;
            let ended = TerminateProcess(handle, 1);
            let _ = CloseHandle(handle);
            ended.map_err(|e| std::io::Error::other(e.message()))
        }
    }

    pub fn snapshot(_self_pid: u32) -> Snapshot {
        let slot = PREV.get_or_init(|| Mutex::new(HashMap::new()));
        let mut previous = slot.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let cores = std::thread::available_parallelism()
            .map(|n| n.get() as f64)
            .unwrap_or(1.0);
        let mut processes = Vec::new();
        let mut current = HashMap::new();

        unsafe {
            let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                return Snapshot::default();
            };
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            if Process32FirstW(snapshot, &mut entry).is_ok() {
                loop {
                    let pid = entry.th32ProcessID;
                    let end = entry
                        .szExeFile
                        .iter()
                        .position(|c| *c == 0)
                        .unwrap_or(entry.szExeFile.len());
                    let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
                    let parent = entry.th32ParentProcessID;
                    let threads = entry.cntThreads;
                    if pid != 0 {
                        let ticks = process_times(pid).unwrap_or(0);
                        let cpu_percent = previous
                            .get(&pid)
                            .map(|(before, taken)| {
                                let delta_ticks =
                                    ticks.saturating_sub(*before) as f64 / 10_000_000.0;
                                let seconds = now.duration_since(*taken).as_secs_f64().max(0.001);
                                // Percent of total machine CPU.
                                (delta_ticks / seconds / cores * 100.0).clamp(0.0, 100.0) as f32
                            })
                            .unwrap_or(0.0);
                        current.insert(pid, (ticks, now));
                        processes.push(ProcessInfo {
                            pid,
                            parent,
                            name,
                            cpu_percent,
                            memory_bytes: memory(pid),
                            threads,
                        });
                    }
                    if Process32NextW(snapshot, &mut entry).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snapshot);
        }
        *previous = current;

        let cpu_percent = match crate::sysinfo::sample(crate::sysinfo::Metric::CpuPercent) {
            crate::sysinfo::Sample::Number(value) => value as f32,
            _ => processes
                .iter()
                .map(|p| p.cpu_percent)
                .sum::<f32>()
                .clamp(0.0, 100.0),
        };
        let (used_memory_bytes, total_memory_bytes) =
            match crate::sysinfo::sample(crate::sysinfo::Metric::MemoryUsedMb) {
                crate::sysinfo::Sample::Number(used_mb) => {
                    let total_mb =
                        match crate::sysinfo::sample(crate::sysinfo::Metric::MemoryTotalMb) {
                            crate::sysinfo::Sample::Number(total) => total,
                            _ => 0.0,
                        };
                    (
                        (used_mb * 1024.0 * 1024.0) as u64,
                        (total_mb * 1024.0 * 1024.0) as u64,
                    )
                }
                _ => (0, 0),
            };
        Snapshot {
            processes,
            cpu_percent,
            used_memory_bytes,
            total_memory_bytes,
        }
    }
}
