//! Query routing: one input line decides what the surface is doing.
//!
//! Explicit `=` for maths, unit conversions, `>` or a keyword for system
//! commands, exact aliases, then ranked file and app search. Every branch returns
//! the actions it can perform, so the UI never invents behaviour.

use crate::actions::{match_command, Action, SystemCommand};
use crate::math;
use crate::Result;
use aether_core::{LauncherConfig, Store};
use aether_indexer::{search, Hit, HitKind, SearchOptions};
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Empty,
    Math {
        expression: String,
        display: String,
    },
    Convert {
        input: String,
        display: String,
    },
    Command {
        command: SystemCommand,
        requires_confirmation: bool,
    },
    Alias {
        alias: String,
        target: String,
    },
    Search {
        hits: Vec<Hit>,
    },
    Invalid {
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Response {
    pub outcome: Outcome,
    pub actions: Vec<Action>,
}

impl Response {
    fn plain(outcome: Outcome, actions: Vec<Action>) -> Response {
        Response { outcome, actions }
    }
}

/// Interprets one query. Pure with respect to the desktop: nothing launches here.
pub fn respond(store: &Store, config: &LauncherConfig, input: &str) -> Result<Response> {
    let raw = input.trim();
    if raw.is_empty() {
        return Ok(Response::plain(Outcome::Empty, Vec::new()));
    }

    if let Some(rest) = raw.strip_prefix('>') {
        let rest = rest.trim();
        if let Some(command) = match_command(rest) {
            return Ok(command_response(config, command));
        }
        return search_response(store, config, rest);
    }

    if let Some(expression) = raw.strip_prefix('=') {
        let expression = expression.trim();
        return Ok(match math::evaluate(expression) {
            Some(value) => math_response(expression, value),
            None => Response::plain(
                Outcome::Invalid {
                    message: format!("{expression} is not a valid expression"),
                },
                Vec::new(),
            ),
        });
    }

    if let Some(display) = math::convert_units(raw) {
        return Ok(Response::plain(
            Outcome::Convert {
                input: raw.to_string(),
                display: display.clone(),
            },
            vec![Action::Copy { text: display }],
        ));
    }

    if config.include_system_commands {
        if let Some(command) = match_command(raw) {
            return Ok(command_response(config, command));
        }
    }

    if math::looks_like_math(raw) {
        if let Some(value) = math::evaluate(raw) {
            return Ok(math_response(raw, value));
        }
    }

    if let Some(target) = store.resolve_alias(raw)? {
        return Ok(Response::plain(
            Outcome::Alias {
                alias: raw.to_string(),
                target: target.clone(),
            },
            vec![Action::Open { target }],
        ));
    }

    let path = Path::new(raw);
    if path.exists() {
        let title = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| raw.to_string());
        let subtitle = path
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        let hit = Hit {
            kind: HitKind::File,
            title,
            subtitle,
            path: path.to_string_lossy().to_string(),
            score: 1200.0,
        };
        return Ok(Response::plain(
            Outcome::Search {
                hits: vec![hit.clone()],
            },
            vec![Action::Open { target: hit.path }],
        ));
    }

    search_response(store, config, raw)
}

fn math_response(expression: &str, value: f64) -> Response {
    let display = math::format_number(value);
    Response::plain(
        Outcome::Math {
            expression: expression.to_string(),
            display: display.clone(),
        },
        vec![Action::Copy { text: display }],
    )
}

fn command_response(config: &LauncherConfig, command: SystemCommand) -> Response {
    let requires_confirmation = command.destructive() && config.confirm_shutdown;
    Response::plain(
        Outcome::Command {
            command,
            requires_confirmation,
        },
        vec![Action::RunSystem {
            command,
            requires_confirmation,
        }],
    )
}

fn search_response(store: &Store, config: &LauncherConfig, text: &str) -> Result<Response> {
    let hits = search(
        store,
        text,
        SearchOptions {
            limit: config.max_results,
            include_apps: true,
        },
    )?;
    let actions = hits
        .iter()
        .take(1)
        .map(|hit| Action::Open {
            target: hit.path.clone(),
        })
        .collect();
    Ok(Response::plain(Outcome::Search { hits }, actions))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::Host;
    use aether_core::Config;
    use aether_indexer::{scan::Cancellation, Indexer};
    use std::io;

    fn setup() -> (tempfile::TempDir, Store, LauncherConfig) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("quarterly-report.pdf"), b"%PDF").unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"notes").unwrap();
        let store = Store::in_memory().unwrap();
        Indexer::new(vec![dir.path().to_path_buf()])
            .run(&store, &Cancellation::new(), &mut |_| {})
            .unwrap();
        store
            .upsert_app("Calculator", "calc.exe", "start_menu")
            .unwrap();
        (dir, store, Config::default().launcher)
    }

    struct FakeHost {
        opened: std::cell::RefCell<Vec<String>>,
        copied: std::cell::RefCell<Vec<String>>,
    }

    impl Host for FakeHost {
        fn open(&self, target: &str) -> io::Result<()> {
            self.opened.borrow_mut().push(target.into());
            Ok(())
        }
        fn run_system(&self, _command: SystemCommand) -> io::Result<()> {
            Ok(())
        }
        fn copy_text(&self, text: &str) -> io::Result<()> {
            self.copied.borrow_mut().push(text.into());
            Ok(())
        }
    }

    #[test]
    fn empty_input_is_empty() {
        let (_dir, store, cfg) = setup();
        let r = respond(&store, &cfg, "   ").unwrap();
        assert_eq!(r.outcome, Outcome::Empty);
        assert!(r.actions.is_empty());
    }

    #[test]
    fn maths_routes_to_a_copy_action() {
        let (_dir, store, cfg) = setup();
        let r = respond(&store, &cfg, "= 2 + 3 * 4").unwrap();
        match r.outcome {
            Outcome::Math { display, .. } => assert_eq!(display, "14"),
            other => panic!("expected maths, got {other:?}"),
        }
        assert_eq!(r.actions, vec![Action::Copy { text: "14".into() }]);
    }

    #[test]
    fn invalid_maths_explains_itself() {
        let (_dir, store, cfg) = setup();
        let r = respond(&store, &cfg, "= 2 +").unwrap();
        assert!(matches!(r.outcome, Outcome::Invalid { .. }));
        assert!(r.actions.is_empty());
    }

    #[test]
    fn unit_conversion_wins_over_commands_and_search() {
        let (_dir, store, cfg) = setup();
        let r = respond(&store, &cfg, "10 km to mi").unwrap();
        assert!(matches!(r.outcome, Outcome::Convert { .. }));
        assert_eq!(r.actions.len(), 1);
    }

    #[test]
    fn destructive_commands_require_confirmation() {
        let (_dir, store, cfg) = setup();
        let r = respond(&store, &cfg, "shutdown").unwrap();
        match r.outcome {
            Outcome::Command {
                command,
                requires_confirmation,
            } => {
                assert_eq!(command, SystemCommand::Shutdown);
                assert!(requires_confirmation);
            }
            other => panic!("expected command, got {other:?}"),
        }

        let mut no_confirm = cfg;
        no_confirm.confirm_shutdown = false;
        let r = respond(&store, &no_confirm, "shutdown").unwrap();
        assert!(matches!(
            r.outcome,
            Outcome::Command {
                requires_confirmation: false,
                ..
            }
        ));
    }

    #[test]
    fn explicit_chevron_runs_a_command_and_unknown_suffix_searches() {
        let (_dir, store, cfg) = setup();
        let r = respond(&store, &cfg, "> lock").unwrap();
        assert!(matches!(
            r.outcome,
            Outcome::Command {
                command: SystemCommand::Lock,
                ..
            }
        ));
        let r = respond(&store, &cfg, "> notes").unwrap();
        assert!(matches!(r.outcome, Outcome::Search { .. }));
    }

    #[test]
    fn aliases_resolve_to_open_actions() {
        let (_dir, store, cfg) = setup();
        store
            .set_alias("shots", "C:/Users/me/Pictures/Screenshots")
            .unwrap();
        let r = respond(&store, &cfg, "shots").unwrap();
        match r.outcome {
            Outcome::Alias { target, .. } => {
                assert_eq!(target, "C:/Users/me/Pictures/Screenshots")
            }
            other => panic!("expected alias, got {other:?}"),
        }
    }

    #[test]
    fn search_returns_files_and_apps_via_the_store() {
        let (_dir, store, cfg) = setup();
        let r = respond(&store, &cfg, "calc").unwrap();
        match r.outcome {
            Outcome::Search { hits } => {
                assert_eq!(hits[0].title, "Calculator");
                assert_eq!(
                    r.actions[0],
                    Action::Open {
                        target: "calc.exe".into()
                    }
                );
            }
            other => panic!("expected search, got {other:?}"),
        }

        let r = respond(&store, &cfg, "report").unwrap();
        match r.outcome {
            Outcome::Search { hits } => assert_eq!(hits[0].title, "quarterly-report.pdf"),
            other => panic!("expected search, got {other:?}"),
        }
    }

    #[test]
    fn existing_paths_are_openable_directly() {
        let (dir, store, cfg) = setup();
        let path = dir.path().join("notes.txt");
        let r = respond(&store, &cfg, path.to_str().unwrap()).unwrap();
        match r.outcome {
            Outcome::Search { hits } => assert_eq!(hits[0].path, path.to_string_lossy()),
            other => panic!("expected direct path, got {other:?}"),
        }
    }

    #[test]
    fn activating_a_hit_records_history_and_calls_the_host() {
        let (_dir, store, cfg) = setup();
        let host = FakeHost {
            opened: Default::default(),
            copied: Default::default(),
        };
        let r = respond(&store, &cfg, "calc").unwrap();
        let Outcome::Search { hits } = &r.outcome else {
            panic!("expected search");
        };
        crate::activate(&store, &host, "calc", &hits[0]).unwrap();
        assert_eq!(host.opened.borrow().as_slice(), &["calc.exe".to_string()]);
        assert_eq!(store.frecency("app", "calc.exe").unwrap().0, 1);
        assert_eq!(store.history_len().unwrap(), 1);
    }
}
