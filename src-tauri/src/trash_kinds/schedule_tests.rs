use super::*;
use crate::schedules::tests::{at, db, input};
use crate::schedules::{get, list as live, save, set_enabled, NOT_FOUND};
use crate::trash_kinds::{list_trash_items_inner, purge_trash_kind_inner, restore_item_inner};

fn daily(time: &str) -> Timing {
    Timing::Daily { times: vec![time.into()] }
}

async fn live_ids(db: &Db) -> Vec<String> {
    let mut ids: Vec<String> = live(db).await.unwrap().into_iter().map(|s| s.id).collect();
    ids.sort();
    ids
}

async fn count(db: &Db) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM schedules").fetch_one(db).await.unwrap()
}

#[tokio::test]
async fn a_trashed_schedule_is_hidden_and_comes_back() {
    let db = db().await;
    let now = at("2026-11-08T08:00:00+07:00");
    let s1 = save(&db, input(None, daily("08:30")), &now).await.unwrap().id;
    let s2 = save(&db, input(None, daily("09:30")), &now).await.unwrap().id;
    assert!(trash(&db, &s1).await.unwrap());
    assert!(!trash(&db, &s1).await.unwrap(), "already in the Trash");
    assert!(!trash(&db, "gone").await.unwrap());
    assert_eq!(live_ids(&db).await, [s2.clone()], "the Schedules screen hides it");
    let not_found = NOT_FOUND.to_string();
    assert!(not_found.starts_with("schedule_not_found: ") && !not_found.contains(&s1), "coded, no id");
    assert_eq!(get(&db, &s1).await, Err(not_found.clone()));
    assert_eq!(set_enabled(&db, &s1, true, &now).await, Err(not_found.clone()), "cannot be switched on");
    assert_eq!(save(&db, input(Some(&s1), daily("10:00")), &now).await, Err(not_found), "cannot be edited");

    let listed = list_trash_items_inner(&db).await.unwrap();
    assert_eq!(listed.iter().map(|i| (i.kind, i.id.as_str())).collect::<Vec<_>>(), [(TrashKind::Schedule, s1.as_str())]);
    restore_item_inner(&db, TrashKind::Schedule, &s1).await.unwrap();
    let mut both = vec![s1.clone(), s2];
    both.sort();
    assert_eq!(live_ids(&db).await, both);
    assert_eq!(get(&db, &s1).await.unwrap().timing, Some(daily("08:30")), "config kept");
}

#[tokio::test]
async fn the_trash_row_names_the_project_and_the_timing() {
    let db = db().await;
    let now = at("2026-11-08T08:00:00+07:00");
    let id = save(&db, input(None, Timing::Weekly { weekdays: vec![1, 3], times: vec!["07:00".into()] }), &now)
        .await
        .unwrap()
        .id;
    save(&db, input(None, daily("08:30")), &now).await.unwrap();
    assert!(trash(&db, &id).await.unwrap());
    let items = list(&db).await.unwrap();
    assert_eq!(items.len(), 1, "a live schedule is not in the Trash");
    let item = &items[0];
    assert_eq!((item.kind, item.id.as_str(), item.name.as_str()), (TrashKind::Schedule, id.as_str(), "Review PRs"));
    assert_eq!((item.project_id.as_deref(), item.project_name.as_deref()), (Some("p1"), Some("proj")));
    let timing: Timing = serde_json::from_str(item.detail.as_deref().unwrap()).unwrap();
    assert_eq!(timing, Timing::Weekly { weekdays: vec![1, 3], times: vec!["07:00".into()] }, "the screen words it");
    chrono::DateTime::parse_from_rfc3339(&item.deleted_at).unwrap();
}

#[test]
fn only_a_timing_that_parses_goes_to_the_row() {
    // An old row (`time`) goes out in today's shape (`times`).
    assert_eq!(timing_detail(r#"{"kind":"daily","time":"07:00"}"#).as_deref(), Some(r#"{"kind":"daily","times":["07:00"]}"#));
    assert_eq!(timing_detail("not json"), None);
}

#[tokio::test]
async fn restore_moves_the_next_slot_from_now_and_keeps_it_on() {
    let db = db().await;
    let then = at("2026-11-01T08:00:00+07:00");
    let id = save(&db, input(None, daily("08:30")), &then).await.unwrap().id;
    set_enabled(&db, &id, true, &then).await.unwrap();
    assert!(trash(&db, &id).await.unwrap());
    restore_at(&db, &id, &at("2026-11-08T08:00:00+07:00")).await.unwrap();
    let s = get(&db, &id).await.unwrap();
    assert!(s.enabled);
    assert_eq!(s.next_run_at.as_deref(), Some("2026-11-08T01:30:00Z"), "the week in the Trash is not run");
}

#[tokio::test]
async fn restoring_a_schedule_records_what_passed_in_the_trash_as_missed() {
    let db = db().await;
    let then = at("2026-11-01T08:00:00+07:00");
    let passed = save(&db, input(None, daily("08:30")), &then).await.unwrap().id;
    set_enabled(&db, &passed, true, &then).await.unwrap();
    let back = at("2026-11-03T08:00:00+07:00");
    let ahead = save(&db, input(None, daily("08:30")), &back).await.unwrap().id;
    set_enabled(&db, &ahead, true, &back).await.unwrap();
    let off = save(&db, input(None, daily("08:30")), &then).await.unwrap().id;
    for id in [&passed, &ahead, &off] {
        assert!(trash(&db, id).await.unwrap());
        restore_at(&db, id, &back).await.unwrap();
    }
    let missed: Vec<(String, String, String, Option<String>)> =
        sqlx::query_as("SELECT schedule_id, slot_at, status, message_code FROM schedule_firings ORDER BY slot_at")
            .fetch_all(&db)
            .await
            .unwrap();
    let row = |slot: &str| (passed.clone(), slot.to_string(), "missed".to_string(), Some(catch_up::MISSED_IN_TRASH.to_string()));
    // 08:30 on the 1st and the 2nd passed; the 3rd's is still ahead. Nothing for the others.
    assert_eq!(missed, [row("2026-11-01T01:30:00Z"), row("2026-11-02T01:30:00Z")]);
}

#[tokio::test]
async fn undo_keeps_an_interval_slot_that_is_still_ahead() {
    let db = db().await;
    let then = at("2026-11-08T08:00:00+07:00");
    let id = save(&db, input(None, Timing::Interval { every_minutes: 1440, anchor: None }), &then).await.unwrap().id;
    set_enabled(&db, &id, true, &then).await.unwrap();
    assert!(trash(&db, &id).await.unwrap());
    restore_at(&db, &id, &at("2026-11-08T08:00:02+07:00")).await.unwrap();
    let s = get(&db, &id).await.unwrap();
    assert!(s.enabled);
    assert_eq!(s.next_run_at.as_deref(), Some("2026-11-09T01:00:00Z"), "the run is not pushed back");
}

#[tokio::test]
async fn restoring_a_once_in_the_past_switches_it_off() {
    let db = db().await;
    let then = at("2026-11-08T08:00:00+07:00");
    let id = save(&db, input(None, Timing::Once { at: "2026-11-09T07:15".into() }), &then).await.unwrap().id;
    set_enabled(&db, &id, true, &then).await.unwrap();
    assert!(trash(&db, &id).await.unwrap());
    restore_at(&db, &id, &at("2026-11-10T08:00:00+07:00")).await.unwrap();
    let s = get(&db, &id).await.unwrap();
    assert!(!s.enabled && s.next_run_at.is_none());
}

#[tokio::test]
async fn restore_keeps_a_switched_off_schedule_off() {
    let db = db().await;
    let now = at("2026-11-08T08:00:00+07:00");
    let id = save(&db, input(None, daily("08:30")), &now).await.unwrap().id;
    assert!(trash(&db, &id).await.unwrap());
    restore_at(&db, &id, &now).await.unwrap();
    let s = get(&db, &id).await.unwrap();
    assert!(!s.enabled && s.next_run_at.is_none());
}

#[tokio::test]
async fn restore_and_purge_refuse_a_live_schedule() {
    let db = db().await;
    let now = at("2026-11-08T08:00:00+07:00");
    let app_data = std::env::temp_dir();
    let id = save(&db, input(None, daily("08:30")), &now).await.unwrap().id;
    assert_eq!(restore_at(&db, &id, &now).await, Err(shared::NOT_IN_TRASH.to_string()));
    assert_eq!(purge(&db, &app_data, &id).await, Err(shared::NOT_IN_TRASH.to_string()));
    assert_eq!(purge(&db, &app_data, "gone").await, Err(shared::NOT_IN_TRASH.to_string()));
    assert!(get(&db, &id).await.is_ok(), "the live row is kept");

    assert!(trash(&db, &id).await.unwrap());
    assert_eq!(purge(&db, &app_data, &id).await, Ok(PurgeOutcome::default()));
    assert_eq!(count(&db).await, 0);
    assert_eq!(restore_at(&db, &id, &now).await, Err(shared::NOT_IN_TRASH.to_string()));
}

#[tokio::test]
async fn purging_the_kind_leaves_live_schedules() {
    let db = db().await;
    let now = at("2026-11-08T08:00:00+07:00");
    let keep = save(&db, input(None, daily("08:30")), &now).await.unwrap().id;
    for _ in 0..2 {
        let id = save(&db, input(None, daily("09:30")), &now).await.unwrap().id;
        assert!(trash(&db, &id).await.unwrap());
    }
    let mut purged = 0;
    let outcome = purge_trash_kind_inner(&db, &std::env::temp_dir(), TrashKind::Schedule, &mut purged).await.unwrap();
    assert_eq!((outcome.count, purged), (2, 2));
    assert!(outcome.errors.is_empty() && outcome.leftovers.is_empty());
    assert_eq!(live_ids(&db).await, [keep]);
    assert_eq!(count(&db).await, 1);
}
