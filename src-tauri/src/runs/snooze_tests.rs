//! Snooze (TU-11) against an in-memory database: the stored time form, what may
//! be snoozed, the due check (catch-up, earliest first, runs the user cannot
//! open), and the hooks that end a snooze on activity.

use super::*;
use std::path::Path;

async fn test_db() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    seed(&db).await;
    db
}

/// Project p1: sessions `s` and `t`, a conductor `c` with its worker `w`, a side
/// chat `side` of `s`, an archived `arch` and a trashed `trash`. Project p2 is
/// in the Trash with its session `lost`.
async fn seed(db: &Db) {
    sqlx::query(
        "INSERT INTO projects (id, name, path, created_at, deleted_at) VALUES
         ('p1', 'p', '/tmp/p', 'c', NULL), ('p2', 'q', '/tmp/q', 'c', 'gone')",
    )
    .execute(db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, status, role, conductor_run_id, created_at, title) VALUES
         ('s', 'p1', 'session', 'done', NULL, NULL, 'c', 'Fix login'),
         ('t', 'p1', 'session', 'done', NULL, NULL, 'c', NULL),
         ('c', 'p1', 'session', 'done', 'conductor', NULL, 'c', 'Lead'),
         ('w', 'p1', 'session', 'done', 'worker', 'c', 'c', NULL),
         ('side', 'p1', 'session', 'done', NULL, NULL, 'c', NULL),
         ('arch', 'p1', 'session', 'done', NULL, NULL, 'c', NULL),
         ('trash', 'p1', 'session', 'done', NULL, NULL, 'c', NULL),
         ('lost', 'p2', 'session', 'done', NULL, NULL, 'c', NULL)",
    )
    .execute(db)
    .await
    .unwrap();
    sqlx::query("UPDATE runs SET side_of_run_id = 's' WHERE id = 'side'").execute(db).await.unwrap();
    sqlx::query("UPDATE runs SET archived_at = 'x' WHERE id = 'arch'").execute(db).await.unwrap();
    sqlx::query("UPDATE runs SET deleted_at = 'x' WHERE id = 'trash'").execute(db).await.unwrap();
}

fn at(s: &str) -> DateTime<Utc> {
    s.parse().unwrap()
}

/// "Now" in every test.
fn now() -> DateTime<Utc> {
    at("2026-12-23T12:00:00Z")
}

async fn snoozed(db: &Db, id: &str) -> Option<String> {
    sqlx::query_scalar("SELECT snoozed_until FROM runs WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
}

async fn unread_at(db: &Db, id: &str) -> Option<String> {
    sqlx::query_scalar("SELECT unread_at FROM runs WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
}

#[test]
fn every_time_is_stored_in_one_utc_form_to_the_second() {
    assert_eq!(stamp(at("2026-12-24T09:00:00.987+07:00")), "2026-12-24T02:00:00Z");
    assert_eq!(stamp(at("2026-12-24T02:00:00Z")), "2026-12-24T02:00:00Z");
    // The form sorts like the time, so the due check compares strings.
    let (early, late) = (stamp(at("2026-12-24T09:59:59Z")), stamp(at("2026-12-24T10:00:00Z")));
    assert!(early < late);
}

#[tokio::test]
async fn snoozing_stores_the_utc_time_and_clears_the_unread_mark() {
    let db = test_db().await;
    sqlx::query("UPDATE runs SET unread_at = '2026-12-23T11:00:00Z' WHERE id = 's'").execute(&db).await.unwrap();

    let change = set_snooze(&db, "s", "2026-12-24T09:00:00.123+07:00", now()).await.unwrap();
    assert_eq!(
        change,
        SnoozeChange {
            run_id: "s".into(),
            project_id: "p1".into(),
            snoozed_until: Some("2026-12-24T02:00:00Z".into()),
            previous_until: None,
            was_unread: true,
            previous_unread_at: Some("2026-12-23T11:00:00Z".into()),
        }
    );
    assert_eq!(snoozed(&db, "s").await.as_deref(), Some("2026-12-24T02:00:00Z"));
    assert_eq!(unread_at(&db, "s").await, None, "a snoozed session is not unread");

    let again = set_snooze(&db, "s", "2026-12-25T00:00:00Z", now()).await.unwrap();
    assert_eq!(again.previous_until.as_deref(), Some("2026-12-24T02:00:00Z"), "Undo puts this back");
    assert!(!again.was_unread);
    assert_eq!(snoozed(&db, "s").await.as_deref(), Some("2026-12-25T00:00:00Z"));
}

#[tokio::test]
async fn a_time_not_in_the_future_or_a_run_the_user_cannot_open_is_refused() {
    let db = test_db().await;
    for until in ["2026-12-23T11:59:59Z", "2026-12-23T12:00:00Z", "2026-12-23T12:00:00.400Z", "tomorrow", ""] {
        assert!(set_snooze(&db, "s", until, now()).await.is_err(), "{until:?}");
    }
    for id in ["w", "side", "trash", "lost", "missing"] {
        assert!(set_snooze(&db, id, "2026-12-24T00:00:00Z", now()).await.is_err(), "{id}");
    }
    for id in ["s", "w", "side", "trash", "lost"] {
        assert_eq!(snoozed(&db, id).await, None, "{id} unchanged");
    }
    assert!(set_snooze(&db, "c", "2026-12-24T00:00:00Z", now()).await.is_ok(), "a conductor is a session");
}

#[tokio::test]
async fn undo_puts_back_the_unread_stamp_as_it_was_and_not_held() {
    let db = test_db().await;
    sqlx::query("UPDATE runs SET unread_at = '2026-12-23T11:00:00Z' WHERE id = 's'").execute(&db).await.unwrap();
    let change = set_snooze(&db, "s", "2026-12-24T00:00:00Z", now()).await.unwrap();

    let (snooze, unread) = undo_snooze(&db, "s", change.previous_until.as_deref(), change.previous_unread_at.as_deref(), now())
        .await
        .unwrap()
        .expect("restored");
    assert_eq!(snooze, SnoozePayload { run_id: "s".into(), project_id: "p1".into(), snoozed_until: None });
    let unread = unread.expect("unread again");
    assert!(unread.unread);
    assert!(!unread.held, "as before the snooze, not a mark by hand");
    assert_eq!(unread.unread_at.as_deref(), Some("2026-12-23T11:00:00Z"));
    assert_eq!(snoozed(&db, "s").await, None);
    assert_eq!(unread_at(&db, "s").await.as_deref(), Some("2026-12-23T11:00:00Z"), "the old stamp, not now");
}

#[tokio::test]
async fn undo_puts_back_a_replaced_snooze_only_while_it_is_ahead() {
    let db = test_db().await;
    set_snooze(&db, "s", "2026-12-24T00:00:00Z", now()).await.unwrap();
    let change = set_snooze(&db, "s", "2026-12-25T00:00:00Z", now()).await.unwrap();
    let (snooze, unread) = undo_snooze(&db, "s", change.previous_until.as_deref(), None, now()).await.unwrap().unwrap();
    assert_eq!(snooze.snoozed_until.as_deref(), Some("2026-12-24T00:00:00Z"));
    assert_eq!(unread, None);
    assert_eq!(snoozed(&db, "s").await.as_deref(), Some("2026-12-24T00:00:00Z"));

    // That time has passed meanwhile: no snooze comes back.
    let (late, _) = undo_snooze(&db, "s", Some("2026-12-24T00:00:00Z"), None, at("2026-12-24T00:00:01Z")).await.unwrap().unwrap();
    assert_eq!(late.snoozed_until, None);
    assert_eq!(snoozed(&db, "s").await, None);
    assert_eq!(unread_at(&db, "s").await, None);

    assert!(undo_snooze(&db, "s", Some("garbage"), None, now()).await.is_err());
    assert_eq!(undo_snooze(&db, "missing", None, None, now()).await.unwrap(), None);
}

#[tokio::test]
async fn unsnoozing_clears_the_time_and_leaves_the_run_read() {
    let db = test_db().await;
    set_snooze(&db, "s", "2026-12-24T00:00:00Z", now()).await.unwrap();
    let cleared = clear_snooze(&db, "s").await.unwrap();
    assert_eq!(cleared, Some(SnoozePayload { run_id: "s".into(), project_id: "p1".into(), snoozed_until: None }));
    assert_eq!(snoozed(&db, "s").await, None);
    assert_eq!(unread_at(&db, "s").await, None, "Unsnooze does not mark it unread");
    assert_eq!(clear_snooze(&db, "s").await.unwrap(), None, "not snoozed");
    assert_eq!(clear_snooze(&db, "missing").await.unwrap(), None);
}

#[tokio::test]
async fn the_due_check_takes_every_overdue_run_earliest_first_and_leaves_the_rest() {
    let db = test_db().await;
    set_snooze(&db, "s", "2026-12-23T12:05:00Z", now()).await.unwrap();
    set_snooze(&db, "t", "2026-12-23T12:01:00Z", now()).await.unwrap();
    set_snooze(&db, "c", "2026-12-23T13:00:00Z", now()).await.unwrap();

    assert_eq!(take_due(&db, at("2026-12-23T12:00:30Z")).await.unwrap(), Vec::new(), "nothing due yet");

    // The app was closed past both: the first check after start-up takes them together.
    let due = take_due(&db, at("2026-12-23T12:10:00Z")).await.unwrap();
    assert_eq!(
        due,
        vec![
            DueRun { run_id: "t".into(), project_id: "p1".into(), title: None, visible: true },
            DueRun { run_id: "s".into(), project_id: "p1".into(), title: Some("Fix login".into()), visible: true },
        ]
    );
    assert_eq!(snoozed(&db, "s").await, None);
    assert_eq!(snoozed(&db, "t").await, None);
    assert_eq!(snoozed(&db, "c").await.as_deref(), Some("2026-12-23T13:00:00Z"), "not due yet");
    assert_eq!(take_due(&db, at("2026-12-23T12:10:00Z")).await.unwrap(), Vec::new(), "fired once");

    // Due exactly at its second.
    let exact = take_due(&db, at("2026-12-23T13:00:00.500Z")).await.unwrap();
    assert_eq!(exact.iter().map(|d| d.run_id.as_str()).collect::<Vec<_>>(), ["c"]);
}

#[tokio::test]
async fn a_run_snoozed_again_meanwhile_keeps_its_new_time() {
    let db = test_db().await;
    set_snooze(&db, "s", "2026-12-23T12:05:00Z", now()).await.unwrap();
    // Read as due at 12:05, then the user moved it to tomorrow before the clear.
    set_snooze(&db, "s", "2026-12-24T09:00:00Z", now()).await.unwrap();
    assert!(!clear_if_unchanged(&db, "s", "2026-12-23T12:05:00Z").await.unwrap());
    assert_eq!(snoozed(&db, "s").await.as_deref(), Some("2026-12-24T09:00:00Z"));
    assert!(clear_if_unchanged(&db, "s", "2026-12-24T09:00:00Z").await.unwrap());
}

#[tokio::test]
async fn archived_trashed_side_and_worker_runs_are_cleared_without_coming_back() {
    let db = test_db().await;
    sqlx::query("UPDATE runs SET snoozed_until = '2026-12-23T12:01:00Z' WHERE id IN ('arch', 'trash', 'w', 'side', 'lost')")
        .execute(&db)
        .await
        .unwrap();
    let due = take_due(&db, at("2026-12-23T12:10:00Z")).await.unwrap();
    let mut ids: Vec<&str> = due.iter().map(|d| d.run_id.as_str()).collect();
    ids.sort_unstable();
    assert_eq!(ids, ["arch", "lost", "side", "trash", "w"]);
    assert!(due.iter().all(|d| !d.visible), "no unread mark, no banner");
    for id in ["arch", "trash", "w", "side", "lost"] {
        assert_eq!(snoozed(&db, id).await, None, "{id}");
    }
}

#[tokio::test]
async fn a_due_run_is_unread_like_a_finished_turn_not_held() {
    let db = test_db().await;
    let payload = crate::runs::unread::due_unread(&db, "s").await.unwrap().expect("unread now");
    assert!(payload.unread);
    assert!(!payload.held, "not a mark by hand");
    assert_eq!(unread_at(&db, "s").await, payload.unread_at);
    assert_eq!(crate::runs::unread::due_unread(&db, "s").await.unwrap(), None, "already unread");
}

#[tokio::test]
async fn activity_ends_a_snooze_once() {
    let db = test_db().await;
    set_snooze(&db, "s", "2026-12-24T00:00:00Z", now()).await.unwrap();
    assert!(unsnooze_on_activity(&db, "s").await);
    assert_eq!(snoozed(&db, "s").await, None);
    assert!(!unsnooze_on_activity(&db, "s").await, "no longer snoozed");
    assert!(!unsnooze_on_activity(&db, "missing").await);
}

#[tokio::test]
async fn a_snoozed_run_is_never_listed_unread() {
    let db = test_db().await;
    sqlx::query("UPDATE runs SET unread_at = '2026-12-23T11:00:00Z', snoozed_until = '2027-01-01T00:00:00Z' WHERE id = 's'")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("UPDATE runs SET unread_at = '2026-12-23T11:00:00Z' WHERE id = 't'").execute(&db).await.unwrap();
    let ids: Vec<String> = crate::runs::unread::list_unread(&db).await.unwrap().into_iter().map(|r| r.run_id).collect();
    assert_eq!(ids, ["t"]);
}

#[tokio::test]
async fn list_runs_returns_the_snooze_time() {
    let db = test_db().await;
    set_snooze(&db, "s", "2026-12-24T00:00:00Z", now()).await.unwrap();
    let runs = crate::commands::github::list_runs_inner(&db, "p1").await.unwrap();
    let of = |id: &str| runs.iter().find(|r| r.id == id).unwrap().snoozed_until.clone();
    assert_eq!(of("s").as_deref(), Some("2026-12-24T00:00:00Z"));
    assert_eq!(of("t"), None);
}

/// Cutoff = this task's migration number (0067_run_snooze.sql).
#[tokio::test]
async fn the_migration_leaves_old_runs_not_snoozed() {
    let dir = std::env::temp_dir().join(format!("puppeteer-mig-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let all = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    for entry in std::fs::read_dir(&all).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if name.as_str() < "0067" {
            std::fs::copy(all.join(&name), dir.join(&name)).unwrap();
        }
    }
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate::Migrator::new(dir.as_path()).await.unwrap().run(&db).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    seed(&db).await;

    sqlx::migrate!("./migrations").run(&db).await.unwrap();

    for id in ["s", "t", "c", "w", "arch"] {
        assert_eq!(snoozed(&db, id).await, None, "{id}");
    }
}

/// Desktop-only, like the notification pause: the phone's command gate refuses both.
#[test]
fn the_snooze_commands_are_not_remote_actions() {
    use crate::remote::command::is_allowed_action;
    for command in ["set_run_snooze", "clear_run_snooze", "undo_run_snooze"] {
        assert!(!is_allowed_action(command), "{command}");
    }
}

/// The body of `fn_start` (up to its closing brace at column 0) in `src`.
fn body<'a>(src: &'a str, fn_start: &str) -> &'a str {
    let b = &src[src.find(fn_start).expect(fn_start)..];
    &b[..b.find("\n}\n").unwrap()]
}

/// Every turn start ends a snooze: a user's message or start, and an agent-driven
/// send or resume too (`stamp_activity = false`, e.g. a conductor woken by its
/// worker), so a running session never sits hidden in the Snoozed tab. Engine-free.
#[test]
fn every_turn_start_ends_a_snooze() {
    let unsnooze = "crate::runs::snooze::unsnooze_on_activity(";
    for (name, src) in [
        ("start.rs", include_str!("../commands/runs/start.rs")),
        ("send.rs", include_str!("../commands/runs/send.rs")),
        ("resume.rs", include_str!("../commands/runs/resume.rs")),
    ] {
        assert_eq!(src.replace("\r\n", "\n").matches(unsnooze).count(), 1, "{name}");
    }
    let start = include_str!("../commands/runs/start.rs").replace("\r\n", "\n");
    let start = body(&start, "pub(crate) async fn start_run_inner(");
    assert!(start.find(unsnooze).expect("start hook") > start.find("super::start_mark::mark_running(").unwrap());
}

/// The agent-driven paths: the hook is outside the `if stamp_activity` block (which
/// only unarchives and stamps the activity), before it in the same function.
#[test]
fn an_agent_driven_send_or_resume_still_ends_a_snooze() {
    let unsnooze = "crate::runs::snooze::unsnooze_on_activity(";
    for (name, src, fn_start) in [
        ("send.rs", include_str!("../commands/runs/send.rs"), "pub(crate) async fn send_user_message_inner("),
        ("resume.rs", include_str!("../commands/runs/resume.rs"), "pub(crate) async fn resume_run_with("),
    ] {
        let src = src.replace("\r\n", "\n");
        let f = body(&src, fn_start);
        let hook = f.find(unsnooze).unwrap_or_else(|| panic!("{name}: no hook"));
        assert!(f[..hook].ends_with("\n    "), "{name}: the hook sits at the function's top level, in no block");
        let unarchive = f.find("crate::commands::run_archive::unarchive_on_activity(").expect(name);
        assert!(hook < unarchive, "{name}");
        assert!(f[hook..unarchive].trim_end().ends_with("if stamp_activity {"), "{name}: right before the stamp_activity block");
    }
}

/// A turn's end ends a snooze before it stamps the run unread (a snoozed run is
/// never unread), and so does a mark unread by hand.
#[test]
fn a_finished_turn_and_a_mark_by_hand_end_a_snooze_first() {
    let src = include_str!("unread.rs").replace("\r\n", "\n");
    let finished = body(&src, "pub(crate) async fn mark_finished_unread(");
    let hook = finished.find("super::snooze::unsnooze_on_activity(db, run_id)").expect("finish hook");
    assert!(hook < finished.find("stamp_finished(db, run_id)").unwrap());
    let by_hand = body(&src, "pub async fn set_run_unread(");
    let hook = by_hand.find("super::snooze::unsnooze_on_activity(").expect("by-hand hook");
    assert!(hook < by_hand.find("set_unread(db.inner()").unwrap());
}

/// Another writer holds the write lock when the user snoozes: the snooze waits for it
/// instead of failing with "database is locked".
#[tokio::test]
async fn a_snooze_waits_for_a_concurrent_writer() {
    let app = crate::db::test_support::AppDb::open().await;
    seed(&app.db).await;
    app.under_concurrent_writer(set_snooze(&app.db, "s", "2026-12-24T09:00:00Z", now())).await.unwrap();
    assert_eq!(snoozed(&app.db, "s").await.as_deref(), Some("2026-12-24T09:00:00Z"));
    app.close().await;
}
