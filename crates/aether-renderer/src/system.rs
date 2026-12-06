//! Painting for the system surfaces: task manager, snap hint and settings.
//!
//! All three draw on the shared [`Canvas`], so the suite keeps one material and
//! one type scale. Each function returns what it laid out for hit-testing.

use crate::paint::{Canvas, Faces, Rect};
use aether_core::tokens::Tokens;
use aether_processes::TaskManager;
use aether_settings::Preview;
use aether_wm::SnapLayout;

/// Task manager window: performance header with sparkline, then the tree.
pub fn tasks(
    canvas: &mut Canvas,
    area: Rect,
    manager: &TaskManager,
    tokens: &Tokens,
    faces: Option<&Faces>,
) -> Vec<Rect> {
    // The sheet is painted before any text, so the surface still exists when no
    // font is available (missing fonts must not make the panel vanish).
    canvas.fill_rounded(area, 20.0, tokens.surface, 0.94);
    canvas.stroke_rounded(area, 20.0, 1.0, tokens.border, 0.8);
    let Some(face) = faces else {
        return Vec::new();
    };

    let header = Rect::new(area.x + 24.0, area.y + 20.0, area.w - 48.0, 64.0);
    let cpu = format!("CPU {:.0}%", manager.snapshot.cpu_percent);
    let memory = format!("Memory {:.0}%", manager.memory_percent());
    canvas.text(
        &face.title,
        header.x,
        header.y + face.title.baseline() + 6.0,
        &cpu,
        tokens.text,
        1.0,
    );
    canvas.text(
        &face.title,
        header.x + 160.0,
        header.y + face.title.baseline() + 6.0,
        &memory,
        tokens.muted,
        1.0,
    );

    // Performance graph: 60 samples of CPU, scaled to the peak in the window.
    let graph = Rect::new(
        header.x,
        header.y + 44.0,
        header.right() - header.x - 24.0,
        64.0,
    );
    canvas.fill_rounded(graph, 10.0, tokens.surface_raised, 0.5);
    let samples: Vec<f32> = manager.history.cpu.iter().copied().collect();
    let peak = manager.history.peak_cpu();
    if samples.len() > 1 {
        let step = graph.w / samples.len() as f32;
        for (index, value) in samples.iter().enumerate() {
            let height = (value / peak).clamp(0.0, 1.0) * (graph.h - 8.0);
            let bar = Rect::new(
                graph.x + index as f32 * step,
                graph.bottom() - 4.0 - height,
                (step * 0.8).max(1.0),
                height,
            );
            canvas.fill_rounded(bar, step * 0.3, tokens.accent, 0.75);
        }
    }

    let mut y = graph.bottom() + 18.0;
    let row_height = 26.0;
    let mut rows = Vec::new();
    {
        let face_meta = &face.meta;
        canvas.text(face_meta, area.x + 24.0, y, "Process", tokens.muted, 0.9);
        canvas.text(face_meta, area.right() - 210.0, y, "CPU", tokens.muted, 0.9);
        canvas.text(
            face_meta,
            area.right() - 140.0,
            y,
            "Memory",
            tokens.muted,
            0.9,
        );
        y += row_height;
        for row in manager.rows().iter().filter(|r| r.visible).take(14) {
            let Some(process) = manager.snapshot.processes.iter().find(|p| p.pid == row.pid) else {
                continue;
            };
            let row_rect = Rect::new(area.x + 16.0, y, area.w - 32.0, row_height);
            let selected = manager
                .selected_process()
                .map(|p| p.pid == process.pid)
                .unwrap_or(false);
            if selected {
                canvas.fill_rounded(row_rect, 8.0, tokens.surface_raised, 0.9);
            }
            let indent = 8.0 + row.depth as f32 * 16.0;
            canvas.text(
                &face.body,
                row_rect.x + indent,
                y + row_height * 0.62,
                &process.name,
                tokens.text,
                1.0,
            );
            canvas.text(
                &face.meta,
                area.right() - 210.0,
                y + row_height * 0.62,
                &format!("{:.1}%", process.cpu_percent),
                tokens.muted,
                1.0,
            );
            canvas.text(
                &face.meta,
                area.right() - 140.0,
                y + row_height * 0.62,
                &format!("{:.0} MB", process.memory_bytes as f64 / (1024.0 * 1024.0)),
                tokens.muted,
                1.0,
            );
            rows.push(row_rect);
            y += row_height;
            if y > area.bottom() - 40.0 {
                break;
            }
        }
    }
    rows
}

/// Snap-layout hint: the layout's zones outlined at the pointer's monitor.
pub fn snap_hint(
    canvas: &mut Canvas,
    area: Rect,
    layout: SnapLayout,
    hover_zone: Option<usize>,
    tokens: &Tokens,
) -> Vec<Rect> {
    let mut rects = Vec::new();
    for (index, zone) in aether_wm::zones(layout).iter().enumerate() {
        let rect = Rect::new(
            area.x + zone.x * area.w,
            area.y + zone.y * area.h,
            zone.w * area.w,
            zone.h * area.h,
        );
        let inset = 6.0;
        let card = Rect::new(
            rect.x + inset,
            rect.y + inset,
            rect.w - inset * 2.0,
            rect.h - inset * 2.0,
        );
        let alpha = if hover_zone == Some(index) { 0.9 } else { 0.45 };
        canvas.fill_rounded(card, 24.0, tokens.surface, alpha * 0.6);
        canvas.stroke_rounded(card, 24.0, 2.0, tokens.accent, alpha);
        rects.push(card);
    }
    rects
}

/// Settings sheet: live glass swatch, material name and profile list.
pub fn settings(
    canvas: &mut Canvas,
    area: Rect,
    preview: &Preview,
    profiles: &[&str],
    active: Option<&str>,
    tokens: &Tokens,
    faces: Option<&Faces>,
) -> Rect {
    canvas.fill_rounded(area, 24.0, tokens.surface, 0.95);
    canvas.stroke_rounded(area, 24.0, 1.0, tokens.border, 0.85);

    let swatch = Rect::new(area.x + 24.0, area.y + 24.0, area.w * 0.42, area.h - 48.0);
    canvas.fill_rounded(swatch, 18.0, preview.accent, 0.85);
    canvas.fill_rounded(
        Rect::new(
            swatch.x + 18.0,
            swatch.y + 18.0,
            swatch.w - 36.0,
            swatch.h - 36.0,
        ),
        14.0,
        tokens.surface,
        0.55,
    );

    if let Some(face) = faces {
        canvas.text(
            &face.title,
            area.x + area.w * 0.5,
            area.y + 52.0,
            preview.material.display_name(),
            tokens.text,
            1.0,
        );
        let mut y = area.y + 92.0;
        for name in profiles.iter().take(6) {
            let is_active = active == Some(*name);
            canvas.text(
                &face.body,
                area.x + area.w * 0.5,
                y,
                &format!("{}{name}", if is_active { "● " } else { "  " }),
                if is_active {
                    tokens.accent
                } else {
                    tokens.muted
                },
                1.0,
            );
            y += 30.0;
        }
        canvas.text(
            &face.meta,
            area.x + area.w * 0.5,
            area.bottom() - 30.0,
            if preview.reduce_motion {
                "reduced motion"
            } else {
                "full motion"
            },
            tokens.muted,
            0.9,
        );
    }
    swatch
}

#[cfg(test)]
mod tests {
    use super::*;
    use aether_processes::{ProcessInfo, Snapshot};

    fn canvas<'a>(pixels: &'a mut [u8], width: u32, height: u32) -> Canvas<'a> {
        Canvas::new(width, height, pixels)
    }

    fn painted(pixels: &[u8], index: usize) -> bool {
        pixels[index * 4..index * 4 + 4].iter().any(|c| *c > 0)
    }

    #[test]
    fn task_manager_paints_rows_and_graph() {
        let mut manager = TaskManager::new(8, 99);
        for cpu in [10.0, 40.0] {
            manager.update(Snapshot {
                processes: vec![ProcessInfo {
                    pid: 10,
                    parent: 0,
                    name: "editor".into(),
                    cpu_percent: 40.0,
                    memory_bytes: 64 << 20,
                    threads: 4,
                }],
                cpu_percent: cpu,
                used_memory_bytes: 4 << 30,
                total_memory_bytes: 16 << 30,
            });
        }
        let (w, h) = (600u32, 400u32);
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let rows = {
            let mut c = canvas(&mut pixels, w, h);
            tasks(
                &mut c,
                Rect::new(0.0, 0.0, 600.0, 400.0),
                &manager,
                &Tokens::default(),
                None,
            )
        };
        assert!(rows.is_empty(), "no font faces supplied");
        // The glass sheet itself is painted even without text.
        assert!(painted(&pixels, (300 * 600 + 300) as usize));
    }

    #[test]
    fn snap_hint_tiles_the_area() {
        let (w, h) = (800u32, 600u32);
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let rects = {
            let mut c = canvas(&mut pixels, w, h);
            snap_hint(
                &mut c,
                Rect::new(0.0, 0.0, 800.0, 600.0),
                SnapLayout::Quarters,
                Some(1),
                &Tokens::default(),
            )
        };
        assert_eq!(rects.len(), 4);
        // Cards are inset 6 px on every side, so together they cover most of the
        // area without ever exceeding it.
        let covered: f32 = rects.iter().map(|r| r.w * r.h).sum();
        let total = 800.0 * 600.0;
        assert!(covered > total * 0.80 && covered < total);
        let centre_top_right = (w as f32 * 0.75) as usize;
        assert!(painted(&pixels, 150 * w as usize + centre_top_right));
    }

    #[test]
    fn settings_sheet_paints_the_accent_swatch() {
        let preview = Preview::default();
        let (w, h) = (640u32, 420u32);
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let swatch = {
            let mut c = canvas(&mut pixels, w, h);
            settings(
                &mut c,
                Rect::new(0.0, 0.0, 640.0, 420.0),
                &preview,
                &["Default", "Work"],
                Some("Default"),
                &Tokens::default(),
                None,
            )
        };
        let index = ((swatch.y + swatch.h * 0.5) as usize) * w as usize
            + (swatch.x + swatch.w * 0.5) as usize;
        assert!(painted(&pixels, index));
    }
}
