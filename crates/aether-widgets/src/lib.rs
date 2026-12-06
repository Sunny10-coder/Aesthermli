//! Widgets: a small polling engine over real system metrics.
//!
//! A widget declares which [`Metric`] it shows and how often it refreshes; the
//! [`Engine`] samples only visible, due widgets, so 72 widgets cost what the
//! desktop actually shows. Values come from [`aether_platform::sysinfo`]; when a
//! metric has no provider on this OS the widget renders an "unavailable" state
//! instead of an invented number.

use aether_platform::sysinfo::{Metric, Sample};

/// One widget in the catalogue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WidgetDef {
    /// Stable id used in config and history.
    pub id: &'static str,
    pub name: &'static str,
    pub category: Category,
    /// The metric this widget reads, or `None` while it has no real source.
    pub metric: Option<Metric>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    System,
    Network,
    Storage,
    Time,
    Media,
    Productivity,
    Developer,
    SmartHome,
    Fun,
}

/// A placed widget: a definition plus its refresh and current value.
#[derive(Debug, Clone)]
pub struct Slot {
    pub def: WidgetDef,
    /// Minimum time between samples, in milliseconds.
    pub interval_ms: u64,
    /// Only visible widgets are sampled.
    pub visible: bool,
    pub value: Value,
    next_due_ms: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// Not sampled yet (first frame shows a skeleton, not a zero).
    Pending,
    Sample(Sample),
}

impl Slot {
    pub fn new(def: WidgetDef, interval_ms: u64) -> Slot {
        Slot {
            def,
            interval_ms,
            visible: true,
            value: Value::Pending,
            next_due_ms: 0,
        }
    }

    /// True when this widget wants a sample at `now_ms`.
    pub fn due(&self, now_ms: u64) -> bool {
        self.visible && self.def.metric.is_some() && now_ms >= self.next_due_ms
    }
}

/// The polling engine.
#[derive(Debug, Clone, Default)]
pub struct Engine {
    pub slots: Vec<Slot>,
    /// Wall-clock ms of the last poll, for scheduling.
    pub last_poll_ms: u64,
    /// Samples taken since start (test and telemetry hook).
    pub samples_taken: u64,
}

impl Engine {
    /// Builds an engine from catalogue ids; unknown ids are skipped.
    pub fn from_ids(ids: &[&str], interval_ms: u64) -> Engine {
        let catalog = catalog();
        let slots = ids
            .iter()
            .filter_map(|id| catalog.iter().find(|d| d.id == *id).cloned())
            .map(|def| Slot::new(def, interval_ms))
            .collect();
        Engine {
            slots,
            last_poll_ms: 0,
            samples_taken: 0,
        }
    }

    /// Samples every visible, due widget. Returns how many were refreshed.
    pub fn poll(&mut self, now_ms: u64) -> usize {
        let mut refreshed = 0;
        for slot in &mut self.slots {
            if !slot.due(now_ms) {
                continue;
            }
            let Some(metric) = slot.def.metric else {
                continue;
            };
            slot.value = Value::Sample(aether_platform::sysinfo::sample(metric));
            slot.next_due_ms = now_ms + slot.interval_ms.max(250);
            refreshed += 1;
        }
        self.last_poll_ms = now_ms;
        self.samples_taken += refreshed as u64;
        refreshed
    }

    /// Hides or shows a widget; hidden widgets are never sampled.
    pub fn set_visible(&mut self, id: &str, visible: bool) -> bool {
        match self.slots.iter_mut().find(|s| s.def.id == id) {
            Some(slot) => {
                slot.visible = visible;
                true
            }
            None => false,
        }
    }

    /// Reorders slots, for drag-and-drop in the widget board.
    pub fn reorder(&mut self, from: usize, to: usize) {
        if from >= self.slots.len() || to >= self.slots.len() || from == to {
            return;
        }
        let slot = self.slots.remove(from);
        self.slots.insert(to, slot);
    }

    /// Grid position for a slot in a `columns`-wide board.
    pub fn grid_position(&self, index: usize, columns: usize) -> (usize, usize) {
        let columns = columns.max(1);
        let placed = self.slots[..index.min(self.slots.len())]
            .iter()
            .filter(|s| s.visible)
            .count();
        (placed % columns, placed / columns)
    }

    /// The text a widget shows right now, formatted for its metric.
    pub fn label(&self, index: usize) -> String {
        let Some(slot) = self.slots.get(index) else {
            return String::new();
        };
        match &slot.value {
            Value::Pending => "—".into(),
            Value::Sample(sample) => format_sample(slot.def.metric, sample),
        }
    }
}

fn format_sample(metric: Option<Metric>, sample: &Sample) -> String {
    match sample {
        Sample::Unavailable(reason) => format!("unavailable · {reason}"),
        Sample::Text(text) => text.clone(),
        Sample::Number(n) => match metric {
            Some(Metric::CpuPercent) | Some(Metric::MemoryPercent) => format!("{n:.0}%"),
            Some(Metric::DiskUsedPercent) => format!("{n:.0}%"),
            Some(Metric::MemoryUsedMb) | Some(Metric::MemoryTotalMb) => {
                format!("{:.1} GB", n / 1024.0)
            }
            Some(Metric::UptimeSecs) => {
                let total = *n as u64;
                let (h, m) = ((total / 3600) % 24, (total / 60) % 60);
                format!("{h}h {m}m")
            }
            Some(Metric::BatteryPercent) => format!("{n:.0}%"),
            Some(Metric::NetDownKbps) | Some(Metric::NetUpKbps) => format!("{n:.0} KB/s"),
            Some(Metric::Clock) => {
                let total = *n as u64;
                format!("{:02}:{:02}", (total / 3600) % 24, (total / 60) % 60)
            }
            Some(Metric::ProcessCount) => format!("{n:.0}"),
            _ => format!("{n:.1}"),
        },
    }
}

/// The full widget catalogue: nine categories of eight.
pub fn catalog() -> Vec<WidgetDef> {
    use Category::*;
    let defs: &[(&str, &str, Category, Option<Metric>)] = &[
        ("cpu", "CPU", System, Some(Metric::CpuPercent)),
        ("memory", "Memory", System, Some(Metric::MemoryPercent)),
        (
            "memory-free",
            "Free memory",
            System,
            Some(Metric::MemoryUsedMb),
        ),
        ("uptime", "Uptime", System, Some(Metric::UptimeSecs)),
        ("processes", "Processes", System, Some(Metric::ProcessCount)),
        ("battery", "Battery", System, Some(Metric::BatteryPercent)),
        ("thermals", "Thermals", System, None),
        ("fans", "Fans", System, None),
        ("download", "Download", Network, Some(Metric::NetDownKbps)),
        ("upload", "Upload", Network, Some(Metric::NetUpKbps)),
        ("ping", "Ping", Network, None),
        ("ip", "Local IP", Network, Some(Metric::LocalIp)),
        ("vpn", "VPN status", Network, None),
        ("wifi", "Wi-Fi signal", Network, None),
        ("data-use", "Data used", Network, None),
        ("connections", "Connections", Network, None),
        ("disk", "Disk", Storage, Some(Metric::DiskUsedPercent)),
        (
            "disk-space",
            "Free space",
            Storage,
            Some(Metric::DiskUsedPercent),
        ),
        ("disk-activity", "Disk activity", Storage, None),
        ("large-files", "Large files", Storage, None),
        ("cleanup", "Cleanup", Storage, None),
        ("backup", "Backup status", Storage, None),
        ("drive-health", "Drive health", Storage, None),
        ("recycle", "Recycle bin", Storage, None),
        ("clock", "Clock", Time, Some(Metric::Clock)),
        ("date", "Date", Time, None),
        ("world-clock", "World clock", Time, None),
        ("timer", "Timer", Time, None),
        ("stopwatch", "Stopwatch", Time, None),
        ("calendar", "Calendar", Time, None),
        ("countdown", "Countdown", Time, None),
        ("timezones", "Time zones", Time, None),
        ("now-playing", "Now playing", Media, None),
        ("volume", "Volume", Media, None),
        ("camera", "Camera", Media, None),
        ("microphone", "Microphone", Media, None),
        ("screen-record", "Screen recording", Media, None),
        ("podcast", "Podcast", Media, None),
        ("radio", "Radio", Media, None),
        ("equaliser", "Equaliser", Media, None),
        ("tasks", "Tasks", Productivity, None),
        ("notes", "Notes", Productivity, None),
        ("clipboard", "Clipboard history", Productivity, None),
        ("focus", "Focus mode", Productivity, None),
        ("pomodoro", "Pomodoro", Productivity, None),
        ("meetings", "Next meeting", Productivity, None),
        ("reminders", "Reminders", Productivity, None),
        ("habits", "Habits", Productivity, None),
        ("git", "Git status", Developer, None),
        ("build", "Build status", Developer, None),
        ("deploys", "Deploys", Developer, None),
        ("todos", "TODO count", Developer, None),
        ("containers", "Containers", Developer, None),
        ("ports", "Open ports", Developer, None),
        ("logs", "Log tail", Developer, None),
        ("api-health", "API health", Developer, None),
        ("lights", "Lights", SmartHome, None),
        ("thermostat", "Thermostat", SmartHome, None),
        ("door", "Door sensor", SmartHome, None),
        ("energy", "Energy", SmartHome, None),
        ("air", "Air quality", SmartHome, None),
        ("plants", "Plants", SmartHome, None),
        ("printer", "Printer", SmartHome, None),
        ("scenes", "Scenes", SmartHome, None),
        ("pets", "Pixel pets", Fun, None),
        ("weather", "Weather", Fun, None),
        ("quotes", "Quotes", Fun, None),
        ("tides", "Tides", Fun, None),
        ("stars", "Star map", Fun, None),
        ("music-visual", "Visualiser", Fun, None),
        ("photoframe", "Photo frame", Fun, None),
        ("focus-sound", "Focus sound", Fun, None),
    ];
    defs.iter()
        .map(|(id, name, category, metric)| WidgetDef {
            id,
            name,
            category: *category,
            metric: *metric,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_is_nine_by_eight_and_unique() {
        let catalog = catalog();
        assert_eq!(catalog.len(), 72);
        let mut ids: Vec<&str> = catalog.iter().map(|d| d.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 72, "widget ids are unique");
        for category in [
            Category::System,
            Category::Network,
            Category::Storage,
            Category::Time,
            Category::Media,
            Category::Productivity,
            Category::Developer,
            Category::SmartHome,
            Category::Fun,
        ] {
            let count = catalog.iter().filter(|d| d.category == category).count();
            assert_eq!(count, 8, "eight widgets per category");
        }
    }

    #[test]
    fn engine_samples_only_due_visible_widgets() {
        let mut engine = Engine::from_ids(&["cpu", "download"], 1000);
        assert_eq!(engine.poll(0), 2);
        assert_eq!(engine.poll(500), 0, "interval not elapsed");
        assert_eq!(engine.poll(1000), 2);
        engine.set_visible("cpu", false);
        assert_eq!(engine.poll(2000), 1, "hidden widget skipped");
        assert_eq!(engine.samples_taken, 5);
    }

    #[test]
    fn widgets_without_a_metric_never_sample() {
        let mut engine = Engine::from_ids(&["weather"], 100);
        assert_eq!(engine.poll(10_000), 0);
        assert_eq!(engine.label(0), "—");
    }

    #[test]
    fn labels_format_real_numbers() {
        let mut engine = Engine::from_ids(&["cpu", "memory", "uptime"], 100);
        engine.poll(100);
        for index in 0..3 {
            let label = engine.label(index);
            assert!(!label.is_empty());
            assert!(
                label.ends_with('%') || label.contains('h') || label.contains("unavailable"),
                "unexpected label {label}"
            );
        }
    }

    #[test]
    fn grid_position_skips_hidden_slots() {
        let mut engine = Engine::from_ids(&["cpu", "memory", "uptime"], 100);
        assert_eq!(engine.grid_position(2, 2), (0, 1));
        engine.set_visible("cpu", false);
        assert_eq!(
            engine.grid_position(2, 2),
            (1, 0),
            "memory and uptime fill the first row"
        );
        assert_eq!(engine.grid_position(1, 2), (0, 0));
    }

    #[test]
    fn reorder_moves_a_slot() {
        let mut engine = Engine::from_ids(&["cpu", "memory", "uptime"], 100);
        engine.reorder(0, 2);
        let ids: Vec<&str> = engine.slots.iter().map(|s| s.def.id).collect();
        assert_eq!(ids, vec!["memory", "uptime", "cpu"]);
    }
}
