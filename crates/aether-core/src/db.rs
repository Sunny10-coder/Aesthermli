//! SQLite store: apps, files, favourites, aliases, history and the file-op journal.
//!
//! WAL mode, parameterised statements and schema versions through
//! `PRAGMA user_version`. No query interpolates user input.

use crate::{now_secs, CoreError, FileRecord, Result};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub struct AppRecord {
    pub id: i64,
    pub name: String,
    pub path: String,
    pub source: String,
    pub last_used: u64,
    pub use_count: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FileOpRecord {
    pub id: i64,
    pub kind: String,
    pub src: String,
    pub dst: String,
    pub state: String,
    pub at: u64,
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS apps (
    id        INTEGER PRIMARY KEY,
    name      TEXT NOT NULL,
    path      TEXT NOT NULL UNIQUE,
    source    TEXT NOT NULL,
    last_used INTEGER NOT NULL DEFAULT 0,
    use_count INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_apps_name ON apps(name);

CREATE TABLE IF NOT EXISTS files (
    id       INTEGER PRIMARY KEY,
    path     TEXT NOT NULL UNIQUE,
    name     TEXT NOT NULL,
    parent   TEXT NOT NULL,
    size     INTEGER NOT NULL,
    modified INTEGER NOT NULL,
    kind     TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_files_name ON files(name);
CREATE INDEX IF NOT EXISTS idx_files_parent ON files(parent);

CREATE TABLE IF NOT EXISTS favorites (
    kind     TEXT NOT NULL,
    ref      TEXT NOT NULL,
    position INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (kind, ref)
);

CREATE TABLE IF NOT EXISTS aliases (
    alias  TEXT PRIMARY KEY,
    target TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS history (
    id    INTEGER PRIMARY KEY AUTOINCREMENT,
    query TEXT NOT NULL,
    kind  TEXT NOT NULL,
    ref   TEXT NOT NULL,
    at    INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_history_ref ON history(kind, ref);
CREATE INDEX IF NOT EXISTS idx_history_at ON history(at);

CREATE TABLE IF NOT EXISTS file_ops (
    id    INTEGER PRIMARY KEY AUTOINCREMENT,
    kind  TEXT NOT NULL,
    src   TEXT NOT NULL,
    dst   TEXT NOT NULL,
    state TEXT NOT NULL,
    at    INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_file_ops_state ON file_ops(state);
"#;

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Store> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.busy_timeout(std::time::Duration::from_secs(3))?;
        let store = Store { conn };
        store.migrate()?;
        Ok(store)
    }

    pub fn in_memory() -> Result<Store> {
        let conn = Connection::open_in_memory()?;
        let store = Store { conn };
        store.migrate()?;
        Ok(store)
    }

    fn migrate(&self) -> Result<()> {
        self.conn.execute_batch(SCHEMA)?;
        self.conn.execute_batch("PRAGMA user_version = 1;")?;
        Ok(())
    }

    pub fn schema_version(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }

    fn freelist(&self) -> Result<usize> {
        Ok(self
            .conn
            .query_row("PRAGMA freelist_count", [], |r| r.get::<_, i64>(0))? as usize)
    }

    // ---- apps -----------------------------------------------------------

    pub fn upsert_app(&self, name: &str, path: &str, source: &str) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO apps (name, path, source) VALUES (?1, ?2, ?3)
             ON CONFLICT(path) DO UPDATE SET name = excluded.name, source = excluded.source",
            params![name, path, source],
        )?;
        Ok(self
            .conn
            .query_row("SELECT id FROM apps WHERE path = ?1", params![path], |r| {
                r.get(0)
            })?)
    }

    pub fn apps(&self) -> Result<Vec<AppRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, path, source, last_used, use_count FROM apps ORDER BY name COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(AppRecord {
                id: r.get(0)?,
                name: r.get(1)?,
                path: r.get(2)?,
                source: r.get(3)?,
                last_used: r.get::<_, i64>(4)? as u64,
                use_count: r.get::<_, i64>(5)? as u32,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn touch_app(&self, path: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE apps SET last_used = ?2, use_count = use_count + 1 WHERE path = ?1",
            params![path, now_secs() as i64],
        )?;
        Ok(())
    }

    /// Removes app rows whose executable disappeared, returning how many went.
    pub fn prune_apps(&self) -> Result<usize> {
        let missing: Vec<String> = {
            let mut stmt = self.conn.prepare("SELECT path FROM apps")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            let mut v = Vec::new();
            for row in rows {
                let p = row?;
                if !Path::new(&p).exists() {
                    v.push(p);
                }
            }
            v
        };
        for path in &missing {
            self.conn
                .execute("DELETE FROM apps WHERE path = ?1", params![path])?;
        }
        Ok(missing.len())
    }

    // ---- files ----------------------------------------------------------

    /// Upserts a batch inside one transaction; returns rows written.
    pub fn replace_files(&self, records: &[FileRecord]) -> Result<usize> {
        if records.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO files (path, name, parent, size, modified, kind)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(path) DO UPDATE SET
                   name = excluded.name, parent = excluded.parent, size = excluded.size,
                   modified = excluded.modified, kind = excluded.kind",
            )?;
            for r in records {
                stmt.execute(params![
                    r.path,
                    r.name,
                    r.parent,
                    r.size as i64,
                    r.modified as i64,
                    r.kind
                ])?;
            }
        }
        tx.commit()?;
        Ok(records.len())
    }

    pub fn file_count(&self) -> Result<usize> {
        Ok(self
            .conn
            .query_row("SELECT COUNT(*) FROM files", [], |r| r.get::<_, i64>(0))?
            as usize)
    }

    pub fn clear_files(&self) -> Result<()> {
        self.conn.execute("DELETE FROM files", [])?;
        Ok(())
    }

    /// SQL prefilter for the in-memory fuzzy ranker; `%` and `_` are escaped.
    pub fn candidate_files(&self, needle: &str, limit: usize) -> Result<Vec<FileRecord>> {
        let pattern = format!("%{}%", escape_like(&needle.to_lowercase()));
        let mut stmt = self.conn.prepare(
            "SELECT path, name, parent, size, modified, kind FROM files
             WHERE name LIKE ?1 ESCAPE '\\' OR path LIKE ?1 ESCAPE '\\'
             ORDER BY size DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![pattern, limit as i64], row_to_file)?;
        collect(rows)
    }

    /// Files under a directory prefix, used for breadcrumb and folder expansion.
    pub fn files_in(&self, parent: &str, limit: usize) -> Result<Vec<FileRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT path, name, parent, size, modified, kind FROM files
             WHERE parent = ?1 ORDER BY name COLLATE NOCASE LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![parent, limit as i64], row_to_file)?;
        collect(rows)
    }

    pub fn recent_files(&self, limit: usize) -> Result<Vec<FileRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT path, name, parent, size, modified, kind FROM files
             ORDER BY modified DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], row_to_file)?;
        collect(rows)
    }

    // ---- favourites and aliases ----------------------------------------

    /// Returns true when the item is now a favourite.
    pub fn toggle_favorite(&self, kind: &str, reference: &str) -> Result<bool> {
        let exists: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM favorites WHERE kind = ?1 AND ref = ?2",
                params![kind, reference],
                |r| r.get(0),
            )
            .optional()?;
        if exists.is_some() {
            self.conn.execute(
                "DELETE FROM favorites WHERE kind = ?1 AND ref = ?2",
                params![kind, reference],
            )?;
            Ok(false)
        } else {
            let next: i64 = self.conn.query_row(
                "SELECT COALESCE(MAX(position), -1) + 1 FROM favorites WHERE kind = ?1",
                params![kind],
                |r| r.get(0),
            )?;
            self.conn.execute(
                "INSERT INTO favorites (kind, ref, position) VALUES (?1, ?2, ?3)",
                params![kind, reference, next],
            )?;
            Ok(true)
        }
    }

    pub fn is_favorite(&self, kind: &str, reference: &str) -> Result<bool> {
        Ok(self
            .conn
            .query_row(
                "SELECT 1 FROM favorites WHERE kind = ?1 AND ref = ?2",
                params![kind, reference],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .is_some())
    }

    pub fn favorites(&self, kind: &str) -> Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT ref FROM favorites WHERE kind = ?1 ORDER BY position, ref")?;
        let rows = stmt.query_map(params![kind], |r| r.get::<_, String>(0))?;
        collect(rows)
    }

    pub fn set_alias(&self, alias: &str, target: &str) -> Result<()> {
        let key = alias.trim().to_lowercase();
        if key.is_empty() {
            return Err(CoreError::Invalid("alias must not be empty".into()));
        }
        self.conn.execute(
            "INSERT INTO aliases (alias, target) VALUES (?1, ?2)
             ON CONFLICT(alias) DO UPDATE SET target = excluded.target",
            params![key, target],
        )?;
        Ok(())
    }

    pub fn resolve_alias(&self, alias: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT target FROM aliases WHERE alias = ?1",
                params![alias.trim().to_lowercase()],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn alias_count(&self) -> Result<usize> {
        Ok(self
            .conn
            .query_row("SELECT COUNT(*) FROM aliases", [], |r| r.get::<_, i64>(0))?
            as usize)
    }

    // ---- history and frecency -------------------------------------------

    pub fn record_history(&self, query: &str, kind: &str, reference: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO history (query, kind, ref, at) VALUES (?1, ?2, ?3, ?4)",
            params![query, kind, reference, now_secs() as i64],
        )?;
        // Keep the journal bounded without losing recent signals.
        self.conn.execute(
            "DELETE FROM history WHERE id NOT IN (SELECT id FROM history ORDER BY at DESC LIMIT 5000)",
            [],
        )?;
        Ok(())
    }

    /// (launch count, most-recent timestamp) for a target.
    pub fn frecency(&self, kind: &str, reference: &str) -> Result<(u32, u64)> {
        let row = self.conn.query_row(
            "SELECT COUNT(*), COALESCE(MAX(at), 0) FROM history WHERE kind = ?1 AND ref = ?2",
            params![kind, reference],
            |r| Ok((r.get::<_, i64>(0)? as u32, r.get::<_, i64>(1)? as u64)),
        )?;
        Ok(row)
    }

    pub fn history_len(&self) -> Result<usize> {
        Ok(self
            .conn
            .query_row("SELECT COUNT(*) FROM history", [], |r| r.get::<_, i64>(0))?
            as usize)
    }

    // ---- file operation journal ----------------------------------------

    pub fn log_file_op(&self, kind: &str, src: &str, dst: &str, state: &str) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO file_ops (kind, src, dst, state, at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![kind, src, dst, state, now_secs() as i64],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn set_file_op_state(&self, id: i64, state: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE file_ops SET state = ?2 WHERE id = ?1",
            params![id, state],
        )?;
        Ok(())
    }

    pub fn file_ops_since(&self, timestamp: u64) -> Result<Vec<FileOpRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, kind, src, dst, state, at FROM file_ops
             WHERE at >= ?1 AND state != 'undone' ORDER BY at DESC, id DESC",
        )?;
        let rows = stmt.query_map(params![timestamp as i64], |r| {
            Ok(FileOpRecord {
                id: r.get(0)?,
                kind: r.get(1)?,
                src: r.get(2)?,
                dst: r.get(3)?,
                state: r.get(4)?,
                at: r.get::<_, i64>(5)? as u64,
            })
        })?;
        collect(rows)
    }

    pub fn storage_stats(&self) -> Result<(usize, usize)> {
        Ok((self.file_count()?, self.freelist()?))
    }
}

fn row_to_file(row: &rusqlite::Row<'_>) -> rusqlite::Result<FileRecord> {
    Ok(FileRecord {
        path: row.get(0)?,
        name: row.get(1)?,
        parent: row.get(2)?,
        size: row.get::<_, i64>(3)? as u64,
        modified: row.get::<_, i64>(4)? as u64,
        kind: row.get(5)?,
    })
}

fn collect<T>(
    rows: rusqlite::MappedRows<'_, impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>>,
) -> Result<Vec<T>> {
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn escape_like(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if matches!(ch, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(path: &str, name: &str) -> FileRecord {
        FileRecord {
            path: path.into(),
            name: name.into(),
            parent: "/tmp".into(),
            size: 10,
            modified: 100,
            kind: "file".into(),
        }
    }

    #[test]
    fn apps_upsert_and_prune() {
        let store = Store::in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let existing = dir.path().join("tool.exe");
        std::fs::write(&existing, b"x").unwrap();
        store
            .upsert_app("Tool", existing.to_str().unwrap(), "start_menu")
            .unwrap();
        store
            .upsert_app("Gone", "/definitely/missing.exe", "start_menu")
            .unwrap();
        assert_eq!(store.apps().unwrap().len(), 2);
        assert_eq!(store.prune_apps().unwrap(), 1);
        assert_eq!(store.apps().unwrap()[0].name, "Tool");
        store.touch_app(existing.to_str().unwrap()).unwrap();
        assert_eq!(store.apps().unwrap()[0].use_count, 1);
    }

    #[test]
    fn files_upsert_is_idempotent_and_searchable() {
        let store = Store::in_memory().unwrap();
        store
            .replace_files(&[
                rec("/tmp/report.pdf", "report.pdf"),
                rec("/tmp/notes.txt", "notes.txt"),
            ])
            .unwrap();
        store
            .replace_files(&[rec("/tmp/report.pdf", "report.pdf")])
            .unwrap();
        assert_eq!(store.file_count().unwrap(), 2);

        let hits = store.candidate_files("rep", 50).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "report.pdf");

        // Wildcards are data, not patterns.
        assert!(store.candidate_files("%", 50).unwrap().is_empty());
    }

    #[test]
    fn favorites_toggle_and_order() {
        let store = Store::in_memory().unwrap();
        assert!(store.toggle_favorite("app", "a").unwrap());
        assert!(store.toggle_favorite("app", "b").unwrap());
        assert_eq!(store.favorites("app").unwrap(), vec!["a", "b"]);
        assert!(!store.toggle_favorite("app", "a").unwrap());
        assert_eq!(store.favorites("app").unwrap(), vec!["b"]);
        assert!(!store.is_favorite("app", "a").unwrap());
    }

    #[test]
    fn aliases_are_case_insensitive() {
        let store = Store::in_memory().unwrap();
        store
            .set_alias("Shots", "C:/Users/me/Pictures/Screenshots")
            .unwrap();
        assert_eq!(
            store.resolve_alias("shots").unwrap().as_deref(),
            Some("C:/Users/me/Pictures/Screenshots")
        );
        assert!(store.set_alias("  ", "x").is_err());
    }

    #[test]
    fn frecency_counts_launches() {
        let store = Store::in_memory().unwrap();
        store.record_history("code", "app", "C:/Code.exe").unwrap();
        store.record_history("code", "app", "C:/Code.exe").unwrap();
        assert_eq!(store.frecency("app", "C:/Code.exe").unwrap().0, 2);
        assert_eq!(store.frecency("app", "C:/Other.exe").unwrap(), (0, 0));
    }

    #[test]
    fn file_op_journal_updates_state() {
        let store = Store::in_memory().unwrap();
        let id = store.log_file_op("move", "a", "b", "done").unwrap();
        store.set_file_op_state(id, "undone").unwrap();
        assert!(store.file_ops_since(0).unwrap().is_empty());
    }

    #[test]
    fn schema_version_is_recorded() {
        let store = Store::in_memory().unwrap();
        assert_eq!(store.schema_version().unwrap(), 1);
    }
}
