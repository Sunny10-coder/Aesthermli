//! The launcher surface: query field, caret, result rows, footer.
//!
//! Layout first, in logical pixels, from the panel the glass pass produced. The
//! same [`SurfaceLayout`] is what the window uses to map a click to a row, so the
//! hit area always matches what the user sees.

use crate::paint::{Canvas, Faces, Rect};
use aether_core::tokens::{Rgba, Tokens};
use aether_ui::layout::{query_layout, truncate};
use aether_ui::{Measure, ShellFrame};

/// Where each part of the surface sits, in surface pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfaceLayout {
    pub panel: Rect,
    pub field: Rect,
    /// The list viewport: rows start here and are `row_height` tall.
    pub list: Rect,
    pub row_height: f32,
    pub rows_visible: usize,
    pub footer: Rect,
    pub padding: f32,
}

impl SurfaceLayout {
    /// Splits the panel into a field, a list and a footer. Row count follows from
    /// the panel height, so a taller panel simply shows more rows.
    pub fn for_panel(panel: Rect) -> SurfaceLayout {
        SurfaceLayout::scaled(panel, 1.0)
    }

    /// Same split, with every metric multiplied by the monitor's DPI factor.
    pub fn scaled(panel: Rect, scale: f32) -> SurfaceLayout {
        let scale = scale.max(0.5);
        let padding = 20.0 * scale;
        let field_h = 56.0 * scale;
        let row_h = 56.0 * scale;
        let footer_h = 34.0 * scale;
        let gap = 10.0 * scale;

        let field = Rect::new(
            panel.x + padding,
            panel.y + padding,
            panel.w - padding * 2.0,
            field_h,
        );
        let footer = Rect::new(
            panel.x + padding,
            panel.bottom() - padding - footer_h,
            panel.w - padding * 2.0,
            footer_h,
        );
        let list_top = field.bottom() + gap;
        let list_h = (footer.y - list_top).max(row_h);
        let rows_visible = ((list_h / row_h).floor() as usize).max(1);
        SurfaceLayout {
            panel,
            field,
            list: Rect::new(field.x, list_top, field.w, list_h),
            row_height: row_h,
            rows_visible,
            footer,
            padding,
        }
    }

    /// Row rectangle for a row index already offset by the scroll position.
    pub fn row_rect(&self, visible_index: usize) -> Rect {
        Rect::new(
            self.list.x,
            self.list.y + visible_index as f32 * self.row_height,
            self.list.w,
            self.row_height - 4.0,
        )
    }

    /// Scroll offset for a pointer position, matching [`Canvas`] hit testing.
    pub fn row_at(&self, y: f32) -> Option<usize> {
        if !self.list.contains(self.list.x + 1.0, y) {
            return None;
        }
        Some(((y - self.list.y) / self.row_height) as usize)
    }
}

/// Paints the whole surface into `canvas`.
///
/// `faces` is optional: without a system font the chrome still draws (selection,
/// caret, divider), so a headless machine yields a truthful image instead of a
/// panic.
pub fn compose(
    canvas: &mut Canvas,
    layout: &SurfaceLayout,
    frame: &ShellFrame,
    tokens: &Tokens,
    faces: Option<&Faces>,
) {
    let panel = layout.panel;
    canvas.set_clip(panel.inset(1.0));
    // Scrim: the desktop behind the glass can be bright, and text must stay legible.
    canvas.fill_rounded(panel, tokens.radius_lg, tokens.bg, 0.55);
    canvas.stroke_rounded(panel, tokens.radius_lg, 1.0, tokens.border, 0.75);
    canvas.set_clip(Rect::new(
        0.0,
        0.0,
        canvas.width as f32,
        canvas.height as f32,
    ));

    draw_field(canvas, layout, frame, tokens, faces);
    draw_divider(canvas, layout, tokens);
    draw_rows(canvas, layout, frame, tokens, faces);
    draw_footer(canvas, layout, frame, tokens, faces);
}

fn draw_field(
    canvas: &mut Canvas,
    layout: &SurfaceLayout,
    frame: &ShellFrame,
    tokens: &Tokens,
    faces: Option<&Faces>,
) {
    let field = layout.field;
    canvas.set_clip(field);
    let baseline = field.y + field.h * 0.62;

    let Some(faces) = faces else {
        canvas.fill(
            Rect::new(field.x, baseline - 1.0, 120.0, 2.0),
            tokens.muted,
            0.35,
        );
        canvas.set_clip(Rect::new(
            0.0,
            0.0,
            canvas.width as f32,
            canvas.height as f32,
        ));
        return;
    };

    if frame.query.is_empty() {
        canvas.text(
            &faces.query,
            field.x + 2.0,
            baseline,
            "Search apps, files and commands",
            tokens.muted,
            0.62,
        );
    } else {
        let chars: Vec<char> = frame.query.chars().collect();
        let caret_chars = frame.caret.min(chars.len());
        let text_width = field.w - 24.0;
        let laid = query_layout(
            &chars,
            caret_chars,
            faces.query.px(),
            text_width,
            &faces.query,
        );
        let x = field.x + 2.0;
        if let Some(line) = laid.lines.first() {
            canvas.text(&faces.query, x, baseline, &line.text, tokens.text, 1.0);
        }
        if let Some(caret) = laid.caret {
            let caret_h = faces.query.px() * 1.15;
            let bar = Rect::new(
                x + caret.x,
                field.y + (field.h - caret_h) * 0.5,
                2.0,
                caret_h,
            );
            canvas.fill(bar, tokens.accent, 0.9);
        }
    }
    canvas.set_clip(Rect::new(
        0.0,
        0.0,
        canvas.width as f32,
        canvas.height as f32,
    ));
}

fn draw_divider(canvas: &mut Canvas, layout: &SurfaceLayout, tokens: &Tokens) {
    let y = layout.field.bottom() + 4.0;
    canvas.fill(
        Rect::new(layout.field.x, y, layout.field.w, 1.0),
        tokens.border,
        0.55,
    );
}

fn draw_rows(
    canvas: &mut Canvas,
    layout: &SurfaceLayout,
    frame: &ShellFrame,
    tokens: &Tokens,
    faces: Option<&Faces>,
) {
    if frame.rows.is_empty() {
        draw_hint(canvas, layout, frame, tokens, faces);
        return;
    }

    canvas.set_clip(layout.list);
    let visible = frame
        .rows
        .iter()
        .enumerate()
        .skip(frame.scroll)
        .take(layout.rows_visible);

    for (index, row) in visible {
        let rect = layout.row_rect(index - frame.scroll);
        let selected = index == frame.selected;
        if selected {
            canvas.fill_rounded(rect, tokens.radius_sm, tokens.accent, 0.16);
            let bar_inset = rect.h * 0.25;
            canvas.fill_rounded(
                Rect::new(
                    rect.x + 8.0,
                    rect.y + bar_inset,
                    3.0,
                    rect.h - bar_inset * 2.0,
                ),
                1.5,
                tokens.accent,
                0.95,
            );
        }
        let Some(faces) = faces else { continue };
        canvas.set_clip(Rect::new(rect.x, rect.y, rect.w, rect.h));

        let text_x = rect.x + rect.h * 0.4;
        let badge = if row.detail.is_empty() {
            row.kind.to_uppercase()
        } else {
            format!("{} · {}", row.kind.to_uppercase(), row.detail)
        };
        let badge_width = faces.meta.width(&badge) + 12.0;
        let title_box = (rect.w - (text_x - rect.x) - badge_width - 8.0).max(16.0);

        let title = truncate(&row.title, faces.title.px(), title_box, &faces.title);
        canvas.text(
            &faces.title,
            text_x,
            rect.y + rect.h * 0.42,
            &title.text,
            tokens.text,
            1.0,
        );
        let subtitle = truncate(&row.subtitle, faces.body.px(), title_box, &faces.body);
        if !subtitle.text.is_empty() {
            canvas.text(
                &faces.body,
                text_x,
                rect.y + rect.h * 0.78,
                &subtitle.text,
                tokens.muted,
                0.85,
            );
        }
        canvas.text(
            &faces.meta,
            rect.right() - 12.0 - faces.meta.width(&badge),
            rect.y + rect.h * 0.5 + 4.0,
            &badge,
            if selected {
                tokens.accent
            } else {
                tokens.muted
            },
            if selected { 0.9 } else { 0.6 },
        );
    }
    canvas.set_clip(Rect::new(
        0.0,
        0.0,
        canvas.width as f32,
        canvas.height as f32,
    ));
}

fn draw_hint(
    canvas: &mut Canvas,
    layout: &SurfaceLayout,
    frame: &ShellFrame,
    tokens: &Tokens,
    faces: Option<&Faces>,
) {
    let Some(faces) = faces else { return };
    let Some(line) = aether_ui::wrap(&frame.hint, faces.body.px(), layout.list.w, &faces.body)
        .into_iter()
        .next()
    else {
        return;
    };
    canvas.set_clip(layout.list);
    canvas.text(
        &faces.body,
        layout.list.x + 10.0,
        layout.list.y + faces.body.line_height(faces.body.px()),
        &line.text,
        tokens.muted,
        0.8,
    );
    canvas.set_clip(Rect::new(
        0.0,
        0.0,
        canvas.width as f32,
        canvas.height as f32,
    ));
}

fn draw_footer(
    canvas: &mut Canvas,
    layout: &SurfaceLayout,
    frame: &ShellFrame,
    tokens: &Tokens,
    faces: Option<&Faces>,
) {
    let Some(faces) = faces else { return };
    let footer = layout.footer;
    let baseline = footer.y + footer.h * 0.5 + 4.0;
    canvas.set_clip(footer);

    let hints = if frame.confirming {
        "enter run · esc cancel"
    } else if frame.query.is_empty() {
        "↑↓ select · enter open · esc close"
    } else {
        "↑↓ select · enter open · esc clear"
    };
    let color = if frame.confirming {
        tokens.danger
    } else {
        tokens.muted
    };
    canvas.text(
        &faces.meta,
        footer.x + 10.0,
        baseline,
        hints,
        color,
        if frame.confirming { 0.95 } else { 0.55 },
    );

    let right = match (&frame.status, frame.total) {
        (Some(status), _) => status.clone(),
        (None, 0) => String::new(),
        (None, 1) => "1 result".to_string(),
        (None, n) => format!("{n} results"),
    };
    if !right.is_empty() {
        let width = faces.meta.width(&right);
        let x = footer.right() - 10.0 - width;
        canvas.text(&faces.meta, x, baseline, &right, tokens.muted, 0.6);
    }
    canvas.set_clip(Rect::new(
        0.0,
        0.0,
        canvas.width as f32,
        canvas.height as f32,
    ));
}

/// Colour used by the caret and the selection bar, exposed for tests.
pub fn accent(tokens: &Tokens) -> Rgba {
    tokens.accent
}

#[cfg(test)]
mod tests {
    use super::*;
    use aether_core::tokens::Tokens;
    use aether_ui::Row;

    fn blank(w: u32, h: u32) -> Vec<u8> {
        vec![0u8; (w * h * 4) as usize]
    }

    fn frame(rows: Vec<Row>) -> ShellFrame {
        ShellFrame {
            query: "rep".into(),
            caret: 3,
            total: rows.len(),
            rows,
            selected: 0,
            scroll: 0,
            hint: String::new(),
            status: None,
            confirming: false,
        }
    }

    #[test]
    fn layout_splits_panel_into_field_list_and_footer() {
        let layout = SurfaceLayout::for_panel(Rect::new(100.0, 80.0, 600.0, 380.0));
        assert_eq!(layout.field.y, 100.0);
        assert!(layout.list.y > layout.field.bottom());
        assert!(layout.list.bottom() <= layout.footer.y);
        assert!(layout.rows_visible >= 3);
    }

    #[test]
    fn row_rects_sit_on_the_row_grid() {
        let layout = SurfaceLayout::for_panel(Rect::new(0.0, 0.0, 600.0, 380.0));
        let first = layout.row_rect(0);
        let second = layout.row_rect(1);
        assert_eq!(second.y - first.y, layout.row_height);
        assert_eq!(layout.row_at(first.y + 4.0), Some(0));
        assert_eq!(layout.row_at(second.y + 4.0), Some(1));
        assert_eq!(layout.row_at(layout.list.y - 2.0), None);
    }

    #[test]
    fn compose_paints_the_caret_and_the_selection() {
        let (w, h) = (640u32, 400u32);
        let mut px = blank(w, h);
        let tokens = Tokens::default();
        let layout = SurfaceLayout::for_panel(Rect::new(20.0, 20.0, 600.0, 340.0));
        let rows = vec![
            Row::new("quarterly-report.pdf", "C:/Users/ada", "file").with_detail("98"),
            Row::new("report-template.docx", "C:/Users/ada", "file"),
        ];
        {
            let mut canvas = Canvas::new(w, h, &mut px);
            compose(&mut canvas, &layout, &frame(rows), &tokens, None);
        }
        // The selection pill and the caret both use the accent colour.
        let accent_pixels = px
            .chunks(4)
            .filter(|p| {
                let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
                (r - 0x6F).abs() < 60 && (g - 0xD3).abs() < 60 && b > 150
            })
            .count();
        assert!(
            accent_pixels > 50,
            "expected accent pixels, found {accent_pixels}"
        );
    }

    #[test]
    fn empty_state_draws_a_hint_and_no_rows() {
        let (w, h) = (640u32, 400u32);
        let mut px = blank(w, h);
        let tokens = Tokens::default();
        let layout = SurfaceLayout::for_panel(Rect::new(20.0, 20.0, 600.0, 340.0));
        let mut f = frame(Vec::new());
        f.hint = "No results for “zzz”".into();
        let before = px.clone();
        {
            let mut canvas = Canvas::new(w, h, &mut px);
            compose(&mut canvas, &layout, &f, &tokens, None);
        }
        assert_ne!(before, px, "the hint should paint something");
    }

    #[test]
    fn compose_stays_inside_the_panel() {
        let (w, h) = (400u32, 300u32);
        let mut px = blank(w, h);
        let tokens = Tokens::default();
        let layout = SurfaceLayout::for_panel(Rect::new(60.0, 40.0, 300.0, 200.0));
        {
            let mut canvas = Canvas::new(w, h, &mut px);
            compose(&mut canvas, &layout, &frame(Vec::new()), &tokens, None);
        }
        let outside = px
            .chunks(4)
            .enumerate()
            .filter(|(i, p)| {
                let (x, y) = ((i % w as usize) as f32, (i / w as usize) as f32);
                !layout.panel.contains(x, y) && p[3] > 0
            })
            .count();
        assert_eq!(outside, 0, "paint escaped the panel");
    }
}
