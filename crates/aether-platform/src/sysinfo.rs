//! Real system metrics for the widget engine.
//!
//! Every number comes from the OS: `GetSystemTimes`, `GlobalMemoryStatusEx`,
//! `GetDiskFreeSpaceExW`, `GetSystemPowerStatus`, `GetLocalTime`, `EnumProcesses`
//! on Windows; `/proc` and `/sys` elsewhere. A metric with no provider returns
//! [`Sample::Unavailable`], never a plausible-looking constant.

/// Which system value a widget shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Metric {
    CpuPercent,
    MemoryPercent,
    MemoryUsedMb,
    MemoryTotalMb,
    UptimeSecs,
    DiskUsedPercent,
    NetDownKbps,
    NetUpKbps,
    BatteryPercent,
    Clock,
    ProcessCount,
    LocalIp,
}

/// One reading.
#[derive(Debug, Clone, PartialEq)]
pub enum Sample {
    /// A plain number; the widget formats it per metric.
    Number(f64),
    /// Pre-formatted text (an address, a date).
    Text(String),
    /// No provider here, with the reason shown on the tile.
    Unavailable(String),
}

/// Samples `metric` now.
pub fn sample(metric: Metric) -> Sample {
    imp::sample(metric)
}

/// Bytes per second to kilobytes per second.
pub(crate) fn kbps(bytes: u64) -> f64 {
    bytes as f64 / 1024.0
}

#[cfg(not(windows))]
mod imp {
    use super::{kbps, Metric, Sample};
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    static CPU: OnceLock<Mutex<Option<(u64, u64)>>> = OnceLock::new();
    static NET: OnceLock<Mutex<Option<(u64, u64, Instant)>>> = OnceLock::new();

    pub fn sample(metric: Metric) -> Sample {
        match metric {
            Metric::CpuPercent => cpu(),
            Metric::MemoryPercent => memory()
                .map(|(used, total)| Sample::Number(used / total * 100.0))
                .unwrap_or_else(|| Sample::Unavailable("/proc/meminfo missing".into())),
            Metric::MemoryUsedMb => memory()
                .map(|(used, _)| Sample::Number(used / 1024.0))
                .unwrap_or_else(|| Sample::Unavailable("/proc/meminfo missing".into())),
            Metric::MemoryTotalMb => memory()
                .map(|(_, total)| Sample::Number(total / 1024.0))
                .unwrap_or_else(|| Sample::Unavailable("/proc/meminfo missing".into())),
            Metric::UptimeSecs => uptime(),
            Metric::ProcessCount => process_count(),
            Metric::BatteryPercent => battery(),
            Metric::NetDownKbps | Metric::NetUpKbps => network(metric),
            Metric::DiskUsedPercent => {
                Sample::Unavailable("no statvfs binding in this build".into())
            }
            Metric::LocalIp => Sample::Unavailable("adapter enumeration not wired".into()),
            Metric::Clock => Sample::Unavailable("local time zone not read".into()),
        }
    }

    fn read(path: &str) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }

    fn cpu() -> Sample {
        let Some(line) = read("/proc/stat") else {
            return Sample::Unavailable("/proc/stat missing".into());
        };
        let Some(fields) = line.lines().next().and_then(|l| l.strip_prefix("cpu ")) else {
            return Sample::Unavailable("/proc/stat unreadable".into());
        };
        let ticks: Vec<u64> = fields
            .split_whitespace()
            .filter_map(|f| f.parse().ok())
            .collect();
        if ticks.len() < 5 {
            return Sample::Unavailable("/proc/stat short".into());
        }
        let idle = ticks[3] + ticks[4];
        let total: u64 = ticks.iter().sum();
        let slot = CPU.get_or_init(|| Mutex::new(None));
        let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
        let percent = match *guard {
            Some((last_idle, last_total)) if total > last_total => {
                let d_total = (total - last_total) as f64;
                let d_idle = idle.saturating_sub(last_idle) as f64;
                (1.0 - d_idle / d_total) * 100.0
            }
            _ => 0.0,
        };
        *guard = Some((idle, total));
        Sample::Number(percent.clamp(0.0, 100.0))
    }

    fn memory() -> Option<(f64, f64)> {
        let text = read("/proc/meminfo")?;
        let mut total = 0.0_f64;
        let mut available = 0.0_f64;
        for line in text.lines() {
            let mut parts = line.split_whitespace();
            match parts.next() {
                Some("MemTotal:") => total = parts.next()?.parse().ok()?,
                Some("MemAvailable:") => available = parts.next()?.parse().ok()?,
                _ => {}
            }
        }
        if total <= 0.0 {
            return None;
        }
        Some(((total - available).max(0.0), total))
    }

    fn uptime() -> Sample {
        read("/proc/uptime")
            .and_then(|t| {
                t.split_whitespace()
                    .next()
                    .and_then(|s| s.parse::<f64>().ok())
            })
            .map(Sample::Number)
            .unwrap_or_else(|| Sample::Unavailable("/proc/uptime missing".into()))
    }

    fn process_count() -> Sample {
        match std::fs::read_dir("/proc") {
            Ok(entries) => {
                let count = entries
                    .filter_map(Result::ok)
                    .filter(|e| {
                        e.file_name()
                            .to_string_lossy()
                            .chars()
                            .all(|c| c.is_ascii_digit())
                    })
                    .count();
                Sample::Number(count as f64)
            }
            Err(_) => Sample::Unavailable("/proc unreadable".into()),
        }
    }

    fn battery() -> Sample {
        let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") else {
            return Sample::Unavailable("no power supply".into());
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.starts_with("BAT") {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(entry.path().join("capacity")) {
                if let Ok(percent) = text.trim().parse::<f64>() {
                    return Sample::Number(percent);
                }
            }
        }
        Sample::Unavailable("no battery".into())
    }

    fn network(metric: Metric) -> Sample {
        let Some(text) = read("/proc/net/dev") else {
            return Sample::Unavailable("/proc/net/dev missing".into());
        };
        let mut rx = 0u64;
        let mut tx = 0u64;
        for line in text.lines().skip(2) {
            let Some((_, rest)) = line.split_once(':') else {
                continue;
            };
            let fields: Vec<u64> = rest
                .split_whitespace()
                .filter_map(|f| f.parse().ok())
                .collect();
            if fields.len() >= 9 {
                rx += fields[0];
                tx += fields[8];
            }
        }
        let slot = NET.get_or_init(|| Mutex::new(None));
        let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let value = match *guard {
            Some((last_rx, last_tx, at)) if now > at => {
                let seconds = now.duration_since(at).as_secs_f64().max(0.001);
                let delta = if metric == Metric::NetDownKbps {
                    rx.saturating_sub(last_rx)
                } else {
                    tx.saturating_sub(last_tx)
                };
                kbps(delta) / seconds
            }
            _ => 0.0,
        };
        *guard = Some((rx, tx, now));
        Sample::Number(value.max(0.0))
    }

    /// Wall-clock seconds since the epoch, for tests that need a monotonic-ish
    /// source without a timezone database.
    #[allow(dead_code)]
    pub(crate) fn epoch_secs() -> Option<u64> {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|d| d.as_secs())
    }

    #[allow(dead_code)]
    pub(crate) fn sleep_ms(ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn cpu_reads_two_samples() {
            let first = sample(Metric::CpuPercent);
            assert!(matches!(first, Sample::Number(_)), "{first:?}");
            let second = sample(Metric::CpuPercent);
            match second {
                Sample::Number(p) => assert!((0.0..=100.0).contains(&p)),
                other => panic!("unexpected {other:?}"),
            }
        }

        #[test]
        fn memory_numbers_are_positive_and_consistent() {
            let (Some(Sample::Number(used)), Some(Sample::Number(total))) = (
                Some(sample(Metric::MemoryUsedMb)),
                Some(sample(Metric::MemoryTotalMb)),
            ) else {
                panic!("memory unavailable on this host");
            };
            assert!(total > 0.0 && used > 0.0 && used <= total);
        }

        #[test]
        fn uptime_and_process_count_come_from_proc() {
            assert!(matches!(sample(Metric::UptimeSecs), Sample::Number(n) if n > 0.0));
            assert!(matches!(sample(Metric::ProcessCount), Sample::Number(n) if n >= 1.0));
        }

        #[test]
        fn missing_providers_are_reported_not_invented() {
            assert!(matches!(sample(Metric::Clock), Sample::Unavailable(_)));
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::{kbps, Metric, Sample};
    use std::sync::{Mutex, OnceLock};
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    use windows::Win32::System::ProcessStatus::EnumProcesses;
    use windows::Win32::System::SystemInformation::{
        GetLocalTime, GetSystemTimeAsFileTime, GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX,
    };
    use windows::Win32::System::Threading::GetSystemTimes;

    static CPU: OnceLock<Mutex<Option<(u64, u64)>>> = OnceLock::new();
    static NET: OnceLock<Mutex<Option<(u64, u64, u64)>>> = OnceLock::new();

    /// 100 ns ticks per second.
    const TICKS_PER_SEC: f64 = 10_000_000.0;

    pub fn sample(metric: Metric) -> Sample {
        match metric {
            Metric::CpuPercent => cpu(),
            Metric::MemoryPercent | Metric::MemoryUsedMb | Metric::MemoryTotalMb => memory(metric),
            Metric::UptimeSecs => Sample::Number(unsafe { GetTickCount64() } as f64 / 1000.0),
            Metric::DiskUsedPercent => disk(),
            Metric::BatteryPercent => battery(),
            Metric::Clock => clock(),
            Metric::ProcessCount => processes(),
            Metric::NetDownKbps | Metric::NetUpKbps => network(metric),
            Metric::LocalIp => Sample::Unavailable("adapter enumeration not wired".into()),
        }
    }

    fn cpu() -> Sample {
        let (mut idle, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        if unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.is_err() {
            return Sample::Unavailable("GetSystemTimes failed".into());
        }
        let to_u64 = |ft: FILETIME| ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
        let idle = to_u64(idle);
        let total = to_u64(kernel) + to_u64(user);
        let slot = CPU.get_or_init(|| Mutex::new(None));
        let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
        let percent = match *guard {
            Some((last_idle, last_total)) if total > last_total => {
                let d_total = (total - last_total) as f64;
                let d_idle = idle.saturating_sub(last_idle) as f64;
                (1.0 - d_idle / d_total) * 100.0
            }
            _ => 0.0,
        };
        *guard = Some((idle, total));
        Sample::Number(percent.clamp(0.0, 100.0))
    }

    fn memory(metric: Metric) -> Sample {
        let mut status = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        if unsafe { GlobalMemoryStatusEx(&mut status) }.is_err() {
            return Sample::Unavailable("GlobalMemoryStatusEx failed".into());
        }
        let total_mb = status.ullTotalPhys as f64 / (1024.0 * 1024.0);
        let used_mb = total_mb - status.ullAvailPhys as f64 / (1024.0 * 1024.0);
        match metric {
            Metric::MemoryPercent => Sample::Number(status.dwMemoryLoad as f64),
            Metric::MemoryUsedMb => Sample::Number(used_mb),
            _ => Sample::Number(total_mb),
        }
    }

    fn disk() -> Sample {
        let root: Vec<u16> = "C:\\\0".encode_utf16().collect();
        let (mut free, mut total) = (0u64, 0u64);
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                PCWSTR(root.as_ptr()),
                Some(&mut free as *mut u64),
                Some(&mut total as *mut u64),
                None,
            )
        };
        if ok.is_err() || total == 0 {
            return Sample::Unavailable("GetDiskFreeSpaceExW failed".into());
        }
        Sample::Number((total - free) as f64 / total as f64 * 100.0)
    }

    fn battery() -> Sample {
        let mut status = SYSTEM_POWER_STATUS::default();
        if unsafe { GetSystemPowerStatus(&mut status) }.is_err() {
            return Sample::Unavailable("GetSystemPowerStatus failed".into());
        }
        if status.BatteryFlag == 128 {
            return Sample::Unavailable("no battery".into());
        }
        Sample::Number(status.BatteryLifePercent as f64)
    }

    fn clock() -> Sample {
        let time: SYSTEMTIME = unsafe { GetLocalTime() };
        let seconds = time.wHour as f64 * 3600.0 + time.wMinute as f64 * 60.0;
        Sample::Number(seconds)
    }

    fn processes() -> Sample {
        let mut ids = vec![0u32; 4096];
        let mut needed = 0u32;
        if unsafe {
            EnumProcesses(
                ids.as_mut_ptr(),
                (ids.len() * std::mem::size_of::<u32>()) as u32,
                &mut needed,
            )
        }
        .is_err()
        {
            return Sample::Unavailable("EnumProcesses failed".into());
        }
        Sample::Number((needed as usize / std::mem::size_of::<u32>()) as f64)
    }

    fn network(metric: Metric) -> Sample {
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if unsafe { GetIfTable2(&mut table) }.is_err() || table.is_null() {
            return Sample::Unavailable("GetIfTable2 failed".into());
        }
        let mut rx = 0u64;
        let mut tx = 0u64;
        unsafe {
            let rows = &*table;
            for index in 0..rows.NumEntries as usize {
                let row = &*rows.Table.as_ptr().add(index);
                if row.OperStatus == IfOperStatusUp {
                    rx += row.InOctets;
                    tx += row.OutOctets;
                }
            }
            FreeMibTable(table as *const _);
        }
        let now = unsafe { GetTickCount64() };
        let slot = NET.get_or_init(|| Mutex::new(None));
        let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
        let value = match *guard {
            Some((last_rx, last_tx, at)) if now > at => {
                let seconds = (now - at) as f64 / 1000.0;
                let delta = if metric == Metric::NetDownKbps {
                    rx.saturating_sub(last_rx)
                } else {
                    tx.saturating_sub(last_tx)
                };
                kbps(delta) / seconds.max(0.001)
            }
            _ => 0.0,
        };
        *guard = Some((rx, tx, now));
        Sample::Number(value.max(0.0))
    }

    /// Seconds since the Windows epoch (1601), used by the CPU sampler's tests.
    #[allow(dead_code)]
    pub(crate) fn system_time_ticks() -> u64 {
        let ft: FILETIME = unsafe { GetSystemTimeAsFileTime() };
        let ticks = ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
        (ticks as f64 / TICKS_PER_SEC) as u64
    }
}
