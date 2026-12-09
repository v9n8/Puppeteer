use super::*;
use crate::commands::notes::{add_note_inner, get_note, set_note_fields_inner};
use crate::note_work::NoteWorkPatch;
use crate::secret_vault::SecretNoteMeta;

async fn db() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    db
}

async fn set(db: &Db, key: &str, value: &str) {
    crate::commands::settings::set_setting(db, key, value).await.unwrap();
}

/// A regular note with the work fields of `patch` (JSON).
async fn note(db: &Db, title: &str, content: &str, patch: &str) -> String {
    let id = add_note_inner(db, title, content, None, None).await.unwrap().id;
    let patch: NoteWorkPatch = serde_json::from_str(patch).unwrap();
    set_note_fields_inner(db, &id, &patch).await.unwrap();
    id
}

fn work(date: Option<&str>, time: Option<&str>, status: Option<&str>) -> NoteWork {
    NoteWork {
        due_date: date.map(Into::into),
        due_time: time.map(Into::into),
        priority: None,
        status: status.map(Into::into),
    }
}

fn meta(id: &str, title: &str, work: NoteWork) -> SecretNoteMeta {
    SecretNoteMeta {
        id: id.into(),
        title: title.into(),
        project_id: None,
        position: 0,
        created_at: String::new(),
        updated_at: String::new(),
        work,
    }
}

fn find<'a>(list: &'a [ReminderSource], id: &str) -> Option<&'a ReminderSource> {
    list.iter().find(|s| s.id == id)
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
async fn a_fired_deadline_is_marked_once_until_it_changes() {
    let db = db().await;
    let id = note(&db, "Report", "", r#"{"due_date": "2026-12-10", "due_time": "17:00"}"#).await;
    let before = get_note(&db, &id).await.unwrap().updated_at;

    claim(&db, "note", &id, "2026-12-10 17:00").await.unwrap();
    let mark: Option<String> = sqlx::query_scalar("SELECT reminded_for FROM notes WHERE id = ?")
        .bind(&id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(mark.as_deref(), Some("2026-12-10 17:00"));
    assert_eq!(get_note(&db, &id).await.unwrap().updated_at, before, "a reminder is not an edit");
    assert!(find(&note_reminders_list_inner(&db).await.unwrap(), &id).unwrap().reminded);
    // Once: a second fire (another window, a restart) shows nothing.
    assert_eq!(claim(&db, "note", &id, "2026-12-10 17:00").await, Err(STALE.into()));

    // A new deadline is reminded again; the old one is stale.
    set_note_fields_inner(&db, &id, &serde_json::from_str(r#"{"due_time": "18:00"}"#).unwrap()).await.unwrap();
    assert!(!find(&note_reminders_list_inner(&db).await.unwrap(), &id).unwrap().reminded);
    assert_eq!(claim(&db, "note", &id, "2026-12-10 17:00").await, Err(STALE.into()));
    claim(&db, "note", &id, "2026-12-10 18:00").await.unwrap();
}

#[tokio::test]
async fn a_note_that_changed_since_the_plan_is_stale() {
    let db = db().await;
    let date_only = note(&db, "A", "", r#"{"due_date": "2026-12-10"}"#).await;
    let done = note(&db, "B", "", r#"{"due_date": "2026-12-10", "status": "done"}"#).await;
    let cleared = note(&db, "C", "", r#"{"due_date": "2026-12-10"}"#).await;
    set_note_fields_inner(&db, &cleared, &serde_json::from_str(r#"{"due_date": null}"#).unwrap()).await.unwrap();

    assert_eq!(claim(&db, "note", &date_only, "2026-12-10 09:00").await, Err(STALE.into()), "other deadline");
    assert_eq!(claim(&db, "note", &done, "2026-12-10").await, Err(STALE.into()));
    assert_eq!(claim(&db, "note", &cleared, "2026-12-10").await, Err(STALE.into()));
    assert_eq!(claim(&db, "note", "gone", "2026-12-10").await, Err(STALE.into()));
    assert!(claim(&db, "folder", &date_only, "2026-12-10").await.is_err());
    claim(&db, "note", &date_only, "2026-12-10").await.unwrap();
}

#[tokio::test]
async fn the_switches_gate_the_list_and_the_fire() {
    let db = db().await;
    let id = note(&db, "A", "", r#"{"due_date": "2026-12-10"}"#).await;

    set(&db, "feature.productivity.notes", "false").await;
    assert!(note_reminders_list_inner(&db).await.unwrap().is_empty(), "no regular rows while Notes is off");
    assert!(claim(&db, "note", &id, "2026-12-10").await.is_err());

    set(&db, "feature.productivity.notes", "true").await;
    set(&db, "feature.productivity.note_reminders", "false").await;
    let off = format!("feature_disabled: {FEATURE}");
    assert_eq!(note_reminders_list_inner(&db).await, Err(off.clone()));
    assert_eq!(claim(&db, "note", &id, "2026-12-10").await, Err(off));
}

#[test]
fn the_secret_cache_is_empty_until_the_vault_is_read() {
    let cache = SecretCache::default();
    assert!(cache.sources().is_empty());
    let mut cache = cache;
    assert_eq!(cache.claim("s1", "2026-12-10"), Err(STALE.into()));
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

    let sources = cache.sources();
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

#[test]
fn a_secret_deadline_is_marked_once_until_it_changes() {
    let mut cache = SecretCache::default();
    cache.refresh(&[meta("s1", "t", work(Some("2026-12-10"), Some("17:00"), None))]);
    assert_eq!(cache.claim("s1", "2026-12-10 16:00"), Err(STALE.into()));
    cache.claim("s1", "2026-12-10 17:00").unwrap();
    assert!(cache.sources()[0].reminded);
    assert_eq!(cache.claim("s1", "2026-12-10 17:00"), Err(STALE.into()));

    // A new read (the vault was edited) keeps the marks; a new deadline is reminded again.
    cache.refresh(&[meta("s1", "t", work(Some("2026-12-10"), Some("18:00"), None))]);
    assert!(!cache.sources()[0].reminded);
    cache.claim("s1", "2026-12-10 18:00").unwrap();
    cache.refresh(&[meta("s1", "t", work(Some("2026-12-10"), Some("18:00"), Some("done")))]);
    assert_eq!(cache.claim("s1", "2026-12-10 18:00"), Err(STALE.into()));
    assert!(cache.sources().is_empty());
}

#[tokio::test]
async fn secret_rows_are_listed_only_while_the_vault_is_on() {
    let db = db().await;
    refresh_secret(&[meta("cache-test-secret", "t", work(Some("2026-12-10"), None, None))]);
    let listed = |list: Vec<ReminderSource>| list.iter().any(|s| s.id == "cache-test-secret");
    assert!(!listed(note_reminders_list_inner(&db).await.unwrap()), "vault off: hidden");
    set(&db, "feature.security.secret_vault", "true").await;
    assert!(listed(note_reminders_list_inner(&db).await.unwrap()), "kept while off, shown again");
}

#[test]
fn the_vault_refreshes_the_cache_only_while_it_is_open() {
    // A Windows checkout has CRLF endings; the "\n}\n" end marker needs LF.
    let src = include_str!("secret_vault.rs").replace("\r\n", "\n");
    let changed = &src[src.find("fn changed(").unwrap()..];
    let changed = &changed[..changed.find("\n}\n").unwrap()];
    // A locked vault fails `unlocked` and leaves the cache as it was.
    assert!(
        changed.contains("if let Ok(") && changed.contains("unlocked(false,") && changed.contains("note_reminders::refresh_secret("),
        "{changed}"
    );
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
fn remote_reach_of_the_reminders() {
    use crate::remote::guard::{is_local_only_command, remote_may_set_setting};
    assert!(is_local_only_command("note_reminders_list"));
    assert!(is_local_only_command("note_reminder_fire"));
    assert!(remote_may_set_setting(LEAD_SETTING));
    assert!(!remote_may_set_setting("feature.productivity.note_reminders"));
    assert!(crate::commands::settings::is_portable_setting(LEAD_SETTING));
}
