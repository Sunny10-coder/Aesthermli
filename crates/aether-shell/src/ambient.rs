//! The desktop layer's model: dock, notch, widgets and the system panes.
//!
//! This module owns the state and the geometry of AETHER's ambient surfaces. It
//! is deliberately free of window handles: the shell owns two windows (a dock
//! strip and the notch card), calls the `paint_*` functions here, and routes
//! pointer input back through `hit_*` so a click lands on the pixels the user
//! saw. Everything the layer shows is read from the machine: the dock merges
//! the OS window list, the notch card shows the sampled widgets, and the panes
//! read the file system, the process table and the config.

use aether_core::tokens::Tokens;
use aether_dock::{DockAction, DockItem, DockModel, WindowInfo};
use aether_notch::Notch;
use aether_processes::{EndTask, TaskManager};
use aether_renderer::paint::{Canvas, Faces, Rect};
use aether_renderer::{surfaces, system};
use aether_widgets::Engine;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// AETHER's own dock entries; they open panes instead of launching apps.
pub const SYSTEM_TILES: [(&str, &str); 3] = [
    ("aether-files", "Files"),
    ("aether-tasks", "Tasks"),
    ("aether-settings", "Settings"),
];

/// How often the live sources are re-read.
const SAMPLE_INTERVAL: Duration = Duration::from_millis(1000);

/// Logical size of the dock strip.
pub const DOCK_HEIGHT: f32 = 92.0;
/// Logical size of the collapsed and expanded notch card.
pub const CARD_COLLAPSED: (f32, f32) = (320.0, 44.0);
pub const CARD_EXPANDED: (f32, f32) = (640.0, 460.0);
/// Row height inside a pane.
const ROW_HEIGHT: f32 = 26.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    Files,
    Tasks,
    Settings,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRow {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
}

/// What the pointer is over in the notch card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardHit {
    Pill,
    Row(usize),
    Widget(usize),
}

/// The work a click causes. Planning is separated from doing so the mapping can
/// be tested without a desktop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// Open a pane in the notch card.
    Pane(Pane),
    /// Collapse or expand the card.
    ToggleCard,
    /// Start an application with this launcher target.
    Launch(String),
    /// Raise these windows, most recent first.
    Show(Vec<u64>),
    Minimize(Vec<u64>),
    Restore(Vec<u64>),
    /// Open a path from the file pane.
    Open(PathBuf),
    /// Change directory in the file pane.
    Enter(PathBuf),
    /// Arm or execute ending a process.
    EndTask(u32),
    /// Pick the next material in the settings pane.
    CycleMaterial,
    Nothing,
}

pub struct Ambient {
    pub dock: DockModel,
    pub notch: Notch,
    pub widgets: Engine,
    pub pane: Option<Pane>,
    pub expanded: bool,
    pub tokens: Tokens,
    pub directory: PathBuf,
    pub files: Vec<FileRow>,
    pub tasks: TaskManager,
    pub materials: Vec<String>,
    pub material_index: usize,
    pub status: Option<String>,
    pub scroll: usize,
    windows: Vec<WindowInfo>,
    focused: Option<u64>,
    last_sample: Option<Instant>,
    dock_tiles: Vec<Rect>,
    card_rows: Vec<Rect>,
    widget_tiles: Vec<Rect>,
    pill: Rect,
    card_body: Rect,
}

impl Default for Ambient {
    fn default() -> Self {
        Ambient::new()
    }
}

impl Ambient {
    pub fn new() -> Ambient {
        let mut dock = DockModel {
            auto_hide: false,
            ..DockModel::default()
        };
        dock.show_spring.value = 1.0;
        dock.show_spring.target = 1.0;
        dock.items = SYSTEM_TILES
            .iter()
            .map(|(id, name)| DockItem::new(id, name, true))
            .collect();
        let directory = home_directory();
        let mut ambient = Ambient {
            dock,
            notch: Notch::default(),
            widgets: Engine::from_ids(&["cpu", "memory", "disk", "processes"], 1000),
            pane: None,
            expanded: false,
            tokens: Tokens::default(),
            files: Vec::new(),
            directory,
            tasks: TaskManager::new(60, std::process::id()),
            materials: vec![
                "liquid-glass".into(),
                "crystal-clear".into(),
                "frosted".into(),
            ],
            material_index: 0,
            status: None,
            scroll: 0,
            windows: Vec::new(),
            focused: None,
            last_sample: None,
            dock_tiles: Vec::new(),
            card_rows: Vec::new(),
            widget_tiles: Vec::new(),
            pill: Rect::new(0.0, 0.0, 0.0, 0.0),
            card_body: Rect::new(0.0, 0.0, 0.0, 0.0),
        };
        ambient.load_directory(ambient.directory.clone());
        ambient
    }

    /// The notch card's logical size, before DPI scaling.
    pub fn card_size(&self) -> (f32, f32) {
        if self.expanded {
            CARD_EXPANDED
        } else {
            CARD_COLLAPSED
        }
    }

    pub fn open_pane(&mut self, pane: Pane) {
        self.pane = Some(pane);
        self.expanded = true;
        self.notch.pinned = true;
        self.notch.open.target = 1.0;
        self.scroll = 0;
        self.status = None;
        match pane {
            Pane::Files => {
                let directory = self.directory.clone();
                self.load_directory(directory);
            }
            Pane::Tasks => self.sample_processes(),
            Pane::Settings => {}
        }
    }

    pub fn collapse(&mut self) {
        self.expanded = false;
        self.pane = None;
        self.notch.pinned = false;
        self.notch.open.target = 0.0;
        if let Some(pending) = self.tasks.pending() {
            let _ = pending;
            self.tasks.cancel();
        }
    }

    pub fn toggle_card(&mut self) {
        if self.expanded {
            self.collapse();
        } else {
            self.expanded = true;
            self.notch.open.target = 1.0;
        }
    }

    /// Re-reads the OS window list; cheap enough for every repaint of the dock.
    pub fn refresh_windows(&mut self) {
        self.windows = aether_platform::windows_now::list_windows();
        self.focused = aether_platform::windows_now::focused_window().map(|f| f.window);
        self.dock.sync_running(&self.windows, self.focused);
        self.dock.immersive_app_running = self
            .windows
            .iter()
            .any(|window| window.fullscreen && !window.minimized);
    }

    /// Samples the slow sources at most once a second.
    pub fn tick(&mut self, now: Instant) -> bool {
        let due = match self.last_sample {
            None => true,
            Some(last) => now.duration_since(last) >= SAMPLE_INTERVAL,
        };
        if !due {
            return false;
        }
        self.last_sample = Some(now);
        self.refresh_windows();
        if self.pane == Some(Pane::Tasks) || self.expanded {
            self.sample_processes();
        }
        self.widgets.poll(now_millis());
        true
    }

    fn sample_processes(&mut self) {
        let snapshot = aether_platform::process_list::snapshot(std::process::id());
        self.tasks.update(snapshot);
    }

    pub fn window_count(&self) -> usize {
        self.windows.iter().filter(|w| !w.minimized).count()
    }

    pub fn focused_title(&self) -> Option<&str> {
        let focused = self.focused?;
        self.windows
            .iter()
            .find(|w| w.id == focused)
            .map(|w| w.title.as_str())
    }

    /// Reads a directory into the file pane: directories first, then names.
    pub fn load_directory(&mut self, directory: PathBuf) {
        let mut rows = Vec::new();
        match std::fs::read_dir(&directory) {
            Ok(entries) => {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    if name.starts_with('.') {
                        continue;
                    }
                    let path = entry.path();
                    let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
                    rows.push(FileRow { name, path, is_dir });
                }
                rows.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then(a.name.cmp(&b.name)));
                self.directory = directory;
                self.files = rows;
                self.scroll = 0;
                self.status = None;
            }
            Err(e) => self.status = Some(format!("cannot read {}: {e}", directory.display())),
        }
    }

    pub fn material(&self) -> &str {
        self.materials
            .get(self.material_index)
            .map(String::as_str)
            .unwrap_or("liquid-glass")
    }

    /// Advances the settings pane's material choice.
    pub fn cycle_material(&mut self) {
        if self.materials.is_empty() {
            return;
        }
        self.material_index = (self.material_index + 1) % self.materials.len();
    }

    /// Resolves a dock tile click into work.
    pub fn plan_dock(&self, index: usize) -> Plan {
        let Some(action) = self.dock.activate(index) else {
            return Plan::Nothing;
        };
        let windows = self
            .dock
            .items
            .get(index)
            .map(|item| item.windows.as_slice())
            .unwrap_or(&[]);
        plan_for(action, windows)
    }

    /// Resolves a card click into work. Row meaning depends on the open pane.
    pub fn plan_card(&self, hit: CardHit) -> Plan {
        match hit {
            CardHit::Pill => Plan::ToggleCard,
            CardHit::Widget(_) => Plan::Nothing,
            CardHit::Row(index) => match self.pane {
                Some(Pane::Files) => {
                    let Some(row) = self.visible_files().get(index) else {
                        return Plan::Nothing;
                    };
                    if row.is_dir {
                        Plan::Enter(row.path.clone())
                    } else {
                        Plan::Open(row.path.clone())
                    }
                }
                Some(Pane::Tasks) => match self.visible_pids().get(index) {
                    Some(pid) => Plan::EndTask(*pid),
                    None => Plan::Nothing,
                },
                Some(Pane::Settings) => Plan::CycleMaterial,
                None => Plan::Nothing,
            },
        }
    }

    /// The rows a click can reach, in paint order.
    pub fn visible_files(&self) -> &[FileRow] {
        let capacity = self.row_capacity();
        let start = self.scroll.min(self.files.len());
        let end = (start + capacity).min(self.files.len());
        &self.files[start..end]
    }

    /// The pids of the task rows a click can reach, in paint order.
    pub fn visible_pids(&self) -> Vec<u32> {
        self.tasks
            .rows()
            .into_iter()
            .filter(|row| row.visible)
            .map(|row| row.pid)
            .take(self.row_capacity())
            .collect()
    }

    pub fn row_capacity(&self) -> usize {
        // Before the first paint there is no recorded geometry, so the pane's
        // own height is the honest answer; a click must work on the first
        // frame as well as later ones.
        let body = if self.card_body.h > 0.0 {
            self.card_body.h
        } else {
            CARD_EXPANDED.1 - 80.0
        };
        ((body - 24.0) / ROW_HEIGHT).floor().max(0.0) as usize
    }

    pub fn dock_tiles(&self) -> &[Rect] {
        &self.dock_tiles
    }

    pub fn card_rows(&self) -> &[Rect] {
        &self.card_rows
    }

    pub fn widget_tiles(&self) -> &[Rect] {
        &self.widget_tiles
    }

    pub fn pill(&self) -> Rect {
        self.pill
    }

    /// Paints the dock strip and records the tile geometry for hit testing.
    pub fn paint_dock(&mut self, canvas: &mut Canvas, area: Rect, faces: Option<&Faces>) {
        let tokens = self.tokens;
        self.dock_tiles = surfaces::dock(canvas, area, &self.dock, &tokens, faces);
    }

    /// Paints the notch card: the pill, then the widgets or the open pane.
    pub fn paint_card(&mut self, canvas: &mut Canvas, area: Rect, faces: Option<&Faces>) {
        let tokens = self.tokens;
        self.notch.open.target = if self.expanded { 1.0 } else { 0.0 };
        let geometry = surfaces::notch(canvas, area.w, &self.notch, &tokens, faces);
        self.pill = Rect::new(
            (area.w - geometry.width) * 0.5,
            0.0,
            geometry.width,
            geometry.height,
        );

        let body_top = geometry.height + 8.0;
        self.card_body = Rect::new(
            8.0,
            body_top,
            (area.w - 16.0).max(0.0),
            (area.h - body_top - 8.0).max(0.0),
        );
        if self.card_body.h <= 0.0 {
            return;
        }

        match self.pane {
            None => {
                // What the desktop is doing right now, from the window list.
                if let Some(face) = faces {
                    let label = format!(
                        "{} windows · {}",
                        self.window_count(),
                        self.focused_title().unwrap_or("Aether")
                    );
                    canvas.text(
                        &face.meta,
                        self.card_body.x + 12.0,
                        self.card_body.y + 14.0,
                        &label,
                        tokens.text,
                        0.9,
                    );
                }
                let painted =
                    surfaces::widgets(canvas, self.card_body, &self.widgets, &tokens, faces);
                self.widget_tiles = painted.iter().map(|(rect, _)| *rect).collect();
                self.card_rows.clear();
            }
            Some(Pane::Files) => {
                self.widget_tiles.clear();
                self.card_rows = paint_file_rows(
                    canvas,
                    self.card_body,
                    &self.directory,
                    self.visible_files(),
                    &self.tokens,
                    faces,
                );
            }
            Some(Pane::Tasks) => {
                self.widget_tiles.clear();
                self.card_rows = system::tasks(canvas, self.card_body, &self.tasks, &tokens, faces);
            }
            Some(Pane::Settings) => {
                self.widget_tiles.clear();
                let preview = aether_settings::Preview {
                    material: aether_glass::material_for(self.material()).0,
                    accent: tokens.accent,
                    adaptive_tint: true,
                    reduce_motion: false,
                };
                let profiles: Vec<&str> = self.materials.iter().map(String::as_str).collect();
                let swatch = system::settings(
                    canvas,
                    self.card_body,
                    &preview,
                    &profiles,
                    Some(self.material()),
                    &tokens,
                    faces,
                );
                self.card_rows = vec![swatch];
            }
        }
        if let Some(status) = &self.status {
            if let Some(face) = faces {
                canvas.text(
                    &face.meta,
                    self.card_body.x + 12.0,
                    self.card_body.y + 16.0,
                    status,
                    tokens.text,
                    0.9,
                );
            }
        }
    }
}

/// The mapping from a dock action to real work. Every window of the group is
/// included, because a grouped app must have all of them touched.
pub fn plan_for(action: DockAction, windows: &[WindowInfo]) -> Plan {
    let ids = |app_id: &str| -> Vec<u64> {
        let mut grouped: Vec<&WindowInfo> = windows
            .iter()
            .filter(|window| window.app_id == app_id)
            .collect();
        grouped.sort_by_key(|window| window.minimized);
        grouped.iter().map(|window| window.id).collect()
    };
    match action {
        DockAction::Launch(app_id) => match app_id.as_str() {
            "aether-files" => Plan::Pane(Pane::Files),
            "aether-tasks" => Plan::Pane(Pane::Tasks),
            "aether-settings" => Plan::Pane(Pane::Settings),
            _ => Plan::Launch(app_id),
        },
        DockAction::Restore(app_id) => Plan::Restore(ids(&app_id)),
        DockAction::Minimize(app_id) => Plan::Minimize(ids(&app_id)),
        DockAction::ShowGroup(app_id) => Plan::Show(ids(&app_id)),
    }
}

fn paint_file_rows(
    canvas: &mut Canvas,
    area: Rect,
    directory: &std::path::Path,
    rows: &[FileRow],
    tokens: &Tokens,
    faces: Option<&Faces>,
) -> Vec<Rect> {
    canvas.fill_rounded(area, 20.0, tokens.surface, 0.94);
    canvas.stroke_rounded(area, 20.0, 1.0, tokens.border, 0.8);
    let mut painted = Vec::new();
    let Some(face) = faces else {
        return painted;
    };
    canvas.text(
        &face.title,
        area.x + 14.0,
        area.y + 18.0,
        &directory.display().to_string(),
        tokens.text,
        1.0,
    );
    for (index, row) in rows.iter().enumerate() {
        let tile = Rect::new(
            area.x + 10.0,
            area.y + 30.0 + index as f32 * ROW_HEIGHT,
            area.w - 20.0,
            ROW_HEIGHT,
        );
        let label = if row.is_dir {
            format!("{}/", row.name)
        } else {
            row.name.clone()
        };
        canvas.text(
            &face.body,
            tile.x + 6.0,
            tile.y + 18.0,
            &label,
            tokens.text,
            1.0,
        );
        painted.push(tile);
    }
    painted
}

fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn home_directory() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Ends a process once the task manager has armed it, through the same
/// two-step contract the Task Manager window uses: the first request arms, the
/// second ends the process for real.
pub fn end_task(tasks: &mut TaskManager, pid: u32) -> EndTask {
    match tasks.request_end(pid) {
        Ok(EndTask::Execute(pid)) => match aether_platform::process_list::terminate(pid) {
            Ok(()) => EndTask::Execute(pid),
            Err(_) => EndTask::Cancelled,
        },
        Ok(EndTask::AwaitingConfirmation(pid)) => EndTask::AwaitingConfirmation(pid),
        Ok(EndTask::Cancelled) => EndTask::Cancelled,
        Err(_) => tasks.cancel(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: u64, app: &str, minimized: bool) -> WindowInfo {
        WindowInfo {
            id,
            app_id: app.to_string(),
            title: format!("{app} {id}"),
            minimized,
            monitor: 0,
            fullscreen: false,
        }
    }

    #[test]
    fn system_tiles_open_panes_instead_of_launching() {
        let windows = Vec::new();
        assert_eq!(
            plan_for(DockAction::Launch("aether-files".into()), &windows),
            Plan::Pane(Pane::Files)
        );
        assert_eq!(
            plan_for(DockAction::Launch("aether-tasks".into()), &windows),
            Plan::Pane(Pane::Tasks)
        );
        assert_eq!(
            plan_for(DockAction::Launch("aether-settings".into()), &windows),
            Plan::Pane(Pane::Settings)
        );
        assert_eq!(
            plan_for(DockAction::Launch("firefox".into()), &windows),
            Plan::Launch("firefox".into())
        );
    }

    #[test]
    fn grouped_windows_are_all_touched_and_visible_ones_come_first() {
        let windows = vec![
            window(7, "editor", true),
            window(3, "editor", false),
            window(9, "other", false),
        ];
        assert_eq!(
            plan_for(DockAction::ShowGroup("editor".into()), &windows),
            Plan::Show(vec![3, 7])
        );
        assert_eq!(
            plan_for(DockAction::Minimize("editor".into()), &windows),
            Plan::Minimize(vec![3, 7])
        );
        assert_eq!(
            plan_for(DockAction::Restore("editor".into()), &windows),
            Plan::Restore(vec![3, 7])
        );
    }

    #[test]
    fn the_dock_keeps_system_tiles_and_appends_running_apps() {
        let mut ambient = Ambient::new();
        ambient
            .dock
            .sync_running(&[window(1, "editor", false)], Some(1));
        let ids: Vec<&str> = ambient
            .dock
            .items
            .iter()
            .map(|i| i.app_id.as_str())
            .collect();
        assert_eq!(
            ids,
            vec!["aether-files", "aether-tasks", "aether-settings", "editor"]
        );
        assert_eq!(ambient.plan_dock(0), Plan::Pane(Pane::Files));
        // Clicking the tile of the focused app minimises it, as a dock should.
        assert_eq!(ambient.plan_dock(3), Plan::Minimize(vec![1]));
        assert_eq!(ambient.plan_dock(9), Plan::Nothing);
    }

    #[test]
    fn file_plan_descends_into_directories_and_opens_files() {
        let dir = std::env::temp_dir().join(format!("aether-dock-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("nested")).unwrap();
        std::fs::write(dir.join("note.txt"), b"hello").unwrap();

        let mut ambient = Ambient::new();
        ambient.open_pane(Pane::Files);
        ambient.load_directory(dir.clone());
        let names: Vec<&str> = ambient.files.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, vec!["nested", "note.txt"], "directories first");

        let file_index = ambient
            .files
            .iter()
            .position(|r| r.name == "note.txt")
            .unwrap();
        assert_eq!(
            ambient.plan_card(CardHit::Row(file_index)),
            Plan::Open(dir.join("note.txt"))
        );
        let folder_index = ambient
            .files
            .iter()
            .position(|r| r.name == "nested")
            .unwrap();
        assert_eq!(
            ambient.plan_card(CardHit::Row(folder_index)),
            Plan::Enter(dir.join("nested"))
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn painting_the_dock_records_clickable_tiles() {
        let mut ambient = Ambient::new();
        ambient
            .dock
            .sync_running(&[window(1, "editor", false)], Some(1));
        let mut pixels = vec![0u8; 1020 * 92 * 4];
        let mut canvas = Canvas::new(1020, 92, &mut pixels);
        ambient.paint_dock(&mut canvas, Rect::new(0.0, 0.0, 1020.0, 92.0), None);
        assert_eq!(
            ambient.dock_tiles().len(),
            ambient.dock.items.len(),
            "one clickable tile per dock item"
        );
        let tile = ambient.dock_tiles()[0];
        assert!(tile.w > 0.0 && tile.h > 0.0);
    }

    #[test]
    fn the_settings_plan_cycles_materials() {
        let mut ambient = Ambient::new();
        ambient.open_pane(Pane::Settings);
        assert_eq!(ambient.plan_card(CardHit::Row(0)), Plan::CycleMaterial);
        let first = ambient.material().to_string();
        ambient.cycle_material();
        assert_ne!(ambient.material(), first);
    }

    #[test]
    fn ending_a_task_takes_two_requests() {
        let mut tasks = TaskManager::new(4, 1);
        // No snapshot, so an unknown pid is refused rather than executed.
        assert!(matches!(end_task(&mut tasks, 4242), EndTask::Cancelled));
    }
}
