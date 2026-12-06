//! Window management: snap zones, workspaces and edge gestures.
//!
//! Zones are fractions of the monitor's work area, so the same layout applies to
//! any resolution and DPI. Workspaces remember which window sits in which zone;
//! restoring maps that back to pixels, which is what the platform layer applies.

/// A snap layout, in the style of Windows 11's hover menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapLayout {
    Halves,
    Thirds,
    Quarters,
    LeftLarge,
    RightLarge,
}

/// A zone as fractions of the work area, 0..1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Zone {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Zone {
    const fn new(x: f32, y: f32, w: f32, h: f32) -> Zone {
        Zone { x, y, w, h }
    }
}

/// The zones of a layout, left to right, top to bottom. Every layout tiles the
/// work area exactly: no gaps, no overlap.
pub fn zones(layout: SnapLayout) -> Vec<Zone> {
    use SnapLayout::*;
    match layout {
        Halves => vec![Zone::new(0.0, 0.0, 0.5, 1.0), Zone::new(0.5, 0.0, 0.5, 1.0)],
        Thirds => vec![
            Zone::new(0.0, 0.0, 1.0 / 3.0, 1.0),
            Zone::new(1.0 / 3.0, 0.0, 1.0 / 3.0, 1.0),
            Zone::new(2.0 / 3.0, 0.0, 1.0 / 3.0, 1.0),
        ],
        Quarters => vec![
            Zone::new(0.0, 0.0, 0.5, 0.5),
            Zone::new(0.5, 0.0, 0.5, 0.5),
            Zone::new(0.0, 0.5, 0.5, 0.5),
            Zone::new(0.5, 0.5, 0.5, 0.5),
        ],
        LeftLarge => vec![
            Zone::new(0.0, 0.0, 0.62, 1.0),
            Zone::new(0.62, 0.0, 0.38, 1.0),
        ],
        RightLarge => vec![
            Zone::new(0.0, 0.0, 0.38, 1.0),
            Zone::new(0.38, 0.0, 0.62, 1.0),
        ],
    }
}

/// A window handle id with the zone it occupies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Assignment {
    pub window: u64,
    pub zone: usize,
}

/// One workspace.
#[derive(Debug, Clone, PartialEq)]
pub struct Workspace {
    pub name: String,
    pub layout: SnapLayout,
    pub assignments: Vec<Assignment>,
}

impl Workspace {
    pub fn new(name: &str, layout: SnapLayout) -> Workspace {
        Workspace {
            name: name.to_string(),
            layout,
            assignments: Vec::new(),
        }
    }

    /// Places a window in a zone; a window already present moves, and a window
    /// already in the target zone is swapped out rather than doubled.
    pub fn assign(&mut self, window: u64, zone: usize) -> bool {
        if zone >= zones(self.layout).len() {
            return false;
        }
        self.assignments
            .retain(|a| a.window != window && a.zone != zone);
        self.assignments.push(Assignment { window, zone });
        self.assignments.sort_by_key(|a| a.zone);
        true
    }

    pub fn remove(&mut self, window: u64) -> bool {
        let before = self.assignments.len();
        self.assignments.retain(|a| a.window != window);
        before != self.assignments.len()
    }
}

/// Exact pixel rectangle, as the platform applies it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    pub window: u64,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// The workspace set, with the active index.
#[derive(Debug, Clone)]
pub struct Workspaces {
    pub all: Vec<Workspace>,
    pub active: usize,
}

impl Default for Workspaces {
    fn default() -> Self {
        Workspaces {
            all: vec![Workspace::new("Main", SnapLayout::Quarters)],
            active: 0,
        }
    }
}

impl Workspaces {
    pub fn add(&mut self, name: &str, layout: SnapLayout) -> usize {
        self.all.push(Workspace::new(name, layout));
        self.all.len() - 1
    }

    pub fn switch(&mut self, index: usize) -> bool {
        if index < self.all.len() {
            self.active = index;
            true
        } else {
            false
        }
    }

    pub fn current(&self) -> &Workspace {
        &self.all[self.active]
    }

    pub fn current_mut(&mut self) -> &mut Workspace {
        &mut self.all[self.active]
    }

    /// The workspace that holds a window, if any.
    pub fn find_window(&self, window: u64) -> Option<(usize, usize)> {
        for (index, workspace) in self.all.iter().enumerate() {
            if let Some(assignment) = workspace.assignments.iter().find(|a| a.window == window) {
                return Some((index, assignment.zone));
            }
        }
        None
    }

    /// Pixels for the active workspace's assignments inside `work_area`.
    /// Windows whose zone count no longer matches the layout are skipped.
    pub fn restore(&self, x: i32, y: i32, w: i32, h: i32) -> Vec<Placement> {
        let workspace = self.current();
        let zones = zones(workspace.layout);
        workspace
            .assignments
            .iter()
            .filter_map(|assignment| {
                zones
                    .get(assignment.zone)
                    .map(|zone| assignment.zone_is(zone, x, y, w, h, assignment.window))
            })
            .collect()
    }
}

impl Assignment {
    fn zone_is(&self, zone: &Zone, x: i32, y: i32, w: i32, h: i32, window: u64) -> Placement {
        Placement {
            window,
            x: x + (zone.x * w as f32).round() as i32,
            y: y + (zone.y * h as f32).round() as i32,
            w: (zone.w * w as f32).round() as i32,
            h: (zone.h * h as f32).round() as i32,
        }
    }
}

/// The edge a gesture came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

/// A finished pointer gesture, and the snap it should trigger.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gesture {
    pub edge: Edge,
    /// Where along the edge the drag ended, 0..1.
    pub along: f32,
}

/// Recognises a window-drag gesture: a drag that ends within `margin` of an
/// edge, having travelled at least `min_travel`, from somewhere inside the
/// screen. Returns the edge and the fraction along it.
pub fn detect_gesture(
    start: (f32, f32),
    end: (f32, f32),
    width: f32,
    height: f32,
    margin: f32,
    min_travel: f32,
) -> Option<Gesture> {
    let dx = end.0 - start.0;
    let dy = end.1 - start.1;
    if (dx * dx + dy * dy).sqrt() < min_travel {
        return None;
    }
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    let (edge, along) = if end.0 <= margin {
        (Edge::Left, (end.1 / height).clamp(0.0, 1.0))
    } else if end.0 >= width - margin {
        (Edge::Right, (end.1 / height).clamp(0.0, 1.0))
    } else if end.1 <= margin {
        (Edge::Top, (end.0 / width).clamp(0.0, 1.0))
    } else if end.1 >= height - margin {
        (Edge::Bottom, (end.0 / width).clamp(0.0, 1.0))
    } else {
        return None;
    };
    Some(Gesture { edge, along })
}

/// The snap layout a gesture previews: halves along the dragged edge, quarters
/// for a top-edge drag (the Windows 11 hint).
pub fn hint_for(gesture: Gesture) -> SnapLayout {
    match gesture.edge {
        Edge::Top => SnapLayout::Quarters,
        _ => SnapLayout::Halves,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area() -> (i32, i32, i32, i32) {
        (0, 0, 1920, 1080)
    }

    #[test]
    fn every_layout_tiles_the_area_exactly() {
        for layout in [
            SnapLayout::Halves,
            SnapLayout::Thirds,
            SnapLayout::Quarters,
            SnapLayout::LeftLarge,
            SnapLayout::RightLarge,
        ] {
            let zones = zones(layout);
            let area: f32 = zones.iter().map(|z| z.w * z.h).sum();
            assert!((area - 1.0).abs() < 0.001, "{layout:?} covers the area");
            for zone in &zones {
                assert!(zone.x >= 0.0 && zone.y >= 0.0);
                assert!(zone.x + zone.w <= 1.001 && zone.y + zone.h <= 1.001);
            }
            // Within each row, columns must be adjacent and not overlap.
            let mut rows: Vec<f32> = zones.iter().map(|z| z.y).collect();
            rows.sort_by(f32::total_cmp);
            rows.dedup_by(|a, b| (*a - *b).abs() < 0.001);
            for row_y in rows {
                let mut row: Vec<Zone> = zones
                    .iter()
                    .filter(|z| (z.y - row_y).abs() < 0.001)
                    .copied()
                    .collect();
                row.sort_by(|a, b| a.x.total_cmp(&b.x));
                for pair in row.windows(2) {
                    assert!((pair[0].x + pair[0].w - pair[1].x).abs() < 0.001);
                }
                let last = row.last().unwrap();
                assert!((last.x + last.w - 1.0).abs() < 0.001);
            }
        }
    }

    #[test]
    fn a_window_occupies_one_zone_at_a_time() {
        let mut w = Workspace::new("Main", SnapLayout::Quarters);
        assert!(w.assign(1, 0));
        assert!(w.assign(1, 2));
        assert_eq!(w.assignments.len(), 1);
        assert_eq!(w.assignments[0].zone, 2);
    }

    #[test]
    fn assigning_into_an_occupied_zone_evicts_the_old_window() {
        let mut w = Workspace::new("Main", SnapLayout::Halves);
        w.assign(1, 0);
        w.assign(2, 0);
        assert_eq!(w.assignments.len(), 1);
        assert_eq!(w.assignments[0].window, 2);
    }

    #[test]
    fn out_of_range_zone_is_refused() {
        let mut w = Workspace::new("Main", SnapLayout::Halves);
        assert!(!w.assign(1, 9));
        assert!(w.assignments.is_empty());
    }

    #[test]
    fn restore_maps_zones_to_pixels() {
        let mut workspaces = Workspaces::default();
        workspaces.current_mut().assign(10, 0);
        workspaces.current_mut().assign(11, 3);
        let (x, y, w, h) = area();
        let placements = workspaces.restore(x, y, w, h);
        assert_eq!(placements.len(), 2);
        assert_eq!(
            placements[0],
            Placement {
                window: 10,
                x: 0,
                y: 0,
                w: 960,
                h: 540
            }
        );
        assert_eq!(placements[1].x, 960);
        assert_eq!(placements[1].y, 540);
    }

    #[test]
    fn switching_workspaces_keeps_assignments() {
        let mut workspaces = Workspaces::default();
        workspaces.current_mut().assign(10, 0);
        let second = workspaces.add("Work", SnapLayout::Thirds);
        assert!(workspaces.switch(second));
        assert!(workspaces.restore(0, 0, 1920, 1080).is_empty());
        assert!(workspaces.switch(0));
        assert_eq!(workspaces.restore(0, 0, 1920, 1080).len(), 1);
        assert!(!workspaces.switch(9));
        assert_eq!(workspaces.find_window(10), Some((0, 0)));
    }

    #[test]
    fn edge_gestures_need_travel_and_proximity() {
        let (w, h) = (1920.0, 1080.0);
        assert_eq!(
            detect_gesture((900.0, 500.0), (905.0, 500.0), w, h, 8.0, 20.0),
            None
        );
        assert_eq!(
            detect_gesture((900.0, 500.0), (900.0, 505.0), w, h, 8.0, 20.0),
            None
        );
        let left = detect_gesture((900.0, 500.0), (3.0, 540.0), w, h, 8.0, 20.0).unwrap();
        assert_eq!(left.edge, Edge::Left);
        assert!((left.along - 0.5).abs() < 0.01);
        let top = detect_gesture((900.0, 500.0), (960.0, 2.0), w, h, 8.0, 20.0).unwrap();
        assert_eq!(top.edge, Edge::Top);
        assert_eq!(hint_for(top), SnapLayout::Quarters);
        assert_eq!(hint_for(left), SnapLayout::Halves);
    }
}
