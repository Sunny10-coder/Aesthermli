//! Filesystem crawl with batching, exclusion rules and cooperative cancellation.

use crate::classify;
use crate::Result;
use aether_core::{FileRecord, Store};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Instant, UNIX_EPOCH};
use walkdir::WalkDir;

/// A cloneable cancel token shared between the UI thread and the crawler.
#[derive(Clone, Debug, Default)]
pub struct Cancellation {
    flag: Arc<AtomicBool>,
}

impl Cancellation {
    pub fn new() -> Cancellation {
        Cancellation::default()
    }

    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }

    pub fn reset(&self) {
        self.flag.store(false, Ordering::SeqCst);
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    pub root: PathBuf,
    pub scanned: usize,
    pub indexed: usize,
    pub current: PathBuf,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct IndexStats {
    pub scanned: usize,
    pub indexed: usize,
    pub skipped: usize,
    pub cancelled: bool,
    /// The crawl stopped at `max_entries` before finishing the tree.
    pub truncated: bool,
    pub elapsed_ms: u128,
}

/// Configuration for one crawl.
#[derive(Debug, Clone)]
pub struct Indexer {
    pub roots: Vec<PathBuf>,
    pub exclude: Vec<String>,
    pub max_entries: usize,
    pub follow_symlinks: bool,
    pub batch_size: usize,
}

impl Indexer {
    pub fn new(roots: Vec<PathBuf>) -> Indexer {
        Indexer {
            roots,
            exclude: Vec::new(),
            max_entries: 250_000,
            follow_symlinks: false,
            batch_size: 512,
        }
    }

    pub fn from_config(cfg: &aether_core::Indexing) -> Indexer {
        Indexer {
            roots: cfg.roots.clone(),
            exclude: cfg.exclude.clone(),
            max_entries: cfg.max_entries,
            follow_symlinks: cfg.follow_symlinks,
            batch_size: 512,
        }
    }

    fn excluded(&self, path: &Path) -> bool {
        let lower = path.to_string_lossy().to_lowercase().replace('\\', "/");
        let components: Vec<&str> = lower.split('/').filter(|c| !c.is_empty()).collect();
        for raw in &self.exclude {
            let pat = raw
                .trim()
                .trim_start_matches(['\\', '/'])
                .replace('\\', "/")
                .to_lowercase();
            if pat.is_empty() {
                continue;
            }
            if pat.contains('/') {
                if lower.contains(&pat) {
                    return true;
                }
            } else if components.iter().any(|c| *c == pat) {
                return true;
            }
        }
        false
    }

    /// Crawls every root, upserting entries. `progress` runs per batch.
    pub fn run(
        &self,
        store: &Store,
        cancel: &Cancellation,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<IndexStats> {
        let started = Instant::now();
        let mut stats = IndexStats::default();
        let mut batch: Vec<FileRecord> = Vec::with_capacity(self.batch_size);

        for root in &self.roots {
            if stats.cancelled || stats.truncated {
                break;
            }
            if !root.exists() {
                stats.skipped += 1;
                continue;
            }
            let walker = WalkDir::new(root)
                .follow_links(self.follow_symlinks)
                .into_iter()
                .filter_entry(|e| !self.excluded(e.path()));

            for entry in walker {
                if cancel.is_cancelled() {
                    stats.cancelled = true;
                    break;
                }
                let entry = match entry {
                    Ok(e) => e,
                    Err(_) => {
                        stats.skipped += 1;
                        continue;
                    }
                };
                if entry.depth() == 0 {
                    continue;
                }
                let meta = match entry.metadata() {
                    Ok(m) => m,
                    Err(_) => {
                        stats.skipped += 1;
                        continue;
                    }
                };
                if !self.follow_symlinks && meta.file_type().is_symlink() {
                    stats.skipped += 1;
                    continue;
                }
                let path = entry.path();
                let parent = path
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default();
                let modified = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                batch.push(FileRecord {
                    path: path.to_string_lossy().to_string(),
                    name: entry.file_name().to_string_lossy().to_string(),
                    parent,
                    size: meta.len(),
                    modified,
                    kind: classify(path, meta.is_dir()).to_string(),
                });
                stats.scanned += 1;

                if batch.len() >= self.batch_size {
                    store.replace_files(&batch)?;
                    stats.indexed += batch.len();
                    progress(Progress {
                        root: root.clone(),
                        scanned: stats.scanned,
                        indexed: stats.indexed,
                        current: path.to_path_buf(),
                    });
                    batch.clear();
                }
                if stats.scanned >= self.max_entries {
                    stats.truncated = true;
                    break;
                }
            }
        }

        if !batch.is_empty() {
            store.replace_files(&batch)?;
            stats.indexed += batch.len();
        }
        stats.elapsed_ms = started.elapsed().as_millis();
        Ok(stats)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_tree(root: &Path) {
        std::fs::create_dir_all(root.join("Projects/atlas/src")).unwrap();
        std::fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
        std::fs::write(root.join("Projects/atlas/README.md"), "# Atlas\n").unwrap();
        std::fs::write(root.join("Projects/atlas/src/main.rs"), "fn main() {}\n").unwrap();
        std::fs::write(
            root.join("node_modules/pkg/index.js"),
            "module.exports = 1;\n",
        )
        .unwrap();
        std::fs::write(root.join("quarterly-report.pdf"), "%PDF-1.7\n").unwrap();
    }

    #[test]
    fn indexes_files_and_skips_excluded_directories() {
        let dir = tempfile::tempdir().unwrap();
        make_tree(dir.path());
        let store = Store::in_memory().unwrap();
        let mut indexer = Indexer::new(vec![dir.path().to_path_buf()]);
        indexer.exclude = vec!["node_modules".into(), ".git".into()];
        let stats = indexer
            .run(&store, &Cancellation::new(), &mut |_| {})
            .unwrap();

        assert!(stats.indexed >= 5, "indexed {} entries", stats.indexed);
        assert!(!stats.cancelled);
        let hits = store.candidate_files("index", 20).unwrap();
        assert!(hits.is_empty(), "node_modules must stay out of the index");
        let hits = store.candidate_files("main", 20).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].kind, "code");
    }

    #[test]
    fn cancellation_stops_the_crawl() {
        let dir = tempfile::tempdir().unwrap();
        make_tree(dir.path());
        let store = Store::in_memory().unwrap();
        let cancel = Cancellation::new();
        cancel.cancel();
        let stats = Indexer::new(vec![dir.path().to_path_buf()])
            .run(&store, &cancel, &mut |_| {})
            .unwrap();
        assert!(stats.cancelled);
        assert_eq!(stats.indexed, 0);
        assert_eq!(store.file_count().unwrap(), 0);
    }

    #[test]
    fn max_entries_truncates_instead_of_running_away() {
        let dir = tempfile::tempdir().unwrap();
        make_tree(dir.path());
        let store = Store::in_memory().unwrap();
        let mut indexer = Indexer::new(vec![dir.path().to_path_buf()]);
        indexer.max_entries = 2;
        let stats = indexer
            .run(&store, &Cancellation::new(), &mut |_| {})
            .unwrap();
        assert!(stats.truncated);
        assert!(store.file_count().unwrap() <= 3);
    }

    #[test]
    fn progress_reports_real_entries() {
        let dir = tempfile::tempdir().unwrap();
        make_tree(dir.path());
        let store = Store::in_memory().unwrap();
        let mut indexer = Indexer::new(vec![dir.path().to_path_buf()]);
        indexer.batch_size = 2;
        let mut seen = 0usize;
        indexer
            .run(&store, &Cancellation::new(), &mut |p| {
                assert!(p.current.exists());
                seen = p.indexed;
            })
            .unwrap();
        assert!(seen >= 2);
    }
}
