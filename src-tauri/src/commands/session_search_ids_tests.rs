//! Finding a run by a pasted id ([`find`] through `search`): which queries are
//! id-shaped, which ids match, how a side chat shows, order, dedupe and scope.

use super::super::tests::{db, project, user, write_log};
use super::super::{catch_up, search, Scope, MAX_HITS};
use super::*;

const SID_A: &str = "3f2a9c1e-7b4d-4e8a-9c2f-1a2b3c4d5e6f";
const SID_B: &str = "8e1d4c7a-2f3b-4a5c-8d9e-0f1a2b3c4d5e";
const SID_OLD: &str = "c0ffee00-1111-4222-8333-444455556666";
const SID_SIDE: &str = "5eed0000-aaaa-4bbb-8ccc-dddddddddddd";

async fn exec(db: &Db, sql: &str) {
    sqlx::query(sql).execute(db).await.unwrap();
}

async fn set_session(db: &Db, run: &str, session_id: &str) {
    sqlx::query("UPDATE runs SET session_id = ? WHERE id = ?").bind(session_id).bind(run).execute(db).await.unwrap();
}

async fn add_chain(db: &Db, run: &str, seq: i64, session_id: &str) {
    sqlx::query("INSERT INTO run_transcript_chain (run_id, seq, session_id, added_at) VALUES (?, ?, ?, 'a')")
        .bind(run)
        .bind(seq)
        .bind(session_id)
        .execute(db)
        .await
        .unwrap();
}

async fn side_of(db: &Db, side: &str, main: &str) {
    sqlx::query("UPDATE runs SET side_of_run_id = ? WHERE id = ?").bind(main).bind(side).execute(db).await.unwrap();
}

async fn ids(db: &Db, query: &str) -> Vec<SessionIdMatch> {
    search(db, query, None, Scope::Live, MAX_HITS).await.unwrap().id_matches
}

/// `(run_id, matched_id, via_side_chat)` of each id match, in order.
async fn found(db: &Db, query: &str) -> Vec<(String, String, bool)> {
    ids(db, query).await.into_iter().map(|m| (m.run_id, m.matched_id, m.via_side_chat)).collect()
}

fn row(run: &str, matched: &str, via: bool) -> (String, String, bool) {
    (run.to_string(), matched.to_string(), via)
}

#[test]
fn id_query_accepts_pasted_ids_and_rejects_the_rest() {
    let lower = SID_A.to_string();
    for raw in [
        SID_A.to_string(),
        format!("  {SID_A}\n"),
        format!("\"{SID_A}\""),
        format!("'{SID_A}'"),
        format!("`{SID_A}`"),
        format!("“{SID_A}”"),
        format!("‘{SID_A}’"),
        format!(" \" {SID_A} \" "),
        SID_A.to_ascii_uppercase(),
    ] {
        assert_eq!(id_query(&raw), Some(lower.clone()), "{raw:?}");
    }
    assert_eq!(id_query("3f2a9c1e"), Some("3f2a9c1e".into()));
    for raw in [
        "",
        "3f2a9c1",
        "--------",
        "3f-2a-9c-1",
        "abc-def",
        "3f2a9c1e 7b4d",
        "3f2a9c1g",
        "\"3f2a9c1e",
        "\"\"3f2a9c1e\"\"",
        "\"3f2a9c1e'",
        "needle",
    ] {
        assert_eq!(id_query(raw), None, "{raw:?}");
    }
}

#[tokio::test]
async fn a_full_session_id_finds_its_run_first_and_text_search_is_unchanged() {
    let db = db().await;
    let dir = project(&db, "p1", &[("r1", "2026-11-01"), ("r2", "2026-11-02")]).await;
    set_session(&db, "r1", SID_A).await;
    set_session(&db, "r2", SID_B).await;

    let r = search(&db, SID_A, None, Scope::Live, MAX_HITS).await.unwrap();
    assert_eq!(
        r.id_matches,
        vec![SessionIdMatch {
            run_id: "r1".into(),
            project_id: "p1".into(),
            project_name: "p1-name".into(),
            title: Some("r1 title".into()),
            engine: "claude".into(),
            run_type: "session".into(),
            activity_at: "2026-11-01".into(),
            matched_id: SID_A.into(),
            prefix_len: SID_A.len(),
            via_side_chat: false,
        }]
    );
    // Nothing indexed mentions the id, so there are no text hits.
    assert!(r.hits.is_empty());
    assert!(!r.truncated);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn an_eight_digit_prefix_or_a_run_id_prefix_finds_the_run_and_seven_digits_do_not() {
    let db = db().await;
    let run_id = "a1b2c3d4-0000-4000-8000-000000000001";
    let dir = project(&db, "p1", &[(run_id, "2026-11-01")]).await;
    set_session(&db, run_id, SID_A).await;

    assert_eq!(found(&db, "3f2a9c1e").await, vec![row(run_id, SID_A, false)]);
    assert_eq!(ids(&db, "3f2a9c1e").await[0].prefix_len, 8);
    assert_eq!(found(&db, "A1B2C3D4-00").await, vec![row(run_id, run_id, false)]);
    assert!(found(&db, "3f2a9c1").await.is_empty());
    // An id-shaped query that matches nothing gives no id rows.
    assert!(found(&db, "deadbeef").await.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn an_earlier_session_id_finds_the_continued_run() {
    let db = db().await;
    let dir = project(&db, "p1", &[("r1", "2026-11-01")]).await;
    set_session(&db, "r1", SID_A).await;
    add_chain(&db, "r1", 0, SID_OLD).await;

    assert_eq!(found(&db, SID_OLD).await, vec![row("r1", SID_OLD, false)]);
    assert_eq!(found(&db, "C0FFEE00").await, vec![row("r1", SID_OLD, false)]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_side_chat_id_finds_its_main_session_marked_via_side_chat() {
    let db = db().await;
    let side_run = "5eed1111-0000-4000-8000-000000000001";
    let dir = project(&db, "p1", &[("main", "2026-11-01"), (side_run, "2026-11-05")]).await;
    set_session(&db, "main", SID_A).await;
    set_session(&db, side_run, SID_SIDE).await;
    side_of(&db, side_run, "main").await;

    assert_eq!(found(&db, SID_SIDE).await, vec![row("main", SID_SIDE, true)]);
    assert_eq!(found(&db, side_run).await, vec![row("main", side_run, true)]);
    let m = &ids(&db, SID_SIDE).await[0];
    assert_eq!((m.title.as_deref(), m.activity_at.as_str()), (Some("main title"), "2026-11-01"));

    // A closed side chat is archived: still found.
    exec(&db, &format!("UPDATE runs SET archived_at = 'x' WHERE id = '{side_run}'")).await;
    assert_eq!(found(&db, SID_SIDE).await, vec![row("main", SID_SIDE, true)]);

    // A side chat in the Trash is not.
    exec(&db, &format!("UPDATE runs SET deleted_at = 'x' WHERE id = '{side_run}'")).await;
    assert!(found(&db, SID_SIDE).await.is_empty());
    exec(&db, &format!("UPDATE runs SET deleted_at = NULL WHERE id = '{side_run}'")).await;

    // Kept as a session: its own row, no mark.
    exec(&db, &format!("UPDATE runs SET side_of_run_id = NULL WHERE id = '{side_run}'")).await;
    assert_eq!(found(&db, SID_SIDE).await, vec![row(side_run, SID_SIDE, false)]);

    // A side chat whose main session row is gone is not shown.
    side_of(&db, side_run, "purged").await;
    assert!(found(&db, SID_SIDE).await.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn several_runs_are_listed_once_each_most_recent_first() {
    let db = db().await;
    let shared = "abcdef01";
    let r_old = format!("{shared}-0000-4000-8000-000000000001");
    let r_new = format!("{shared}-0000-4000-8000-000000000002");
    let dir = project(&db, "p1", &[(r_old.as_str(), "2026-11-01"), (r_new.as_str(), "2026-11-09"), ("side", "2026-11-10")])
        .await;
    // r_old matches by run id, session id and an earlier session id: one row, its session id shown.
    set_session(&db, &r_old, &format!("{shared}-aaaa-4000-8000-000000000003")).await;
    add_chain(&db, &r_old, 0, &format!("{shared}-bbbb-4000-8000-000000000004")).await;
    // r_new matches directly (run id) and through its side chat: the direct match wins, no mark.
    set_session(&db, "side", &format!("{shared}-cccc-4000-8000-000000000005")).await;
    side_of(&db, "side", &r_new).await;

    assert_eq!(
        found(&db, shared).await,
        vec![row(&r_new, &r_new, false), row(&r_old, &format!("{shared}-aaaa-4000-8000-000000000003"), false)]
    );

    // Without its session id, r_old shows its run id; without that, the earlier session id.
    exec(&db, &format!("UPDATE runs SET session_id = NULL WHERE id = '{r_old}'")).await;
    assert_eq!(found(&db, shared).await[1], row(&r_old, &r_old, false));
    assert_eq!(found(&db, "abcdef01-bbbb").await, vec![row(&r_old, &format!("{shared}-bbbb-4000-8000-000000000004"), false)]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn id_matches_stop_at_twenty_and_do_not_mark_text_results_truncated() {
    let db = db().await;
    let runs: Vec<(String, String)> =
        (0..25).map(|i| (format!("feedface-0000-4000-8000-{i:012}"), format!("2026-11-{:02}", i + 1))).collect();
    let refs: Vec<(&str, &str)> = runs.iter().map(|(r, a)| (r.as_str(), a.as_str())).collect();
    let dir = project(&db, "p1", &refs).await;

    let r = search(&db, "feedface", None, Scope::Live, MAX_HITS).await.unwrap();
    assert_eq!(r.id_matches.len(), MAX_ID_MATCHES);
    assert_eq!(r.id_matches[0].run_id, runs[24].0);
    assert!(!r.truncated);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn the_trash_hides_id_matches_archive_does_not_and_the_project_filter_applies() {
    let db = db().await;
    let d1 = project(&db, "p1", &[("r1", "2026-11-01"), ("main", "2026-11-02"), ("side", "2026-11-03")]).await;
    let d2 = project(&db, "p2", &[("r2", "2026-11-04")]).await;
    set_session(&db, "r1", "facade00-0000-4000-8000-000000000001").await;
    set_session(&db, "side", "facade00-0000-4000-8000-000000000002").await;
    side_of(&db, "side", "main").await;
    set_session(&db, "r2", "facade00-0000-4000-8000-000000000003").await;
    let runs_of = |v: Vec<(String, String, bool)>| v.into_iter().map(|(r, _, _)| r).collect::<Vec<_>>();

    assert_eq!(runs_of(found(&db, "facade00").await), ["r2", "main", "r1"]);

    // Archived: still found.
    exec(&db, "UPDATE runs SET archived_at = 'x' WHERE id = 'r1'").await;
    assert_eq!(runs_of(found(&db, "facade00").await), ["r2", "main", "r1"]);

    // The project picker filters id matches.
    let in_p1 = search(&db, "facade00", Some("p1"), Scope::Live, MAX_HITS).await.unwrap().id_matches;
    assert_eq!(in_p1.into_iter().map(|m| m.run_id).collect::<Vec<_>>(), ["main", "r1"]);

    // A run, a side chat's main session, or a project in the Trash is not found.
    exec(&db, "UPDATE runs SET deleted_at = 'x' WHERE id IN ('r1', 'main')").await;
    exec(&db, "UPDATE projects SET deleted_at = 'x' WHERE id = 'p2'").await;
    assert!(found(&db, "facade00").await.is_empty());

    // The Trash screen gets no id matches.
    let trash = search(&db, "facade00", None, Scope::Trash, MAX_HITS).await.unwrap();
    assert!(trash.id_matches.is_empty());
    let _ = (std::fs::remove_dir_all(&d1), std::fs::remove_dir_all(&d2));
}

#[tokio::test]
async fn a_run_found_by_id_keeps_its_text_hits_and_an_unindexed_run_is_found() {
    let db = db().await;
    let dir = project(&db, "p1", &[("r1", "2026-11-01"), ("r2", "2026-11-02")]).await;
    set_session(&db, "r1", SID_A).await;
    // r2's log mentions r1's id; r1 has no log at all (never indexed).
    write_log(&dir, "r2", &user(&format!("see {SID_A}")));
    catch_up(&db).await;

    let r = search(&db, SID_A, None, Scope::Live, MAX_HITS).await.unwrap();
    assert_eq!(r.id_matches.into_iter().map(|m| m.run_id).collect::<Vec<_>>(), ["r1"]);
    assert_eq!(r.hits.into_iter().map(|h| h.run_id).collect::<Vec<_>>(), ["r2"]);
    let _ = std::fs::remove_dir_all(&dir);
}
