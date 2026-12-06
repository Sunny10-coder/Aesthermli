//! The shell state machine: query in, effects out.
//!
//! The window forwards keys and text here; this type decides what the surface
//! shows and returns one [`Effect`] the binary must carry out. No effect touches
//! the desktop on its own, so the whole interaction is testable headless.

use crate::list::{ResultList, Row};
use crate::text::TextField;
use aether_indexer::Hit;
use aether_launcher::{Action, Outcome, Response, SystemCommand};

/// Keys the surface understands. Modifier chords are resolved by the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Backspace,
    DeleteWord,
    Delete,
    Left,
    Right,
    WordLeft,
    WordRight,
    Home,
    End,
    Up,
    Down,
    PageUp,
    PageDown,
    Enter,
    Escape,
}

/// What the window must do after a key or a click.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Nothing changed; no repaint needed.
    None,
    /// Repaint only (selection or caret moved).
    Redraw,
    /// The query changed: run `respond` and call [`Shell::apply`].
    Query(String),
    /// Open the row at this index (from [`Shell::hits`] when the outcome is a search).
    Activate(usize),
    /// Put this text on the clipboard.
    Copy(String),
    /// Run a confirmed system command.
    RunCommand(SystemCommand),
    /// Hide the surface.
    Dismiss,
}

/// Everything the renderer needs for one paint. No geometry: the renderer owns
/// the pixel grid, the model owns the words.
#[derive(Debug, Clone, PartialEq)]
pub struct ShellFrame {
    pub query: String,
    pub caret: usize,
    pub rows: Vec<Row>,
    pub selected: usize,
    pub scroll: usize,
    pub total: usize,
    /// Shown in the result area when there is nothing to list.
    pub hint: String,
    /// Right-aligned state line under the field, e.g. "Press Enter again to run".
    pub status: Option<String>,
    pub confirming: bool,
}

/// Interaction state of the summoned surface.
#[derive(Debug, Clone)]
pub struct Shell {
    field: TextField,
    list: ResultList,
    outcome: Option<Outcome>,
    hits: Vec<Hit>,
    actions: Vec<Action>,
    pending: Option<SystemCommand>,
    status: Option<String>,
    hint: String,
}

impl Default for Shell {
    fn default() -> Self {
        Shell::new(7)
    }
}

impl Shell {
    pub fn new(visible_rows: usize) -> Shell {
        Shell {
            field: TextField::new(),
            list: ResultList::new(visible_rows),
            outcome: None,
            hits: Vec::new(),
            actions: Vec::new(),
            pending: None,
            status: None,
            hint: empty_hint(),
        }
    }

    pub fn query(&self) -> String {
        self.field.text()
    }

    /// Sets the query text without running it — used when the snapshot renderer
    /// paints a state the caller has already resolved.
    pub fn set_query(&mut self, text: &str) {
        self.field.set_text(text);
    }

    pub fn field(&self) -> &TextField {
        &self.field
    }

    pub fn list(&self) -> &ResultList {
        &self.list
    }

    pub fn outcome(&self) -> Option<&Outcome> {
        self.outcome.as_ref()
    }

    /// Search hits behind the rows, in row order.
    pub fn hits(&self) -> &[Hit] {
        &self.hits
    }

    pub fn actions(&self) -> &[Action] {
        &self.actions
    }

    pub fn confirming(&self) -> bool {
        self.pending.is_some()
    }

    pub fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }

    pub fn set_viewport(&mut self, rows: usize) {
        self.list.set_viewport(rows);
    }

    /// Clears everything for a fresh summon.
    pub fn reset(&mut self) {
        self.field.clear();
        self.list.clear();
        self.outcome = None;
        self.hits.clear();
        self.actions.clear();
        self.pending = None;
        self.status = None;
        self.hint = empty_hint();
    }

    /// Takes the parsed response and turns it into rows and a hint.
    pub fn apply(&mut self, response: &Response) {
        self.outcome = Some(response.outcome.clone());
        self.actions = response.actions.clone();
        self.pending = None;

        let mut rows = Vec::new();
        let mut hits = Vec::new();
        self.hint = match &response.outcome {
            Outcome::Empty => empty_hint(),
            Outcome::Math {
                expression,
                display,
            } => {
                rows.push(Row::new(
                    display.clone(),
                    format!("{expression} · Enter copies"),
                    "calc",
                ));
                String::new()
            }
            Outcome::Convert { input, display } => {
                rows.push(Row::new(
                    display.clone(),
                    format!("{input} · Enter copies"),
                    "calc",
                ));
                String::new()
            }
            Outcome::Command { command, .. } => {
                rows.push(Row::new(
                    command.title(),
                    if command.destructive() {
                        "system command · Enter again to confirm"
                    } else {
                        "system command · Enter runs it"
                    },
                    "command",
                ));
                String::new()
            }
            Outcome::Alias { alias, target } => {
                rows.push(Row::new(target.clone(), format!("alias {alias}"), "alias"));
                String::new()
            }
            Outcome::Invalid { message } => message.clone(),
            Outcome::Search { hits: found } => {
                for hit in found {
                    rows.push(Row::new(
                        hit.title.clone(),
                        hit.subtitle.clone(),
                        hit.kind.as_str(),
                    ));
                }
                hits = found.clone();
                if found.is_empty() {
                    format!("No results for “{}”", self.field.text())
                } else {
                    String::new()
                }
            }
        };
        self.hits = hits;
        self.list.set_rows(rows);
    }

    /// A printable run from the platform (also what IME composition commits).
    pub fn handle_text(&mut self, text: &str) -> Effect {
        if text.chars().all(|c| c.is_control()) || text.is_empty() {
            return Effect::None;
        }
        self.pending = None;
        self.status = None;
        self.field.insert(text);
        Effect::Query(self.field.text())
    }

    pub fn handle_key(&mut self, key: Key) -> Effect {
        match key {
            Key::Escape => self.escape(),
            Key::Enter => self.enter(),
            Key::Up => {
                self.list.cycle(-1);
                Effect::Redraw
            }
            Key::Down => {
                self.list.cycle(1);
                Effect::Redraw
            }
            Key::PageUp => {
                self.list.page(-1);
                Effect::Redraw
            }
            Key::PageDown => {
                self.list.page(1);
                Effect::Redraw
            }
            Key::Backspace => self.edit(|f| f.backspace()),
            Key::DeleteWord => self.edit(|f| f.delete_word_backward()),
            Key::Delete => self.edit(|f| f.delete_forward()),
            Key::Left => self.move_caret(|f| f.move_left(false)),
            Key::Right => self.move_caret(|f| f.move_right(false)),
            Key::WordLeft => self.move_caret(|f| f.move_word_left(false)),
            Key::WordRight => self.move_caret(|f| f.move_word_right(false)),
            Key::Home => self.move_caret(|f| f.home(false)),
            Key::End => self.move_caret(|f| f.end(false)),
        }
    }

    /// Pointer hover over the result area. Returns true when the selection moved.
    pub fn hover(&mut self, y: f32, list_top: f32, row_height: f32) -> bool {
        match self.list.row_at(y, list_top, row_height) {
            Some(index) if index != self.list.selected() => {
                self.list.select(index);
                true
            }
            _ => false,
        }
    }

    /// Click on the result area: select the row under the pointer and open it.
    pub fn click(&mut self, y: f32, list_top: f32, row_height: f32) -> Effect {
        match self.list.row_at(y, list_top, row_height) {
            Some(index) => {
                self.list.select(index);
                self.enter()
            }
            None => Effect::None,
        }
    }

    pub fn set_status(&mut self, text: impl Into<String>) {
        self.status = Some(text.into());
    }

    pub fn clear_status(&mut self) {
        self.status = None;
    }

    pub fn frame(&self) -> ShellFrame {
        ShellFrame {
            query: self.field.text(),
            caret: self.field.caret(),
            rows: self.list.rows().to_vec(),
            selected: self.list.selected(),
            scroll: self.list.scroll(),
            total: self.list.len(),
            hint: self.hint.clone(),
            status: self.status.clone(),
            confirming: self.pending.is_some(),
        }
    }

    fn escape(&mut self) -> Effect {
        if self.pending.take().is_some() {
            self.status = Some("cancelled".into());
            return Effect::Redraw;
        }
        if self.field.is_empty() {
            return Effect::Dismiss;
        }
        self.field.clear();
        self.list.clear();
        self.hits.clear();
        self.actions.clear();
        self.outcome = None;
        self.status = None;
        self.hint = empty_hint();
        Effect::Query(String::new())
    }

    fn enter(&mut self) -> Effect {
        // A confirmed command is the only thing a second Enter may run.
        if let Some(command) = self.pending.take() {
            return Effect::RunCommand(command);
        }
        match self.outcome.clone() {
            Some(Outcome::Command {
                command,
                requires_confirmation,
            }) => {
                if requires_confirmation || command.destructive() {
                    self.pending = Some(command);
                    self.status = Some(format!("Press Enter again to run “{}”", command.title()));
                    Effect::Redraw
                } else {
                    Effect::RunCommand(command)
                }
            }
            Some(Outcome::Math { display, .. }) | Some(Outcome::Convert { display, .. }) => {
                Effect::Copy(display)
            }
            Some(Outcome::Search { hits }) if !hits.is_empty() => {
                Effect::Activate(self.list.selected())
            }
            Some(Outcome::Alias { .. }) => Effect::Activate(0),
            _ => Effect::None,
        }
    }

    fn edit(&mut self, change: impl FnOnce(&mut TextField) -> bool) -> Effect {
        self.pending = None;
        self.status = None;
        if change(&mut self.field) {
            Effect::Query(self.field.text())
        } else {
            Effect::Redraw
        }
    }

    fn move_caret(&mut self, change: impl FnOnce(&mut TextField)) -> Effect {
        change(&mut self.field);
        Effect::Redraw
    }
}

fn empty_hint() -> String {
    "Search apps and files · = maths · > system commands".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use aether_indexer::HitKind;

    fn hit(title: &str, score: f64) -> Hit {
        Hit {
            kind: HitKind::File,
            title: title.to_string(),
            subtitle: "C:/Users/ada/Documents".to_string(),
            path: format!("C:/Users/ada/Documents/{title}"),
            score,
        }
    }

    fn search_shell(titles: &[&str]) -> Shell {
        let mut shell = Shell::new(5);
        let hits: Vec<Hit> = titles
            .iter()
            .enumerate()
            .map(|(i, t)| hit(t, 100.0 - i as f64))
            .collect();
        shell.apply(&Response {
            outcome: Outcome::Search { hits },
            actions: Vec::new(),
        });
        shell
    }

    #[test]
    fn typing_returns_the_new_query() {
        let mut shell = Shell::new(5);
        assert_eq!(shell.handle_text("rep"), Effect::Query("rep".into()));
        assert_eq!(shell.handle_text("ort"), Effect::Query("report".into()));
        assert_eq!(shell.query(), "report");
    }

    #[test]
    fn search_response_becomes_rows_in_order() {
        let shell = search_shell(&["quarterly-report.pdf", "report-template.docx"]);
        let frame = shell.frame();
        assert_eq!(frame.rows.len(), 2);
        assert_eq!(frame.rows[0].title, "quarterly-report.pdf");
        assert_eq!(frame.rows[0].kind, "file");
        assert!(frame.rows[0].detail.is_empty());
        assert_eq!(frame.selected, 0);
        assert!(frame.hint.is_empty());
    }

    #[test]
    fn empty_search_explains_itself() {
        let mut shell = Shell::new(5);
        shell.field.set_text("zzzz");
        shell.apply(&Response {
            outcome: Outcome::Search { hits: Vec::new() },
            actions: Vec::new(),
        });
        assert!(shell.frame().hint.contains("No results"));
        assert!(shell.frame().rows.is_empty());
    }

    #[test]
    fn enter_opens_the_selected_hit() {
        let mut shell = search_shell(&["a.pdf", "b.pdf", "c.pdf"]);
        shell.handle_key(Key::Down);
        assert_eq!(shell.handle_key(Key::Enter), Effect::Activate(1));
        assert_eq!(shell.hits()[1].title, "b.pdf");
    }

    #[test]
    fn selection_cycles_with_arrows_and_pages() {
        let mut shell = Shell::new(3);
        let hits: Vec<Hit> = (0..10).map(|i| hit(&format!("{i}.pdf"), 10.0)).collect();
        shell.apply(&Response {
            outcome: Outcome::Search { hits },
            actions: Vec::new(),
        });
        shell.handle_key(Key::Up);
        assert_eq!(shell.list().selected(), 9);
        shell.handle_key(Key::PageUp);
        assert!(shell.list().selected() < 9);
        shell.handle_key(Key::PageDown);
        assert_eq!(shell.list().selected(), 9);
        assert!(shell.list().scroll() > 0);
        assert!(shell.list().visible_range().contains(&9));
    }

    #[test]
    fn backspace_re_queries_and_escape_clears_then_dismisses() {
        let mut shell = Shell::new(5);
        shell.field.set_text("rep");
        assert_eq!(shell.handle_key(Key::Backspace), Effect::Query("re".into()));
        assert_eq!(shell.handle_key(Key::Escape), Effect::Query(String::new()));
        assert_eq!(shell.handle_key(Key::Escape), Effect::Dismiss);
    }

    #[test]
    fn maths_results_copy_on_enter() {
        let mut shell = Shell::new(5);
        shell.apply(&Response {
            outcome: Outcome::Math {
                expression: "2+2".into(),
                display: "4".into(),
            },
            actions: vec![Action::Copy { text: "4".into() }],
        });
        assert_eq!(shell.frame().rows[0].kind, "calc");
        assert_eq!(shell.handle_key(Key::Enter), Effect::Copy("4".into()));
    }

    #[test]
    fn destructive_commands_require_a_second_enter() {
        let mut shell = Shell::new(5);
        let command = SystemCommand::ALL
            .iter()
            .copied()
            .find(|c| c.destructive())
            .expect("a destructive command exists");
        shell.apply(&Response {
            outcome: Outcome::Command {
                command,
                requires_confirmation: true,
            },
            actions: Vec::new(),
        });
        assert_eq!(shell.handle_key(Key::Enter), Effect::Redraw);
        assert!(shell.confirming());
        assert!(shell.status().unwrap().contains("again"));
        assert_eq!(shell.handle_key(Key::Enter), Effect::RunCommand(command));
        assert!(!shell.confirming());
    }

    #[test]
    fn escape_cancels_a_pending_confirmation_instead_of_dismissing() {
        let mut shell = Shell::new(5);
        let command = SystemCommand::ALL
            .iter()
            .copied()
            .find(|c| c.destructive())
            .unwrap();
        shell.field.set_text("> shutdown");
        shell.apply(&Response {
            outcome: Outcome::Command {
                command,
                requires_confirmation: true,
            },
            actions: Vec::new(),
        });
        shell.handle_key(Key::Enter);
        assert_eq!(shell.handle_key(Key::Escape), Effect::Redraw);
        assert!(!shell.confirming());
        assert_eq!(
            shell.query(),
            "> shutdown",
            "the query stays so nothing is lost"
        );
    }

    #[test]
    fn typing_cancels_a_pending_confirmation() {
        let mut shell = Shell::new(5);
        let command = SystemCommand::ALL
            .iter()
            .copied()
            .find(|c| c.destructive())
            .unwrap();
        shell.apply(&Response {
            outcome: Outcome::Command {
                command,
                requires_confirmation: true,
            },
            actions: Vec::new(),
        });
        shell.handle_key(Key::Enter);
        assert_eq!(shell.handle_text("x"), Effect::Query("x".into()));
        assert!(!shell.confirming());
    }

    #[test]
    fn invalid_input_shows_the_message_as_the_hint() {
        let mut shell = Shell::new(5);
        shell.apply(&Response {
            outcome: Outcome::Invalid {
                message: "1 + is not a valid expression".into(),
            },
            actions: Vec::new(),
        });
        assert_eq!(shell.frame().hint, "1 + is not a valid expression");
        assert_eq!(shell.handle_key(Key::Enter), Effect::None);
    }

    #[test]
    fn hover_and_click_address_the_row_under_the_pointer() {
        let mut shell = search_shell(&["a.pdf", "b.pdf", "c.pdf"]);
        assert!(!shell.hover(10.0, 0.0, 50.0), "row 0 is already selected");
        assert!(shell.hover(60.0, 0.0, 50.0));
        assert_eq!(shell.list().selected(), 1);
        assert_eq!(shell.click(120.0, 0.0, 50.0), Effect::Activate(2));
    }

    #[test]
    fn reset_for_summon_clears_everything() {
        let mut shell = search_shell(&["a.pdf"]);
        shell.field.set_text("a");
        shell.set_status("copied");
        shell.reset();
        let frame = shell.frame();
        assert!(frame.query.is_empty());
        assert!(frame.rows.is_empty());
        assert!(frame.status.is_none());
        assert!(!frame.confirming);
        assert_eq!(frame.hint, empty_hint());
    }
}
