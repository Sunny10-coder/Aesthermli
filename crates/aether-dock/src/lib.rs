//! The smart dock: pinned and running apps on a glass strip.
//!
//! Model first: [`DockModel`] owns what the strip shows and answers layout,
//! grouping and hiding questions in pure functions, so the placement maths and
//! the hide rules are testable without a window. The shell maps the returned
//! rects to pixels and forwards clicks back as [`DockAction`]s.

use aether_core::Rgba;

/// Which screen edge the dock hugs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Bottom,
    Top,
    Left,
    Right,
}

/// Icon alignment along the dock's long axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Centered,
    Leading,
}

/// A window reported by the platform layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowInfo {
    /// Platform window handle as an opaque id.
    pub id: u64,
    /// Groups windows per application: usually the executable stem.
    pub app_id: String,
    pub title: String,
    pub minimized: bool,
    /// Monitor ordinal from the platform layer.
    pub monitor: usize,
    /// A full-screen window (game or video) hides the dock.
    pub fullscreen: bool,
}

/// A dock entry: pinned (with or without windows) or running only.
#[derive(Debug, Clone, PartialEq)]
pub struct DockItem {
    pub app_id: String,
    pub name: String,
    pub pinned: bool,
    /// One entry per window; a single window shares the app's rect.
    pub windows: Vec<WindowInfo>,
    /// Accent swatch painted behind the icon while any window is unfocused.
    pub needs_attention: bool,
    /// One of this app's windows has the foreground.
    pub focused: bool,
}

impl DockItem {
    pub fn new(app_id: &str, name: &str, pinned: bool) -> DockItem {
        DockItem {
            app_id: app_id.to_string(),
            name: name.to_string(),
            pinned,
            windows: Vec::new(),
            needs_attention: false,
            focused: false,
        }
    }

    /// Running state: never fabricated — an item with no windows is just a pin.
    pub fn is_running(&self) -> bool {
        !self.windows.is_empty()
    }

    /// The foreground window belongs to this app.
    pub fn focused(&self) -> bool {
        self.focused
    }

    fn minimized_all(&self) -> bool {
        !self.windows.is_empty() && self.windows.iter().all(|w| w.minimized)
    }
}

/// What a click or Enter on a dock item should do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DockAction {
    /// Not running: launch it.
    Launch(String),
    /// Running and all windows minimized (or behind others): restore the last.
    Restore(String),
    /// Running and focused: minimize every window of the app.
    Minimize(String),
    /// Open the app's window group (jump list entry point).
    ShowGroup(String),
}

/// A critically damped spring, used for hover magnification and show/hide.
pub use aether_core::Spring;

/// Placement of one item in dock-local pixels (x is along the long axis).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ItemLayout {
    pub x: f32,
    pub size: f32,
    /// Extra lift while hovered, for the renderer to draw the tooltip anchor.
    pub lift: f32,
    /// 0..1 how magnified this item is right now.
    pub magnify: Spring,
}

/// Where the dock sits on one monitor, in that monitor's pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DockArea {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub edge: Edge,
    pub align: Align,
}

/// The full dock state for one monitor.
#[derive(Debug, Clone)]
pub struct DockModel {
    pub items: Vec<DockItem>,
    pub edge: Edge,
    pub align: Align,
    /// Icon size at rest, in logical pixels.
    pub icon_size: f32,
    /// Extra size at the hover peak.
    pub magnification: f32,
    /// Auto-hide is on: hidden unless the pointer nears the edge or an item is open.
    pub auto_hide: bool,
    /// Full-screen windows are present: hide even without auto-hide.
    pub immersive_app_running: bool,
    pub hover_spring: Spring,
    pub show_spring: Spring,
    /// Index of the item with an open context menu or drag, if any.
    pub engaged: Option<usize>,
}

impl Default for DockModel {
    fn default() -> Self {
        DockModel {
            items: Vec::new(),
            edge: Edge::Bottom,
            align: Align::Centered,
            icon_size: 48.0,
            magnification: 1.6,
            auto_hide: true,
            immersive_app_running: false,
            hover_spring: Spring::new(0.0),
            // Starts retracted: with auto-hide on, the dock is hidden until the
            // pointer reaches the edge.
            show_spring: Spring::new(0.0),
            engaged: None,
        }
    }
}

impl DockModel {
    /// Merges the live window list into pins and running-only apps.
    /// Order is stable: pins keep their pin order, new apps append.
    pub fn sync_running(&mut self, windows: &[WindowInfo], focused_id: Option<u64>) {
        for item in &mut self.items {
            item.windows.clear();
        }
        for window in windows {
            match self.items.iter_mut().find(|i| i.app_id == window.app_id) {
                Some(item) => item.windows.push(window.clone()),
                None => {
                    let mut item = DockItem::new(&window.app_id, &window.app_id, false);
                    item.windows.push(window.clone());
                    self.items.push(item);
                }
            }
        }
        self.items.retain(|i| i.pinned || i.is_running());
        // Immersive is derived from the enumerated windows, never set by hand:
        // one full-screen window hides the strip even without auto-hide.
        self.immersive_app_running = windows.iter().any(|w| w.fullscreen);
        // Focus is recorded from the platform, never inferred: an app is focused
        // only when its window is the foreground one. Attention follows the
        // documented rule — any visible, unfocused window lights the swatch.
        for item in &mut self.items {
            item.focused = item
                .windows
                .iter()
                .any(|w| Some(w.id) == focused_id && !w.minimized);
            item.needs_attention = item
                .windows
                .iter()
                .any(|w| Some(w.id) != focused_id && !w.minimized && !w.fullscreen);
        }
    }

    /// Moves a pin (or a running group) from `from` to `to`; drag-to-reorder.
    pub fn reorder(&mut self, from: usize, to: usize) {
        if from >= self.items.len() || to >= self.items.len() || from == to {
            return;
        }
        let item = self.items.remove(from);
        self.items.insert(to, item);
    }

    /// Window groups with more than one window, for the jump-list affordance.
    pub fn grouped(&self) -> Vec<&DockItem> {
        self.items.iter().filter(|i| i.windows.len() > 1).collect()
    }

    /// Should the dock be visible right now?
    pub fn visible(&self, pointer_near_edge: bool) -> bool {
        // Immersive first: a full-screen game or video hides the dock even when
        // the pointer is at the edge, so it can never pop over gameplay.
        if self.immersive_app_running {
            return false;
        }
        if self.engaged.is_some() || pointer_near_edge {
            return true;
        }
        if !self.auto_hide {
            return true;
        }
        // Auto-hide: revealed only while the reveal spring is open.
        self.show_spring.value > 0.5
    }

    /// Reveals or retracts the auto-hidden dock; the spring animates the change.
    pub fn reveal(&mut self, open: bool) {
        self.show_spring.target = if open { 1.0 } else { 0.0 };
    }

    /// One animation step; returns true while either spring is still moving.
    pub fn animate(&mut self, dt: f32) -> bool {
        self.hover_spring.step(dt, 170.0, 26.0);
        self.show_spring.step(dt, 220.0, 30.0);
        !self.hover_spring.settled() || !self.show_spring.settled()
    }

    /// Sets the hover peak: 0 when the pointer is outside, 1 on an item.
    pub fn set_hover(&mut self, active: bool) {
        self.hover_spring.target = if active { 1.0 } else { 0.0 };
    }

    /// Lays items out along the long axis. Hover magnification pushes
    /// neighbours aside with a cosine falloff, so the strip breathes instead
    /// of jumping. Returns one rect per item, dock-local.
    pub fn layout(&self) -> Vec<ItemLayout> {
        let count = self.items.len().max(1) as f32;
        let base = self.icon_size;
        let peak = base * self.magnification;
        let hover = self.hover_spring.value.clamp(0.0, 1.0);
        let gap = base * 0.18;
        let hover_index = self.engaged;

        // First pass: sizes with a falloff around the hovered item.
        let sizes: Vec<f32> = self
            .items
            .iter()
            .enumerate()
            .map(|(i, _)| match hover_index {
                Some(h) => {
                    let distance = (i as f32 - h as f32).abs();
                    let falloff = (-(distance * distance) / (2.0 * 1.6_f32.powi(2))).exp();
                    base + (peak - base) * falloff * hover
                }
                None => base,
            })
            .collect();

        let total: f32 = sizes.iter().sum::<f32>() + gap * (count - 1.0);
        let mut x = match self.align {
            // The caller centres the strip itself; Leading starts at the padding.
            Align::Leading => 0.0,
            Align::Centered => -total / 2.0,
        };
        self.items
            .iter()
            .enumerate()
            .map(|(i, _)| {
                let size = sizes[i];
                let layout = ItemLayout {
                    x,
                    size,
                    lift: if hover_index == Some(i) {
                        size - base
                    } else {
                        0.0
                    },
                    magnify: Spring::new(size / base),
                };
                x += size + gap;
                layout
            })
            .collect()
    }

    /// The action for activating item `index` (click or Enter).
    pub fn activate(&self, index: usize) -> Option<DockAction> {
        let item = self.items.get(index)?;
        if !item.is_running() {
            return Some(DockAction::Launch(item.app_id.clone()));
        }
        if item.minimized_all() {
            return Some(DockAction::Restore(item.app_id.clone()));
        }
        if item.focused() {
            return Some(DockAction::Minimize(item.app_id.clone()));
        }
        Some(DockAction::ShowGroup(item.app_id.clone()))
    }

    /// Accent colour used for the running indicator dot.
    pub fn indicator_color(&self, index: usize, tokens: &aether_core::tokens::Tokens) -> Rgba {
        match self.items.get(index) {
            Some(item) if item.focused() => tokens.accent,
            Some(item) if item.is_running() => tokens.muted,
            _ => Rgba::rgba(0, 0, 0, 0.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: u64, app: &str, monitor: usize) -> WindowInfo {
        WindowInfo {
            id,
            app_id: app.into(),
            title: format!("{app} window"),
            minimized: false,
            monitor,
            fullscreen: false,
        }
    }

    #[test]
    fn running_apps_merge_with_pins_and_keep_order() {
        let mut dock = DockModel::default();
        dock.items.push(DockItem::new("files", "Files", true));
        dock.items.push(DockItem::new("editor", "Editor", true));
        let windows = vec![window(1, "editor", 0), window(2, "terminal", 0)];
        dock.sync_running(&windows, None);
        let ids: Vec<&str> = dock.items.iter().map(|i| i.app_id.as_str()).collect();
        assert_eq!(ids, vec!["files", "editor", "terminal"]);
        assert!(dock.items[0].pinned && !dock.items[0].is_running());
        assert_eq!(dock.items[1].windows.len(), 1);
    }

    #[test]
    fn windows_of_one_app_group_under_one_item() {
        let mut dock = DockModel::default();
        let windows = vec![window(1, "editor", 0), window(2, "editor", 0)];
        dock.sync_running(&windows, None);
        assert_eq!(dock.items.len(), 1);
        assert_eq!(dock.items[0].windows.len(), 2);
        assert_eq!(dock.grouped().len(), 1);
    }

    #[test]
    fn defunct_pins_drop_out() {
        let mut dock = DockModel::default();
        dock.items.push(DockItem::new("temp", "Temp", false));
        dock.sync_running(&[], None);
        assert!(dock.items.is_empty(), "unpinned app with no windows leaves");
    }

    #[test]
    fn activation_cycles_launch_restore_minimize_group() {
        let mut dock = DockModel::default();
        dock.items.push(DockItem::new("files", "Files", true));
        assert_eq!(dock.activate(0), Some(DockAction::Launch("files".into())));
        let mut mini = window(1, "files", 0);
        mini.minimized = true;
        dock.sync_running(&[mini], None);
        assert_eq!(dock.activate(0), Some(DockAction::Restore("files".into())));
        dock.sync_running(&[window(1, "files", 0)], Some(1));
        assert_eq!(dock.activate(0), Some(DockAction::Minimize("files".into())));
        let windows = vec![window(1, "files", 0), window(2, "files", 0)];
        dock.sync_running(&windows, None);
        assert_eq!(
            dock.activate(0),
            Some(DockAction::ShowGroup("files".into()))
        );
    }

    #[test]
    fn magnification_peaks_at_hover_and_falls_off() {
        let mut dock = DockModel::default();
        for i in 0..7 {
            dock.items.push(DockItem::new(&format!("a{i}"), "A", true));
        }
        dock.engaged = Some(3);
        dock.hover_spring.value = 1.0;
        let layout = dock.layout();
        assert!(layout[3].size > layout[0].size * 1.4);
        assert!(layout[2].size > layout[1].size);
        assert!(layout[1].size > layout[0].size);
        dock.set_hover(false);
        dock.hover_spring.value = 0.0;
        let idle = dock.layout();
        assert!((idle[3].size - dock.icon_size).abs() < 0.01);
    }

    #[test]
    fn spring_settles_at_target() {
        let mut s = Spring::new(0.0);
        s.target = 1.0;
        for _ in 0..400 {
            s.step(1.0 / 60.0, 170.0, 26.0);
        }
        assert!(s.settled());
        assert!((s.value - 1.0).abs() < 0.01);
    }

    #[test]
    fn auto_hide_rules() {
        let mut dock = DockModel {
            auto_hide: true,
            ..Default::default()
        };
        assert!(!dock.visible(false));
        assert!(dock.visible(true), "pointer near the edge shows it");
        dock.engaged = Some(0);
        assert!(dock.visible(false), "an open menu keeps it up");
        dock.engaged = None;
        dock.immersive_app_running = true;
        assert!(
            !dock.visible(true),
            "a full-screen game hides it even on hover"
        );
    }

    #[test]
    fn a_full_screen_window_from_the_platform_hides_the_dock() {
        let mut dock = DockModel::default();
        assert!(dock.visible(true), "without auto-hide the dock shows");

        let mut full = window(1, "game", 0);
        full.fullscreen = true;
        dock.sync_running(std::slice::from_ref(&full), Some(1));
        assert!(dock.immersive_app_running, "derived from the window list");
        assert!(!dock.visible(true), "full screen hides it on hover");

        dock.sync_running(&[window(1, "game", 0)], Some(1));
        assert!(!dock.immersive_app_running, "cleared with the window");
        assert!(dock.visible(true), "the dock returns at the edge");
    }

    #[test]
    fn a_full_screen_window_does_not_raise_an_attention_swatch() {
        let mut dock = DockModel::default();
        let mut full = window(1, "video", 0);
        full.fullscreen = true;
        dock.sync_running(&[full], None);
        assert!(!dock.items[0].needs_attention);
    }

    #[test]
    fn reorder_moves_without_dropping() {
        let mut dock = DockModel::default();
        for i in 0..4 {
            dock.items.push(DockItem::new(&format!("a{i}"), "A", true));
        }
        dock.reorder(0, 2);
        let ids: Vec<String> = dock.items.iter().map(|i| i.app_id.clone()).collect();
        assert_eq!(ids, vec!["a1", "a2", "a0", "a3"]);
        dock.reorder(9, 0);
        assert_eq!(dock.items.len(), 4);
    }

    #[test]
    fn indicator_reflects_running_state() {
        let mut dock = DockModel::default();
        dock.items.push(DockItem::new("pin", "Pin", true));
        assert!(dock.indicator_color(0, &Default::default()).a == 0.0);
        dock.sync_running(&[window(1, "pin", 0)], None);
        assert!(dock.indicator_color(0, &Default::default()).a > 0.0);
    }

    #[test]
    fn attention_goes_to_unfocused_visible_windows_only() {
        let mut dock = DockModel::default();
        dock.items.push(DockItem::new("a", "A", true));
        dock.sync_running(&[window(1, "a", 0)], Some(1));
        assert!(!dock.items[0].needs_attention);
        dock.sync_running(&[window(1, "a", 0), window(2, "a", 0)], Some(1));
        assert!(dock.items[0].needs_attention);
    }
}
