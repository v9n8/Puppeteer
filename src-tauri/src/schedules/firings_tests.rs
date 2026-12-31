use super::*;
use crate::schedules::tests::db;
use std::path::Path;

fn t(s: &str) -> DateTime<Utc> {
    parse_stamp(s).unwrap()
}

async fn schedule(db: &Db, id: &str, project: &str, name: &str, engine: Option<&str>) {
    sqlx::query(
        "INSERT INTO schedules (id, project_id, name, prompt, engine, timing, created_at, updated_at)
         VALUES (?, ?, ?, 'p', ?, '{\"kind\":\"interval\",\"every_minutes\":30}', 'c', 'u')",
    )
    .bind(id)
    .bind(project)
    .bind(name)
    .bind(engine)
    .execute(db)
    .await
    .unwrap();
}

async fn run(db: &Db, id: &str, status: &str, engine: &str, started: Option<&str>, finished: Option<&str>) {
    sqlx::query(
        "INSERT INTO runs (id, project_id, type, status, engine, started_at, finished_at, end_reason, created_at)
         VALUES (?, 'p1', 'session', ?, ?, ?, ?, ?, 'c')",
    )
    .bind(id)
    .bind(status)
    .bind(engine)
    .bind(started)
    .bind(finished)
    .bind((status == "cancelled").then_some("user_stopped"))
    .execute(db)
    .await
    .unwrap();
}

async fn put(db: &Db, schedule_id: &str, slot: &str, trigger: Trigger, status: Status, run_id: Option<&str>, message: Option<&str>) {
    let f = NewFiring {
        schedule_id,
        slot_at: t(slot),
        fired_at: Some(t(slot)),
        trigger,
        status,
        run_id,
        message_code: None,
        message,
    };
    record(db, &f).await.unwrap();
}

fn query() -> FiringQuery {
    FiringQuery { page: 1, per_page: 100, ..Default::default() }
}

async fn slots(db: &Db, q: FiringQuery) -> Vec<String> {
    list(db, &q).await.unwrap().rows.into_iter().map(|r| r.slot_at).collect()
}

const A: &str = "2026-01-01T01:00:00Z";
const B: &str = "2026-01-01T02:00:00Z";
const C: &str = "2026-01-01T03:00:00Z";
const D: &str = "2026-01-01T04:00:00Z";
const E: &str = "2026-01-02T01:00:00Z";
const F: &str = "2026-01-02T02:00:00Z";
const G: &str = "2026-01-02T03:00:00Z";
const H: &str = "2026-01-02T04:00:00Z";

/// Two schedules in two projects, both engines, every status, trigger and run outcome:
/// - s1 "Nightly 50 tests" (p1, claude): A started/done, B catch-up started/failed (codex run),
///   C manual error, D skipped behind the running `rr`;
/// - s2 "Weekly 50%_ report" (p2 "Shop", codex): E started/running, F catch-up started/cancelled,
///   G missed, H manual started whose run is gone.
async fn seeded() -> Db {
    let db = db().await;
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p2', 'Shop', '/tmp/p2', 'c')")
        .execute(&db)
        .await
        .unwrap();
    schedule(&db, "s1", "p1", "Nightly 50 tests", Some("claude")).await;
    schedule(&db, "s2", "p2", "Weekly 50%_ report", Some("codex")).await;
    run(&db, "rd", "done", "claude", Some("2026-01-01T01:00:05.123456789+00:00"), Some("2026-01-01T01:01:35.5+00:00")).await;
    run(&db, "rf", "failed", "codex", Some("2026-01-01T02:00:05+00:00"), Some("2026-01-01T02:00:09+00:00")).await;
    run(&db, "rc", "cancelled", "codex", None, None).await;
    run(&db, "rr", "running", "codex", Some("2026-01-02T01:00:05+00:00"), None).await;
    put(&db, "s1", A, Trigger::OnTime, Status::Started, Some("rd"), None).await;
    put(&db, "s1", B, Trigger::CatchUp, Status::Started, Some("rf"), None).await;
    put(&db, "s1", C, Trigger::Manual, Status::Error, None, Some("session_no_model: no model for claude")).await;
    put(&db, "s1", D, Trigger::OnTime, Status::Skipped, Some("rr"), Some("session rr is still running")).await;
    put(&db, "s2", E, Trigger::OnTime, Status::Started, Some("rr"), None).await;
    put(&db, "s2", F, Trigger::CatchUp, Status::Started, Some("rc"), None).await;
    record_missed(&db, "s2", t(G), "app_closed").await.unwrap();
    put(&db, "s2", H, Trigger::Manual, Status::Started, Some("gone"), None).await;
    db
}

#[test]
fn trigger_is_on_time_up_to_a_minute_late_and_catch_up_after() {
    let slot = t(A);
    for (late, want) in [(0, Trigger::OnTime), (30, Trigger::OnTime), (60, Trigger::OnTime), (61, Trigger::CatchUp), (3600, Trigger::CatchUp)] {
        assert_eq!(trigger_for(slot, slot + Duration::seconds(late)), want, "{late} s late");
    }
}

#[test]
fn message_code_takes_the_leading_code_only() {
    let cases = [
        ("session_no_model: no model for claude", Some("session_no_model")),
        ("project_trashed: project 'proj' is in the Trash.", Some("project_trashed")),
        ("model_disabled:gpt-5: Model gpt-5 is turned off", Some("model_disabled")),
        ("BUDGET_EXCEEDED: over the daily budget", Some("BUDGET_EXCEEDED")),
        ("session r1 is still running", None),
        ("could not check the last session: no such table", None),
        ("over budget", None),
        ("plain", None),
        ("half:", None),
        ("a:b c: d", None),
        ("", None),
    ];
    for (message, want) in cases {
        assert_eq!(message_code(message).as_deref(), want, "{message}");
    }
}

#[test]
fn a_duration_is_never_negative() {
    let start = Some(t(A));
    assert_eq!(duration_s(start, Some(t(A) + Duration::seconds(90))), Some(90));
    assert_eq!(duration_s(start, Some(t(A))), Some(0));
    assert_eq!(duration_s(start, Some(t(A) - Duration::seconds(5))), None, "the clock went back");
    assert_eq!(duration_s(start, None), None, "still running");
    assert_eq!(duration_s(None, Some(t(A))), None);
}

#[tokio::test]
async fn a_started_row_takes_the_engine_of_its_run_else_the_schedule() {
    let db = db().await;
    schedule(&db, "s1", "p1", "Nightly", Some("claude")).await;
    schedule(&db, "s0", "p1", "Unpinned", None).await;
    run(&db, "rx", "done", "codex", None, None).await;
    put(&db, "s1", A, Trigger::OnTime, Status::Started, Some("rx"), None).await;
    put(&db, "s1", B, Trigger::OnTime, Status::Skipped, Some("rx"), None).await;
    put(&db, "s1", C, Trigger::OnTime, Status::Started, Some("missing"), None).await;
    put(&db, "s0", D, Trigger::OnTime, Status::Error, None, Some("over budget")).await;
    let engines: Vec<(String, Option<String>)> =
        sqlx::query_as("SELECT slot_at, engine FROM schedule_firings ORDER BY slot_at").fetch_all(&db).await.unwrap();
    let want = [(A, Some("codex")), (B, Some("claude")), (C, Some("claude")), (D, None)];
    assert_eq!(engines, want.map(|(s, e)| (s.to_string(), e.map(str::to_string))));
}

/// `(id, slot_at)` of a schedule's rows, newest slot first.
async fn kept(db: &Db, schedule_id: &str) -> Vec<(i64, String)> {
    sqlx::query_as("SELECT id, slot_at FROM schedule_firings WHERE schedule_id = ? ORDER BY slot_at DESC, id DESC")
        .bind(schedule_id)
        .fetch_all(db)
        .await
        .unwrap()
}

fn minute(n: i64) -> String {
    stamp(t(A) + Duration::minutes(n))
}

#[tokio::test]
async fn the_101st_row_drops_the_oldest_and_leaves_other_schedules_alone() {
    let db = db().await;
    schedule(&db, "s1", "p1", "Nightly", None).await;
    schedule(&db, "s2", "p1", "Other", None).await;
    for n in 1..=3 {
        put(&db, "s2", &minute(n), Trigger::OnTime, Status::Started, None, None).await;
    }
    for n in 1..=100 {
        put(&db, "s1", &minute(n), Trigger::OnTime, Status::Started, None, None).await;
    }
    let rows = kept(&db, "s1").await;
    assert_eq!(rows.len(), 100, "the 100th row deletes nothing");
    assert_eq!(rows.last().unwrap().1, minute(1));

    put(&db, "s1", &minute(101), Trigger::OnTime, Status::Started, None, None).await;
    let rows = kept(&db, "s1").await;
    assert_eq!(rows.len(), 100);
    assert_eq!((rows[0].1.clone(), rows[99].1.clone()), (minute(101), minute(2)), "the oldest slot went");

    // A second row on the oldest slot (a press on a tick's slot): the lower id goes, not the new row.
    let old_id = rows[99].0;
    put(&db, "s1", &minute(2), Trigger::Manual, Status::Started, None, None).await;
    let rows = kept(&db, "s1").await;
    assert_eq!(rows.len(), 100);
    assert_eq!(rows[99].1, minute(2));
    assert!(rows[99].0 > old_id, "ties on the slot drop the lower id");

    // A slot older than every kept one (a late `missed`) is pruned by its own write.
    record_missed(&db, "s1", t(&minute(0)), "app_closed").await.unwrap();
    let rows = kept(&db, "s1").await;
    assert_eq!(rows.len(), 100);
    assert!(rows.iter().all(|(_, slot)| *slot != minute(0)));
    assert_eq!(kept(&db, "s2").await.len(), 3, "another schedule's rows stay");
}

#[tokio::test]
async fn a_failed_prune_writes_no_row_either() {
    let db = db().await;
    schedule(&db, "s1", "p1", "Nightly", None).await;
    for n in 1..=100 {
        put(&db, "s1", &minute(n), Trigger::OnTime, Status::Started, None, None).await;
    }
    sqlx::query("CREATE TRIGGER no_prune BEFORE DELETE ON schedule_firings BEGIN SELECT RAISE(ABORT, 'prune refused'); END")
        .execute(&db)
        .await
        .unwrap();
    let f = NewFiring {
        schedule_id: "s1",
        slot_at: t(&minute(101)),
        fired_at: None,
        trigger: Trigger::OnTime,
        status: Status::Skipped,
        run_id: None,
        message_code: None,
        message: None,
    };
    assert!(record(&db, &f).await.unwrap_err().contains("prune refused"));
    let rows = kept(&db, "s1").await;
    assert_eq!(rows.len(), 100, "insert and prune are one transaction");
    assert_eq!(rows[0].1, minute(100));
}

#[tokio::test]
async fn record_missed_writes_one_missed_on_time_row_and_prunes() {
    let db = db().await;
    schedule(&db, "s2", "p1", "Weekly", Some("codex")).await;
    record_missed(&db, "s2", t(B), "app_closed").await.unwrap();
    let row: (String, Option<String>, String, String, Option<String>, Option<String>, Option<String>, Option<String>) =
        sqlx::query_as("SELECT slot_at, fired_at, trigger, status, run_id, engine, message_code, message FROM schedule_firings")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(
        row,
        (B.into(), None, "on_time".into(), "missed".into(), None, Some("codex".into()), Some("app_closed".into()), None)
    );

    assert!(record_missed(&db, "unknown", t(C), "app_closed").await.is_err(), "no schedule, no row");
    assert_eq!(kept(&db, "s2").await.len(), 1);

    for n in 0..99 {
        put(&db, "s2", &stamp(t(B) - Duration::minutes(n + 1)), Trigger::OnTime, Status::Started, None, None).await;
    }
    record_missed(&db, "s2", t(C), "machine_asleep").await.unwrap();
    let rows = kept(&db, "s2").await;
    assert_eq!(rows.len(), 100);
    assert_eq!(rows[0].1, C);
    assert_eq!(rows[99].1, stamp(t(B) - Duration::minutes(98)), "the oldest went");
}

#[tokio::test]
async fn skipped_in_a_row_counts_until_another_status() {
    let db = db().await;
    schedule(&db, "s1", "p1", "Nightly", None).await;
    assert_eq!(skipped_in_a_row(&db, "s1").await.unwrap(), 0);
    put(&db, "s1", A, Trigger::OnTime, Status::Skipped, Some("r1"), None).await;
    put(&db, "s1", B, Trigger::OnTime, Status::Started, Some("r1"), None).await;
    assert_eq!(skipped_in_a_row(&db, "s1").await.unwrap(), 0, "the newest started");
    put(&db, "s1", C, Trigger::OnTime, Status::Skipped, Some("r1"), None).await;
    put(&db, "s1", D, Trigger::CatchUp, Status::Skipped, Some("r1"), None).await;
    assert_eq!(skipped_in_a_row(&db, "s1").await.unwrap(), 2);
    put(&db, "s1", E, Trigger::Manual, Status::Error, None, Some("over budget")).await;
    assert_eq!(skipped_in_a_row(&db, "s1").await.unwrap(), 0);
}

#[tokio::test]
async fn the_query_filters_by_each_field() {
    let db = seeded().await;
    let s = |v: &str| Some(v.to_string());
    let cases: Vec<(FiringQuery, Vec<&str>)> = vec![
        (query(), vec![H, G, F, E, D, C, B, A]),
        (FiringQuery { schedule_id: s("s1"), ..query() }, vec![D, C, B, A]),
        (FiringQuery { project_id: s("p2"), ..query() }, vec![H, G, F, E]),
        (FiringQuery { result: s("done"), ..query() }, vec![A]),
        (FiringQuery { result: s("failed"), ..query() }, vec![F, C, B]),
        (FiringQuery { result: s("missed"), ..query() }, vec![G]),
        (FiringQuery { result: s("skipped"), ..query() }, vec![D]),
        (FiringQuery { result: s("running"), ..query() }, vec![E]),
        (FiringQuery { trigger: s("catch_up"), ..query() }, vec![F, B]),
        (FiringQuery { trigger: s("manual"), ..query() }, vec![H, C]),
        (FiringQuery { trigger: s("on_time"), ..query() }, vec![G, E, D, A]),
        (FiringQuery { engine: s("codex"), ..query() }, vec![H, G, F, E, B]),
        (FiringQuery { engine: s("claude"), ..query() }, vec![D, C, A]),
        // `from` inclusive, `to` exclusive, as instants whatever the offset or fraction.
        (FiringQuery { from: s(C), to: s(F), ..query() }, vec![E, D, C]),
        (FiringQuery { from: s("2026-01-01T10:00:00+07:00"), to: s("2026-01-02T09:00:00+07:00"), ..query() }, vec![E, D, C]),
        (FiringQuery { from: s("2026-01-01T02:59:59.5Z"), to: s("2026-01-02T01:00:00.5Z"), ..query() }, vec![E, D, C]),
        (FiringQuery { from: s("2026-01-01T03:00:00.5Z"), ..query() }, vec![H, G, F, E, D]),
        (FiringQuery { to: s(A), ..query() }, vec![]),
        // `q`: schedule name, project name or message, any case, `%` `_` `\` literal.
        (FiringQuery { q: s("nightly"), ..query() }, vec![D, C, B, A]),
        (FiringQuery { q: s("SHOP"), ..query() }, vec![H, G, F, E]),
        (FiringQuery { q: s(" no model "), ..query() }, vec![C]),
        (FiringQuery { q: s("50%_"), ..query() }, vec![H, G, F, E]),
        (FiringQuery { q: s("\\"), ..query() }, vec![]),
        (FiringQuery { q: s("it's"), ..query() }, vec![]),
        (FiringQuery { q: s("Đêm"), ..query() }, vec![]),
        (FiringQuery { q: s("   "), ..query() }, vec![H, G, F, E, D, C, B, A]),
        (FiringQuery { q: s(&"x".repeat(MAX_Q_CHARS)), ..query() }, vec![]),
    ];
    for (q, want) in cases {
        assert_eq!(slots(&db, q.clone()).await, want, "{q:?}");
    }

    let page = list(&db, &query()).await.unwrap();
    let row = |slot: &str| page.rows.iter().find(|r| r.slot_at == slot).unwrap().clone();
    let a = row(A);
    assert_eq!(
        (a.schedule_id.as_str(), a.schedule_name.as_str(), a.project_id.as_str(), a.project_name.as_str()),
        ("s1", "Nightly 50 tests", "p1", "proj")
    );
    assert_eq!((a.fired_at.as_deref(), a.trigger.as_str(), a.status.as_str()), (Some(A), "on_time", "started"));
    assert_eq!((a.run_id.as_deref(), a.run_status.as_deref(), a.duration_s), (Some("rd"), Some("done"), Some(90)));
    assert_eq!(a.engine.as_deref(), Some("claude"));
    let c = row(C);
    assert_eq!((c.message_code.as_deref(), c.message.as_deref()), (Some("session_no_model"), Some("session_no_model: no model for claude")));
    assert_eq!((c.run_id, c.engine.as_deref()), (None, Some("claude")));
    let d = row(D);
    assert_eq!((d.run_id.as_deref(), d.run_status.as_deref(), d.message_code), (Some("rr"), Some("running"), None));
    let e = row(E);
    assert_eq!((e.run_status.as_deref(), e.duration_s, e.engine.as_deref()), (Some("running"), None, Some("codex")));
    let f = row(F);
    assert_eq!((f.run_status.as_deref(), f.run_end_reason.as_deref(), f.duration_s), (Some("cancelled"), Some("user_stopped"), None));
    let g = row(G);
    assert_eq!((g.fired_at, g.status.as_str(), g.message_code.as_deref()), (None, "missed", Some("app_closed")));
}

#[tokio::test]
async fn counts_ignore_the_result_filter_and_total_follows_it() {
    let db = seeded().await;
    let s = |v: &str| Some(v.to_string());
    let counts = |all, done, failed, missed, skipped, running| FiringCounts { all, done, failed, missed, skipped, running };
    let cases = [
        (query(), counts(8, 1, 3, 1, 1, 1), 8),
        (FiringQuery { result: s("failed"), ..query() }, counts(8, 1, 3, 1, 1, 1), 3),
        (FiringQuery { schedule_id: s("s1"), result: s("failed"), ..query() }, counts(4, 1, 2, 0, 1, 0), 2),
        (FiringQuery { trigger: s("manual"), ..query() }, counts(2, 0, 1, 0, 0, 0), 2),
        (FiringQuery { q: s("shop"), result: s("running"), ..query() }, counts(4, 0, 1, 1, 0, 1), 1),
        (FiringQuery { from: s(C), to: s(F), result: s("done"), ..query() }, counts(3, 0, 1, 0, 1, 1), 0),
    ];
    for (q, want, total) in cases {
        let page = list(&db, &q).await.unwrap();
        assert_eq!((page.counts, page.total), (want, total), "{q:?}");
        assert_eq!(page.rows.len() as i64, total);
    }
}

#[tokio::test]
async fn pages_slice_in_slot_order() {
    let db = db().await;
    schedule(&db, "s1", "p1", "Nightly", None).await;
    for slot in [A, B, C, C, D] {
        put(&db, "s1", slot, Trigger::OnTime, Status::Skipped, None, None).await;
    }
    let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM schedule_firings ORDER BY id").fetch_all(&db).await.unwrap();
    let page = |page: i64, per_page: i64| {
        let db = db.clone();
        async move {
            let p = list(&db, &FiringQuery { page, per_page, ..query() }).await.unwrap();
            assert_eq!((p.total, p.counts.all), (5, 5));
            p.rows.into_iter().map(|r| r.id).collect::<Vec<_>>()
        }
    };
    assert_eq!(page(1, 2).await, [ids[4], ids[3]]);
    assert_eq!(page(2, 2).await, [ids[2], ids[1]], "the same slot: the later row first");
    assert_eq!(page(3, 2).await, [ids[0]]);
    assert_eq!(page(99, 2).await, Vec::<i64>::new(), "past the end");
    assert_eq!(page(1, 1).await, [ids[4]]);
    assert_eq!(page(1, 100).await.len(), 5);
    assert_eq!(page(i64::MAX, 1).await, Vec::<i64>::new(), "a huge page is only past the end");
}

#[tokio::test]
async fn bad_queries_are_refused_with_their_field() {
    let db = db().await;
    // Any SQL that ran would fail with another error.
    sqlx::query("DROP TABLE schedule_firings").execute(&db).await.unwrap();
    let s = |v: &str| Some(v.to_string());
    let cases = [
        (FiringQuery { page: 0, ..query() }, "page"),
        (FiringQuery { page: -1, ..query() }, "page"),
        (FiringQuery { page: i64::MAX, per_page: 2, ..query() }, "page"),
        (FiringQuery { per_page: 0, ..query() }, "per_page"),
        (FiringQuery { per_page: 101, ..query() }, "per_page"),
        (FiringQuery { result: s("all"), ..query() }, "result"),
        (FiringQuery { result: s(""), ..query() }, "result"),
        (FiringQuery { trigger: s("x"), ..query() }, "trigger"),
        (FiringQuery { engine: s("gemini"), ..query() }, "engine"),
        (FiringQuery { from: s("nope"), ..query() }, "from"),
        (FiringQuery { from: s("2026-13-01T00:00:00Z"), ..query() }, "from"),
        (FiringQuery { from: s("2026-12-30"), ..query() }, "from"),
        (FiringQuery { from: s(""), ..query() }, "from"),
        (FiringQuery { to: s("2026-12-30T25:00:00Z"), ..query() }, "to"),
        (FiringQuery { from: s(B), to: s(A), ..query() }, "to"),
        (FiringQuery { from: s(A), to: s(A), ..query() }, "to"),
        (FiringQuery { q: s(&"x".repeat(MAX_Q_CHARS + 1)), ..query() }, "q"),
    ];
    for (q, field) in cases {
        assert_eq!(list(&db, &q).await, Err(format!("schedule_firings_invalid_query: {field}")), "{q:?}");
    }
    let padded = format!("  {}  ", "x".repeat(MAX_Q_CHARS));
    for q in [FiringQuery { q: Some(padded), ..query() }, FiringQuery { per_page: 1, ..query() }] {
        let err = list(&db, &q).await.unwrap_err();
        assert!(err.contains("no such table"), "valid, so it reached the SQL: {err}");
    }
}

#[tokio::test]
async fn a_trashed_schedule_or_project_hides_its_rows_until_restored() {
    let db = seeded().await;
    assert!(crate::trash_kinds::schedule::trash(&db, "s1").await.unwrap());
    assert_eq!(slots(&db, query()).await, [H, G, F, E]);
    assert_eq!(list(&db, &query()).await.unwrap().counts.all, 4);
    crate::trash_kinds::schedule::restore(&db, "s1").await.unwrap();
    assert_eq!(slots(&db, query()).await, [H, G, F, E, D, C, B, A], "the history comes back with it");
    sqlx::query("UPDATE projects SET deleted_at = 'x' WHERE id = 'p2'").execute(&db).await.unwrap();
    assert_eq!(slots(&db, query()).await, [D, C, B, A]);
}

#[tokio::test]
async fn a_purge_drops_the_rows_also_through_a_project_purge() {
    let db = seeded().await;
    let count = |db: Db, id: &'static str| async move {
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM schedule_firings WHERE schedule_id = ?")
            .bind(id)
            .fetch_one(&db)
            .await
            .unwrap()
    };
    crate::trash_kinds::schedule::trash(&db, "s1").await.unwrap();
    assert_eq!(count(db.clone(), "s1").await, 4, "kept while in the Trash");
    crate::trash_kinds::schedule::purge(&db, Path::new("/tmp"), "s1").await.unwrap();
    assert_eq!(count(db.clone(), "s1").await, 0);
    assert_eq!(count(db.clone(), "s2").await, 4, "another schedule's rows stay");
    sqlx::query("DELETE FROM projects WHERE id = 'p2'").execute(&db).await.unwrap();
    assert_eq!(count(db.clone(), "s2").await, 0, "a project purge cascades through its schedules");
}

#[tokio::test]
async fn rows_left_without_their_schedule_or_project_are_not_listed() {
    let db = seeded().await;
    // A writer without foreign keys (the sidecar's connection) can leave such rows.
    sqlx::query("PRAGMA foreign_keys = OFF").execute(&db).await.unwrap();
    sqlx::query("DELETE FROM schedules WHERE id = 's1'").execute(&db).await.unwrap();
    sqlx::query("DELETE FROM projects WHERE id = 'p2'").execute(&db).await.unwrap();
    sqlx::query("PRAGMA foreign_keys = ON").execute(&db).await.unwrap();
    let page = list(&db, &query()).await.unwrap();
    assert!(page.rows.is_empty());
    assert_eq!((page.total, page.counts.all), (0, 0));
}

#[tokio::test]
async fn a_gone_or_trashed_run_reads_as_no_run() {
    let db = seeded().await;
    run(&db, "rt", "done", "claude", Some(A), Some(B)).await;
    sqlx::query("UPDATE runs SET deleted_at = 'x' WHERE id = 'rt'").execute(&db).await.unwrap();
    let i = "2026-01-03T01:00:00Z";
    put(&db, "s1", i, Trigger::OnTime, Status::Started, Some("rt"), None).await;
    let page = list(&db, &query()).await.unwrap();
    for slot in [H, i] {
        let r = page.rows.iter().find(|r| r.slot_at == slot).unwrap();
        assert_eq!((&r.run_id, &r.run_status, &r.run_end_reason, r.duration_s), (&None, &None, &None, None), "{slot}");
        assert_eq!(r.status, "started");
    }
    assert_eq!((page.counts.all, page.counts.done), (9, 1), "only in `all`");
}

#[tokio::test]
async fn ten_thousand_rows_page_uses_the_index() {
    let db = db().await;
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 99)
         INSERT INTO schedules (id, project_id, name, prompt, engine, timing, created_at, updated_at)
         SELECT 's' || i, 'p1', 'sched ' || i, 'p', 'claude', '{}', 'c', 'u' FROM n",
    )
    .execute(&db)
    .await
    .unwrap();
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 9999)
         INSERT INTO schedule_firings (schedule_id, slot_at, fired_at, trigger, status, run_id, engine, message, created_at)
         SELECT 's' || (i % 100), strftime('%Y-%m-%dT%H:%M:%SZ', 1767225600 + i * 60, 'unixepoch'), NULL, 'on_time',
                CASE WHEN i % 2 = 0 THEN 'skipped' ELSE 'started' END, 'r' || i, 'claude', 'message ' || i, 'c'
         FROM n",
    )
    .execute(&db)
    .await
    .unwrap();
    let s = |v: &str| Some(v.to_string());
    let q = FiringQuery {
        schedule_id: s("s42"),
        project_id: s("p1"),
        result: s("skipped"),
        trigger: s("on_time"),
        engine: s("claude"),
        from: s("2026-01-01T00:00:00Z"),
        to: s("2027-01-01T00:00:00Z"),
        q: s("sched"),
        page: 1,
        per_page: 50,
    };
    let started = std::time::Instant::now();
    let page = list(&db, &q).await.unwrap();
    let elapsed = started.elapsed();
    eprintln!("schedule_firings: one filtered page of 10 000 rows in {elapsed:?}");
    assert_eq!((page.rows.len(), page.total, page.counts.all), (50, 100, 100));
    assert!(elapsed < std::time::Duration::from_millis(250), "{elapsed:?}");
    let plan = explain(&db).await;
    assert!(plan.iter().any(|d| d.contains("idx_schedule_firings_")), "{plan:?}");
}

/// `EXPLAIN QUERY PLAN` rows of the page query (column `detail`).
async fn explain(db: &Db) -> Vec<String> {
    let sql = format!("EXPLAIN QUERY PLAN {}", page_sql());
    let mut q = sqlx::query(&sql);
    for _ in 0..8 {
        q = q.bind(None::<String>);
    }
    q.bind(50_i64).bind(0_i64).fetch_all(db).await.unwrap().iter().map(|r| r.get::<String, _>("detail")).collect()
}

#[tokio::test]
async fn the_history_command_is_desktop_only_and_follows_the_switch() {
    assert!(!crate::remote::command::ALLOW_LIST.contains(&"list_schedule_firings"));
    assert!(include_str!("../handlers.rs").contains("schedules::commands::list_schedule_firings,"));
    let db = db().await;
    let switch = |on: &'static str| {
        let db = db.clone();
        async move { crate::commands::settings::set_setting(&db, "feature.orchestration.schedules", on).await.unwrap() }
    };
    switch("false").await;
    let err = super::super::commands::list_schedule_firings_inner(&db, query()).await.unwrap_err();
    assert!(err.starts_with("feature_disabled: "), "{err}");
    switch("true").await;
    assert!(super::super::commands::list_schedule_firings_inner(&db, query()).await.unwrap().rows.is_empty());
}
