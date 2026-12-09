use super::*;
use crate::runs::codex_mode_origin::{from_remote, queued, sent};
use crate::runs::codex_plan_mode;
use crate::runs::codex_turn_state::{prompt_line, track};
use serde_json::Value;

async fn line(run_id: &str) -> Value {
    serde_json::from_str(prompt_line(run_id, 1, "x", vec![]).await.trim_end()).unwrap()
}

/// A live Codex worker in `default` whose desktop chip says `mode` (not applied).
fn worker(run_id: &str, mode: &str) {
    codex_plan_mode::spawned(run_id, "default");
    codex_plan_mode::note_selected(run_id, Some(mode));
    track(run_id, 1, std::env::temp_dir());
}

/// A desktop send whose prompt line reached the sidecar (`send_prompt`): the
/// `local` mark comes with the write (`turn_sender`).
async fn desktop_turn(run_id: &str) {
    let written = crate::runs::turn_sender::written(run_id, crate::runs::stdin_writer::SendOutcome::Written);
    sent(false, run_id, written).await;
}

/// A migrated in-memory database with conductors `ro-c` (legacy: no origin
/// stored), `ro-c-remote` / `ro-c-local` and workers `ro-w`, `ro-w2`.
async fn db() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    for sql in [
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'proj', '/tmp/p1', '2026-01-01')",
        "INSERT INTO runs (id, project_id, type, engine, status, created_at, role, conductor_run_id) VALUES
         ('ro-c', 'p1', 'session', 'claude', 'done', '2026-01-01', 'conductor', NULL),
         ('ro-c-remote', 'p1', 'session', 'claude', 'done', '2026-01-01', 'conductor', NULL),
         ('ro-c-local', 'p1', 'session', 'claude', 'done', '2026-01-01', 'conductor', NULL),
         ('ro-w', 'p1', 'session', 'codex', 'done', '2026-01-01', 'worker', 'ro-c'),
         ('ro-w2', 'p1', 'session', 'codex', 'done', '2026-01-01', 'worker', 'ro-c')",
        "INSERT INTO conductor_sessions (id, project_id, goal, status, max_workers, created_at) VALUES
         ('ro-c', 'p1', '', 'running', 3, '2026-01-01'),
         ('ro-c-remote', 'p1', '', 'running', 3, '2026-01-01'),
         ('ro-c-local', 'p1', '', 'running', 3, '2026-01-01')",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    db
}

/// AC-1: the phone chats with the Conductor, which relays to a worker whose
/// desktop chip says Bypass permissions / Don't ask (not applied): the
/// worker's line carries no refused mode and the worker counts as sent to by
/// a paired device (a message waiting behind it is built as remote too).
#[tokio::test]
async fn a_relay_from_a_remote_conductor_turn_drops_a_refused_mode() {
    let db = db().await;
    for mode in ["bypassPermissions", "dontAsk"] {
        let (c, w) = (format!("ro-ac1-c-{mode}"), format!("ro-ac1-w-{mode}"));
        worker(&w, mode);
        from_remote(&c, async {}).await;
        assert!(relayed(&db, &c, &w, line(&w)).await.get("mode").is_none(), "{mode}");
        assert!(queued(line(&w)).await.get("mode").is_none(), "{mode}: the worker's remote mark is set");
    }
}

/// AC-2: the same relay from a turn the desktop gave keeps the selection.
#[tokio::test]
async fn a_relay_from_a_local_conductor_turn_keeps_the_selection() {
    let db = db().await;
    for mode in ["bypassPermissions", "dontAsk"] {
        let (c, w) = (format!("ro-ac2-c-{mode}"), format!("ro-ac2-w-{mode}"));
        worker(&w, mode);
        desktop_turn(&c).await;
        assert_eq!(relayed(&db, &c, &w, line(&w)).await["mode"], mode);
    }
}

/// FR-5: a Conductor with no run row to read counts as remote.
#[tokio::test]
async fn an_unknown_conductor_turn_counts_as_remote() {
    let db = db().await;
    assert!(remote_turn(&db, "ro-unknown").await);
    worker("ro-unknown-w", "bypassPermissions");
    assert!(relayed(&db, "ro-unknown", "ro-unknown-w", line("ro-unknown-w")).await.get("mode").is_none());
}

/// The mark is whoever last handed the Conductor a turn; a deleted run is unknown.
#[tokio::test]
async fn the_last_turn_giver_wins() {
    let db = db().await;
    from_remote("ro-last", async {}).await;
    assert!(remote_turn(&db, "ro-last").await);
    desktop_turn("ro-last").await;
    assert!(!remote_turn(&db, "ro-last").await);
    from_remote("ro-last", async {}).await;
    assert!(remote_turn(&db, "ro-last").await);
    desktop_turn("ro-last").await;
    crate::runs::codex_mode_origin::forget("ro-last");
    assert!(remote_turn(&db, "ro-last").await, "forgotten, no row: unknown");
}

/// Amendment: the mark is stored. After a restart (empty cache) a stored
/// remote mark still counts; a legacy row with nothing stored is local; a
/// Conductor started from the bridge is stored remote before its first turn.
#[tokio::test]
async fn the_mark_survives_a_restart() {
    let db = db().await;
    save(&db, "ro-c-remote", true).await;
    save(&db, "ro-c-local", false).await;
    started(&db, "ro-c", true).await.unwrap();
    for id in ["ro-c-remote", "ro-c-local", "ro-c"] {
        forget(id); // a fresh process
    }
    assert!(remote_turn(&db, "ro-c-remote").await, "remote survives a restart");
    assert!(!remote_turn(&db, "ro-c-local").await);
    assert!(remote_turn(&db, "ro-c").await, "a bridge start is stored");
    sqlx::query("UPDATE conductor_sessions SET turn_origin = NULL WHERE id = 'ro-c'").execute(&db).await.unwrap();
    forget("ro-c");
    assert!(!remote_turn(&db, "ro-c").await, "legacy NULL counts as local");
}

/// AC-1 (FR-4) / AC-2: a remote turn cannot launch a worker into a refused
/// mode (coded error + audit row); other modes and local turns pass.
#[tokio::test]
async fn a_remote_conductor_turn_cannot_launch_a_worker_in_a_refused_mode() {
    let db = db().await;
    for mode in ["bypassPermissions", "dontAsk"] {
        let err = check(&db, true, "ro-w", mode.into(), "conductor:session_spawn").await.unwrap_err();
        assert!(err.starts_with("permission_mode_not_allowed"), "{err}");
        assert_eq!(check(&db, false, "ro-w", mode.into(), "conductor:session_spawn").await.as_deref(), Ok(mode));
    }
    assert_eq!(check(&db, true, "ro-w", "acceptEdits".into(), "x").await.as_deref(), Ok("acceptEdits"));
    let audited: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM remote_audit WHERE run_id = 'ro-w' AND action = 'conductor:session_spawn' AND result = 'rejected'")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(audited, 2);

    // Through the Conductor's mark; a refused spawn leaves no worker row.
    save(&db, "ro-c-remote", true).await;
    assert!(launch_mode(&db, "ro-c-remote", "ro-w", "dontAsk".into(), "conductor:session_send").await.is_err());
    assert_eq!(launch_mode(&db, "ro-c", "ro-w", "dontAsk".into(), "x").await.as_deref(), Ok("dontAsk"), "legacy: local");
    let cst = super::super::ConductorState::new();
    assert!(spawn_mode(&db, &cst, "ro-c-remote", "ro-w2", "bypassPermissions".into()).await.is_err());
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM runs WHERE id = 'ro-w2'").fetch_one(&db).await.unwrap();
    assert_eq!(left, 0);
}

fn fix(src: &str) -> String {
    src.replace("\r\n", "\n")
}

fn section<'a>(src: &'a str, start: &str, end: &str) -> &'a str {
    let rest = &src[src.find(start).unwrap_or_else(|| panic!("missing {start}"))..];
    &rest[..rest.find(end).unwrap_or_else(|| panic!("no {end:?} after {start}"))]
}

fn before(body: &str, first: &str, then: &str) {
    let a = body.find(first).unwrap_or_else(|| panic!("missing {first}"));
    let b = body.find(then).unwrap_or_else(|| panic!("missing {then}"));
    assert!(a < b, "{first} must come before {then}");
}

fn code(src: &str) -> &str {
    &src[..src.find("#[cfg(test)]").unwrap_or(src.len())]
}

/// AC-3: every Conductor tool that starts, resumes or sends to a worker, the
/// FAIL-retry escalation, and every turn hand-off to a Conductor go through
/// this module. A new Conductor tool fails here until it is classified.
#[test]
fn every_conductor_worker_launch_and_send_is_origin_aware() {
    let tools = fix(include_str!("tools.rs"));
    let dispatch = section(&tools, "pub async fn dispatch(", "\n}\n");
    let arms: Vec<&str> = dispatch.lines().filter_map(|l| l.trim().strip_prefix('"')).map(|l| &l[..l.find('"').unwrap()]).collect();
    // Read only / stop only: session_list, session_poll, session_wait, session_read, session_cancel, session_guide.
    assert_eq!(
        arms,
        ["session_spawn", "session_list", "session_poll", "session_wait", "session_read", "session_send", "session_cancel", "session_guide"]
    );
    let tools_code = code(&tools);
    assert_eq!(tools_code.matches("send_user_message_inner(").count(), 1);
    assert!(tools_code.contains("super::relay_origin::relayed(&db, conductor_run_id, &worker_id, crate::commands::runs::send_user_message_inner("));
    before(section(tools_code, "async fn session_spawn(", "\n}\n"), "super::relay_origin::spawn_mode(", "start_run_inner(");
    let send = section(tools_code, "async fn session_send(", "\n}\n");
    before(send, "super::relay_origin::launch_mode(", "resume_run_with(");
    before(send, "super::defaults::worker_resume_mode(", "super::relay_origin::launch_mode(");

    let escalate = fix(include_str!("../runs/routing/escalate.rs"));
    let retry = section(&escalate, "async fn retry_if_failed(", "\n}\n");
    before(retry, "crate::conductor::relay_origin::launch_mode(", "resume_run_with(");
    assert_eq!(retry.matches("send_user_message_inner(").count(), 1);
    assert!(retry.contains("crate::conductor::relay_origin::relayed(&db, &conductor_run_id, run_id, crate::commands::runs::send_user_message_inner("));

    let origin = fix(include_str!("../runs/codex_mode_origin.rs"));
    assert!(section(&origin, "pub async fn from_remote<", "\n}\n").contains("crate::conductor::relay_origin::mark(run_id, true).await;"));
    // The desktop's `local` mark waits for its prompt's delivery (`turn_sender`).
    assert!(section(&origin, "pub async fn sent<", "\n}\n").contains("crate::runs::turn_sender::scope(crate::runs::turn_sender::Sender::Desktop, send).await"));
    let sender = fix(include_str!("../runs/turn_sender.rs"));
    assert_eq!(sender.matches("crate::conductor::relay_origin::mark(run_id, remote).await;").count(), 2);
    assert!(section(&origin, "pub fn forget(", "\n}\n").contains("crate::conductor::relay_origin::forget(run_id);"));

    let commands = fix(include_str!("commands.rs"));
    let start = section(&commands, "pub async fn start_conductor(", "\n}\n");
    before(start, "launch_token(", "super::relay_origin::started(db.inner(), &run_id, crate::remote::guard::from_remote_bridge(&webview))");
    before(start, "super::relay_origin::started(", "start_run_inner(");
    let runs = fix(include_str!("../commands/runs/send.rs"));
    assert!(section(&runs, "pub async fn steer_run(", "\n}\n").contains("crate::conductor::relay_origin::steered(&webview, db.inner(), &payload.run_id).await;"));
    assert!(fix(include_str!("../db.rs")).contains("crate::conductor::relay_origin::attach(&pool);"));
}

/// CR F-1: a failed `'remote'` write is retried with growing waits (the last
/// repeats) while the run's mark is still remote, and stops once it is not.
#[test]
fn a_failed_remote_write_is_retried_while_the_mark_is_remote() {
    let secs = |attempt| retry_wait(Some(true), attempt).map(|d| d.as_secs());
    assert_eq!((0..7).map(secs).collect::<Vec<_>>(), [1, 2, 5, 15, 60, 60, 60].map(Some));
    assert_eq!(retry_wait(Some(false), 0), None, "a later local turn-giver");
    assert_eq!(retry_wait(None, 3), None, "the run was deleted");
}

/// CR F-2: the real `mark` path (as `from_remote` / `sent` call it) stores the
/// origin in the column once a database is attached; a fresh cache reads it back.
#[tokio::test]
async fn a_mark_is_stored_once_a_database_is_attached() {
    let db = db().await;
    attach(&db);
    let stored = |id: &'static str| {
        let db = db.clone();
        async move {
            sqlx::query_scalar::<_, Option<String>>("SELECT turn_origin FROM conductor_sessions WHERE id = ?")
                .bind(id)
                .fetch_one(&db)
                .await
                .unwrap()
        }
    };
    from_remote("ro-c-remote", async {}).await;
    desktop_turn("ro-c-local").await;
    assert_eq!(stored("ro-c-remote").await.as_deref(), Some("remote"));
    assert_eq!(stored("ro-c-local").await.as_deref(), Some("local"));
    forget("ro-c-remote");
    forget("ro-c-local");
    assert!(remote_turn(&db, "ro-c-remote").await);
    assert!(!remote_turn(&db, "ro-c-local").await);
}
