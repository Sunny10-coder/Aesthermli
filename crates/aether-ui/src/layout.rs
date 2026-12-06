//! The native text layout pass.
//!
//! Layout is measured through [`Measure`], which the renderer backs with a real
//! font and the tests back with a fixed advance. That keeps line breaking, caret
//! placement and clipping testable without a GPU or a Windows host.
//!
//! One pass, in order: measure each character, greedily break words that do not
//! fit, clip the last line with an ellipsis, then place the caret in the visible
//! window (scrolling the query field when the caret would leave it).

/// Font metrics the layout needs. One text face, one size per call.
pub trait Measure {
    /// Advance width of one character at `px`, in logical pixels.
    fn advance(&self, ch: char, px: f32) -> f32;

    /// Baseline-to-baseline distance at `px`.
    fn line_height(&self, px: f32) -> f32;

    /// Width of a run, in logical pixels.
    fn text_width(&self, text: &str, px: f32) -> f32 {
        text.chars().map(|c| self.advance(c, px)).sum()
    }
}

/// Deterministic metrics for tests and for the CPU reference renderer.
#[derive(Debug, Clone, Copy)]
pub struct Monospace {
    pub ratio: f32,
}

impl Monospace {
    pub fn new(ratio: f32) -> Monospace {
        Monospace { ratio }
    }
}

impl Default for Monospace {
    fn default() -> Self {
        Monospace { ratio: 0.6 }
    }
}

impl Measure for Monospace {
    fn advance(&self, ch: char, px: f32) -> f32 {
        // Wide characters take two cells, the way a terminal font would.
        let wide = matches!(ch, '…' | '中' | '日' | '🦀');
        px * self.ratio * if wide { 2.0 } else { 1.0 }
    }

    fn line_height(&self, px: f32) -> f32 {
        px * 1.3
    }
}

pub const ELLIPSIS: char = '…';

/// One laid-out line of text.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub text: String,
    pub width: f32,
    /// True when the line was cut and the visible text ends (or starts) with an ellipsis.
    pub truncated: bool,
}

impl Line {
    fn plain(text: String, width: f32) -> Line {
        Line {
            text,
            width,
            truncated: false,
        }
    }
}

/// Caret position in the laid-out output: which line, and the x offset in it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Caret {
    pub line: usize,
    pub x: f32,
}

/// Result of laying out a text run.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLayout {
    pub lines: Vec<Line>,
    pub caret: Option<Caret>,
}

/// Greedy word wrap. Words longer than the line are broken between characters.
pub fn wrap(text: &str, px: f32, max_width: f32, measure: &dyn Measure) -> Vec<Line> {
    let max_width = max_width.max(px);
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut current_width = 0.0;
    let mut pending_space = false;

    for word in text.split_whitespace() {
        let space = if current.is_empty() {
            0.0
        } else {
            measure.advance(' ', px)
        };
        let word_width = measure.text_width(word, px);

        if !current.is_empty() && current_width + space + word_width > max_width {
            lines.push(Line::plain(std::mem::take(&mut current), current_width));
            current_width = 0.0;
            pending_space = false;
        }
        if !current.is_empty() && (pending_space || current_width > 0.0) {
            current.push(' ');
            current_width += measure.advance(' ', px);
        }
        pending_space = false;

        if word_width > max_width {
            // Break the word itself.
            for ch in word.chars() {
                let w = measure.advance(ch, px);
                if current_width + w > max_width && !current.is_empty() {
                    lines.push(Line::plain(std::mem::take(&mut current), current_width));
                    current_width = 0.0;
                }
                current.push(ch);
                current_width += w;
            }
            pending_space = true;
        } else {
            current.push_str(word);
            current_width += word_width;
        }
    }

    if !current.is_empty() || lines.is_empty() {
        lines.push(Line::plain(current, current_width));
    }
    lines
}

/// Clips one line to `max_width`, ending with an ellipsis when it does not fit.
pub fn truncate(text: &str, px: f32, max_width: f32, measure: &dyn Measure) -> Line {
    let full = measure.text_width(text, px);
    if full <= max_width {
        return Line::plain(text.to_string(), full);
    }
    let ellipsis = measure.advance(ELLIPSIS, px);
    if ellipsis > max_width {
        return Line {
            text: String::new(),
            width: 0.0,
            truncated: true,
        };
    }
    let mut kept = String::new();
    let mut width = 0.0;
    for ch in text.chars() {
        let w = measure.advance(ch, px);
        if width + w + ellipsis > max_width {
            break;
        }
        kept.push(ch);
        width += w;
    }
    kept.push(ELLIPSIS);
    Line {
        text: kept,
        width: width + ellipsis,
        truncated: true,
    }
}

/// Lays out the query field: one line, scrolled so the caret stays visible.
///
/// When the head is scrolled off, the visible text starts with an ellipsis so the
/// user can tell there is more to the left. The returned caret is in view space.
pub fn query_layout(
    chars: &[char],
    caret: usize,
    px: f32,
    max_width: f32,
    measure: &dyn Measure,
) -> TextLayout {
    let max_width = max_width.max(px);
    let caret = caret.min(chars.len());
    let full: String = chars.iter().collect();
    let full_width = measure.text_width(&full, px);
    let prefix =
        |n: usize| -> f32 { measure.text_width(&chars[..n].iter().collect::<String>(), px) };
    let caret_x = prefix(caret);

    if full_width <= max_width {
        return TextLayout {
            lines: vec![Line::plain(full, full_width)],
            caret: Some(Caret {
                line: 0,
                x: caret_x,
            }),
        };
    }

    // Scroll just enough that the caret sits inside the field.
    let ellipsis = measure.advance(ELLIPSIS, px);
    let mut scroll = (caret_x + ellipsis - max_width).max(0.0);

    // First visible character: the first whose right edge is past the scroll point.
    let mut first = 0;
    let mut acc = 0.0;
    while first < chars.len() && acc + measure.advance(chars[first], px) <= scroll {
        acc += measure.advance(chars[first], px);
        first += 1;
    }
    if first == 0 {
        scroll = 0.0;
    }

    let lead = if first > 0 { ellipsis } else { 0.0 };
    let mut visible = String::new();
    if first > 0 {
        visible.push(ELLIPSIS);
    }
    let mut width = lead;
    let mut last = first;
    while last < chars.len() {
        let w = measure.advance(chars[last], px);
        if width + w > max_width {
            break;
        }
        visible.push(chars[last]);
        width += w;
        last += 1;
    }

    TextLayout {
        lines: vec![Line {
            text: visible,
            width,
            truncated: last < chars.len(),
        }],
        caret: Some(Caret {
            line: 0,
            x: (caret_x - scroll + lead).clamp(0.0, max_width),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m() -> Monospace {
        // 10 px per character at 20 px: easy arithmetic in the assertions.
        Monospace::new(0.5)
    }

    fn chars(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    #[test]
    fn short_text_is_one_untruncated_line() {
        let line = truncate("report", 20.0, 200.0, &m());
        assert_eq!(line.text, "report");
        assert_eq!(line.width, 60.0);
        assert!(!line.truncated);
    }

    #[test]
    fn long_text_is_clipped_with_an_ellipsis() {
        let line = truncate("quarterly-report-2026.pdf", 20.0, 100.0, &m());
        assert!(line.truncated);
        assert!(line.text.ends_with('…'));
        assert!(line.width <= 100.0);
        // Eight 10 px characters plus the 20 px ellipsis fill the box exactly.
        assert_eq!(line.text, "quarterl…");
        assert_eq!(line.width, 100.0);
    }

    #[test]
    fn wrapping_breaks_on_words() {
        let lines = wrap("open the quarterly report now", 20.0, 100.0, &m());
        assert!(lines.len() >= 3);
        for line in &lines {
            assert!(line.width <= 100.0, "{line:?} exceeded the line box");
        }
        assert_eq!(lines[0].text, "open the");
    }

    #[test]
    fn wrapping_breaks_a_word_that_cannot_fit() {
        let lines = wrap("supercalifragilistic", 20.0, 50.0, &m());
        assert!(lines.len() > 1);
        for line in &lines {
            assert!(line.width <= 50.0);
        }
        let joined: String = lines.iter().map(|l| l.text.clone()).collect();
        assert_eq!(joined, "supercalifragilistic");
    }

    #[test]
    fn empty_text_still_yields_one_line() {
        let lines = wrap("", 20.0, 100.0, &m());
        assert_eq!(lines.len(), 1);
        assert!(lines[0].text.is_empty());
    }

    #[test]
    fn caret_sits_after_the_characters_before_it() {
        let layout = query_layout(&chars("abc"), 2, 20.0, 200.0, &m());
        assert_eq!(layout.caret, Some(Caret { line: 0, x: 20.0 }));
    }

    #[test]
    fn query_scrolls_so_the_caret_stays_visible() {
        let text = chars("0123456789012345678901234567890");
        let layout = query_layout(&text, 31, 20.0, 100.0, &m());
        let caret = layout.caret.unwrap();
        assert!(caret.x <= 100.0, "caret {} left the field", caret.x);
        assert!(caret.x >= 0.0);
        assert!(layout.lines[0].text.starts_with('…'));
        assert!(layout.lines[0].width <= 100.0);
        // The character under the caret is the last one typed.
        assert!(layout.lines[0].text.ends_with('0'));
    }

    #[test]
    fn query_never_drops_the_caret_character() {
        let text = chars("reprot");
        let layout = query_layout(&text, 6, 20.0, 200.0, &m());
        assert_eq!(layout.lines[0].text, "reprot");
        assert_eq!(layout.caret.unwrap().x, 60.0);
    }
}
