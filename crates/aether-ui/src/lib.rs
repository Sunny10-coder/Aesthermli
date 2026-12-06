//! The AETHER surface model: what the window shows and what a key does to it.
//!
//! Everything here is pure and host-free, so the interactive shell, the snapshot
//! renderer and the tests drive exactly the same code. The window only translates
//! `winit` events into [`Key`] and paints the [`Shell`] state.

pub mod layout;
pub mod list;
pub mod shell;
pub mod text;

pub use layout::{query_layout, truncate, wrap, Caret, Line, Measure, TextLayout};
pub use list::{ResultList, Row};
pub use shell::{Effect, Key, Shell, ShellFrame};
pub use text::TextField;
