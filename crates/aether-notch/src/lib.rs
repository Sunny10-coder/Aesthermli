//! The Dynamic-Island notch at the top of the primary monitor.
//!
//! The notch is a state machine plus a spring: each state has a target
//! geometry, and the actual geometry chases it, so the pill stretches instead
//! of snapping. Activities (media, timers, downloads) decide how far it opens;
//! nothing is invented — with no activity the notch stays minimal.

use aether_core::{Rgba, Spring};

/// How open the notch is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum NotchState {
    /// Just the camera housing: a small pill.
    Minimal,
    /// One activity: icon, title, progress.
    Compact,
    /// Two activities side by side, each with its own progress.
    Dual,
    /// Hover/click: full list, transport controls and details.
    Expanded,
}

/// A live activity the notch can show.
#[derive(Debug, Clone, PartialEq)]
pub struct Activity {
    pub id: String,
    pub kind: ActivityKind,
    pub title: String,
    pub subtitle: String,
    /// 0..1; `None` for an indeterminate or timeless activity (e.g. a call).
    pub progress: Option<f32>,
    /// A stop/pause control is available.
    pub controllable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityKind {
    Media,
    Download,
    Timer,
    Recording,
    Call,
    Sync,
}

impl ActivityKind {
    /// Which transport glyph the renderer draws.
    pub fn glyph(self) -> &'static str {
        match self {
            ActivityKind::Media => "play",
            ActivityKind::Download => "down",
            ActivityKind::Timer => "timer",
            ActivityKind::Recording => "rec",
            ActivityKind::Call => "call",
            ActivityKind::Sync => "sync",
        }
    }
}

/// Pixel geometry of the notch for one state, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NotchGeometry {
    pub width: f32,
    pub height: f32,
    /// Radius of the bottom corners; the top edge is flush with the screen.
    pub radius: f32,
}

impl NotchGeometry {
    pub fn for_state(state: NotchState) -> NotchGeometry {
        match state {
            NotchState::Minimal => NotchGeometry {
                width: 190.0,
                height: 34.0,
                radius: 17.0,
            },
            NotchState::Compact => NotchGeometry {
                width: 340.0,
                height: 56.0,
                radius: 22.0,
            },
            NotchState::Dual => NotchGeometry {
                width: 520.0,
                height: 64.0,
                radius: 24.0,
            },
            NotchState::Expanded => NotchGeometry {
                width: 620.0,
                height: 220.0,
                radius: 30.0,
            },
        }
    }

    pub fn lerp(from: NotchGeometry, to: NotchGeometry, t: f32) -> NotchGeometry {
        let t = t.clamp(0.0, 1.0);
        NotchGeometry {
            width: from.width + (to.width - from.width) * t,
            height: from.height + (to.height - from.height) * t,
            radius: from.radius + (to.radius - from.radius) * t,
        }
    }
}

/// What a pointer or key event asks the shell to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotchAction {
    /// Expand on hover or click.
    Open,
    /// Collapse back to the activity-derived state.
    Close,
    /// Send a transport command to an activity.
    Toggle(String),
    /// Open the activity's source app.
    OpenSource(String),
}

/// The notch model: activities plus the spring-driven open amount.
#[derive(Debug, Clone)]
pub struct Notch {
    pub activities: Vec<Activity>,
    /// 0 = minimal, 1 = fully expanded; the state below picks the target.
    pub open: Spring,
    /// The pointer or keyboard is on the notch, keeping it open.
    pub hovered: bool,
    /// Expanded was clicked open and stays until it is dismissed.
    pub pinned: bool,
    /// Monitor ordinal the notch is centred on.
    pub monitor: usize,
}

impl Default for Notch {
    fn default() -> Self {
        Notch {
            activities: Vec::new(),
            open: Spring::new(0.0),
            hovered: false,
            pinned: false,
            monitor: 0,
        }
    }
}

impl Notch {
    /// Replaces the activity list, keeping the notch's own state.
    pub fn set_activities(&mut self, activities: Vec<Activity>) {
        self.activities = activities;
        self.activities.truncate(4);
    }

    /// The state the notch settles into with no hover: an open detail view if
    /// pinned, otherwise the shape its activities need.
    pub fn resting_state(&self) -> NotchState {
        if self.pinned {
            return NotchState::Expanded;
        }
        match self.activities.len() {
            0 => NotchState::Minimal,
            1 => NotchState::Compact,
            _ => NotchState::Dual,
        }
    }

    /// Geometry the springs chase right now.
    pub fn target_state(&self) -> NotchState {
        if self.pinned || (self.hovered && !self.activities.is_empty()) {
            NotchState::Expanded
        } else {
            self.resting_state()
        }
    }

    /// Interpolates between the resting pill and the expanded sheet with the
    /// spring value, so a half-open notch is a real, drawable shape.
    pub fn geometry(&self) -> NotchGeometry {
        let resting = NotchGeometry::for_state(self.resting_state());
        let expanded = NotchGeometry::for_state(NotchState::Expanded);
        NotchGeometry::lerp(resting, expanded, self.open.value)
    }

    /// True while the spring is still moving.
    pub fn animate(&mut self, dt: f32) -> bool {
        let target = if self.target_state() == NotchState::Expanded {
            1.0
        } else {
            0.0
        };
        self.open.target = target;
        self.open.step(dt, 230.0, 28.0);
        !self.open.settled()
    }

    pub fn hover(&mut self, hovering: bool) {
        self.hovered = hovering;
    }

    pub fn click(&mut self) -> NotchAction {
        if self.pinned || self.target_state() == NotchState::Expanded {
            self.pinned = false;
            NotchAction::Close
        } else if self.activities.is_empty() {
            NotchAction::Close
        } else {
            self.pinned = true;
            NotchAction::Open
        }
    }

    /// Escape or a click outside: unpin and collapse.
    pub fn dismiss(&mut self) -> NotchAction {
        self.pinned = false;
        self.hovered = false;
        NotchAction::Close
    }

    /// Applies a progress update from a live activity source.
    pub fn set_progress(&mut self, id: &str, progress: Option<f32>) -> bool {
        let Some(activity) = self.activities.iter_mut().find(|a| a.id == id) else {
            return false;
        };
        activity.progress = progress.map(|p| p.clamp(0.0, 1.0));
        true
    }

    /// Drops activities that finished and returns the notch to its resting shape.
    pub fn complete(&mut self, id: &str) -> bool {
        let before = self.activities.len();
        self.activities.retain(|a| a.id != id);
        before != self.activities.len()
    }

    /// Accent tint for an activity kind.
    pub fn tint(&self, kind: ActivityKind) -> Rgba {
        match kind {
            ActivityKind::Media => Rgba::rgb(0xB8, 0x8C, 0xFF),
            ActivityKind::Download => Rgba::rgb(0x6F, 0xD3, 0xFF),
            ActivityKind::Timer => Rgba::rgb(0xFF, 0xC4, 0x6F),
            ActivityKind::Recording => Rgba::rgb(0xFF, 0x7A, 0x7A),
            ActivityKind::Call => Rgba::rgb(0x6F, 0xE5, 0xB0),
            ActivityKind::Sync => Rgba::rgb(0x9A, 0xA6, 0xB8),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn activity(id: &str) -> Activity {
        Activity {
            id: id.into(),
            kind: ActivityKind::Media,
            title: "Track".into(),
            subtitle: "Artist".into(),
            progress: Some(0.4),
            controllable: true,
        }
    }

    #[test]
    fn resting_state_follows_activity_count() {
        let mut notch = Notch::default();
        assert_eq!(notch.resting_state(), NotchState::Minimal);
        notch.set_activities(vec![activity("a")]);
        assert_eq!(notch.resting_state(), NotchState::Compact);
        notch.set_activities(vec![activity("a"), activity("b")]);
        assert_eq!(notch.resting_state(), NotchState::Dual);
    }

    #[test]
    fn hover_expands_and_release_collapses() {
        let mut notch = Notch::default();
        notch.set_activities(vec![activity("a")]);
        notch.hover(true);
        assert_eq!(notch.target_state(), NotchState::Expanded);
        notch.hover(false);
        assert_eq!(notch.target_state(), NotchState::Compact);
    }

    #[test]
    fn empty_notch_never_expands_on_hover() {
        let mut notch = Notch::default();
        notch.hover(true);
        assert_eq!(notch.target_state(), NotchState::Minimal);
        for _ in 0..300 {
            notch.animate(1.0 / 60.0);
        }
        assert!(notch.open.value < 0.01);
        assert_eq!(
            notch.geometry(),
            NotchGeometry::for_state(NotchState::Minimal)
        );
    }

    #[test]
    fn click_pins_expanded_until_dismissed() {
        let mut notch = Notch::default();
        notch.set_activities(vec![activity("a"), activity("b")]);
        assert_eq!(notch.click(), NotchAction::Open);
        notch.hover(false);
        assert_eq!(notch.resting_state(), NotchState::Expanded);
        assert_eq!(notch.dismiss(), NotchAction::Close);
        assert_eq!(notch.resting_state(), NotchState::Dual);
    }

    #[test]
    fn spring_reaches_expanded_geometry() {
        let mut notch = Notch::default();
        notch.set_activities(vec![activity("a")]);
        notch.pinned = true;
        for _ in 0..400 {
            notch.animate(1.0 / 60.0);
        }
        assert!(notch.open.value > 0.99);
        let geo = notch.geometry();
        assert!((geo.height - 220.0).abs() < 2.0);
    }

    #[test]
    fn halfway_geometry_is_between_the_two_shapes() {
        let resting = NotchGeometry::for_state(NotchState::Compact);
        let open = NotchGeometry::for_state(NotchState::Expanded);
        let mid = NotchGeometry::lerp(resting, open, 0.5);
        assert!(mid.width > resting.width && mid.width < open.width);
        assert!(mid.height > resting.height && mid.height < open.height);
    }

    #[test]
    fn progress_updates_are_clamped_and_scoped() {
        let mut notch = Notch::default();
        notch.set_activities(vec![activity("a")]);
        assert!(notch.set_progress("a", Some(2.0)));
        assert_eq!(notch.activities[0].progress, Some(1.0));
        assert!(!notch.set_progress("missing", Some(0.5)));
        assert!(notch.complete("a"));
        assert_eq!(notch.resting_state(), NotchState::Minimal);
    }
}
