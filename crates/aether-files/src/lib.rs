//! Real file operations for Atlas: copy, move, rename, delete, with cancellation,
//! conflict policy, byte-level progress and an undo journal in the store.
//!
//! Destructive operations are explicit: `delete` is permanent, refuses obvious
//! roots, and is not added to the undo journal as reversible work.

use aether_core::{now_secs, CoreError, Store};
use std::fmt;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use walkdir::WalkDir;

const CHUNK: usize = 64 * 1024;

#[derive(Clone, Debug, Default)]
pub struct CancelFlag {
    flag: Arc<AtomicBool>,
}

impl CancelFlag {
    pub fn new() -> CancelFlag {
        CancelFlag::default()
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictPolicy {
    Fail,
    Overwrite,
    Skip,
    /// Keep both: "report (1).pdf".
    Rename,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OpProgress {
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub current: PathBuf,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct OpReport {
    pub files: usize,
    pub bytes: u64,
    pub skipped: usize,
    pub cancelled: bool,
    pub destination: Option<PathBuf>,
}

#[derive(Debug)]
pub enum FileOpError {
    Io(io::Error),
    Store(CoreError),
    Conflict(PathBuf),
    Cancelled,
    /// Refuses to delete a filesystem root or an empty path.
    UnsafeTarget(PathBuf),
    NothingToUndo,
}

impl fmt::Display for FileOpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FileOpError::Io(e) => write!(f, "file error: {e}"),
            FileOpError::Store(e) => write!(f, "journal error: {e}"),
            FileOpError::Conflict(p) => write!(f, "destination exists: {}", p.display()),
            FileOpError::Cancelled => write!(f, "operation cancelled"),
            FileOpError::UnsafeTarget(p) => write!(f, "refusing unsafe target: {}", p.display()),
            FileOpError::NothingToUndo => write!(f, "nothing to undo"),
        }
    }
}

impl std::error::Error for FileOpError {}

impl From<io::Error> for FileOpError {
    fn from(e: io::Error) -> Self {
        FileOpError::Io(e)
    }
}

impl From<CoreError> for FileOpError {
    fn from(e: CoreError) -> Self {
        FileOpError::Store(e)
    }
}

pub type Result<T> = std::result::Result<T, FileOpError>;

pub struct FileEngine<'a> {
    store: &'a Store,
}

impl<'a> FileEngine<'a> {
    pub fn new(store: &'a Store) -> FileEngine<'a> {
        FileEngine { store }
    }

    /// Copies `src` into `dst_dir`, keeping its own name.
    pub fn copy(
        &self,
        src: &Path,
        dst_dir: &Path,
        policy: ConflictPolicy,
        cancel: &CancelFlag,
        progress: &mut dyn FnMut(OpProgress),
    ) -> Result<OpReport> {
        self.transfer(src, dst_dir, policy, cancel, progress, Transfer::Copy)
    }

    pub fn move_to(
        &self,
        src: &Path,
        dst_dir: &Path,
        policy: ConflictPolicy,
        cancel: &CancelFlag,
        progress: &mut dyn FnMut(OpProgress),
    ) -> Result<OpReport> {
        self.transfer(src, dst_dir, policy, cancel, progress, Transfer::Move)
    }

    fn transfer(
        &self,
        src: &Path,
        dst_dir: &Path,
        policy: ConflictPolicy,
        cancel: &CancelFlag,
        progress: &mut dyn FnMut(OpProgress),
        kind: Transfer,
    ) -> Result<OpReport> {
        if !src.exists() {
            return Err(FileOpError::Io(io::Error::new(
                io::ErrorKind::NotFound,
                src.display().to_string(),
            )));
        }
        fs::create_dir_all(dst_dir)?;
        let name = src
            .file_name()
            .ok_or_else(|| FileOpError::UnsafeTarget(src.to_path_buf()))?;
        let mut destination = dst_dir.join(name);
        if destination.exists() {
            match policy {
                ConflictPolicy::Fail => return Err(FileOpError::Conflict(destination)),
                ConflictPolicy::Skip => {
                    return Ok(OpReport {
                        skipped: 1,
                        destination: Some(destination),
                        ..OpReport::default()
                    })
                }
                ConflictPolicy::Overwrite => remove_any(&destination)?,
                ConflictPolicy::Rename => destination = unique_path(&destination),
            }
        }

        let total = measure(src).unwrap_or(0);
        let mut done = 0u64;
        let mut report = OpReport {
            destination: Some(destination.clone()),
            ..OpReport::default()
        };
        let mut copier = Copier {
            cancel,
            total,
            done: &mut done,
            progress,
            report: &mut report,
        };
        let outcome = copier.copy_path(src, &destination);
        match outcome {
            Ok(()) => {}
            Err(FileOpError::Cancelled) => {
                // Remove the partial destination so a cancelled copy leaves no debris.
                let _ = remove_any(&destination);
                report.cancelled = true;
                return Ok(report);
            }
            Err(e) => {
                let _ = remove_any(&destination);
                return Err(e);
            }
        }

        if kind == Transfer::Move {
            if cancel.is_cancelled() {
                let _ = remove_any(&destination);
                report.cancelled = true;
                return Ok(report);
            }
            fs::rename(
                src,
                dst_dir.join(destination.file_name().unwrap_or_default()),
            )
            .or_else(|_| {
                // Cross-device: remove the now-copied source tree.
                remove_any(src)
            })?;
        }

        let op_kind = if kind == Transfer::Copy {
            "copy"
        } else {
            "move"
        };
        self.store.log_file_op(
            op_kind,
            &src.to_string_lossy(),
            &destination.to_string_lossy(),
            "done",
        )?;
        report.bytes = done;
        Ok(report)
    }

    /// Renames in place. Refuses to overwrite without the caller choosing a name.
    pub fn rename(&self, src: &Path, new_name: &str) -> Result<PathBuf> {
        if new_name.trim().is_empty()
            || new_name.contains('/')
            || new_name.contains('\\')
            || new_name == "."
            || new_name == ".."
        {
            return Err(FileOpError::UnsafeTarget(PathBuf::from(new_name)));
        }
        if !src.exists() {
            return Err(FileOpError::Io(io::Error::new(
                io::ErrorKind::NotFound,
                src.display().to_string(),
            )));
        }
        let parent = src
            .parent()
            .ok_or_else(|| FileOpError::UnsafeTarget(src.to_path_buf()))?;
        let dst = parent.join(new_name);
        if dst.exists() {
            return Err(FileOpError::Conflict(dst));
        }
        fs::rename(src, &dst)?;
        self.store.log_file_op(
            "rename",
            &src.to_string_lossy(),
            &dst.to_string_lossy(),
            "done",
        )?;
        Ok(dst)
    }

    /// Permanent delete with a root guard. Not reversible from the journal.
    pub fn delete(&self, path: &Path, cancel: &CancelFlag) -> Result<OpReport> {
        if is_unsafe_target(path) {
            return Err(FileOpError::UnsafeTarget(path.to_path_buf()));
        }
        if !path.exists() {
            return Err(FileOpError::Io(io::Error::new(
                io::ErrorKind::NotFound,
                path.display().to_string(),
            )));
        }
        let mut report = OpReport {
            destination: Some(path.to_path_buf()),
            ..OpReport::default()
        };
        if path.is_dir() {
            let mut entries: Vec<PathBuf> = WalkDir::new(path)
                .follow_links(false)
                .into_iter()
                .filter_map(|e| e.ok())
                .map(|e| e.path().to_path_buf())
                .collect();
            entries.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
            for entry in entries {
                if cancel.is_cancelled() {
                    report.cancelled = true;
                    return Ok(report);
                }
                if entry == path {
                    continue;
                }
                let meta = fs::symlink_metadata(&entry)?;
                if meta.is_dir() {
                    fs::remove_dir(&entry)?;
                } else {
                    fs::remove_file(&entry)?;
                    report.files += 1;
                    report.bytes += meta.len();
                }
            }
            fs::remove_dir(path)?;
        } else {
            let meta = fs::metadata(path)?;
            fs::remove_file(path)?;
            report.files = 1;
            report.bytes = meta.len();
        }
        self.store.log_file_op(
            "delete",
            &path.to_string_lossy(),
            "",
            &format!("deleted:{}", now_secs()),
        )?;
        Ok(report)
    }

    /// Reverts the most recent undoable operation (copy, move or rename).
    pub fn undo_last(&self) -> Result<PathBuf> {
        let ops = self.store.file_ops_since(0)?;
        let Some(op) = ops.into_iter().next() else {
            return Err(FileOpError::NothingToUndo);
        };
        let src = PathBuf::from(&op.src);
        let dst = PathBuf::from(&op.dst);
        match op.kind.as_str() {
            "copy" => {
                if dst.exists() {
                    remove_any(&dst)?;
                }
            }
            "move" | "rename" => {
                if !dst.exists() {
                    return Err(FileOpError::Io(io::Error::new(
                        io::ErrorKind::NotFound,
                        format!("{} no longer exists", dst.display()),
                    )));
                }
                if src.exists() {
                    return Err(FileOpError::Conflict(src));
                }
                if let Some(parent) = src.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::rename(&dst, &src).or_else(|_| -> io::Result<()> {
                    fs::copy(&dst, &src)?;
                    remove_any(&dst)
                })?;
            }
            _ => return Err(FileOpError::NothingToUndo),
        }
        self.store.set_file_op_state(op.id, "undone")?;
        Ok(src)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Transfer {
    Copy,
    Move,
}

struct Copier<'a> {
    cancel: &'a CancelFlag,
    total: u64,
    done: &'a mut u64,
    progress: &'a mut dyn FnMut(OpProgress),
    report: &'a mut OpReport,
}

impl Copier<'_> {
    fn copy_path(&mut self, src: &Path, dst: &Path) -> Result<()> {
        if self.cancel.is_cancelled() {
            return Err(FileOpError::Cancelled);
        }
        let meta = fs::symlink_metadata(src)?;
        if meta.is_dir() {
            fs::create_dir_all(dst)?;
            let mut entries: Vec<PathBuf> = fs::read_dir(src)?
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .collect();
            entries.sort();
            for entry in entries {
                let name = entry
                    .file_name()
                    .ok_or_else(|| FileOpError::UnsafeTarget(entry.clone()))?;
                self.copy_path(&entry, &dst.join(name))?;
            }
            Ok(())
        } else if meta.is_file() {
            self.copy_file(src, dst, &meta)?;
            self.report.files += 1;
            self.report.bytes += meta.len();
            Ok(())
        } else {
            // Symlinks and special files are skipped rather than followed.
            Ok(())
        }
    }

    fn copy_file(&mut self, src: &Path, dst: &Path, meta: &fs::Metadata) -> Result<()> {
        let mut input = fs::File::open(src)?;
        let mut output = fs::File::create(dst)?;
        let mut buffer = vec![0u8; CHUNK];
        loop {
            if self.cancel.is_cancelled() {
                return Err(FileOpError::Cancelled);
            }
            let read = input.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            output.write_all(&buffer[..read])?;
            *self.done += read as u64;
            (self.progress)(OpProgress {
                done_bytes: *self.done,
                total_bytes: self.total,
                current: src.to_path_buf(),
            });
        }
        output.flush()?;
        if let Ok(modified) = meta.modified() {
            // Best-effort timestamp preservation; failures are not fatal.
            let _ = output.set_modified(modified);
        }
        Ok(())
    }
}

fn measure(path: &Path) -> io::Result<u64> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_file() {
        return Ok(meta.len());
    }
    if meta.is_dir() {
        let mut total = 0;
        for entry in WalkDir::new(path).follow_links(false).into_iter().flatten() {
            if let Ok(m) = entry.metadata() {
                if m.is_file() {
                    total += m.len();
                }
            }
        }
        return Ok(total);
    }
    Ok(0)
}

fn unique_path(path: &Path) -> PathBuf {
    let parent = path.parent().unwrap_or(Path::new("."));
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".into());
    let extension = path.extension().map(|e| e.to_string_lossy().to_string());
    for n in 1..10_000 {
        let name = match &extension {
            Some(ext) => format!("{stem} ({n}).{ext}"),
            None => format!("{stem} ({n})"),
        };
        let candidate = parent.join(name);
        if !candidate.exists() {
            return candidate;
        }
    }
    parent.join(format!("{stem} ({})", now_secs()))
}

fn remove_any(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

/// Root, empty and relative parent chains are unsafe to delete.
pub fn is_unsafe_target(path: &Path) -> bool {
    if path.as_os_str().is_empty() {
        return true;
    }
    let absolute = path.components().count();
    if absolute <= 1 {
        return true;
    }
    let text = path.to_string_lossy();
    matches!(text.as_ref(), ".." | "." | "C:\\" | "C:/" | "\\")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

    fn engine_setup() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::in_memory().unwrap();
        (dir, store)
    }

    #[test]
    fn copies_a_file_with_matching_contents() {
        let (dir, store) = engine_setup();
        let src = dir.path().join("report.txt");
        fs::write(&src, b"quarterly numbers").unwrap();
        let out = dir.path().join("out");
        let engine = FileEngine::new(&store);
        let report = engine
            .copy(
                &src,
                &out,
                ConflictPolicy::Fail,
                &CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        assert_eq!(report.files, 1);
        assert_eq!(report.bytes, 17);
        assert_eq!(
            fs::read(out.join("report.txt")).unwrap(),
            b"quarterly numbers"
        );
    }

    #[test]
    fn copies_a_tree_and_reports_totals() {
        let (dir, store) = engine_setup();
        let src = dir.path().join("atlas");
        fs::create_dir_all(src.join("src")).unwrap();
        fs::write(src.join("README.md"), b"docs").unwrap();
        fs::write(src.join("src/main.rs"), b"fn main() {}").unwrap();
        let out = dir.path().join("backup");
        let report = FileEngine::new(&store)
            .copy(
                &src,
                &out,
                ConflictPolicy::Fail,
                &CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        assert_eq!(report.files, 2);
        assert_eq!(report.bytes, 4 + 12);
        assert!(out.join("atlas/src/main.rs").exists());
    }

    #[test]
    fn conflict_rename_keeps_both_copies() {
        let (dir, store) = engine_setup();
        let src = dir.path().join("notes.txt");
        fs::write(&src, b"new").unwrap();
        let out = dir.path().join("out");
        fs::create_dir_all(&out).unwrap();
        fs::write(out.join("notes.txt"), b"old").unwrap();
        let report = FileEngine::new(&store)
            .copy(
                &src,
                &out,
                ConflictPolicy::Rename,
                &CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        assert_eq!(report.destination.unwrap(), out.join("notes (1).txt"));
        assert_eq!(fs::read(out.join("notes (1).txt")).unwrap(), b"new");
        assert_eq!(fs::read(out.join("notes.txt")).unwrap(), b"old");
    }

    #[test]
    fn conflict_policies_fail_and_skip() {
        let (dir, store) = engine_setup();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"a").unwrap();
        let out = dir.path().join("out");
        fs::create_dir_all(&out).unwrap();
        fs::write(out.join("a.txt"), b"existing").unwrap();
        let engine = FileEngine::new(&store);
        let err = engine
            .copy(
                &src,
                &out,
                ConflictPolicy::Fail,
                &CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap_err();
        assert!(matches!(err, FileOpError::Conflict(_)));
        let report = engine
            .copy(
                &src,
                &out,
                ConflictPolicy::Skip,
                &CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        assert_eq!(report.skipped, 1);
        assert_eq!(fs::read(out.join("a.txt")).unwrap(), b"existing");
        engine
            .copy(
                &src,
                &out,
                ConflictPolicy::Overwrite,
                &CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        assert_eq!(fs::read(out.join("a.txt")).unwrap(), b"a");
    }

    #[test]
    fn cancelling_mid_copy_leaves_no_partial_destination() {
        let (dir, store) = engine_setup();
        let src = dir.path().join("big.bin");
        fs::write(&src, vec![7u8; 512 * 1024]).unwrap();
        let out = dir.path().join("out");
        let cancel = CancelFlag::new();
        let calls = AtomicUsize::new(0);
        let report = FileEngine::new(&store)
            .copy(&src, &out, ConflictPolicy::Fail, &cancel, &mut |_| {
                if calls.fetch_add(1, AtomicOrdering::SeqCst) == 0 {
                    cancel.cancel();
                }
            })
            .unwrap();
        assert!(report.cancelled);
        assert!(!out.join("big.bin").exists());
    }

    #[test]
    fn moves_and_undoes() {
        let (dir, store) = engine_setup();
        let src = dir.path().join("draft.md");
        fs::write(&src, b"draft").unwrap();
        let out = dir.path().join("archive");
        let engine = FileEngine::new(&store);
        let report = engine
            .move_to(
                &src,
                &out,
                ConflictPolicy::Fail,
                &CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        assert!(!src.exists());
        assert_eq!(
            report.destination.as_deref(),
            Some(out.join("draft.md").as_path())
        );
        engine.undo_last().unwrap();
        assert!(src.exists());
        assert!(!out.join("draft.md").exists());
    }

    #[test]
    fn undo_of_a_copy_removes_the_copy() {
        let (dir, store) = engine_setup();
        let src = dir.path().join("a.txt");
        fs::write(&src, b"a").unwrap();
        let out = dir.path().join("out");
        let engine = FileEngine::new(&store);
        engine
            .copy(
                &src,
                &out,
                ConflictPolicy::Fail,
                &CancelFlag::new(),
                &mut |_| {},
            )
            .unwrap();
        engine.undo_last().unwrap();
        assert!(src.exists());
        assert!(!out.join("a.txt").exists());
    }

    #[test]
    fn delete_removes_a_tree_and_refuses_roots() {
        let (dir, store) = engine_setup();
        let tree = dir.path().join("junk");
        fs::create_dir_all(tree.join("nested")).unwrap();
        fs::write(tree.join("nested/a.txt"), b"a").unwrap();
        FileEngine::new(&store)
            .delete(&tree, &CancelFlag::new())
            .unwrap();
        assert!(!tree.exists());
        assert!(is_unsafe_target(Path::new("/")));
        assert!(is_unsafe_target(Path::new("")));
        assert!(is_unsafe_target(Path::new("C:\\")));
        assert!(!is_unsafe_target(&dir.path().join("junk")));
    }

    #[test]
    fn rename_moves_in_place_and_undo_restores() {
        let (dir, store) = engine_setup();
        let src = dir.path().join("old.txt");
        fs::write(&src, b"x").unwrap();
        let engine = FileEngine::new(&store);
        let dst = engine.rename(&src, "new.txt").unwrap();
        assert!(dst.exists());
        assert!(!src.exists());
        assert!(engine.rename(&dst, "new.txt").is_err());
        engine.undo_last().unwrap();
        assert!(src.exists());
    }

    #[test]
    fn undo_with_empty_journal_reports_cleanly() {
        let (_dir, store) = engine_setup();
        let err = FileEngine::new(&store).undo_last().unwrap_err();
        assert!(matches!(err, FileOpError::NothingToUndo));
    }
}
