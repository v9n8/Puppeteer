//! "Re-sync" a session (#19, RT-16): rebuild its log (`.puppeteer/runs/<id>.log`) from the
//! engine's transcript now — the watcher and the project-open reconcile only follow a
//! transcript that grew, and only after their guards (`sessions::upsert_session_run_core`).
//!
//! The transcript is the copy the run follows (RT-01 `pick_claude_transcript`: its
//! `transcript_path`, or a copy whose last entry is later); a Codex thread's tracked rollout, else
//! the full one found. A running session is refused: its live stream owns the log.
//! When the copy the run follows has not grown past what was last mirrored (RT-52), nothing
//! is rebuilt and the outcome says `unchanged`. Otherwise the rebuild replaces the whole log:
//! quote sets and answer durations of matched turns are carried over (`app_carry`, RT-53),
//! other lines only the app wrote (stderr, its own notes) go, and bookmarks placed by
//! position may move: the UI asks first.

use std::path::{Path, PathBuf};

use serde::Serialize;
use sqlx::Row;
use tauri::State;

use crate::commands::codex_sessions::{codex_session_file_in, codex_sessions_roots, parse_codex_rollout};
use crate::commands::sessions::{
    claude_sessions_dirs, parse_transcript, pick_claude_transcript, upsert_session_run_core, SyncOutcome,
};
use crate::db::Db;
use crate::runs::RunRegistry;

/// What a re-sync did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResyncOutcome {
    /// The transcript the log was rebuilt from.
    pub transcript_path: String,
    /// Nothing new to bring in: the log and the run were left as they were.
    pub unchanged: bool,
}

/// Where to look for transcripts (the stores of this machine, or a test's folders).
pub(crate) struct Stores {
    pub claude_dirs: Vec<PathBuf>,
    pub codex_roots: Vec<PathBuf>,
}

/// Rebuild `run_id`'s log from its transcript (see the module docs).
pub(crate) async fn resync(db: &Db, registry: &RunRegistry, run_id: &str, stores: &Stores) -> Result<ResyncOutcome, String> {
    // Not while a merge removes this card (RT-58): it would write a log and a usage row
    // for a run that is gone. Taken before the row is read, held until the rebuild ends.
    let walks = crate::commands::session_continuation::sync_guard().await;
    let row = sqlx::query(
        "SELECT r.status, r.session_id, r.engine, r.transcript_path, r.transcript_synced_size, r.project_id, p.name AS project_name, \
                p.path AS project_path, r.session_cwd \
         FROM runs r JOIN projects p ON p.id = r.project_id WHERE r.id = ? AND r.deleted_at IS NULL",
    )
    .bind(run_id)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?
    .ok_or("Session not found")?;
    let status: String = row.get("status");
    if status == "running" || registry.lock().await.contains_key(run_id) {
        return Err("The session is running: re-sync it once the turn has finished".into());
    }
    let session_id: String = row
        .get::<Option<String>, _>("session_id")
        .ok_or("This session has no engine transcript yet")?;
    let engine: String = row.get("engine");
    let tracked: Option<String> = row.get("transcript_path");
    let tracked = tracked.as_deref().map(Path::new);
    let project_id: String = row.get("project_id");
    let project_name: String = row.get("project_name");
    let project_path: String = row.get("project_path");
    let cwd: String = row.get::<Option<String>, _>("session_cwd").unwrap_or_else(|| project_path.clone());

    let codex = engine == "codex";
    let file = if codex {
        tracked
            .filter(|p| p.is_file())
            .map(Path::to_path_buf)
            .or_else(|| codex_session_file_in(&stores.codex_roots, &session_id))
    } else {
        pick_claude_transcript(&stores.claude_dirs, &session_id, tracked, None)
    }
    .ok_or("The session's transcript was not found on this machine")?;

    // The copy the run follows has not grown since the app last mirrored or wrote it
    // (transcripts are append-only): a rebuild would bring nothing and only drop what the
    // app's log alone holds. Another copy, or an unknown size, says nothing: rebuilt.
    let synced_size: Option<i64> = row.get("transcript_synced_size");
    let log = crate::data_root::get().runs_dir(&project_path).join(format!("{run_id}.log"));
    let size = std::fs::metadata(&file).ok().map(|m| m.len() as i64);
    let not_grown = size.zip(synced_size).is_some_and(|(n, s)| n <= s);
    if tracked == Some(file.as_path()) && not_grown && log.is_file() {
        tracing::info!(event = "run_resync_unchanged", run_id, transcript = %file.display());
        // A session synced before the CLI's window was read gets it now; a stale one of
        // ours gets the window the CLI reports today.
        if !codex {
            crate::commands::claude_window_reading::ensure(db, run_id).await;
        }
        return Ok(ResyncOutcome { transcript_path: file.to_string_lossy().into_owned(), unchanged: true });
    }
    // A warm process holds the run's pre-resync state: the next turn spawns anew.
    crate::runs::warm_idle::discard(registry, run_id).await;

    let parse = if codex { parse_codex_rollout } else { parse_transcript };
    let outcome = upsert_session_run_core(
        db,
        &project_id,
        &project_name,
        &project_path,
        &cwd,
        &session_id,
        &engine,
        &file,
        parse,
        false,
        true,
    )
    .await?;
    drop(walks);
    match outcome {
        SyncOutcome::Updated(id) if id == run_id => {
            // The rebuilt log has no context reading: the rollout's last one goes back in,
            // or the window the Claude CLI reports.
            if codex {
                crate::commands::codex_rollout_reading::ensure(db, run_id).await;
            } else {
                crate::commands::claude_window_reading::ensure(db, run_id).await;
            }
            tracing::info!(event = "run_resynced", run_id, transcript = %file.display());
            Ok(ResyncOutcome { transcript_path: file.to_string_lossy().into_owned(), unchanged: false })
        }
        _ => Err("The transcript could not be read for this session".into()),
    }
}

/// Rebuild a session's log from its engine transcript.
#[tauri::command]
pub async fn resync_run(
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    run_id: String,
) -> Result<ResyncOutcome, String> {
    let db = db.inner();
    // The folder the session was started in names its transcript folders.
    let cwd: Option<String> = sqlx::query_scalar(
        "SELECT COALESCE(r.session_cwd, p.path) FROM runs r JOIN projects p ON p.id = r.project_id WHERE r.id = ?",
    )
    .bind(&run_id)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?;
    let stores = Stores {
        claude_dirs: match cwd {
            Some(cwd) => claude_sessions_dirs(db, &cwd).await,
            None => Vec::new(),
        },
        codex_roots: codex_sessions_roots(db).await,
    };
    resync(db, registry.inner(), &run_id, &stores).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::SqlitePool;
    use std::fs;

    fn exchange(cwd: &str, prompt: &str, reply: &str) -> String {
        let user = serde_json::json!({"type": "user", "cwd": cwd, "message": {"role": "user", "content": prompt}});
        let assistant = serde_json::json!({"type": "assistant", "cwd": cwd, "message": {"role": "assistant", "content": [{"type": "text", "text": reply}]}});
        format!("{user}\n{assistant}\n")
    }

    /// An exchange whose entries carry a `uuid` and a `timestamp`: which copy is later is read from them.
    fn stamped(cwd: &str, prompt: &str, at: &str) -> String {
        let user = serde_json::json!({"type": "user", "cwd": cwd, "uuid": format!("u-{at}"), "timestamp": at, "message": {"role": "user", "content": prompt}});
        let assistant = serde_json::json!({"type": "assistant", "cwd": cwd, "uuid": format!("a-{at}"), "timestamp": at, "message": {"role": "assistant", "content": [{"type": "text", "text": "ok"}]}});
        format!("{user}\n{assistant}\n")
    }

    /// A project with an account and a home transcript store, and the app's log of run `r1`.
    struct Fixture {
        root: PathBuf,
        cwd: String,
        home: PathBuf,
        account: PathBuf,
        log: PathBuf,
        db: SqlitePool,
    }

    const APP_LOG: &str = "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"turn one\"},\"quote_set\":\"q1\"}\n\
                           {\"type\":\"result\",\"duration_ms\":4200}\n";

    async fn fixture() -> Fixture {
        let root = std::env::temp_dir().join(format!("puppeteer-resync-{}", uuid::Uuid::new_v4()));
        let project = root.join("proj");
        let cwd = project.to_str().unwrap().to_string();
        let home = root.join("home");
        let account = root.join("account");
        for d in [&project.join(".puppeteer").join("runs"), &home, &account] {
            fs::create_dir_all(d).unwrap();
        }
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', ?, 'c')")
            .bind(&cwd)
            .execute(&db)
            .await
            .unwrap();
        let log = project.join(".puppeteer").join("runs").join("r1.log");
        fs::write(&log, APP_LOG).unwrap();
        Fixture { root, cwd, home, account, log, db }
    }

    impl Fixture {
        async fn add_run(&self, engine: &str, tracked: &Path, synced_size: Option<i64>) {
            sqlx::query(
                "INSERT INTO runs (id, project_id, type, status, engine, session_id, transcript_path, transcript_synced_size, created_at)
                 VALUES ('r1', 'p1', 'session', 'done', ?, 's1', ?, ?, 'c')",
            )
            .bind(engine)
            .bind(tracked.to_str().unwrap())
            .bind(synced_size)
            .execute(&self.db)
            .await
            .unwrap();
        }

        async fn synced_size(&self) -> Option<i64> {
            sqlx::query_scalar("SELECT transcript_synced_size FROM runs WHERE id = 'r1'").fetch_one(&self.db).await.unwrap()
        }

        fn stores(&self) -> Stores {
            Stores { claude_dirs: vec![self.home.clone(), self.account.clone()], codex_roots: Vec::new() }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[tokio::test]
    async fn a_tracked_copy_that_did_not_grow_leaves_the_log_and_the_run_as_they_were() {
        let f = fixture().await;
        let tracked = f.account.join("s1.jsonl");
        let turns = exchange(&f.cwd, "turn one", "ok one");
        fs::write(&tracked, &turns).unwrap();
        let registry = crate::runs::new_registry();

        // Same size as last mirrored / written by the app, then a smaller one (an older state).
        for synced in [turns.len() as i64, turns.len() as i64 + 100] {
            sqlx::query("DELETE FROM runs").execute(&f.db).await.unwrap();
            f.add_run("claude", &tracked, Some(synced)).await;
            let out = resync(&f.db, &registry, "r1", &f.stores()).await.unwrap();
            assert!(out.unchanged, "synced at {synced}");
            assert_eq!(out.transcript_path, tracked.to_string_lossy());
            assert_eq!(fs::read_to_string(&f.log).unwrap(), APP_LOG);
            assert_eq!(f.synced_size().await, Some(synced));
        }

        // No log to keep: rebuilt.
        fs::remove_file(&f.log).unwrap();
        let out = resync(&f.db, &registry, "r1", &f.stores()).await.unwrap();
        assert!(!out.unchanged);
        assert!(fs::read_to_string(&f.log).unwrap().contains("ok one"));
    }

    /// A merge in progress may be removing this card: the Re-sync waits until it ends.
    #[tokio::test]
    async fn a_resync_waits_for_a_merge_in_progress() {
        let f = fixture().await;
        let tracked = f.account.join("s1.jsonl");
        fs::write(&tracked, exchange(&f.cwd, "turn one", "ok one")).unwrap();
        f.add_run("claude", &tracked, None).await;
        let registry = crate::runs::new_registry();
        let merge = crate::commands::session_continuation::hold_walks().await;
        let wait = std::time::Duration::from_millis(300);
        assert!(tokio::time::timeout(wait, resync(&f.db, &registry, "r1", &f.stores())).await.is_err());
        assert_eq!(fs::read_to_string(&f.log).unwrap(), APP_LOG);
        drop(merge);
        assert!(!resync(&f.db, &registry, "r1", &f.stores()).await.unwrap().unchanged);
    }

    #[tokio::test]
    async fn a_grown_copy_or_an_unknown_mirrored_size_is_rebuilt() {
        let f = fixture().await;
        let tracked = f.account.join("s1.jsonl");
        let first = exchange(&f.cwd, "turn one", "ok one");
        fs::write(&tracked, first.clone() + &exchange(&f.cwd, "progress so far?", "halfway")).unwrap();
        let registry = crate::runs::new_registry();

        f.add_run("claude", &tracked, Some(first.len() as i64)).await;
        let out = resync(&f.db, &registry, "r1", &f.stores()).await.unwrap();
        assert!(!out.unchanged);
        assert!(fs::read_to_string(&f.log).unwrap().contains("progress so far?"));
        let grown = fs::metadata(&tracked).unwrap().len() as i64;
        assert_eq!(f.synced_size().await, Some(grown));

        // Never mirrored from a transcript: the size says nothing, so it is rebuilt as before.
        fs::write(&f.log, APP_LOG).unwrap();
        sqlx::query("UPDATE runs SET transcript_synced_size = NULL").execute(&f.db).await.unwrap();
        let out = resync(&f.db, &registry, "r1", &f.stores()).await.unwrap();
        assert!(!out.unchanged);
        assert!(fs::read_to_string(&f.log).unwrap().contains("halfway"));
    }

    #[tokio::test]
    async fn another_later_copy_is_rebuilt_from_whatever_its_size() {
        let f = fixture().await;
        let tracked = f.account.join("s1.jsonl");
        let home_copy = f.home.join("s1.jsonl");
        let turns = stamped(&f.cwd, "turn one", "2026-12-01T10:00:00Z");
        fs::write(&tracked, &turns).unwrap();
        // Shorter than the tracked copy, but its last entry is later (RT-01): the run moves to it.
        fs::write(&home_copy, stamped(&f.cwd, "cli", "2026-12-02T10:00:00Z")).unwrap();
        assert!(fs::metadata(&home_copy).unwrap().len() < turns.len() as u64);
        f.add_run("claude", &tracked, Some(turns.len() as i64)).await;
        let registry = crate::runs::new_registry();

        let out = resync(&f.db, &registry, "r1", &f.stores()).await.unwrap();
        assert!(!out.unchanged);
        assert_eq!(out.transcript_path, home_copy.to_string_lossy());
        let text = fs::read_to_string(&f.log).unwrap();
        assert!(text.contains("cli") && !text.contains("turn one"), "{text}");
    }

    #[tokio::test]
    async fn a_codex_rollout_that_did_not_grow_is_left_as_is() {
        let f = fixture().await;
        let rollout = f.account.join("rollout-s1.jsonl");
        let lines = [
            serde_json::json!({"type": "session_meta", "payload": {"cwd": f.cwd, "id": "s1"}}),
            serde_json::json!({"type": "event_msg", "payload": {"type": "user_message", "message": "turn one"}}),
            serde_json::json!({"type": "event_msg", "payload": {"type": "agent_message", "message": "ok one"}}),
        ];
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        fs::write(&rollout, &text).unwrap();
        f.add_run("codex", &rollout, Some(text.len() as i64)).await;
        let registry = crate::runs::new_registry();

        let out = resync(&f.db, &registry, "r1", &f.stores()).await.unwrap();
        assert!(out.unchanged);
        assert_eq!(fs::read_to_string(&f.log).unwrap(), APP_LOG);

        // Once it grew, the rollout is mirrored again.
        let more = serde_json::json!({"type": "event_msg", "payload": {"type": "user_message", "message": "from the cli"}});
        fs::write(&rollout, format!("{text}{more}\n")).unwrap();
        let out = resync(&f.db, &registry, "r1", &f.stores()).await.unwrap();
        assert!(!out.unchanged);
        assert!(fs::read_to_string(&f.log).unwrap().contains("from the cli"));
    }

    #[tokio::test]
    async fn a_running_or_unknown_session_is_refused() {
        let f = fixture().await;
        let tracked = f.account.join("s1.jsonl");
        let turns = exchange(&f.cwd, "turn one", "ok one");
        fs::write(&tracked, &turns).unwrap();
        f.add_run("claude", &tracked, Some(0)).await;
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, engine, session_id, transcript_path, transcript_synced_size, created_at)
             VALUES ('r2', 'p1', 'session', 'done', 'claude', NULL, NULL, NULL, 'c')",
        )
        .execute(&f.db)
        .await
        .unwrap();
        let registry = crate::runs::new_registry();

        // Running: refused with the same words, the log untouched.
        fs::write(&f.log, "live\n").unwrap();
        sqlx::query("UPDATE runs SET status = 'running' WHERE id = 'r1'").execute(&f.db).await.unwrap();
        assert_eq!(
            resync(&f.db, &registry, "r1", &f.stores()).await.unwrap_err(),
            "The session is running: re-sync it once the turn has finished"
        );
        sqlx::query("UPDATE runs SET status = 'done' WHERE id = 'r1'").execute(&f.db).await.unwrap();
        assert_eq!(fs::read_to_string(&f.log).unwrap(), "live\n");

        // No session id, no transcript, or no such session: refused.
        assert!(resync(&f.db, &registry, "r2", &f.stores()).await.is_err());
        assert!(resync(&f.db, &registry, "missing", &f.stores()).await.is_err());
        let empty = Stores { claude_dirs: Vec::new(), codex_roots: Vec::new() };
        fs::remove_file(&tracked).unwrap();
        assert!(resync(&f.db, &registry, "r1", &empty).await.unwrap_err().contains("not found"));
    }
}
