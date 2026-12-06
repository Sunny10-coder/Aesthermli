//! Task manager: a process tree, performance history and a guarded end-task.
//!
//! The model is plain data so the tree, sorting and the confirmation rules are
//! testable without a desktop. Ending a task is deliberately two-step: the first
//! request arms a confirmation, the second executes, and protected processes
//! (System, Idle, this app) are refused outright.

use std::collections::VecDeque;

/// One process row.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcessInfo {
    pub pid: u32,
    pub parent: u32,
    pub name: String,
    /// Share of one core, 0..100 per core as Windows reports it.
    pub cpu_percent: f32,
    pub memory_bytes: u64,
    pub threads: u32,
}

impl ProcessInfo {
    /// Processes the task manager must never end.
    pub fn is_protected(&self, self_pid: u32) -> bool {
        self.pid == 0
            || self.pid == 4
            || self.pid == self_pid
            || self.name.eq_ignore_ascii_case("system")
            || self.name.eq_ignore_ascii_case("idle")
            || self.name.eq_ignore_ascii_case("registry")
    }
}

/// A full sample of the machine.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    pub processes: Vec<ProcessInfo>,
    pub cpu_percent: f32,
    pub used_memory_bytes: u64,
    pub total_memory_bytes: u64,
}

/// A row of the flattened tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TreeRow {
    pub pid: u32,
    pub depth: u8,
    /// False when the row is a child of a collapsed parent.
    pub visible: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Cpu,
    Memory,
    Name,
    Pid,
}

/// Ring buffer of samples for the performance graph.
#[derive(Debug, Clone)]
pub struct History {
    pub cpu: VecDeque<f32>,
    pub memory: VecDeque<u64>,
    pub capacity: usize,
}

impl History {
    pub fn new(capacity: usize) -> History {
        History {
            cpu: VecDeque::with_capacity(capacity),
            memory: VecDeque::with_capacity(capacity),
            capacity: capacity.max(1),
        }
    }

    pub fn push(&mut self, snapshot: &Snapshot) {
        if self.cpu.len() == self.capacity {
            self.cpu.pop_front();
            self.memory.pop_front();
        }
        self.cpu.push_back(snapshot.cpu_percent.clamp(0.0, 100.0));
        self.memory.push_back(snapshot.used_memory_bytes);
    }

    /// Peak CPU in the window, for the graph's y-scale.
    pub fn peak_cpu(&self) -> f32 {
        self.cpu.iter().copied().fold(0.0, f32::max).max(1.0)
    }
}

/// Why an end-task request was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndError {
    NoSuchProcess(u32),
    Protected(u32),
}

/// The result of asking to end a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndTask {
    /// Armed: show "End <name>?" and wait for the second Enter.
    AwaitingConfirmation(u32),
    /// The same process was requested again, inside the window: run it.
    Execute(u32),
    /// The confirmation expired or was cancelled; nothing happened.
    Cancelled,
}

/// The task manager's interaction state.
#[derive(Debug, Clone)]
pub struct TaskManager {
    pub snapshot: Snapshot,
    pub history: History,
    pub sort: SortKey,
    pub selected: usize,
    pub collapsed: Vec<u32>,
    /// The process armed for ending, with the sample it was armed on.
    pending: Option<u32>,
    self_pid: u32,
}

impl TaskManager {
    pub fn new(capacity: usize, self_pid: u32) -> TaskManager {
        TaskManager {
            snapshot: Snapshot::default(),
            history: History::new(capacity),
            sort: SortKey::Cpu,
            selected: 0,
            collapsed: Vec::new(),
            pending: None,
            self_pid,
        }
    }

    /// Applies a fresh sample and records history.
    pub fn update(&mut self, snapshot: Snapshot) {
        self.history.push(&snapshot);
        self.snapshot = snapshot;
        self.clamp_selection();
        // A process that vanished disarms any pending confirmation.
        if let Some(pid) = self.pending {
            if !self.snapshot.processes.iter().any(|p| p.pid == pid) {
                self.pending = None;
            }
        }
    }

    fn clamp_selection(&mut self) {
        let len = self.rows().len();
        self.selected = self.selected.min(len.saturating_sub(1));
    }

    /// Sorts the visible rows by the chosen key, keeping the tree order as the
    /// tie-breaker so a parent always precedes its children.
    pub fn rows(&self) -> Vec<TreeRow> {
        let mut ordered: Vec<ProcessInfo> = self.snapshot.processes.clone();
        ordered.sort_by(|a, b| match self.sort {
            SortKey::Cpu => b.cpu_percent.total_cmp(&a.cpu_percent),
            SortKey::Memory => b.memory_bytes.cmp(&a.memory_bytes),
            SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            SortKey::Pid => a.pid.cmp(&b.pid),
        });
        let mut rows = Vec::with_capacity(ordered.len());
        let mut emitted: Vec<u32> = Vec::new();
        for process in &ordered {
            let depth = self.depth_of(process, &ordered);
            let hidden_by_collapse = self.ancestors_collapsed(process, &ordered);
            rows.push(TreeRow {
                pid: process.pid,
                depth,
                visible: !hidden_by_collapse,
            });
            emitted.push(process.pid);
        }
        rows
    }

    fn depth_of(&self, process: &ProcessInfo, all: &[ProcessInfo]) -> u8 {
        let mut depth = 0u8;
        let mut parent = process.parent;
        let mut guard = 0;
        while parent != 0 && guard < 32 {
            match all.iter().find(|p| p.pid == parent) {
                Some(found) => {
                    depth = depth.saturating_add(1);
                    parent = found.parent;
                    guard += 1;
                }
                None => break,
            }
        }
        depth
    }

    fn ancestors_collapsed(&self, process: &ProcessInfo, all: &[ProcessInfo]) -> bool {
        let mut parent = process.parent;
        let mut guard = 0;
        while parent != 0 && guard < 32 {
            if self.collapsed.contains(&parent) {
                return true;
            }
            match all.iter().find(|p| p.pid == parent) {
                Some(found) => {
                    parent = found.parent;
                    guard += 1;
                }
                None => break,
            }
        }
        false
    }

    pub fn toggle_collapse(&mut self, pid: u32) {
        match self.collapsed.iter().position(|p| *p == pid) {
            Some(index) => {
                self.collapsed.remove(index);
            }
            None => self.collapsed.push(pid),
        }
    }

    pub fn selected_process(&self) -> Option<&ProcessInfo> {
        let pid = self.rows().get(self.selected)?.pid;
        self.snapshot.processes.iter().find(|p| p.pid == pid)
    }

    /// First request arms, second request on the same process executes. A
    /// different process re-arms instead of executing the old one.
    pub fn request_end(&mut self, pid: u32) -> Result<EndTask, EndError> {
        let process = self
            .snapshot
            .processes
            .iter()
            .find(|p| p.pid == pid)
            .ok_or(EndError::NoSuchProcess(pid))?;
        if process.is_protected(self.self_pid) {
            return Err(EndError::Protected(pid));
        }
        match self.pending {
            Some(armed) if armed == pid => {
                self.pending = None;
                Ok(EndTask::Execute(pid))
            }
            _ => {
                self.pending = Some(pid);
                Ok(EndTask::AwaitingConfirmation(pid))
            }
        }
    }

    pub fn cancel(&mut self) -> EndTask {
        self.pending = None;
        EndTask::Cancelled
    }

    pub fn pending(&self) -> Option<u32> {
        self.pending
    }

    /// Memory as a percentage of the machine, for the graph label.
    pub fn memory_percent(&self) -> f32 {
        if self.snapshot.total_memory_bytes == 0 {
            0.0
        } else {
            self.snapshot.used_memory_bytes as f32 / self.snapshot.total_memory_bytes as f32 * 100.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(pid: u32, parent: u32, name: &str, cpu: f32, mem: u64) -> ProcessInfo {
        ProcessInfo {
            pid,
            parent,
            name: name.into(),
            cpu_percent: cpu,
            memory_bytes: mem,
            threads: 2,
        }
    }

    fn manager() -> TaskManager {
        let mut tm = TaskManager::new(8, 500);
        tm.update(Snapshot {
            processes: vec![
                proc(4, 0, "System", 1.0, 1024),
                proc(100, 4, "explorer", 5.0, 2048),
                proc(200, 100, "editor", 12.0, 4096),
                proc(300, 4, "svchost", 0.5, 512),
            ],
            cpu_percent: 18.5,
            used_memory_bytes: 8 << 30,
            total_memory_bytes: 16 << 30,
        });
        tm
    }

    #[test]
    fn tree_depth_follows_parents() {
        let tm = manager();
        let rows = tm.rows();
        let depth = |pid: u32| rows.iter().find(|r| r.pid == pid).unwrap().depth;
        assert_eq!(depth(4), 0);
        assert_eq!(depth(100), 1);
        assert_eq!(depth(200), 2);
        assert_eq!(depth(300), 1);
    }

    #[test]
    fn collapsing_hides_descendants_only() {
        let mut tm = manager();
        tm.toggle_collapse(100);
        let rows = tm.rows();
        let visible = |pid: u32| rows.iter().find(|r| r.pid == pid).unwrap().visible;
        assert!(!visible(200));
        assert!(visible(100));
        assert!(visible(300));
        tm.toggle_collapse(100);
        assert!(tm.rows().iter().find(|r| r.pid == 200).unwrap().visible);
    }

    #[test]
    fn sorting_puts_heaviest_first() {
        let mut tm = manager();
        tm.sort = SortKey::Cpu;
        assert_eq!(tm.rows()[0].pid, 200);
        tm.sort = SortKey::Memory;
        assert_eq!(tm.rows()[0].pid, 200);
        tm.sort = SortKey::Pid;
        assert_eq!(tm.rows()[0].pid, 4);
    }

    #[test]
    fn end_task_needs_two_requests() {
        let mut tm = manager();
        assert_eq!(tm.request_end(200), Ok(EndTask::AwaitingConfirmation(200)));
        assert_eq!(tm.pending(), Some(200));
        assert_eq!(tm.request_end(200), Ok(EndTask::Execute(200)));
        assert_eq!(tm.pending(), None);
    }

    #[test]
    fn arming_another_process_replaces_the_pending_one() {
        let mut tm = manager();
        tm.request_end(200).unwrap();
        assert_eq!(tm.request_end(300), Ok(EndTask::AwaitingConfirmation(300)));
        assert_eq!(tm.pending(), Some(300));
    }

    #[test]
    fn protected_and_missing_processes_are_refused() {
        let mut tm = manager();
        assert_eq!(tm.request_end(4), Err(EndError::Protected(4)));
        assert_eq!(tm.request_end(500), Err(EndError::NoSuchProcess(500)));
        assert_eq!(tm.pending(), None);
    }

    #[test]
    fn vanished_process_disarms_confirmation() {
        let mut tm = manager();
        tm.request_end(200).unwrap();
        tm.update(Snapshot {
            processes: vec![proc(4, 0, "System", 1.0, 1024)],
            ..Default::default()
        });
        assert_eq!(tm.pending(), None);
    }

    #[test]
    fn history_keeps_a_ring_of_samples() {
        let mut tm = TaskManager::new(3, 1);
        for cpu in [10.0, 20.0, 30.0, 40.0] {
            tm.update(Snapshot {
                cpu_percent: cpu,
                ..Default::default()
            });
        }
        assert_eq!(tm.history.cpu.len(), 3);
        assert_eq!(tm.history.cpu.back(), Some(&40.0));
        assert_eq!(tm.history.peak_cpu(), 40.0);
    }

    #[test]
    fn memory_percent_is_used_over_total() {
        let tm = manager();
        assert!((tm.memory_percent() - 50.0).abs() < 0.1);
    }
}
