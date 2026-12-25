use super::*;
use crate::commands::notes::{add_note_inner, get_note, set_note_fields_inner};
use crate::note_work::NoteWorkPatch;
use crate::secret_vault::SecretNoteMeta;

/// "Today" of every test here: the secret deadlines below are on or after it.
pub(super) const TODAY: &str = "2026-12-10";
pub(super) const HEADING: &str = "Note deadline";
pub(super) const DEADLINE: &str = "Today 17:00";

pub(super) type Shown = Vec<(String, String)>;

pub(super) async fn db() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    db
}

pub(super) async fn set(db: &Db, key: &str, value: &str) {
    crate::commands::settings::set_setting(db, key, value).await.unwrap();
}

pub(super) async fn vault_on(db: &Db) {
    set(db, "feature.security.secret_vault", "true").await;
}

/// A regular note with the work fields of `patch` (JSON).
async fn note(db: &Db, title: &str, content: &str, patch: &str) -> String {
    let id = add_note_inner(db, title, content, None, None).await.unwrap().id;
    let patch: NoteWorkPatch = serde_json::from_str(patch).unwrap();
    set_note_fields_inner(db, &id, &patch).await.unwrap();
    id
}

pub(super) fn work(date: Option<&str>, time: Option<&str>, status: Option<&str>) -> NoteWork {
    NoteWork {
        due_date: date.map(Into::into),
        due_time: time.map(Into::into),
        priority: None,
        status: status.map(Into::into),
    }
}

pub(super) fn meta(id: &str, title: &str, work: NoteWork) -> SecretNoteMeta {
    SecretNoteMeta {
        id: id.into(),
        title: title.into(),
        project_id: None,
        position: 0,
        created_at: String::new(),
        updated_at: String::new(),
        work,
        public_reminder: false,
    }
}

/// A fresh app start whose vault was read once with `metas` (none: still locked).
pub(super) fn state(metas: &[SecretNoteMeta]) -> Mutex<ReminderState> {
    let state = Mutex::new(ReminderState::default());
    if !metas.is_empty() {
        lock(&state).secret.refresh(metas);
    }
    state
}

pub(super) fn find<'a>(list: &'a [ReminderSource], id: &str) -> Option<&'a ReminderSource> {
    list.iter().find(|s| s.id == id)
}

async fn reminded(db: &Db, st: &Mutex<ReminderState>, id: &str) -> bool {
    find(&list_with(db, st, TODAY).await.unwrap(), id).unwrap().reminded
}

/// Fire with labels `heading` / [`DEADLINE`]; the OS accepts the notification when `ok`.
pub(super) async fn fire_as(
    db: &Db,
    st: &Mutex<ReminderState>,
    kind: &str,
    id: &str,
    due: &str,
    heading: &str,
    ok: bool,
) -> (Result<&'static str, String>, Shown) {
    let shown = Mutex::new(Vec::new());
    let planned = Planned { kind, id, due, heading, deadline: DEADLINE };
    let result = fire_inner(db, st, TODAY, planned, |title, body| {
        shown.lock().unwrap().push((title, body));
        async move { if ok { Ok(()) } else { Err("refused".to_string()) } }
    })
    .await;
    (result, shown.into_inner().unwrap())
}

pub(super) async fn fire(db: &Db, st: &Mutex<ReminderState>, kind: &str, id: &str, due: &str) -> Result<&'static str, String> {
    fire_as(db, st, kind, id, due, HEADING, true).await.0
}

async fn reminded_for(db: &Db, id: &str) -> Option<String> {
    sqlx::query_scalar("SELECT reminded_for FROM notes WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
}

pub(super) async fn mark_rows(db: &Db) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM secret_note_reminder_marks").fetch_one(db).await.unwrap()
}

#[tokio::test]
async fn list_has_open_deadlines_only_with_a_title_for_each() {
    let db = db().await;
    let timed = note(&db, "Report", "", r#"{"due_date": "2026-12-10", "due_time": "17:00", "status": "todo"}"#).await;
    let no_status = note(&db, "", "\n  first line  \nsecond", r#"{"due_date": "2026-12-11"}"#).await;
    let long = note(&db, &"x".repeat(100), "", r#"{"due_date": "2026-12-12"}"#).await;
    let done = note(&db, "Done", "", r#"{"due_date": "2026-12-10", "status": "done"}"#).await;
    let none = note(&db, "No deadline", "", r#"{"status": "todo"}"#).await;

    let list = note_reminders_list_inner(&db).await.unwrap();
    assert_eq!(list.len(), 3);
    let s = find(&list, &timed).unwrap();
    assert_eq!(
        (s.kind, s.title.as_deref(), s.due_date.as_str(), s.due_time.as_deref(), s.status.as_deref(), s.reminded),
        ("note", Some("Report"), "2026-12-10", Some("17:00"), Some("todo"), false)
    );
    let s = find(&list, &no_status).unwrap();
    assert_eq!((s.title.as_deref(), s.due_time.as_deref(), s.status.as_deref()), (Some("first line"), None, None));
    assert_eq!(find(&list, &long).unwrap().title.as_deref().map(|t| t.chars().count()), Some(80));
    assert!(find(&list, &done).is_none() && find(&list, &none).is_none());
}

#[tokio::test]
async fn a_shown_reminder_is_marked_once_until_it_changes() {
    let db = db().await;
    let st = state(&[]);
    let id = note(&db, "Report", "", r#"{"due_date": "2026-12-10", "due_time": "17:00"}"#).await;
    let before = get_note(&db, &id).await.unwrap().updated_at;

    let (result, shown) = fire_as(&db, &st, "note", &id, "2026-12-10 17:00", HEADING, true).await;
    assert_eq!(result, Ok("note"));
    assert_eq!(shown, [(HEADING.to_string(), format!("Report · {DEADLINE}"))]);
    assert_eq!(reminded_for(&db, &id).await.as_deref(), Some("2026-12-10 17:00"));
    assert_eq!(get_note(&db, &id).await.unwrap().updated_at, before, "a reminder is not an edit");
    assert!(reminded(&db, &st, &id).await);
    // Once: a second fire (another window, a restart) shows nothing.
    let (again, shown) = fire_as(&db, &st, "note", &id, "2026-12-10 17:00", HEADING, true).await;
    assert_eq!((again, shown.len()), (Err(STALE.into()), 0));

    // A new deadline is reminded again; the old one is stale.
    set_note_fields_inner(&db, &id, &serde_json::from_str(r#"{"due_time": "18:00"}"#).unwrap()).await.unwrap();
    assert!(!reminded(&db, &st, &id).await);
    assert_eq!(fire(&db, &st, "note", &id, "2026-12-10 17:00").await, Err(STALE.into()));
    fire(&db, &st, "note", &id, "2026-12-10 18:00").await.unwrap();
}

#[tokio::test]
async fn a_note_in_the_trash_is_not_listed_nor_fired() {
    let db = db().await;
    let st = state(&[]);
    let id = note(&db, "Report", "", r#"{"due_date": "2026-12-10", "due_time": "17:00"}"#).await;
    assert!(crate::trash_kinds::note::trash(&db, &id).await.unwrap());

    assert!(find(&note_reminders_list_inner(&db).await.unwrap(), &id).is_none());
    // A reminder planned before the delete shows nothing.
    let (result, shown) = fire_as(&db, &st, "note", &id, "2026-12-10 17:00", HEADING, true).await;
    assert_eq!((result, shown.len()), (Err(STALE.into()), 0));
    assert_eq!(reminded_for(&db, &id).await, None);

    crate::trash_kinds::note::restore(&db, &id).await.unwrap();
    assert!(!reminded(&db, &st, &id).await, "back in the plan after a restore");
}

#[tokio::test]
async fn a_failed_show_leaves_the_deadline_unmarked() {
    let db = db().await;
    vault_on(&db).await;
    let st = state(&[meta("s1", "t", work(Some("2026-12-10"), Some("17:00"), None))]);
    let id = note(&db, "Report", "", r#"{"due_date": "2026-12-10", "due_time": "17:00"}"#).await;

    for (kind, id) in [("note", id.as_str()), ("secret", "s1")] {
        let (result, shown) = fire_as(&db, &st, kind, id, "2026-12-10 17:00", HEADING, false).await;
        assert_eq!((result, shown.len()), (Err(NOTIFY_FAILED.into()), 1), "{kind}");
        assert!(!reminded(&db, &st, id).await, "{kind}: the next pass retries");
    }
    assert_eq!(reminded_for(&db, &id).await, None);
    assert_eq!(mark_rows(&db).await, 0);

    // The retry that the OS accepts marks it.
    fire(&db, &st, "note", &id, "2026-12-10 17:00").await.unwrap();
    fire(&db, &st, "secret", "s1", "2026-12-10 17:00").await.unwrap();
    assert!(reminded(&db, &st, &id).await && reminded(&db, &st, "s1").await);
}

#[tokio::test]
async fn two_fires_at_once_show_one() {
    let db = db().await;
    let st = state(&[]);
    let id = note(&db, "Report", "", r#"{"due_date": "2026-12-10", "due_time": "17:00"}"#).await;
    let shown = std::sync::atomic::AtomicUsize::new(0);
    let gate = &tokio::sync::Notify::new();
    let planned = || Planned { kind: "note", id: &id, due: "2026-12-10 17:00", heading: HEADING, deadline: DEADLINE };
    // The first to show waits until the other one has finished.
    let first = fire_inner(&db, &st, TODAY, planned(), |_, _| {
        shown.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        async move {
            gate.notified().await;
            Ok(())
        }
    });
    let second = async {
        let result = fire_inner(&db, &st, TODAY, planned(), |_, _| {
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
    assert!(lock(&st).in_flight.is_empty());
}

#[tokio::test]
async fn a_note_that_changed_since_the_plan_is_stale_and_not_shown() {
    let db = db().await;
    let st = state(&[]);
    let date_only = note(&db, "A", "", r#"{"due_date": "2026-12-10"}"#).await;
    let done = note(&db, "B", "", r#"{"due_date": "2026-12-10", "status": "done"}"#).await;
    let cleared = note(&db, "C", "", r#"{"due_date": "2026-12-10"}"#).await;
    set_note_fields_inner(&db, &cleared, &serde_json::from_str(r#"{"due_date": null}"#).unwrap()).await.unwrap();

    for (id, due) in [(date_only.as_str(), "2026-12-10 09:00"), (&done, "2026-12-10"), (&cleared, "2026-12-10"), ("gone", "2026-12-10")] {
        let (result, shown) = fire_as(&db, &st, "note", id, due, HEADING, true).await;
        assert_eq!((result, shown.len()), (Err(STALE.into()), 0), "{id} {due}");
    }
    assert!(fire(&db, &st, "folder", &date_only, "2026-12-10").await.is_err());
    fire(&db, &st, "note", &date_only, "2026-12-10").await.unwrap();
}

async fn locked_fire_now(db: &Db) -> Result<(), String> {
    locked_fire_inner(db, &state(&[]), TODAY, "Secret note due", "Deadlines are waiting", |_, _| async { Ok(()) }).await
}

#[tokio::test]
async fn notes_and_the_vault_gate_the_list_and_the_fire() {
    let db = db().await;
    let st = state(&[]);
    let id = note(&db, "A", "", r#"{"due_date": "2026-12-10"}"#).await;

    set(&db, "feature.productivity.notes", "false").await;
    assert!(list_with(&db, &st, TODAY).await.unwrap().is_empty(), "no regular rows while Notes is off");
    let notes_off = format!("feature_disabled: {}", crate::commands::notes::FEATURE);
    assert_eq!(fire(&db, &st, "note", &id, "2026-12-10").await, Err(notes_off));

    set(&db, "feature.productivity.notes", "true").await;
    assert!(find(&list_with(&db, &st, TODAY).await.unwrap(), &id).is_some());
    assert_eq!(fire(&db, &st, "note", &id, "2026-12-10").await, Ok("note"));

    let secret = state(&[meta("s1", "t", work(Some("2026-12-10"), Some("17:00"), None))]);
    marks::set_waiting_until(&db, Some(TODAY)).await.unwrap();
    set(&db, "feature.security.secret_vault", "false").await;
    let vault_off = format!("feature_disabled: {}", crate::commands::secret_vault::FEATURE);
    assert_eq!(fire(&db, &secret, "secret", "s1", "2026-12-10 17:00").await, Err(vault_off.clone()));
    assert_eq!(locked_fire_now(&db).await, Err(vault_off));

    vault_on(&db).await;
    // The locked notice first: the secret fire marks the only waiting deadline.
    assert_eq!(locked_fire_now(&db).await, Ok(()));
    assert_eq!(fire(&db, &secret, "secret", "s1", "2026-12-10 17:00").await, Ok("secret"));
}

/// Off is the lead now; a switch row left by an older version gates nothing.
#[tokio::test]
async fn a_stale_note_reminders_switch_changes_nothing() {
    let db = db().await;
    let st = state(&[]);
    let id = note(&db, "A", "", r#"{"due_date": "2026-12-10"}"#).await;
    set(&db, "feature.productivity.note_reminders", "false").await;
    assert!(find(&list_with(&db, &st, TODAY).await.unwrap(), &id).is_some());
    assert_eq!(fire(&db, &st, "note", &id, "2026-12-10").await, Ok("note"));
}

#[test]
fn the_off_value_matches_the_frontend() {
    let src = include_str!("../../../src/lib/noteReminders.ts");
    assert!(src.contains(&format!("export const REMINDER_OFF = '{LEAD_OFF}'")));
}

#[tokio::test]
async fn the_body_is_the_cleaned_stored_title() {
    let db = db().await;
    vault_on(&db).await;
    let st = state(&[meta("s1", "Bank PIN 1234", work(Some("2026-12-10"), Some("17:00"), None))]);
    let spoof = format!("Approve\nrun \u{202E}x\u{1b}[31m\u{2028}{}", "y".repeat(200));
    let long = note(&db, &spoof, "", r#"{"due_date": "2026-12-10", "due_time": "17:00"}"#).await;
    let blank = note(&db, "B", "", r#"{"due_date": "2026-12-10", "due_time": "17:00"}"#).await;
    // The app refuses an empty note; an agent's direct write may still leave one.
    sqlx::query("UPDATE notes SET title = ' ', content = ? WHERE id = ?")
        .bind("\n\t\n")
        .bind(&blank)
        .execute(&db)
        .await
        .unwrap();

    let (_, shown) = fire_as(&db, &st, "note", &long, "2026-12-10 17:00", "Note\ndeadline\u{2066}", true).await;
    let (heading, body) = &shown[0];
    assert_eq!(heading, HEADING);
    let (title, deadline) = body.rsplit_once(" · ").unwrap();
    assert_eq!(deadline, DEADLINE);
    assert!(title.starts_with("Approve run x [31m yyy"), "{title}");
    assert!(title.chars().count() <= TITLE_MAX_CHARS);
    assert!(!body.chars().any(|c| c.is_control() || matches!(c, '\u{202E}' | '\u{2028}')), "{body:?}");

    let (_, shown) = fire_as(&db, &st, "note", &blank, "2026-12-10 17:00", HEADING, true).await;
    assert_eq!(shown[0].1, DEADLINE, "no title: the deadline label alone");
    let (_, shown) = fire_as(&db, &st, "secret", "s1", "2026-12-10 17:00", "Secret note due", true).await;
    assert_eq!(shown, [("Secret note due".to_string(), DEADLINE.to_string())], "the vault title never leaves it");
}

#[test]
fn the_secret_cache_is_empty_until_the_vault_is_read() {
    let cache = SecretCache::default();
    assert!(cache.sources(&HashSet::new()).is_empty());
    assert!(!cache.is_due("s1", "2026-12-10") && !cache.loaded);
}

#[test]
fn the_secret_cache_keeps_ids_and_work_fields_only() {
    let mut cache = SecretCache::default();
    cache.refresh(&[
        meta("s1", "Top secret plan", work(Some("2026-12-10"), Some("17:00"), Some("todo"))),
        meta("s2", "Done secret", work(Some("2026-12-10"), None, Some("done"))),
        meta("s3", "No deadline", work(None, None, Some("todo"))),
    ]);
    let stored = serde_json::to_string(&cache.dues).unwrap();
    assert!(!stored.contains("secret") && !stored.contains("title") && !stored.contains("No deadline"), "{stored}");

    let sources = cache.sources(&HashSet::new());
    assert_eq!(sources.len(), 1);
    assert_eq!(
        sources[0],
        ReminderSource {
            kind: "secret",
            id: "s1".into(),
            title: None,
            due_date: "2026-12-10".into(),
            due_time: Some("17:00".into()),
            status: Some("todo".into()),
            reminded: false,
        }
    );
}

#[tokio::test]
async fn a_secret_deadline_is_marked_once_until_it_changes() {
    let db = db().await;
    vault_on(&db).await;
    let st = state(&[meta("s1", "t", work(Some("2026-12-10"), Some("17:00"), None))]);
    assert!(!reminded(&db, &st, "s1").await);
    assert_eq!(marks::waiting_until(&db).await.unwrap().as_deref(), Some("2026-12-10"));
    assert_eq!(fire(&db, &st, "secret", "s1", "2026-12-10 16:00").await, Err(STALE.into()));
    assert_eq!(fire(&db, &st, "secret", "s1", "2026-12-10 17:00").await, Ok("secret"));
    assert!(reminded(&db, &st, "s1").await);
    assert_eq!(marks::waiting_until(&db).await.unwrap(), None, "nothing waits once it was shown");
    assert_eq!(fire(&db, &st, "secret", "s1", "2026-12-10 17:00").await, Err(STALE.into()));

    // A new read (the vault was edited) drops the old mark; a new deadline is reminded again.
    lock(&st).secret.refresh(&[meta("s1", "t", work(Some("2026-12-11"), Some("18:00"), None))]);
    assert!(!reminded(&db, &st, "s1").await);
    assert_eq!(mark_rows(&db).await, 0, "pruned");
    assert_eq!(marks::waiting_until(&db).await.unwrap().as_deref(), Some("2026-12-11"));
    fire(&db, &st, "secret", "s1", "2026-12-11 18:00").await.unwrap();
    lock(&st).secret.refresh(&[meta("s1", "t", work(Some("2026-12-11"), Some("18:00"), Some("done")))]);
    assert_eq!(fire(&db, &st, "secret", "s1", "2026-12-11 18:00").await, Err(STALE.into()));
    assert!(list_with(&db, &st, TODAY).await.unwrap().is_empty());
    assert_eq!(mark_rows(&db).await, 0, "a done note keeps no mark");
}

#[tokio::test]
async fn secret_marks_survive_a_restart_and_hold_no_secret_text() {
    let dir = std::env::temp_dir().join(format!("puppeteer-reminders-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let opts = sqlx::sqlite::SqliteConnectOptions::new().filename(dir.join("data.db")).create_if_missing(true);
    let open = |opts: sqlx::sqlite::SqliteConnectOptions| async move {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect_with(opts).await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        db
    };
    let id = "secret-id-0f3a";
    let metas = [
        meta(id, "Top secret plan", work(Some("2026-12-10"), Some("17:00"), None)),
        meta("secret-id-later", "Later plan", work(Some("2026-12-12"), None, None)),
    ];

    let db = open(opts.clone()).await;
    vault_on(&db).await;
    fire(&db, &state(&metas), "secret", id, "2026-12-10 17:00").await.unwrap();
    db.close().await;

    // Restart: a fresh memory state, the vault read again.
    let db = open(opts.clone()).await;
    let st = state(&metas);
    assert!(reminded(&db, &st, id).await);
    assert_eq!(fire(&db, &st, "secret", id, "2026-12-10 17:00").await, Err(STALE.into()));

    let rows: Vec<(String, String)> = sqlx::query_as("SELECT mark_key, created_at FROM secret_note_reminder_marks")
        .fetch_all(&db)
        .await
        .unwrap();
    let state_row: Vec<(i64, Option<String>)> =
        sqlx::query_as("SELECT id, waiting_until FROM secret_note_reminder_state").fetch_all(&db).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].0.len() == 64 && rows[0].0.chars().all(|c| c.is_ascii_hexdigit()));
    assert_eq!(state_row, [(1, Some("2026-12-12".to_string()))], "a date only");
    let stored = format!("{rows:?} {state_row:?}");
    for secret in [id, "secret-id-later", "Top secret", "Later plan", "2026-12-10 17:00"] {
        assert!(!stored.contains(secret), "{secret} in {stored}");
    }
    db.close().await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn locked_vault_fires_one_generic_reminder() {
    let db = db().await;
    vault_on(&db).await;
    async fn locked_fire(db: &Db, st: &Mutex<ReminderState>, ok: bool) -> Result<(), String> {
        locked_fire_inner(db, st, TODAY, "Secret note due\n", "Deadlines are waiting", |t, b| {
            assert_eq!((t.as_str(), b.as_str()), ("Secret note due", "Deadlines are waiting"));
            async move { if ok { Ok(()) } else { Err("refused".to_string()) } }
        })
        .await
    }

    let st = state(&[]);
    assert_eq!(locked_fire(&db, &st, true).await, Err(STALE.into()), "nothing waiting");
    marks::set_waiting_until(&db, Some(TODAY)).await.unwrap();
    assert_eq!(locked_fire(&db, &st, false).await, Err(NOTIFY_FAILED.into()));
    assert_eq!(locked_fire(&db, &st, true).await, Ok(()), "a failed show is retried");
    assert_eq!(locked_fire(&db, &st, true).await, Err(STALE.into()), "once per start");

    let unlocked = state(&[meta("s1", "t", work(Some("2026-12-10"), None, None))]);
    assert_eq!(locked_fire(&db, &unlocked, true).await, Err(STALE.into()), "the vault was read");
    marks::set_waiting_until(&db, Some("2026-12-09")).await.unwrap();
    assert_eq!(locked_fire(&db, &state(&[]), true).await, Err(STALE.into()), "only past deadlines");
    marks::set_waiting_until(&db, Some(TODAY)).await.unwrap();
    set(&db, "feature.security.secret_vault", "false").await;
    assert!(locked_fire(&db, &state(&[]), true).await.is_err(), "no vault, no reminder");
}

#[tokio::test]
async fn secret_rows_are_listed_only_while_the_vault_is_on() {
    let db = db().await;
    refresh_secret(&[meta("cache-test-secret", "t", work(Some("2026-12-10"), None, None))]);
    let listed = |list: Vec<ReminderSource>| list.iter().any(|s| s.id == "cache-test-secret");
    assert!(!listed(note_reminders_list_inner(&db).await.unwrap()), "vault off: hidden");
    vault_on(&db).await;
    assert!(listed(note_reminders_list_inner(&db).await.unwrap()), "kept while off, shown again");
}

#[test]
fn the_vault_refreshes_the_cache_only_while_it_is_open() {
    // A Windows checkout has CRLF endings; the "\n}\n" end marker needs LF.
    let src = include_str!("secret_vault.rs").replace("\r\n", "\n");
    let body = |name: &str| {
        let f = &src[src.find(name).unwrap()..];
        f[..f.find("\n}\n").unwrap()].to_string()
    };
    let refresh = body("fn refresh_reminders(");
    // A locked vault fails `unlocked` and leaves the cache as it was.
    assert!(
        refresh.contains("if let Ok(") && refresh.contains("unlocked(false,") && refresh.contains("note_reminders::refresh_secret("),
        "{refresh}"
    );
    for changed in [body("fn changed("), body("async fn changed_synced(")] {
        assert!(changed.contains("refresh_reminders()"), "{changed}");
    }
    let list = &src[src.find("pub async fn secret_notes_list(").unwrap()..];
    let list = &list[..list.find("\n}\n").unwrap()];
    assert!(list.contains("note_reminders::refresh_secret("), "{list}");
}

#[test]
fn nothing_here_is_logged() {
    let src = include_str!("note_reminders.rs");
    for word in ["tracing", "println!", "eprintln!", "dbg!", "log::"] {
        assert!(!src.contains(word), "{word}");
    }
}

#[test]
fn the_lead_setting_is_portable() {
    assert!(crate::commands::settings::is_portable_setting(LEAD_SETTING));
}
