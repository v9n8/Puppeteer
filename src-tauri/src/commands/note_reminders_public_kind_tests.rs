//! Reminders of secret notes whose public deadline reminder is on: listed and
//! fired from the table while the vault is locked, once per deadline whatever
//! path shows it, outside the locked-vault notice.

use super::tests::{db, fire, fire_as, find, mark_rows, meta, set, state, vault_on, work, Shown, DEADLINE, TODAY};
use super::*;
use crate::secret_vault::SecretNoteMeta;

const SECRET_HEADING: &str = "Secret note due";
const DUE: &str = "2026-12-10 17:00";

fn flagged(id: &str, title: &str, work: NoteWork) -> SecretNoteMeta {
    SecretNoteMeta { public_reminder: true, ..meta(id, title, work) }
}

fn s1() -> SecretNoteMeta {
    flagged("s1", "Top secret plan", work(Some("2026-12-10"), Some("17:00"), Some("todo")))
}

/// The table as the last vault read left it.
async fn rows_from(db: &Db, metas: &[SecretNoteMeta]) {
    public::reconcile(db, metas).await.unwrap();
}

async fn fire_public(db: &Db, st: &Mutex<ReminderState>, id: &str, due: &str, ok: bool) -> (Result<&'static str, String>, Shown) {
    fire_as(db, st, "secret_public", &handle(id), due, SECRET_HEADING, ok).await
}

async fn locked_fire(db: &Db, st: &Mutex<ReminderState>) -> Result<(), String> {
    locked_fire_inner(db, st, TODAY, SECRET_HEADING, "Deadlines are waiting", |_, _| async { Ok(()) }).await
}

#[tokio::test]
async fn a_locked_vault_lists_the_public_note_without_its_title() {
    let db = db().await;
    vault_on(&db).await;
    let private = meta("s2", "Private plan", work(Some("2026-12-10"), Some("17:00"), None));
    rows_from(&db, &[s1(), private]).await;

    let list = list_with(&db, &state(&[]), TODAY).await.unwrap();
    assert_eq!(
        list,
        [ReminderSource {
            kind: "secret_public",
            id: handle("s1"),
            title: None,
            due_date: "2026-12-10".into(),
            due_time: Some("17:00".into()),
            status: None,
            reminded: false,
        }]
    );
    let json = serde_json::to_string(&list).unwrap();
    for secret in ["s1", "s2", "Top secret", "Private", "todo"] {
        assert!(!json.contains(&format!("\"{secret}")), "{secret} in {json}");
    }
}

#[tokio::test]
async fn a_public_reminder_shows_the_deadline_only_and_once() {
    let db = db().await;
    vault_on(&db).await;
    rows_from(&db, &[s1()]).await;
    let st = state(&[]);

    let (result, shown) = fire_public(&db, &st, "s1", DUE, true).await;
    assert_eq!(result, Ok("secret_public"));
    assert_eq!(shown, [(SECRET_HEADING.to_string(), DEADLINE.to_string())]);
    assert!(marks::is_marked(&db, &public_mark(&handle("s1"), DUE)).await.unwrap());
    assert!(find(&list_with(&db, &st, TODAY).await.unwrap(), &handle("s1")).unwrap().reminded);
    let (again, shown) = fire_public(&db, &st, "s1", DUE, true).await;
    assert_eq!((again, shown.len()), (Err(STALE.into()), 0));

    // Restart: a fresh memory state, the vault still locked.
    let st = state(&[]);
    assert!(find(&list_with(&db, &st, TODAY).await.unwrap(), &handle("s1")).unwrap().reminded);
    assert_eq!(fire_public(&db, &st, "s1", DUE, true).await.0, Err(STALE.into()));
}

#[tokio::test]
async fn a_refused_public_notification_is_retried() {
    let db = db().await;
    vault_on(&db).await;
    rows_from(&db, &[s1()]).await;
    let st = state(&[]);
    let (result, shown) = fire_public(&db, &st, "s1", DUE, false).await;
    assert_eq!((result, shown.len()), (Err(NOTIFY_FAILED.into()), 1));
    assert_eq!(mark_rows(&db).await, 0);
    assert!(!find(&list_with(&db, &st, TODAY).await.unwrap(), &handle("s1")).unwrap().reminded);
    assert_eq!(fire_public(&db, &st, "s1", DUE, true).await.0, Ok("secret_public"));
}

#[tokio::test]
async fn a_row_changed_since_the_plan_is_stale() {
    let db = db().await;
    vault_on(&db).await;
    let st = state(&[]);
    rows_from(&db, &[flagged("s1", "t", work(Some("2026-12-10"), Some("18:00"), None))]).await;
    let (result, shown) = fire_public(&db, &st, "s1", DUE, true).await;
    assert_eq!((result, shown.len()), (Err(STALE.into()), 0), "re-dated");
    rows_from(&db, &[]).await;
    let (result, shown) = fire_public(&db, &st, "s1", "2026-12-10 18:00", true).await;
    assert_eq!((result, shown.len()), (Err(STALE.into()), 0), "deleted");
    // A date-only deadline keys on its date.
    rows_from(&db, &[flagged("s1", "t", work(Some("2026-12-10"), None, None))]).await;
    assert!(public::is_listed(&db, &handle("s1"), "2026-12-10").await.unwrap());
    assert!(!public::is_listed(&db, &handle("s1"), "2026-12-10 09:00").await.unwrap());
}

#[tokio::test]
async fn an_unlocked_vault_reminds_a_public_note_once() {
    let db = db().await;
    vault_on(&db).await;
    rows_from(&db, &[s1()]).await;
    let st = state(&[s1()]);
    let list = list_with(&db, &st, TODAY).await.unwrap();
    assert_eq!(list.len(), 1, "{list:?}");
    assert_eq!((list[0].kind, list[0].id.as_str()), ("secret", "s1"));

    assert_eq!(fire(&db, &st, "secret", "s1", DUE).await, Ok("secret"));
    assert_eq!(mark_rows(&db).await, 2, "the note's mark and its handle's");
    assert_eq!(fire_public(&db, &st, "s1", DUE, true).await.0, Err(STALE.into()));

    // The other way round: shown while locked, then the vault is read.
    let db = super::tests::db().await;
    vault_on(&db).await;
    rows_from(&db, &[s1()]).await;
    assert_eq!(fire_public(&db, &state(&[]), "s1", DUE, true).await.0, Ok("secret_public"));
    let st = state(&[s1()]);
    assert!(find(&list_with(&db, &st, TODAY).await.unwrap(), "s1").unwrap().reminded);
    assert_eq!(fire(&db, &st, "secret", "s1", DUE).await, Err(STALE.into()));
    // Turned off after: still reminded, its handle's mark is kept by the next read.
    let off = meta("s1", "t", work(Some("2026-12-10"), Some("17:00"), Some("todo")));
    let st = state(&[off]);
    assert!(find(&list_with(&db, &st, TODAY).await.unwrap(), "s1").unwrap().reminded);
    assert_eq!(mark_rows(&db).await, 1);
}

#[tokio::test]
async fn a_cached_and_a_public_pass_at_once_show_one() {
    let db = db().await;
    vault_on(&db).await;
    rows_from(&db, &[s1()]).await;
    let st = state(&[s1()]);
    let shown = std::sync::atomic::AtomicUsize::new(0);
    let gate = &tokio::sync::Notify::new();
    let h = handle("s1");
    let cached = Planned { kind: "secret", id: "s1", due: DUE, heading: SECRET_HEADING, deadline: DEADLINE };
    let public = Planned { kind: "secret_public", id: &h, due: DUE, heading: SECRET_HEADING, deadline: DEADLINE };
    let first = fire_inner(&db, &st, TODAY, cached, |_, _| {
        shown.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        async move {
            gate.notified().await;
            Ok(())
        }
    });
    let second = async {
        let result = fire_inner(&db, &st, TODAY, public, |_, _| {
            shown.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            async { Ok(()) }
        })
        .await;
        gate.notify_one();
        result
    };
    let both = async { tokio::join!(first, second) };
    let (a, b) = tokio::time::timeout(std::time::Duration::from_secs(10), both).await.expect("no fire may wait forever");
    assert_eq!(shown.into_inner(), 1, "{a:?} {b:?}");
    assert!(a.is_ok() != b.is_ok(), "{a:?} {b:?}");
}

#[tokio::test]
async fn public_notes_do_not_make_the_locked_notice() {
    let db = db().await;
    vault_on(&db).await;
    marks::set_waiting_until(&db, Some(TODAY)).await.unwrap();
    rows_from(&db, &[s1()]).await;
    // A vault read with open deadlines of public notes only.
    list_with(&db, &state(&[s1()]), TODAY).await.unwrap();
    assert_eq!(marks::waiting_until(&db).await.unwrap(), None);
    assert_eq!(locked_fire(&db, &state(&[])).await, Err(STALE.into()));
}

#[tokio::test]
async fn a_public_reminder_keeps_the_notice_of_the_other_deadlines() {
    let db = db().await;
    vault_on(&db).await;
    let private = meta("s2", "t", work(Some("2026-12-11"), None, None));
    rows_from(&db, &[s1(), private.clone()]).await;
    list_with(&db, &state(&[s1(), private]), TODAY).await.unwrap();
    assert_eq!(marks::waiting_until(&db).await.unwrap().as_deref(), Some("2026-12-11"));

    // Restart, the vault stays locked: the public one fires on time.
    let st = state(&[]);
    assert_eq!(fire_public(&db, &st, "s1", DUE, true).await.0, Ok("secret_public"));
    assert_eq!(marks::waiting_until(&db).await.unwrap().as_deref(), Some("2026-12-11"), "kept");
    assert_eq!(locked_fire(&db, &st).await, Ok(()));
    assert_eq!(locked_fire(&db, &state(&[])).await, Ok(()), "and on the next start");
}

#[tokio::test]
async fn no_public_reminder_while_the_vault_is_off() {
    let db = db().await;
    vault_on(&db).await;
    rows_from(&db, &[s1()]).await;
    set(&db, "feature.security.secret_vault", "false").await;
    let st = state(&[]);
    assert!(list_with(&db, &st, TODAY).await.unwrap().iter().all(|s| s.kind != "secret_public"));
    let vault_off = format!("feature_disabled: {}", crate::commands::secret_vault::FEATURE);
    let (result, shown) = fire_public(&db, &st, "s1", DUE, true).await;
    assert_eq!((result, shown.len()), (Err(vault_off), 0));
}

#[test]
fn a_click_carries_the_kind_and_the_planned_id_only() {
    let h = handle("s1");
    let json = serde_json::to_value(clicked("secret_public", h.clone())).unwrap();
    assert_eq!(json, serde_json::json!({ "kind": "secret_public", "id": h }));
    assert_eq!(clicked("secret", "s1".into()).kind, "secret");
    assert_eq!(clicked("folder", "x".into()).kind, "note");
    // Only the main window listens; no other webview is sent the click.
    let src = include_str!("note_reminders.rs");
    assert!(src.contains("app.emit_to(\"main\", CLICKED_EVENT, clicked)") && !src.contains("app.emit(CLICKED_EVENT"));
}
