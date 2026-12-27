//! The Storage table's rows for what the cleanup knows about (`commands::storage`
//! keeps the original rows). Each row is the whole location; what the next
//! cleanup would take from it comes from the preview. The sidecar-junk row is
//! the exception: only what a cleanup takes, since the rest of its folder is
//! the user's. A row already counted in another one is marked `subset` and left
//! out of the totals.

use super::accounts::canonical;
use super::fs_safe::{size_of, size_of_root};
use super::breakdown::{Window, FRESH};
use super::sidecar_junk;
use super::trash::run_files;
use crate::commands::storage::StorageCategory;
use crate::db::Db;
use chrono::{DateTime, Utc};
use sqlx::Row;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use walkdir::WalkDir;

/// What the rows read from the database before the folders are walked.
struct Inputs {
    app_data: PathBuf,
    /// The sidecar-junk row: (bytes, files) a "Clean now" would take ([`junk_size`]).
    junk: (u64, u64),
    /// Live accounts: (id, config dir).
    accounts: Option<Vec<(String, PathBuf)>>,
    trashed: Vec<PathBuf>,
    /// What Compact would give back; `None` when the database cannot say.
    freeable: Option<u64>,
}

pub async fn categories(db: &Db, app_data: &Path) -> Vec<StorageCategory> {
    let accounts = sqlx::query("SELECT id, config_dir FROM claude_accounts")
        .fetch_all(db)
        .await
        .ok()
        .map(|rows| {
            rows.iter()
                .filter_map(|r| Some((r.try_get::<String, _>("id").ok()?, PathBuf::from(r.try_get::<String, _>("config_dir").ok()?))))
                .collect()
        });
    let trashed: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT r.id, p.path, r.transcript_path FROM runs r JOIN projects p ON p.id = r.project_id \
         WHERE r.deleted_at IS NOT NULL OR p.deleted_at IS NOT NULL",
    )
    .fetch_all(db)
    .await
    .unwrap_or_default();
    let freeable = freeable_bytes(db).await;
    let home = crate::home::home_dir();
    let junk = junk_size(db, home.as_deref(), &std::env::temp_dir(), Utc::now()).await;
    let inputs = Inputs {
        app_data: app_data.to_path_buf(),
        junk,
        accounts,
        trashed: trashed.into_iter().flat_map(|(id, project, transcript)| run_files(&project, &id, transcript)).collect(),
        freeable,
    };
    tokio::task::spawn_blocking(move || rows(&inputs)).await.unwrap_or_default()
}

/// The sidecars' transcripts a "Clean now" would take: the cleanup's own pick
/// (`sidecar_junk::pick`), so the row never counts a user's session, `memory/`
/// or a run's transcript in the temp folder's project. The window is the manual
/// cleanup's (not changed within the last hour): the action beside the row, and
/// a fresher file is never removed by any cleanup.
pub(super) async fn junk_size(db: &Db, home: Option<&Path>, temp: &Path, now: DateTime<Utc>) -> (u64, u64) {
    let window = Window::before(DateTime::from(SystemTime::from(now) - FRESH));
    match sidecar_junk::pick(db, home, temp, window).await {
        Ok(category) => {
            let summary = category.summary();
            (summary.bytes, summary.files)
        }
        // Like an unreadable account table: show nothing rather than the whole folder.
        Err(error) => {
            tracing::warn!(event = "storage_stats_junk_failed", error = %error);
            (0, 0)
        }
    }
}

fn row(id: &str, label: &str, description: &str, path: &str, (size_bytes, file_count): (u64, u64), subset: bool) -> StorageCategory {
    StorageCategory {
        id: id.into(),
        label: label.into(),
        description: description.into(),
        path: path.into(),
        size_bytes,
        file_count,
        subset,
        modified_at: None,
        freeable_bytes: None,
    }
}

/// The free pages SQLite keeps for reuse: what VACUUM gives back.
async fn freeable_bytes(db: &Db) -> Option<u64> {
    let pages: i64 = sqlx::query_scalar("PRAGMA freelist_count").fetch_one(db).await.ok()?;
    let size: i64 = sqlx::query_scalar("PRAGMA page_size").fetch_one(db).await.ok()?;
    u64::try_from(pages * size).ok()
}

/// The newest mtime of the files under `path` (or of `path` itself).
fn newest_of(path: &Path) -> Option<SystemTime> {
    WalkDir::new(path)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| !e.file_type().is_dir())
        .filter_map(|e| e.metadata().ok()?.modified().ok())
        .max()
}

/// [`newest_of`] for `dir` without its child `skip`, as [`size_except`] counts it.
fn newest_except(dir: &Path, skip: &str) -> Option<SystemTime> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|part| part.file_name() != skip).filter_map(|part| newest_of(&part.path())).max()
}

fn rfc3339(t: SystemTime) -> String {
    chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339()
}

fn add((a, b): (u64, u64), (c, d): (u64, u64)) -> (u64, u64) {
    (a + c, b + d)
}

/// Claude account folders under `accounts_root`: (deleted accounts' whole
/// folders, live accounts' everything but the transcripts in `projects/`,
/// which are a row of their own).
pub(super) fn account_sizes(accounts_root: &Path, live: &[(String, PathBuf)]) -> ((u64, u64), (u64, u64)) {
    let (mut deleted, mut other) = ((0, 0), (0, 0));
    for (dir, is_live) in account_dirs(accounts_root, live) {
        if is_live {
            other = add(other, size_except(&dir, "projects"));
        } else {
            deleted = add(deleted, size_of(&dir));
        }
    }
    (deleted, other)
}

/// The folders under `accounts_root`, each with whether a live account owns it.
fn account_dirs(accounts_root: &Path, live: &[(String, PathBuf)]) -> Vec<(PathBuf, bool)> {
    let live_ids: HashSet<&str> = live.iter().map(|(id, _)| id.as_str()).collect();
    let live_dirs: HashSet<PathBuf> = live.iter().map(|(_, dir)| canonical(dir)).collect();
    std::fs::read_dir(accounts_root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_dir()))
        .map(|entry| {
            let dir = entry.path();
            let is_live = live_ids.contains(entry.file_name().to_string_lossy().as_ref()) || live_dirs.contains(&canonical(&dir));
            (dir, is_live)
        })
        .collect()
}

/// Newest change in the live accounts' folders, transcripts left out as in [`account_sizes`].
fn account_other_newest(accounts_root: &Path, live: &[(String, PathBuf)]) -> Option<SystemTime> {
    account_dirs(accounts_root, live).into_iter().filter(|(_, is_live)| *is_live).filter_map(|(dir, _)| newest_except(&dir, "projects")).max()
}

/// `dir` without its child `skip`.
fn size_except(dir: &Path, skip: &str) -> (u64, u64) {
    std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|part| part.file_name() != skip).fold((0, 0), |sum, part| add(sum, size_of(&part.path())))
}

/// The Codex account folders without their rollouts (`<home>/sessions`), which
/// the Codex rows count.
pub(super) fn codex_accounts_size(app_data: &Path) -> (u64, u64) {
    let root = app_data.join("codex-accounts");
    std::fs::read_dir(&root).into_iter().flatten().flatten().fold((0, 0), |sum, entry| {
        let part = if entry.file_type().is_ok_and(|t| t.is_dir()) { size_except(&entry.path(), "sessions") } else { size_of(&entry.path()) };
        add(sum, part)
    })
}

/// Newest change in the Codex account folders, rollouts left out as in [`codex_accounts_size`].
fn codex_accounts_newest(app_data: &Path) -> Option<SystemTime> {
    let root = app_data.join("codex-accounts");
    std::fs::read_dir(&root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| if entry.file_type().is_ok_and(|t| t.is_dir()) { newest_except(&entry.path(), "sessions") } else { newest_of(&entry.path()) })
        .max()
}

const DATABASE_FILES: [&str; 3] = ["data.db", "data.db-wal", "data.db-shm"];

/// The database with its WAL and shared-memory files.
pub(super) fn database_size(app_data: &Path) -> (u64, u64) {
    DATABASE_FILES
        .iter()
        .filter_map(|f| std::fs::metadata(app_data.join(f)).ok())
        .fold((0, 0), |(bytes, files), m| (bytes + m.len(), files + 1))
}

fn database_newest(app_data: &Path) -> Option<SystemTime> {
    DATABASE_FILES.iter().filter_map(|f| std::fs::metadata(app_data.join(f)).ok()?.modified().ok()).max()
}

fn rows(inputs: &Inputs) -> Vec<StorageCategory> {
    let data = &inputs.app_data;
    let live = inputs.accounts.clone().unwrap_or_default();
    // An unreadable account table shows no deleted account.
    let (deleted, other) = if inputs.accounts.is_some() { account_sizes(&data.join("claude-accounts"), &live) } else { ((0, 0), (0, 0)) };

    let trash = inputs.trashed.iter().fold((0, 0), |sum, f| add(sum, size_of(f)));
    let database = database_size(data);

    let mut out = vec![
        row("app_logs", "App logs", "Puppeteer's own log, one file per day. Days older than the auto-clean age are removed; today's file never is.", "<app data>/logs", size_of_root(&data.join("logs")), false),
        row("pastes", "Pastes saved as files", "Long pastes kept as files for a session. They go with their session; only those whose session is gone are cleaned.", "<app data>/pastes", size_of_root(&data.join("pastes")), false),
        row("worktrees", "Worker worktrees", "Copies of a project a Conductor worker ran in. Cleaned only when the worker finished long ago and everything it did is committed and merged.", "<app data>/worktrees", size_of_root(&data.join("worktrees")), false),
        row("trash", "Sessions in the Trash", "Logs and transcripts of sessions and projects in the Trash (already counted above). Purged once they have been in the Trash longer than the auto-clean age.", "Trash", trash, true),
        row("deleted_accounts", "Deleted Claude accounts", "Folders of Claude accounts that were removed. Cleaned unless a session's transcript is still inside.", "<app data>/claude-accounts", deleted, false),
        row("sidecar_junk", "Model check / translate transcripts", "Transcripts the model check and translation left in the temp folder's project (already counted in Claude CLI sessions). Never resumed.", "~/.claude/projects/<temp folder>", inputs.junk, true),
        row("account_other", "Claude account settings and caches", "Everything in the managed Claude accounts except transcripts: plugins, backups, shell snapshots, caches. Shown only.", "<app data>/claude-accounts", other, false),
        row("codex_accounts", "Codex accounts", "Managed Codex account folders, without their sessions (counted in Codex CLI sessions). Shown only.", "<app data>/codex-accounts", codex_accounts_size(data), false),
        row("database", "Database", "Puppeteer's database. Compact it to give back the space of deleted rows.", "<app data>/data.db", database, false),
    ];
    // The view-only rows also say when they last changed; the database what Compact frees.
    for c in &mut out {
        let newest = match c.id.as_str() {
            "worktrees" => newest_of(&data.join("worktrees")),
            "account_other" if inputs.accounts.is_some() => account_other_newest(&data.join("claude-accounts"), &live),
            "codex_accounts" => codex_accounts_newest(data),
            "database" => {
                c.freeable_bytes = inputs.freeable;
                database_newest(data)
            }
            _ => continue,
        };
        c.modified_at = newest.map(rfc3339);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage_cleanup::fs_safe::tests::{temp_dir, write};

    fn get<'a>(rows: &'a [StorageCategory], id: &str) -> &'a StorageCategory {
        rows.iter().find(|r| r.id == id).unwrap()
    }

    #[test]
    fn each_row_sizes_its_own_location() {
        let base = temp_dir("stats");
        let data = base.join("data");
        for rel in ["logs/puppeteer.log.2026-11-01", "pastes/r1/p.txt", "worktrees/w1/a.txt", "codex-accounts/c1/auth.json", "data.db", "data.db-wal"] {
            write(&data.join(rel));
        }
        write(&data.join("claude-accounts/live/projects/p/s.jsonl"));
        write(&data.join("codex-accounts/c1/sessions/2026/11/01/rollout-x.jsonl"));
        write(&data.join("claude-accounts/live/plugins/x.json"));
        write(&data.join("claude-accounts/live/.claude.json"));
        write(&data.join("claude-accounts/gone/.claude.json"));
        write(&data.join("claude-accounts/gone/projects/p/s.jsonl"));
        write(&base.join("proj/.puppeteer/runs/r9.log"));
        let inputs = Inputs {
            app_data: data.clone(),
            junk: (1, 1),
            accounts: Some(vec![("live".into(), data.join("claude-accounts/live"))]),
            trashed: run_files(&base.join("proj").to_string_lossy(), "r9", None),
            freeable: Some(4096),
        };
        let rows = rows(&inputs);
        for (id, files) in [("app_logs", 1), ("pastes", 1), ("worktrees", 1), ("codex_accounts", 1), ("database", 2), ("deleted_accounts", 2), ("account_other", 2), ("sidecar_junk", 1), ("trash", 1)] {
            assert_eq!(get(&rows, id).file_count, files, "{id}");
        }
        assert!(get(&rows, "trash").subset && get(&rows, "sidecar_junk").subset);
        assert_eq!(get(&rows, "database").freeable_bytes, Some(4096));
        assert_eq!(get(&rows, "worktrees").freeable_bytes, None);
        std::fs::remove_dir_all(&base).unwrap();
    }

    fn touch(path: &Path, secs: u64) -> SystemTime {
        write(path);
        let at = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs);
        std::fs::File::options().write(true).open(path).unwrap().set_modified(at).unwrap();
        at
    }

    #[test]
    fn view_only_rows_show_their_newest_file_without_the_excluded_folders() {
        let base = temp_dir("stats-mtime");
        let data = base.join("data");
        let plugin = touch(&data.join("claude-accounts/live/plugins/x.json"), 1_700_000_000);
        touch(&data.join("claude-accounts/live/projects/p/s.jsonl"), 1_800_000_000);
        touch(&data.join("claude-accounts/gone/.claude.json"), 1_800_000_000);
        let auth = touch(&data.join("codex-accounts/c1/auth.json"), 1_700_000_100);
        touch(&data.join("codex-accounts/c1/sessions/2026/11/01/rollout-x.jsonl"), 1_800_000_000);
        touch(&data.join("worktrees/w1/a.txt"), 1_700_000_200);
        let edit = touch(&data.join("worktrees/w1/src/b.txt"), 1_700_000_300);
        let wal = touch(&data.join("data.db-wal"), 1_700_000_400);
        touch(&data.join("data.db"), 1_700_000_000);
        let inputs = Inputs {
            app_data: data.clone(),
            junk: (0, 0),
            accounts: Some(vec![("live".into(), data.join("claude-accounts/live"))]),
            trashed: Vec::new(),
            freeable: None,
        };
        let rows = rows(&inputs);
        for (id, at) in [("account_other", plugin), ("codex_accounts", auth), ("worktrees", edit), ("database", wal)] {
            assert_eq!(get(&rows, id).modified_at, Some(rfc3339(at)), "{id}");
        }
        assert_eq!(get(&rows, "app_logs").modified_at, None);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn an_empty_location_has_no_last_change() {
        let base = temp_dir("stats-empty");
        let inputs = Inputs { app_data: base.clone(), junk: (0, 0), accounts: Some(Vec::new()), trashed: Vec::new(), freeable: None };
        let rows = rows(&inputs);
        for id in ["account_other", "codex_accounts", "worktrees", "database"] {
            assert_eq!(get(&rows, id).modified_at, None, "{id}");
        }
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// Dropped rows leave free pages; that is what Compact gives back.
    #[tokio::test]
    async fn freeable_bytes_are_the_free_pages() {
        let base = temp_dir("stats-freelist");
        let db = crate::db::init_db(&base.join("data.db")).await.unwrap();
        sqlx::query("CREATE TABLE filler (b BLOB)").execute(&db).await.unwrap();
        for _ in 0..64 {
            sqlx::query("INSERT INTO filler VALUES (zeroblob(8192))").execute(&db).await.unwrap();
        }
        sqlx::query("DROP TABLE filler").execute(&db).await.unwrap();
        let pages: i64 = sqlx::query_scalar("PRAGMA freelist_count").fetch_one(&db).await.unwrap();
        let size: i64 = sqlx::query_scalar("PRAGMA page_size").fetch_one(&db).await.unwrap();
        assert!(pages > 0);
        assert_eq!(freeable_bytes(&db).await, Some((pages * size) as u64));
        db.close().await;
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn an_unreadable_account_table_shows_no_deleted_account() {
        let base = temp_dir("stats-no-db");
        write(&base.join("claude-accounts/a/.claude.json"));
        let inputs = Inputs { app_data: base.clone(), junk: (0, 0), accounts: None, trashed: Vec::new(), freeable: None };
        assert_eq!(get(&rows(&inputs), "deleted_accounts").file_count, 0);
        std::fs::remove_dir_all(&base).unwrap();
    }
}
