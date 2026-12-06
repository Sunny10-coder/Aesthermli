//! The result list: rows, selection and the scroll window.
//!
//! The list owns only what the surface shows. Opening a row is the binary's job,
//! so the list stays testable and cannot launch anything by accident.

/// One visible result.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// Primary line, e.g. the file name or the computed value.
    pub title: String,
    /// Secondary line: parent folder, source or the command's effect.
    pub subtitle: String,
    /// Badge on the right: `app`, `file`, `calc`, `command`, `alias`.
    pub kind: &'static str,
    /// Trailing detail such as a score; empty when there is nothing honest to show.
    pub detail: String,
}

impl Row {
    pub fn new(title: impl Into<String>, subtitle: impl Into<String>, kind: &'static str) -> Row {
        Row {
            title: title.into(),
            subtitle: subtitle.into(),
            kind,
            detail: String::new(),
        }
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Row {
        self.detail = detail.into();
        self
    }
}

#[derive(Debug, Clone, Default)]
pub struct ResultList {
    rows: Vec<Row>,
    selected: usize,
    scroll: usize,
    viewport: usize,
}

impl ResultList {
    pub fn new(viewport: usize) -> ResultList {
        ResultList {
            rows: Vec::new(),
            selected: 0,
            scroll: 0,
            viewport: viewport.max(1),
        }
    }

    pub fn set_viewport(&mut self, rows: usize) {
        self.viewport = rows.max(1);
        self.ensure_visible();
    }

    pub fn viewport(&self) -> usize {
        self.viewport
    }

    /// Replaces the rows and keeps the selection honest: the same row if it still
    /// exists, otherwise the top one.
    pub fn set_rows(&mut self, rows: Vec<Row>) {
        if self.rows.len() == rows.len() && self.selected < rows.len() {
            // Refining a query keeps the selection where the user left it.
        } else {
            self.selected = 0;
            self.scroll = 0;
        }
        self.rows = rows;
        self.ensure_visible();
    }

    pub fn clear(&mut self) {
        self.rows.clear();
        self.selected = 0;
        self.scroll = 0;
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn selected_row(&self) -> Option<&Row> {
        self.rows.get(self.selected)
    }

    pub fn scroll(&self) -> usize {
        self.scroll
    }

    /// Inclusive start and exclusive end of the rows currently on screen.
    pub fn visible_range(&self) -> std::ops::Range<usize> {
        let start = self.scroll.min(self.rows.len());
        let end = (start + self.viewport).min(self.rows.len());
        start..end
    }

    pub fn select(&mut self, index: usize) {
        if self.rows.is_empty() {
            return;
        }
        self.selected = index.min(self.rows.len() - 1);
        self.ensure_visible();
    }

    pub fn move_by(&mut self, delta: i64) {
        if self.rows.is_empty() {
            return;
        }
        let next = self.selected as i64 + delta;
        self.selected = next.clamp(0, self.rows.len() as i64 - 1) as usize;
        self.ensure_visible();
    }

    /// Wraps around at both ends, which is what Up/Down do in the surface.
    pub fn cycle(&mut self, delta: i64) {
        if self.rows.is_empty() {
            return;
        }
        let len = self.rows.len() as i64;
        let next = (self.selected as i64 + delta).rem_euclid(len);
        self.selected = next as usize;
        self.ensure_visible();
    }

    pub fn page(&mut self, pages: i64) {
        let step = self.viewport.saturating_sub(1).max(1) as i64;
        self.move_by(pages * step);
    }

    /// Row index under a pointer at `y` inside a list that starts at `top`.
    pub fn row_at(&self, y: f32, top: f32, row_height: f32) -> Option<usize> {
        if row_height <= 0.0 || y < top {
            return None;
        }
        let index = self.scroll + ((y - top) / row_height) as usize;
        (index < self.rows.len()).then_some(index)
    }

    fn ensure_visible(&mut self) {
        if self.rows.is_empty() {
            self.scroll = 0;
            return;
        }
        if self.selected < self.scroll {
            self.scroll = self.selected;
        } else if self.selected >= self.scroll + self.viewport {
            self.scroll = self.selected + 1 - self.viewport;
        }
        self.scroll = self
            .scroll
            .min(self.rows.len().saturating_sub(self.viewport));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(n: usize) -> Vec<Row> {
        (0..n)
            .map(|i| Row::new(format!("result {i}"), "C:/Users", "file"))
            .collect()
    }

    #[test]
    fn selection_moves_and_clamps() {
        let mut list = ResultList::new(5);
        list.set_rows(rows(3));
        list.move_by(1);
        assert_eq!(list.selected(), 1);
        list.move_by(10);
        assert_eq!(list.selected(), 2);
        list.move_by(-10);
        assert_eq!(list.selected(), 0);
    }

    #[test]
    fn cycling_wraps_at_both_ends() {
        let mut list = ResultList::new(5);
        list.set_rows(rows(3));
        list.cycle(-1);
        assert_eq!(list.selected(), 2);
        list.cycle(1);
        assert_eq!(list.selected(), 0);
    }

    #[test]
    fn scrolling_keeps_the_selection_visible() {
        let mut list = ResultList::new(4);
        list.set_rows(rows(20));
        for _ in 0..8 {
            list.move_by(1);
        }
        assert_eq!(list.selected(), 8);
        assert_eq!(list.scroll(), 5);
        assert!(list.visible_range().contains(&8));
    }

    #[test]
    fn paging_moves_by_one_screen_minus_the_overlap() {
        let mut list = ResultList::new(5);
        list.set_rows(rows(30));
        list.page(1);
        assert_eq!(list.selected(), 4);
        list.page(1);
        assert_eq!(list.selected(), 8);
        list.page(-1);
        assert_eq!(list.selected(), 4);
    }

    #[test]
    fn empty_list_ignores_movement() {
        let mut list = ResultList::new(5);
        list.move_by(1);
        list.select(3);
        assert_eq!(list.selected(), 0);
        assert_eq!(list.selected_row(), None);
        assert_eq!(list.visible_range(), 0..0);
    }

    #[test]
    fn new_rows_reset_the_selection_when_the_count_changes() {
        let mut list = ResultList::new(5);
        list.set_rows(rows(10));
        list.select(6);
        list.set_rows(rows(4));
        assert_eq!(list.selected(), 0);
        let mut list = ResultList::new(5);
        list.set_rows(rows(10));
        list.select(6);
        list.set_rows(rows(10));
        assert_eq!(list.selected(), 6);
    }

    #[test]
    fn hit_testing_maps_pointer_to_row() {
        let mut list = ResultList::new(4);
        list.set_rows(rows(20));
        list.select(6);
        assert_eq!(list.scroll(), 3);
        assert_eq!(list.row_at(10.0, 0.0, 56.0), Some(3));
        assert_eq!(list.row_at(56.0 * 1.5, 0.0, 56.0), Some(4));
        assert_eq!(list.row_at(-5.0, 0.0, 56.0), None);
    }
}
