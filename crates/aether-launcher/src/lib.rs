//! The AETHER command surface: interpret one line, perform one action.
//!
//! `respond` is pure (store reads only); `activate` writes history and calls the
//! host once. Destructive commands stay behind the confirmation rule in
//! `aether-launcher::actions`.

pub mod actions;
pub mod math;
pub mod query;

use aether_core::Store;
use aether_indexer::{Hit, HitKind};
use std::{fmt, io};

pub use actions::{execute, match_command, Action, Host, SystemCommand};
pub use query::{respond, Outcome, Response};

#[derive(Debug)]
pub enum LaunchError {
    Store(aether_core::CoreError),
    Index(aether_indexer::IndexError),
    Io(io::Error),
}

impl fmt::Display for LaunchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LaunchError::Store(e) => write!(f, "store error: {e}"),
            LaunchError::Index(e) => write!(f, "search error: {e}"),
            LaunchError::Io(e) => write!(f, "launch error: {e}"),
        }
    }
}

impl std::error::Error for LaunchError {}

impl From<aether_core::CoreError> for LaunchError {
    fn from(e: aether_core::CoreError) -> Self {
        LaunchError::Store(e)
    }
}

impl From<aether_indexer::IndexError> for LaunchError {
    fn from(e: aether_indexer::IndexError) -> Self {
        LaunchError::Index(e)
    }
}

impl From<io::Error> for LaunchError {
    fn from(e: io::Error) -> Self {
        LaunchError::Io(e)
    }
}

pub type Result<T> = std::result::Result<T, LaunchError>;

/// Records the activation (history, app usage) and performs the hit's action.
pub fn activate(store: &Store, host: &dyn Host, query: &str, hit: &Hit) -> Result<()> {
    store.record_history(query, hit.kind.as_str(), &hit.path)?;
    if hit.kind == HitKind::App {
        store.touch_app(&hit.path)?;
    }
    execute(
        host,
        &Action::Open {
            target: hit.path.clone(),
        },
    )?;
    Ok(())
}
