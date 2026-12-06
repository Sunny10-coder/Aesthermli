//! Automation: named rules that run actions when triggers fire.
//!
//! The engine is a pure state machine: callers feed it events and time, it
//! decides which rules run, applies cooldowns and per-run deduplication, records
//! history, and returns the actions to execute. Nothing here touches the system,
//! so a rule can be dry-run in the editor before it is enabled.

use std::collections::VecDeque;

/// True when `path` is `root` itself or lies beneath it. Component-aware, so
/// `/shots-old` is a sibling of `/shots` and does not match.
pub fn is_under(path: &str, root: &str) -> bool {
    let root = root.trim_end_matches(['/', '\\']);
    if root.is_empty() {
        return false;
    }
    if path == root {
        return true;
    }
    path.strip_prefix(root)
        .is_some_and(|rest| rest.starts_with('/') || rest.starts_with('\\'))
}

/// What starts a rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trigger {
    /// A launcher query matched this text.
    Query(String),
    /// A file appeared under this folder.
    FileAdded(String),
    /// A process with this executable stem started.
    ProcessStarted(String),
    /// The notch's media activity changed to this app.
    MediaChanged(String),
    /// Once a day at HH:MM, local time.
    Schedule { hour: u8, minute: u8 },
}

/// An event fed to the engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Query(String),
    FileAdded { path: String, folder: String },
    ProcessStarted(String),
    MediaChanged(String),
    Tick { minutes_of_day: u16 },
}

/// What a rule does when it fires.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Notify(String),
    /// Runs a commands-whitelisted program with arguments.
    Run {
        program: String,
        args: Vec<String>,
    },
    /// Writes a launcher query.
    Query(String),
    /// Opens the settings sheet on a page.
    OpenSettings(String),
}

/// One automation.
#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub name: String,
    pub trigger: Trigger,
    pub actions: Vec<Action>,
    /// Ignore repeat fires within this many seconds.
    pub cooldown_secs: u64,
    pub enabled: bool,
}

impl Rule {
    pub fn new(name: &str, trigger: Trigger, actions: Vec<Action>) -> Rule {
        Rule {
            name: name.to_string(),
            trigger,
            actions,
            cooldown_secs: 0,
            enabled: true,
        }
    }

    /// True when `event` should run this rule.
    fn matches(&self, event: &Event) -> bool {
        match (&self.trigger, event) {
            (Trigger::Query(needle), Event::Query(text)) => {
                !needle.is_empty() && text.to_lowercase().contains(&needle.to_lowercase())
            }
            (Trigger::FileAdded(folder), Event::FileAdded { folder: hit, .. }) => {
                is_under(hit, folder)
            }
            (Trigger::ProcessStarted(app), Event::ProcessStarted(started)) => app == started,
            (Trigger::MediaChanged(app), Event::MediaChanged(playing)) => app == playing,
            (Trigger::Schedule { hour, minute }, Event::Tick { minutes_of_day }) => {
                let want = *hour as u16 * 60 + *minute as u16;
                *minutes_of_day == want
            }
            _ => false,
        }
    }
}

/// One executed automation, kept for the history pane.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub at_minutes: u16,
    pub rule: String,
    pub actions: Vec<Action>,
}

/// The engine.
#[derive(Debug, Clone)]
pub struct Engine {
    pub rules: Vec<Rule>,
    pub history: VecDeque<Run>,
    pub history_capacity: usize,
    /// Minutes since midnight, the engine's clock; supplied by the shell.
    pub now_minutes: u16,
    last_fired: Vec<Option<u16>>,
    fired_actions: u64,
}

impl Engine {
    pub fn new(capacity: usize) -> Engine {
        Engine {
            rules: Vec::new(),
            history: VecDeque::new(),
            history_capacity: capacity.max(1),
            now_minutes: 0,
            last_fired: Vec::new(),
            fired_actions: 0,
        }
    }

    pub fn add(&mut self, rule: Rule) {
        self.rules.push(rule);
        self.last_fired.push(None);
    }

    pub fn set_enabled(&mut self, name: &str, enabled: bool) -> bool {
        match self.rules.iter_mut().find(|r| r.name == name) {
            Some(rule) => {
                rule.enabled = enabled;
                true
            }
            None => false,
        }
    }

    /// Feeds an event and returns the actions to run, in rule order.
    pub fn feed(&mut self, event: Event, now_minutes: u16) -> Vec<(String, Action)> {
        self.now_minutes = now_minutes;
        let mut due: Vec<usize> = Vec::new();
        for (index, rule) in self.rules.iter().enumerate() {
            if !rule.enabled || rule.actions.is_empty() || !rule.matches(&event) {
                continue;
            }
            let cooldown = rule.cooldown_secs.div_ceil(60) as u16;
            if let Some(last) = self.last_fired[index] {
                // Cooldown wraps over midnight.
                let elapsed = now_minutes.wrapping_sub(last);
                if cooldown > 0 && elapsed < cooldown {
                    continue;
                }
            }
            due.push(index);
        }
        let mut out = Vec::new();
        for index in due {
            let rule = &self.rules[index];
            for action in &rule.actions {
                out.push((rule.name.clone(), action.clone()));
            }
            let name = rule.name.clone();
            let actions = rule.actions.clone();
            self.last_fired[index] = Some(now_minutes);
            self.fired_actions += actions.len() as u64;
            if self.history.len() == self.history_capacity {
                self.history.pop_front();
            }
            self.history.push_back(Run {
                at_minutes: now_minutes,
                rule: name,
                actions,
            });
        }
        out
    }

    /// Dry run: what would fire for this event, without recording or cooldown.
    pub fn preview(&self, event: &Event) -> Vec<&Rule> {
        self.rules
            .iter()
            .filter(|rule| rule.enabled && !rule.actions.is_empty() && rule.matches(event))
            .collect()
    }

    pub fn fired_actions(&self) -> u64 {
        self.fired_actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine() -> Engine {
        let mut engine = Engine::new(4);
        engine.add(Rule::new(
            "Open docs",
            Trigger::Query("docs".into()),
            vec![Action::Query("~/docs".into())],
        ));
        engine.add(Rule::new(
            "Screenshot cleanup",
            Trigger::FileAdded("/tmp/shots".into()),
            vec![Action::Notify("New screenshot".into())],
        ));
        engine
    }

    #[test]
    fn query_trigger_is_case_insensitive_and_substring() {
        let mut engine = engine();
        let actions = engine.feed(Event::Query("Open DOCS please".into()), 100);
        assert_eq!(
            actions,
            vec![("Open docs".into(), Action::Query("~/docs".into()))]
        );
        assert_eq!(engine.history.len(), 1);
        assert_eq!(engine.fired_actions(), 1);
    }

    #[test]
    fn folder_trigger_matches_prefix_not_sibling() {
        let mut engine = engine();
        let in_folder = engine.feed(
            Event::FileAdded {
                path: "/tmp/shots/a.png".into(),
                folder: "/tmp/shots".into(),
            },
            100,
        );
        assert_eq!(in_folder.len(), 1);
        let in_subfolder = engine.feed(
            Event::FileAdded {
                path: "/tmp/shots/sub/a.png".into(),
                folder: "/tmp/shots/sub".into(),
            },
            101,
        );
        assert_eq!(in_subfolder.len(), 1);
        let sibling = engine.feed(
            Event::FileAdded {
                path: "/tmp/shots-old/a.png".into(),
                folder: "/tmp/shots-old".into(),
            },
            102,
        );
        assert!(sibling.is_empty());
    }

    #[test]
    fn cooldown_suppresses_repeat_fires() {
        let mut engine = Engine::new(4);
        let mut rule = Rule::new(
            "Ping",
            Trigger::ProcessStarted("game".into()),
            vec![Action::Notify("Game started".into())],
        );
        rule.cooldown_secs = 600;
        engine.add(rule);
        assert_eq!(
            engine.feed(Event::ProcessStarted("game".into()), 0).len(),
            1
        );
        assert!(engine
            .feed(Event::ProcessStarted("game".into()), 5)
            .is_empty());
        assert_eq!(
            engine.feed(Event::ProcessStarted("game".into()), 10).len(),
            1
        );
    }

    #[test]
    fn disabled_rules_and_empty_action_lists_never_fire() {
        let mut engine = engine();
        engine.set_enabled("Open docs", false);
        assert!(engine.feed(Event::Query("docs".into()), 0).is_empty());
        assert!(!engine.set_enabled("missing", false));
        engine.add(Rule::new("Noop", Trigger::Query("x".into()), vec![]));
        assert!(engine.feed(Event::Query("x".into()), 0).is_empty());
    }

    #[test]
    fn schedule_fires_once_at_the_minute() {
        let mut engine = Engine::new(4);
        engine.add(Rule::new(
            "Standup",
            Trigger::Schedule {
                hour: 9,
                minute: 30,
            },
            vec![Action::Notify("Standup".into())],
        ));
        assert!(engine
            .feed(
                Event::Tick {
                    minutes_of_day: 569
                },
                569
            )
            .is_empty());
        assert_eq!(
            engine
                .feed(
                    Event::Tick {
                        minutes_of_day: 570
                    },
                    570
                )
                .len(),
            1
        );
    }

    #[test]
    fn history_is_a_bounded_ring() {
        let mut engine = Engine::new(2);
        engine.add(Rule::new(
            "N",
            Trigger::Query("n".into()),
            vec![Action::Notify("n".into())],
        ));
        for minute in 0..5 {
            engine.feed(Event::Query("n".into()), minute);
        }
        assert_eq!(engine.history.len(), 2);
        assert_eq!(engine.history.back().unwrap().at_minutes, 4);
    }

    #[test]
    fn preview_does_not_record_or_consume_cooldown() {
        let engine = engine();
        assert_eq!(engine.preview(&Event::Query("docs".into())).len(), 1);
        assert!(engine.history.is_empty());
        assert_eq!(engine.fired_actions(), 0);
    }

    #[test]
    fn multiple_actions_from_one_rule_all_return() {
        let mut engine = Engine::new(4);
        engine.add(Rule::new(
            "Two",
            Trigger::Query("go".into()),
            vec![
                Action::Notify("a".into()),
                Action::Run {
                    program: "notepad".into(),
                    args: vec![],
                },
            ],
        ));
        let actions = engine.feed(Event::Query("go".into()), 0);
        assert_eq!(actions.len(), 2);
        assert_eq!(engine.history[0].actions.len(), 2);
    }
}
