//! Fuzzy, typo-tolerant retrieval over the real index.
//!
//! Queries prefilter in SQLite, then rank in memory: exact/prefix/word/substring,
//! bounded edit distance for typos, subsequence for abbreviations, then context —
//! favourites, launch history, recency and path depth. Apps get a small bias.

use crate::Result;
use aether_core::{now_secs, Store};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitKind {
    App,
    File,
}

impl HitKind {
    pub fn as_str(self) -> &'static str {
        match self {
            HitKind::App => "app",
            HitKind::File => "file",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub kind: HitKind,
    pub title: String,
    /// Parent folder for files, the source for apps.
    pub subtitle: String,
    /// Launch target: executable, shortcut or file path.
    pub path: String,
    pub score: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SearchOptions {
    pub limit: usize,
    pub include_apps: bool,
}

impl Default for SearchOptions {
    fn default() -> Self {
        SearchOptions {
            limit: 8,
            include_apps: true,
        }
    }
}

/// Ranked results for `text`, highest score first. Empty text returns nothing.
pub fn search(store: &Store, text: &str, opts: SearchOptions) -> Result<Vec<Hit>> {
    let query = text.trim().to_lowercase();
    if query.is_empty() || opts.limit == 0 {
        return Ok(Vec::new());
    }

    let mut scored: Vec<(f64, Hit)> = Vec::new();
    let file_favorites: HashSet<String> = store.favorites("file")?.into_iter().collect();
    let app_favorites: HashSet<String> = store.favorites("app")?.into_iter().collect();

    // SQL prefilter on the first three characters; typos still land here because
    // the first characters are usually intact ("reprot" -> "report").
    let prefilter: String = query.chars().take(3).collect();
    let mut candidates = store.candidate_files(&prefilter, 800)?;
    if candidates.is_empty() {
        candidates = store.recent_files(150)?;
    }

    for file in candidates {
        let stem = file
            .name
            .rfind('.')
            .map(|i| &file.name[..i])
            .unwrap_or(&file.name);
        let combined = format!("{} {}", file.name, file.parent);
        let base = score_text(&query, &file.name)
            .max(score_text(&query, stem))
            .max(score_text(&query, &combined) * 0.85);
        if base <= 0.0 {
            continue;
        }
        let mut score = base;
        let depth = file.path.matches(['/', '\\']).count().saturating_sub(1);
        score -= (depth as f64 * 4.0).min(60.0);
        if file.kind == "folder" {
            score += 10.0;
        }
        if file_favorites.contains(&file.path) {
            score += 240.0;
        }
        scored.push((
            score,
            Hit {
                kind: HitKind::File,
                title: file.name,
                subtitle: file.parent,
                path: file.path,
                score,
            },
        ));
    }

    if opts.include_apps {
        for app in store.apps()? {
            let stem = app
                .path
                .rsplit(['/', '\\'])
                .next()
                .and_then(|f| f.rsplit_once('.').map(|(s, _)| s).or(Some(f)))
                .unwrap_or(&app.path);
            let mut score = score_text(&query, &app.name).max(score_text(&query, stem));
            if score <= 0.0 {
                continue;
            }
            score += 30.0;
            if app_favorites.contains(&app.path) {
                score += 240.0;
            }
            scored.push((
                score,
                Hit {
                    kind: HitKind::App,
                    title: app.name,
                    subtitle: format!("Application · {}", app.source),
                    path: app.path,
                    score,
                },
            ));
        }
    }

    scored.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.title.to_lowercase().cmp(&b.1.title.to_lowercase()))
    });

    // Context pass on the shortlist only, so a large index stays cheap.
    let shortlist = (opts.limit * 4).max(16);
    scored.truncate(shortlist);
    for (score, hit) in scored.iter_mut() {
        let (count, last) = store.frecency(hit.kind.as_str(), &hit.path)?;
        *score += (count.min(20) as f64) * 18.0 + recency_boost(last);
        hit.score = *score;
    }
    scored.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.title.to_lowercase().cmp(&b.1.title.to_lowercase()))
    });
    scored.truncate(opts.limit);
    Ok(scored.into_iter().map(|(_, hit)| hit).collect())
}

fn recency_boost(last_used: u64) -> f64 {
    if last_used == 0 {
        return 0.0;
    }
    let age = now_secs().saturating_sub(last_used);
    match age {
        0..=3_600 => 140.0,
        3_601..=86_400 => 110.0,
        86_401..=604_800 => 70.0,
        604_801..=2_592_000 => 30.0,
        _ => 0.0,
    }
}

/// Scores a full query (possibly several words) against one candidate string.
pub fn score_text(query: &str, candidate: &str) -> f64 {
    let q = query.trim().to_lowercase();
    let c = candidate.to_lowercase();
    if q.is_empty() || c.is_empty() {
        return 0.0;
    }
    let parts: Vec<&str> = q.split_whitespace().collect();
    if parts.len() <= 1 {
        return score_single(&q, &c);
    }
    let mut total = 0.0;
    for part in &parts {
        let s = score_single(part, &c);
        if s <= 0.0 {
            return 0.0;
        }
        total += s;
    }
    total / parts.len() as f64 + 40.0
}

fn score_single(q: &str, c: &str) -> f64 {
    if q.is_empty() || c.is_empty() {
        return 0.0;
    }
    let c_len = c.chars().count().max(1) as f64;
    let q_len = q.chars().count() as f64;
    if c == q {
        return 1000.0;
    }
    if c.starts_with(q) {
        return 820.0 + 60.0 * (q_len / c_len);
    }
    let tokens: Vec<&str> = c
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.contains(&q) {
        return 700.0;
    }
    if c.contains(q) {
        return 560.0 + 120.0 * (q_len / c_len);
    }
    if tokens.iter().any(|t| t.starts_with(q)) {
        return 640.0;
    }
    let max_distance = if q.chars().count() <= 4 { 1 } else { 2 };
    let q_chars: Vec<char> = q.chars().collect();
    let mut best = 0.0f64;
    for token in tokens.iter().copied().chain(std::iter::once(c)) {
        let t_chars: Vec<char> = token.chars().collect();
        let d = osa_distance(&q_chars, &t_chars, max_distance);
        if d <= max_distance {
            let penalty =
                70.0 * d as f64 + 10.0 * (t_chars.len().saturating_sub(q_chars.len())) as f64;
            let s = (500.0 - penalty).max(60.0);
            if s > best {
                best = s;
            }
        }
    }
    if best > 0.0 {
        return best;
    }
    subsequence_score(q, c).unwrap_or(0.0)
}

/// Bounded optimal string alignment distance (Damerau-Levenshtein with adjacent
/// transpositions), returning `limit + 1` when the bound is exceeded.
pub fn osa_distance(a: &[char], b: &[char], limit: usize) -> usize {
    if a.len().abs_diff(b.len()) > limit {
        return limit + 1;
    }
    let mut prev2 = vec![0usize; b.len() + 1];
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut v = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(prev2[j - 2] + 1);
            }
            cur[j] = v;
        }
        std::mem::swap(&mut prev2, &mut prev);
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

fn subsequence_score(q: &str, c: &str) -> Option<f64> {
    let q_chars: Vec<char> = q.chars().collect();
    let c_chars: Vec<char> = c.chars().collect();
    if q_chars.len() < 2 || q_chars.len() > c_chars.len() {
        return None;
    }
    let mut qi = 0;
    let mut last = 0usize;
    let mut gaps = 0usize;
    for (i, ch) in c_chars.iter().enumerate() {
        if qi < q_chars.len() && *ch == q_chars[qi] {
            if qi > 0 {
                gaps += i.saturating_sub(last + 1);
            }
            last = i;
            qi += 1;
        }
    }
    if qi != q_chars.len() {
        return None;
    }
    let density = (q_chars.len() as f64 / c_chars.len() as f64).max(0.35);
    Some(((260.0 - gaps as f64 * 5.0).max(50.0)) * density + 90.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::{Cancellation, Indexer};
    use std::path::Path;

    fn seeded() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Projects/atlas")).unwrap();
        std::fs::write(dir.path().join("quarterly-report.pdf"), b"%PDF").unwrap();
        std::fs::write(dir.path().join("budget.xlsx"), b"xlsx").unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"notes").unwrap();
        std::fs::write(dir.path().join("Projects/atlas/main.rs"), b"fn main").unwrap();
        let store = Store::in_memory().unwrap();
        Indexer::new(vec![dir.path().to_path_buf()])
            .run(&store, &Cancellation::new(), &mut |_| {})
            .unwrap();
        (dir, store)
    }

    fn titles(hits: &[Hit]) -> Vec<String> {
        hits.iter().map(|h| h.title.clone()).collect()
    }

    #[test]
    fn exact_prefix_and_substring_rank_in_order() {
        assert!(score_text("notes", "notes.txt") > score_text("notes", "notes-archive.txt"));
        assert!(score_text("notes", "notes-archive.txt") > score_text("notes", "my-notes.txt"));
        assert!(score_text("notes", "my-notes.txt") > score_text("nts", "my-notes.txt"));
        assert_eq!(score_text("zzz", "notes.txt"), 0.0);
    }

    #[test]
    fn tolerates_transposed_typos() {
        assert_eq!(
            osa_distance(
                &"reprot".chars().collect::<Vec<_>>(),
                &"report".chars().collect::<Vec<_>>(),
                2
            ),
            1
        );
        assert!(score_text("reprot", "quarterly-report.pdf") > 100.0);
    }

    #[test]
    fn abbreviation_matches_by_subsequence() {
        assert!(score_text("qrp", "quarterly-report.pdf") > 0.0);
    }

    #[test]
    fn search_returns_real_indexed_paths() {
        let (dir, store) = seeded();
        let hits = search(&store, "report", SearchOptions::default()).unwrap();
        assert!(!hits.is_empty());
        assert_eq!(hits[0].title, "quarterly-report.pdf");
        assert_eq!(
            Path::new(&hits[0].path),
            dir.path().join("quarterly-report.pdf")
        );
        assert_eq!(hits[0].kind, HitKind::File);
    }

    #[test]
    fn typo_query_finds_the_file() {
        let (_dir, store) = seeded();
        let hits = search(&store, "reprot", SearchOptions::default()).unwrap();
        assert!(
            titles(&hits).iter().any(|t| t == "quarterly-report.pdf"),
            "got {:?}",
            titles(&hits)
        );
    }

    #[test]
    fn multi_word_query_uses_the_parent_path() {
        let (_dir, store) = seeded();
        let hits = search(&store, "atlas main", SearchOptions::default()).unwrap();
        assert_eq!(hits[0].title, "main.rs");
    }

    #[test]
    fn favourites_lift_a_result() {
        let (_dir, store) = seeded();
        store.toggle_favorite("file", "/nonexistent").unwrap();
        let path = store
            .candidate_files("notes", 10)
            .unwrap()
            .into_iter()
            .find(|f| f.name == "notes.txt")
            .unwrap()
            .path;
        store.toggle_favorite("file", &path).unwrap();
        let hits = search(&store, "notes", SearchOptions::default()).unwrap();
        assert_eq!(hits[0].title, "notes.txt");
        assert!(hits[0].score > 500.0);
    }

    #[test]
    fn empty_query_is_cheap_and_empty() {
        let (_dir, store) = seeded();
        assert!(search(&store, "   ", SearchOptions::default())
            .unwrap()
            .is_empty());
        assert!(search(
            &store,
            "x",
            SearchOptions {
                limit: 0,
                ..Default::default()
            }
        )
        .unwrap()
        .is_empty());
    }

    #[test]
    fn results_persist_across_store_reopen() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("persisted-evidence.txt"), b"yes").unwrap();
        let db_path = dir.path().join("index.db");
        {
            let store = Store::open(&db_path).unwrap();
            Indexer::new(vec![dir.path().to_path_buf()])
                .run(&store, &Cancellation::new(), &mut |_| {})
                .unwrap();
        }
        let reopened = Store::open(&db_path).unwrap();
        let hits = search(&reopened, "persisted", SearchOptions::default()).unwrap();
        assert_eq!(hits[0].title, "persisted-evidence.txt");
    }
}
