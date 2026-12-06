//! One editable line: the launcher's query field.
//!
//! The buffer is a `Vec<char>` so indices are character indices throughout; no
//! UTF-8 boundary can be split by a caret move. Selection is an anchor plus a
//! moving caret, which is exactly what Shift+arrow needs.

/// Text buffer with a caret and a selection anchor.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TextField {
    chars: Vec<char>,
    caret: usize,
    anchor: usize,
}

impl TextField {
    pub fn new() -> TextField {
        TextField::default()
    }

    pub fn with_text(text: &str) -> TextField {
        let chars: Vec<char> = text.chars().collect();
        let caret = chars.len();
        TextField {
            chars,
            caret,
            anchor: caret,
        }
    }

    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    pub fn len(&self) -> usize {
        self.chars.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    /// Sorted selection range, or `None` when the caret is collapsed.
    pub fn selection(&self) -> Option<(usize, usize)> {
        if self.anchor == self.caret {
            None
        } else if self.anchor < self.caret {
            Some((self.anchor, self.caret))
        } else {
            Some((self.caret, self.anchor))
        }
    }

    pub fn selected_text(&self) -> Option<String> {
        self.selection()
            .map(|(a, b)| self.chars[a..b].iter().collect())
    }

    pub fn set_text(&mut self, text: &str) {
        self.chars = text.chars().collect();
        self.caret = self.chars.len();
        self.anchor = self.caret;
    }

    pub fn clear(&mut self) {
        self.chars.clear();
        self.caret = 0;
        self.anchor = 0;
    }

    pub fn set_caret(&mut self, caret: usize) {
        self.caret = caret.min(self.chars.len());
        self.anchor = self.caret;
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.chars.len();
    }

    /// Replaces the selection with `text` and leaves the caret after it.
    pub fn insert(&mut self, text: &str) {
        self.delete_selection();
        let insert_at = self.caret;
        self.chars.splice(
            insert_at..insert_at,
            text.chars().filter(|c| !c.is_control()),
        );
        self.caret = insert_at + text.chars().filter(|c| !c.is_control()).count();
        self.anchor = self.caret;
    }

    /// Removes the selection, or the character before the caret.
    pub fn backspace(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        if self.caret == 0 {
            return false;
        }
        self.chars.remove(self.caret - 1);
        self.caret -= 1;
        self.anchor = self.caret;
        true
    }

    /// Removes the selection, or the character after the caret.
    pub fn delete_forward(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        if self.caret >= self.chars.len() {
            return false;
        }
        self.chars.remove(self.caret);
        true
    }

    /// Ctrl+Backspace: removes the word (and any spaces) before the caret.
    pub fn delete_word_backward(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        if self.caret == 0 {
            return false;
        }
        let start = self.word_start(self.caret);
        self.chars.drain(start..self.caret);
        self.caret = start;
        self.anchor = start;
        true
    }

    pub fn move_left(&mut self, extend: bool) {
        if !extend {
            if let Some((start, _)) = self.selection() {
                self.collapse_to(start);
                return;
            }
        }
        self.caret = self.caret.saturating_sub(1);
        if !extend {
            self.anchor = self.caret;
        }
    }

    pub fn move_right(&mut self, extend: bool) {
        if !extend {
            if let Some((_, end)) = self.selection() {
                self.collapse_to(end);
                return;
            }
        }
        self.caret = (self.caret + 1).min(self.chars.len());
        if !extend {
            self.anchor = self.caret;
        }
    }

    pub fn move_word_left(&mut self, extend: bool) {
        if !extend {
            if let Some((start, _)) = self.selection() {
                self.collapse_to(start);
                return;
            }
        }
        self.caret = self.word_start(self.caret);
        if !extend {
            self.anchor = self.caret;
        }
    }

    pub fn move_word_right(&mut self, extend: bool) {
        if !extend {
            if let Some((_, end)) = self.selection() {
                self.collapse_to(end);
                return;
            }
        }
        self.caret = self.word_end(self.caret);
        if !extend {
            self.anchor = self.caret;
        }
    }

    pub fn home(&mut self, extend: bool) {
        self.caret = 0;
        if !extend {
            self.anchor = 0;
        }
    }

    pub fn end(&mut self, extend: bool) {
        self.caret = self.chars.len();
        if !extend {
            self.anchor = self.caret;
        }
    }

    fn collapse_to(&mut self, at: usize) {
        self.caret = at;
        self.anchor = at;
    }

    fn delete_selection(&mut self) -> bool {
        match self.selection() {
            Some((start, end)) => {
                self.chars.drain(start..end);
                self.caret = start;
                self.anchor = start;
                true
            }
            None => false,
        }
    }

    fn word_start(&self, from: usize) -> usize {
        let mut i = from;
        while i > 0 && self.chars[i - 1].is_whitespace() {
            i -= 1;
        }
        while i > 0 && !self.chars[i - 1].is_whitespace() {
            i -= 1;
        }
        i
    }

    fn word_end(&self, from: usize) -> usize {
        let mut i = from;
        while i < self.chars.len() && self.chars[i].is_whitespace() {
            i += 1;
        }
        while i < self.chars.len() && !self.chars[i].is_whitespace() {
            i += 1;
        }
        i
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_appends_at_the_caret() {
        let mut f = TextField::new();
        f.insert("rep");
        f.insert("ort");
        assert_eq!(f.text(), "report");
        assert_eq!(f.caret(), 6);
    }

    #[test]
    fn backspace_removes_one_character_not_one_byte() {
        let mut f = TextField::with_text("café");
        assert!(f.backspace());
        assert_eq!(f.text(), "caf");
        assert_eq!(f.caret(), 3);
    }

    #[test]
    fn selection_is_replaced_by_typing() {
        let mut f = TextField::with_text("quarterly report");
        f.select_all();
        f.insert("budget");
        assert_eq!(f.text(), "budget");
        assert_eq!(f.selection(), None);
    }

    #[test]
    fn shift_arrows_extend_the_selection() {
        let mut f = TextField::with_text("hello");
        f.move_left(false);
        f.move_left(true);
        f.move_left(true);
        assert_eq!(f.selection(), Some((2, 4)));
        assert_eq!(f.selected_text().as_deref(), Some("ll"));
    }

    #[test]
    fn left_arrow_collapses_a_selection_to_its_start() {
        let mut f = TextField::with_text("hello world");
        f.select_all();
        f.move_left(false);
        assert_eq!(f.caret(), 0);
        assert_eq!(f.selection(), None);
    }

    #[test]
    fn word_motion_stops_at_boundaries() {
        let mut f = TextField::with_text("copy  quarterly report");
        f.home(false);
        f.move_word_right(false);
        assert_eq!(f.caret(), 4);
        f.move_word_right(false);
        assert_eq!(f.caret(), 15);
        f.move_word_left(false);
        assert_eq!(f.caret(), 6);
    }

    #[test]
    fn ctrl_backspace_removes_the_previous_word() {
        let mut f = TextField::with_text("open report.pdf");
        assert!(f.delete_word_backward());
        assert_eq!(f.text(), "open ");
        assert!(f.delete_word_backward());
        assert_eq!(f.text(), "");
        assert!(!f.delete_word_backward());
    }

    #[test]
    fn delete_forward_at_end_is_a_no_op() {
        let mut f = TextField::with_text("abc");
        assert!(!f.delete_forward());
        f.set_caret(1);
        assert!(f.delete_forward());
        assert_eq!(f.text(), "ac");
    }

    #[test]
    fn control_characters_are_not_inserted() {
        let mut f = TextField::new();
        f.insert("a\nb\tc");
        assert_eq!(f.text(), "abc");
    }

    #[test]
    fn emoji_survives_editing() {
        let mut f = TextField::with_text("a🦀b");
        f.set_caret(2);
        assert!(f.backspace());
        assert_eq!(f.text(), "ab");
    }
}
