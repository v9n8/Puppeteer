//! A session synced from the CLI (`runs.mirrored = 1`) belongs to the CLI: the app
//! only reads its transcript. Resuming it would make the app and the CLI write two
//! diverging copies of the same engine session, so every path that could spawn an
//! engine on such a run refuses here, and the user forks it instead.
//!
//! Resume and start call [`refuse`] right after taking the run claim: dropping the
//! claim on the error closes it, and nothing else has been read or written yet.

use crate::db::Db;

/// The code the desktop maps to its message and the phone gets as the refusal reason.
pub(crate) const MIRRORED_FORK_REQUIRED_CODE: &str = "mirrored_fork_required";
/// `<code>: <detail>`, the shape of the other coded backend errors.
pub(crate) const MIRRORED_FORK_REQUIRED: &str =
    "mirrored_fork_required: this session is synced from the CLI; fork it to continue in the app";

/// Whether `run_id` was synced from the CLI. A missing row is not: the caller's
/// own read of the run reports it.
pub(crate) async fn is_mirrored(db: &Db, run_id: &str) -> Result<bool, String> {
    let mirrored: Option<i64> = sqlx::query_scalar("SELECT mirrored FROM runs WHERE id = ?")
        .bind(run_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(mirrored.is_some_and(|m| m != 0))
}

/// [`MIRRORED_FORK_REQUIRED`] for a synced run, before anything spawns on it.
pub(crate) async fn refuse(db: &Db, run_id: &str) -> Result<(), String> {
    match is_mirrored(db, run_id).await? {
        true => Err(MIRRORED_FORK_REQUIRED.to_string()),
        false => Ok(()),
    }
}

/// [`refuse`] for an automatic send, which also writes into a live sidecar without
/// resuming: logged, since nobody asked for this turn and nobody sees the error.
pub(crate) async fn skip_auto_send(db: &Db, run_id: &str) -> Result<(), String> {
    if !is_mirrored(db, run_id).await? {
        return Ok(());
    }
    tracing::info!(event = "auto_send_skipped_mirrored", run_id = %run_id);
    Err(MIRRORED_FORK_REQUIRED.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::{claim, new_registry};
    use sha2::{Digest, Sha256};
    use std::sync::{Arc, Mutex};

    async fn db_with_runs() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', '/tmp/p1', 'c')")
            .execute(&db)
            .await
            .unwrap();
        for (id, mirrored) in [("synced", 1), ("app", 0)] {
            sqlx::query(
                "INSERT INTO runs (id, project_id, type, status, engine, created_at, session_id, transcript_path,
                                   transcript_synced_size, last_activity_at, mirrored)
                 VALUES (?, 'p1', 'session', 'done', 'claude', 'c', ?, ?, 42, '2026-12-23T10:00:00Z', ?)",
            )
            .bind(id)
            .bind(format!("s-{id}"))
            .bind(format!("/tmp/{id}.jsonl"))
            .bind(mirrored)
            .execute(&db)
            .await
            .unwrap();
        }
        db
    }

    type Row = (String, Option<String>, Option<String>, Option<i64>, Option<String>);

    async fn row_of(db: &Db, id: &str) -> Row {
        sqlx::query_as("SELECT status, session_id, transcript_path, transcript_synced_size, last_activity_at FROM runs WHERE id = ?")
            .bind(id)
            .fetch_one(db)
            .await
            .unwrap()
    }

    async fn run_count(db: &Db) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM runs").fetch_one(db).await.unwrap()
    }

    #[tokio::test]
    async fn a_synced_run_is_refused_and_any_other_is_not() {
        let db = db_with_runs().await;
        assert_eq!(refuse(&db, "synced").await, Err(MIRRORED_FORK_REQUIRED.to_string()));
        assert!(MIRRORED_FORK_REQUIRED.starts_with(&format!("{MIRRORED_FORK_REQUIRED_CODE}: ")));
        assert_eq!(refuse(&db, "app").await, Ok(()));
        assert_eq!(refuse(&db, "missing").await, Ok(()), "the caller's own read reports a missing run");
        assert_eq!(is_mirrored(&db, "synced").await, Ok(true));
        assert_eq!(is_mirrored(&db, "app").await, Ok(false));
    }

    /// The refusal runs under the claim like resume does (`take` then `refuse(..)?`):
    /// the run is free again, and its row and transcript are as they were.
    #[tokio::test]
    async fn a_refusal_leaves_the_claim_the_row_and_the_transcript_as_they_were() {
        let db = db_with_runs().await;
        let dir = std::env::temp_dir().join(format!("puppeteer-mirrored-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let transcript = dir.join("synced.jsonl");
        std::fs::write(&transcript, "{\"type\":\"user\"}\n").unwrap();
        sqlx::query("UPDATE runs SET transcript_path = ? WHERE id = 'synced'")
            .bind(transcript.to_string_lossy().as_ref())
            .execute(&db)
            .await
            .unwrap();
        let file = |p: &std::path::Path| {
            let meta = std::fs::metadata(p).unwrap();
            (meta.len(), meta.modified().unwrap(), Sha256::digest(std::fs::read(p).unwrap()).to_vec())
        };
        let (row, before) = (row_of(&db, "synced").await, file(&transcript));
        let registry = new_registry();

        let resume = async {
            let _claim = claim::take(&registry, "synced").await?;
            refuse(&db, "synced").await?;
            Ok::<(), String>(())
        };

        assert_eq!(resume.await, Err(MIRRORED_FORK_REQUIRED.to_string()));
        assert!(claim::take(&registry, "synced").await.is_ok(), "the claim was released");
        assert_eq!(row_of(&db, "synced").await, row);
        assert_eq!(file(&transcript), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[derive(Clone, Default)]
    struct Lines(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Lines {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn an_automatic_send_to_a_synced_run_is_skipped_and_logged() {
        let db = db_with_runs().await;
        let lines = Lines::default();
        let writer = lines.clone();
        let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
        let _guard = tracing::subscriber::set_default(subscriber);
        let runs = run_count(&db).await;

        assert_eq!(skip_auto_send(&db, "synced").await, Err(MIRRORED_FORK_REQUIRED.to_string()));
        assert_eq!(skip_auto_send(&db, "app").await, Ok(()));

        assert_eq!(run_count(&db).await, runs, "no run was created");
        let log = String::from_utf8_lossy(&lines.0.lock().unwrap()).to_string();
        let skipped: Vec<_> = log.lines().filter(|l| l.contains("auto_send_skipped_mirrored")).collect();
        assert_eq!(skipped.len(), 1, "{log}");
        assert!(skipped[0].contains("INFO") && skipped[0].contains("run_id=synced"), "{}", skipped[0]);
    }

    fn body_of(src: &str, head: &str, end: &str) -> String {
        let from = src.find(head).unwrap_or_else(|| panic!("missing {head}"));
        let rest = &src[from..];
        rest[..rest.find(end).unwrap_or(rest.len())].to_string()
    }

    /// `at` comes after `after` and before every one of `before` in `body`.
    fn placed(body: &str, at: &str, after: &str, before: &[&str]) {
        let guard = body.find(at).unwrap_or_else(|| panic!("missing {at}"));
        assert_eq!(body.matches(at).count(), 1, "{at}");
        assert!(body.find(after).unwrap_or_else(|| panic!("missing {after}")) < guard, "{at} after {after}");
        for later in before {
            let first = body.find(later).unwrap_or_else(|| panic!("missing {later}"));
            assert!(guard < first, "{at} before {later}");
        }
    }

    /// Resume and start need an AppHandle (no mock runtime here), so check in the
    /// source that each refuses a synced run right after its claim, before the
    /// model, account and budget checks, any row read or write, transcript copy or spawn.
    #[test]
    fn resume_and_start_refuse_a_synced_run_before_anything_else() {
        let resume = include_str!("../commands/runs/resume.rs").replace("\r\n", "\n");
        let start = include_str!("../commands/runs/start.rs").replace("\r\n", "\n");
        placed(
            &body_of(&resume, "pub(crate) async fn resume_run_with(", "\n}\n"),
            "crate::runs::mirrored_guard::refuse(db.inner(), &run_id).await?;",
            "let claim = crate::runs::claim::take(&registry, &run_id).await?;",
            &[
                "sqlx::query",
                "checked_model(",
                "effective_run_claude_account(",
                "enforce_budget(",
                "mirror_claude_transcript_for_account(",
                ".spawn()",
                "crate::runs::launch_cancel::register(",
            ],
        );
        placed(
            &body_of(&start, "pub(crate) async fn start_run_inner(", "\n}\n"),
            "crate::runs::mirrored_guard::refuse(db, &payload.run_id).await?;",
            "let claim = crate::runs::claim::take(registry, &payload.run_id).await?;",
            &["session_selection::load(", "sqlx::query", "enforce_budget(", ".spawn()", "crate::runs::launch_cancel::register("],
        );
    }

    /// An automatic send to a live idle sidecar skips the resume, so the skip
    /// comes before both the resume and the write into the sidecar.
    #[test]
    fn an_automatic_send_checks_before_it_resumes_or_writes() {
        let src = include_str!("auto_send.rs").replace("\r\n", "\n");
        let body = body_of(&src, "pub async fn send(", "pub async fn cancel_pending(");
        placed(
            &body,
            "crate::runs::mirrored_guard::skip_auto_send(db.inner(), run_id).await?;",
            "let db = app.state::<Db>();",
            &["resume_run_with(", "send_user_message_inner("],
        );
    }
}
