//! Painting for the ambient layer: dock, notch and widget board.
//!
//! Each surface draws with the same [`Canvas`] and [`Faces`] the launcher uses,
//! so the whole suite shares one look. The functions return what they laid out
//! (tile rects, notch geometry) so the shell can hit-test without duplicating
//! the maths and the tests can assert on real output.

use crate::paint::{Canvas, Faces, Rect};
use aether_core::tokens::{Rgba, Tokens};
use aether_dock::{DockModel, Edge};
use aether_notch::{Notch, NotchGeometry};
use aether_widgets::{Engine, Value};

/// Paints the dock inside `area` (screen pixels) and returns each item's tile.
pub fn dock(
    canvas: &mut Canvas,
    area: Rect,
    model: &DockModel,
    tokens: &Tokens,
    faces: Option<&Faces>,
) -> Vec<Rect> {
    if model.items.is_empty() || model.show_spring.value < 0.02 {
        return Vec::new();
    }
    let alpha = model.show_spring.value.clamp(0.0, 1.0);
    let layout = model.layout();
    let base = model.icon_size;
    let padding = base * 0.22;
    let widest: f32 = layout.iter().map(|i| i.size).sum::<f32>()
        + (layout.len() as f32 - 1.0) * base * 0.18
        + padding * 2.0;
    // Vertical edges stack the same icons in a column of the same span.
    let span = widest.min(area.h.max(base + padding * 2.0));

    // The strip is one glass bar behind the icons, hugging the chosen edge.
    let strip = match model.edge {
        Edge::Bottom => Rect::new(
            area.x + (area.w - widest) * 0.5,
            area.y + area.h - base - padding * 2.0 - 12.0,
            widest,
            base + padding * 2.0,
        ),
        Edge::Top => Rect::new(
            area.x + (area.w - widest) * 0.5,
            area.y + 12.0,
            widest,
            base + padding * 2.0,
        ),
        Edge::Left | Edge::Right => Rect::new(
            area.x + area.w - base - padding * 2.0 - 12.0,
            area.y + (area.h - span) * 0.5,
            base + padding * 2.0,
            span,
        ),
    };
    let radius = strip.h.min(strip.w) * 0.28;
    canvas.fill_rounded(strip, radius, tokens.surface, alpha * 0.85);
    canvas.stroke_rounded(strip, radius, 1.0, tokens.border, alpha * 0.8);

    let start = strip.x + (strip.w - widest + padding * 2.0) * 0.5;

    let mut tiles = Vec::with_capacity(layout.len());
    for (index, item_layout) in layout.iter().enumerate() {
        let Some(item) = model.items.get(index) else {
            continue;
        };
        let size = item_layout.size;
        let x = start + item_layout.x;
        let y = strip.y + (strip.h - size) * 0.5;
        let tile = Rect::new(x, y, size, size);

        let fill = if item.focused() {
            tokens.surface_raised
        } else {
            tokens.surface
        };
        canvas.fill_rounded(tile, size * 0.24, fill, alpha);
        if item.needs_attention {
            canvas.stroke_rounded(tile, size * 0.24, 2.0, tokens.accent, alpha);
        }

        // Initial letter stands in for the app icon until packaged icons land.
        if let Some(faces) = faces {
            let initial = item
                .name
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_default();
            canvas.text_centered(
                &faces.title,
                tile,
                tile.y + tile.h * 0.5 + faces.title.baseline() * 0.35,
                &initial,
                tokens.text,
                alpha,
            );
        }

        // Running indicator: a dot under the tile, accent when focused.
        if item.is_running() {
            let dot = size * 0.09;
            let indicator = Rect::new(
                tile.x + (tile.w - dot) * 0.5,
                tile.y + tile.h + dot * 0.6,
                dot,
                dot,
            );
            canvas.fill_rounded(indicator, dot * 0.5, tokens.accent, alpha * 0.9);
        }

        // Window-count badge for grouped apps.
        if item.windows.len() > 1 {
            let badge = 14.0;
            let rect = Rect::new(tile.right() - badge * 1.2, tile.y, badge, badge);
            canvas.fill_rounded(rect, badge * 0.5, tokens.surface_raised, alpha);
            if let Some(faces) = faces {
                canvas.text_centered(
                    &faces.meta,
                    rect,
                    rect.y + rect.h * 0.5 + faces.meta.baseline() * 0.35,
                    &item.windows.len().to_string(),
                    tokens.text,
                    alpha,
                );
            }
        }
        tiles.push(tile);
    }
    tiles
}

/// Paints the notch centred on `screen_w` and returns the geometry used.
pub fn notch(
    canvas: &mut Canvas,
    screen_w: f32,
    notch: &Notch,
    tokens: &Tokens,
    faces: Option<&Faces>,
) -> NotchGeometry {
    let geometry = notch.geometry();
    let x = (screen_w - geometry.width) * 0.5;
    let pill = Rect::new(x, 0.0, geometry.width, geometry.height);
    // Only the bottom corners curve: the top edge is the screen edge.
    canvas.fill_rounded(pill, geometry.radius, tokens.bg, 0.96);
    canvas.stroke_rounded(pill, geometry.radius, 1.0, tokens.border, 0.9);

    let Some(face) = faces else {
        return geometry;
    };
    let text_top = pill.y + pill.h * 0.5;

    match notch.activities.len() {
        0 => {}
        1 => {
            let activity = &notch.activities[0];
            let tint = notch.tint(activity.kind);
            canvas.text(
                &face.body,
                pill.x + geometry.radius * 0.8,
                text_top + face.body.baseline() * 0.35,
                &activity.title,
                tokens.text,
                1.0,
            );
            if let Some(progress) = activity.progress {
                progress_bar(canvas, &pill, geometry.radius, progress, tint, 0.9);
            }
        }
        _ => {
            // Dual: one column per activity, shared height.
            let columns = notch.activities.len().min(2);
            let width = pill.w / columns as f32;
            for (index, activity) in notch.activities.iter().take(columns).enumerate() {
                let column = Rect::new(pill.x + width * index as f32, pill.y, width, pill.h);
                let tint = notch.tint(activity.kind);
                canvas.text(
                    &face.meta,
                    column.x + geometry.radius * 0.7,
                    text_top + face.meta.baseline() * 0.2,
                    &activity.title,
                    tokens.text,
                    1.0,
                );
                if let Some(progress) = activity.progress {
                    progress_bar(canvas, &column, geometry.radius, progress, tint, 1.0);
                }
            }
        }
    }

    // Expanded sheet: stacked rows under the pill's first line.
    if notch.open.value > 0.35 && !notch.activities.is_empty() {
        let line = face.body.px() * 1.35;
        let row_height = line * 1.6;
        let mut y = pill.y + pill.h * 0.5 + line;
        for activity in notch.activities.iter().take(3) {
            let row = Rect::new(
                pill.x + geometry.radius * 0.8,
                y,
                pill.w - geometry.radius * 1.6,
                row_height,
            );
            canvas.fill_rounded(
                row,
                row_height * 0.35,
                tokens.surface,
                notch.open.value * 0.7,
            );
            canvas.text(
                &face.meta,
                row.x + 14.0,
                row.y + row.h * 0.5 + face.meta.baseline() * 0.35,
                &activity.subtitle,
                tokens.muted,
                notch.open.value,
            );
            if let Some(progress) = activity.progress {
                progress_bar(
                    canvas,
                    &row,
                    row_height * 0.35,
                    progress,
                    notch.tint(activity.kind),
                    notch.open.value,
                );
            }
            y += row_height + 8.0;
        }
    }
    geometry
}

fn progress_bar(
    canvas: &mut Canvas,
    bounds: &Rect,
    radius: f32,
    progress: f32,
    tint: Rgba,
    alpha: f32,
) {
    let track_h = 3.0;
    let track = Rect::new(
        bounds.x + radius * 0.8,
        bounds.y + bounds.h - track_h * 2.2,
        bounds.w - radius * 1.6,
        track_h,
    );
    canvas.fill_rounded(track, track_h * 0.5, tint, alpha * 0.25);
    let filled = Rect::new(
        track.x,
        track.y,
        track.w * progress.clamp(0.0, 1.0),
        track_h,
    );
    canvas.fill_rounded(filled, track_h * 0.5, tint, alpha);
}

/// Paints the widget board; returns each tile's rect and the text it shows.
pub fn widgets(
    canvas: &mut Canvas,
    board: Rect,
    engine: &Engine,
    tokens: &Tokens,
    faces: Option<&Faces>,
) -> Vec<(Rect, String)> {
    let columns = 2;
    let gap = 14.0;
    let card_w = (board.w - gap * (columns as f32 - 1.0)) / columns as f32;
    let card_h = 92.0;
    let mut painted = Vec::new();
    for (index, slot) in engine.slots.iter().enumerate() {
        if !slot.visible {
            continue;
        }
        let (col, row) = engine.grid_position(index, columns);
        let card = Rect::new(
            board.x + col as f32 * (card_w + gap),
            board.y + row as f32 * (card_h + gap),
            card_w,
            card_h,
        );
        paint_card(canvas, card, slot, tokens, faces);
        painted.push((card, engine.label(index)));
    }
    painted
}

fn paint_card(
    canvas: &mut Canvas,
    card: Rect,
    slot: &aether_widgets::Slot,
    tokens: &Tokens,
    faces: Option<&Faces>,
) {
    canvas.fill_rounded(card, tokens.radius_sm * 1.6, tokens.surface, 0.9);
    canvas.stroke_rounded(card, tokens.radius_sm * 1.6, 1.0, tokens.border, 0.8);
    let Some(face) = faces else {
        return;
    };
    canvas.text(
        &face.meta,
        card.x + 16.0,
        card.y + 16.0 + face.meta.baseline(),
        slot.def.name,
        tokens.muted,
        1.0,
    );
    let label = match &slot.value {
        Value::Pending => "—".to_string(),
        _ => label_for(canvas, slot),
    };
    canvas.text(
        &face.title,
        card.x + 16.0,
        card.y + card.h - 22.0,
        &label,
        tokens.text,
        1.0,
    );
}

fn label_for(_canvas: &mut Canvas, slot: &aether_widgets::Slot) -> String {
    // The engine owns formatting; this mirrors it without touching the canvas.
    let engine = Engine {
        slots: vec![slot.clone()],
        last_poll_ms: 0,
        samples_taken: 0,
    };
    engine.label(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aether_dock::{DockItem, WindowInfo};
    use aether_notch::{Activity, ActivityKind};

    fn canvas<'a>(pixels: &'a mut [u8]) -> Canvas<'a> {
        Canvas::new(320, 240, pixels)
    }

    fn painted(pixels: &[u8], x: u32, y: u32, width: u32) -> bool {
        let index = ((y * width + x) * 4) as usize;
        pixels[index..index + 4].iter().any(|c| *c > 8)
    }

    #[test]
    fn dock_paints_a_tile_per_item() {
        let mut model = DockModel::default();
        model.items.push(DockItem::new("files", "Files", true));
        model.items.push(DockItem::new("edit", "Editor", true));
        model.show_spring.value = 1.0;
        let mut pixels = vec![0u8; 320 * 240 * 4];
        let tiles = {
            let mut c = canvas(&mut pixels);
            dock(
                &mut c,
                Rect::new(0.0, 0.0, 320.0, 240.0),
                &model,
                &Tokens::default(),
                None,
            )
        };
        assert_eq!(tiles.len(), 2);
        assert!(tiles[0].w > 0.0);
        let centre = tiles[0];
        assert!(painted(
            &pixels,
            (centre.x + centre.w * 0.5) as u32,
            (centre.y + centre.h * 0.5) as u32,
            320
        ));
    }

    #[test]
    fn retracted_dock_paints_nothing() {
        let model = DockModel::default();
        let mut pixels = vec![0u8; 320 * 240 * 4];
        let tiles = {
            let mut c = canvas(&mut pixels);
            dock(
                &mut c,
                Rect::new(0.0, 0.0, 320.0, 240.0),
                &model,
                &Tokens::default(),
                None,
            )
        };
        assert!(tiles.is_empty());
        assert!(!painted(&pixels, 160, 200, 320));
    }

    #[test]
    fn notch_geometry_matches_state_and_is_centred() {
        let mut notch = Notch::default();
        let mut pixels = vec![0u8; 320 * 240 * 4];
        let geometry = {
            let mut c = canvas(&mut pixels);
            notch_paint(&mut c, &notch)
        };
        assert!((geometry.width - 190.0).abs() < 0.1);
        let centre = (320.0 / 2.0) as u32;
        assert!(painted(&pixels, centre, 7, 320), "pill covers the centre");

        notch.set_activities(vec![Activity {
            id: "a".into(),
            kind: ActivityKind::Media,
            title: "Track".into(),
            subtitle: "Artist".into(),
            progress: Some(0.5),
            controllable: true,
        }]);
        let pixels2 = &mut vec![0u8; 320 * 240 * 4];
        let geometry = {
            let mut c = Canvas::new(320, 240, pixels2);
            notch_paint(&mut c, &notch)
        };
        assert!(
            (geometry.width - 340.0).abs() < 0.1,
            "one activity widens it"
        );
    }

    fn notch_paint(canvas: &mut Canvas, notch: &Notch) -> NotchGeometry {
        let tokens = Tokens::default();
        super::notch(canvas, 320.0, notch, &tokens, None)
    }

    #[test]
    fn widget_board_lays_out_two_columns_with_real_labels() {
        let mut engine = Engine::from_ids(&["cpu", "memory", "uptime"], 100);
        engine.poll(100);
        let mut pixels = vec![0u8; 320 * 240 * 4];
        let painted_tiles = {
            let mut c = canvas(&mut pixels);
            widgets(
                &mut c,
                Rect::new(0.0, 0.0, 320.0, 240.0),
                &engine,
                &Tokens::default(),
                None,
            )
        };
        assert_eq!(painted_tiles.len(), 3);
        assert_eq!(
            painted_tiles[0].0.y, painted_tiles[1].0.y,
            "first row shares y"
        );
        assert!(painted_tiles[2].0.y > painted_tiles[0].0.y, "third wraps");
        assert!(!painted_tiles[0].1.is_empty());
    }

    #[test]
    fn hidden_widgets_are_not_painted() {
        let mut engine = Engine::from_ids(&["cpu", "memory"], 100);
        engine.poll(100);
        engine.set_visible("cpu", false);
        let mut pixels = vec![0u8; 320 * 240 * 4];
        let tiles = {
            let mut c = canvas(&mut pixels);
            widgets(
                &mut c,
                Rect::new(0.0, 0.0, 320.0, 240.0),
                &engine,
                &Tokens::default(),
                None,
            )
        };
        assert_eq!(tiles.len(), 1);
    }

    #[test]
    fn running_item_gets_a_dot() {
        let mut model = DockModel::default();
        model.items.push(DockItem::new("files", "Files", true));
        model.show_spring.value = 1.0;
        model.sync_running(
            &[WindowInfo {
                id: 1,
                app_id: "files".into(),
                title: "Files".into(),
                minimized: false,
                monitor: 0,
                fullscreen: false,
            }],
            Some(1),
        );
        let mut pixels = vec![0u8; 320 * 240 * 4];
        let tiles = {
            let mut c = canvas(&mut pixels);
            dock(
                &mut c,
                Rect::new(0.0, 0.0, 320.0, 240.0),
                &model,
                &Tokens::default(),
                None,
            )
        };
        let tile = tiles[0];
        let dot_y = (tile.y + tile.h + 2.0) as u32;
        assert!(painted(&pixels, (tile.x + tile.w * 0.5) as u32, dot_y, 320));
    }
}
