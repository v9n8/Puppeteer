//! The public deadline reminders table: the handle, the rebuild from a real
//! vault, what the table may hold and who can reach it.

use super::*;
use crate::note_work::{NoteWork, NoteWorkPatch};
use crate::secret_vault::{KdfParams, VaultData};
use zeroize::Zeroizing;

const CHEAP: KdfParams = KdfParams { opslimit: 1, memlimit: 64 * 1024 };
const TABLE: &str = "secret_note_public_reminders";

type Row = (String, String, Option<String>);

async fn db() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    db
}

fn vault_with(password: &str) -> (VaultData, Zeroizing<[u8; 32]>) {
    let (h, dek, _) = vault::new_header(password, CHEAP).unwrap();
    (VaultData { header: Some(h), ..Default::default() }, dek)
}

fn work(date: Option<&str>, time: Option<&str>, status: Option<&str>) -> NoteWork {
    NoteWork { due_date: date.map(Into::into), due_time: time.map(Into::into), priority: None, status: status.map(Into::into) }
}

fn patch(json: &str) -> NoteWorkPatch {
    serde_json::from_str(json).unwrap()
}

async fn rows(db: &Db) -> Vec<Row> {
    sqlx::query_as("SELECT handle, due_date, due_time FROM secret_note_public_reminders ORDER BY handle")
        .fetch_all(db)
        .await
        .unwrap()
}

fn row(id: &str, date: &str, time: Option<&str>) -> Row {
    (handle(id), date.into(), time.map(Into::into))
}

/// Rebuild the table from every note of the open vault, as a vault command does.
async fn sync_from(db: &Db, data: &VaultData, dek: &[u8; 32]) {
    reconcile(db, &vault::list(data, dek).unwrap()).await.unwrap();
}

async fn insert_row(db: &Db, h: &str, date: &str, time: Option<&str>) {
    sqlx::query("INSERT INTO secret_note_public_reminders (handle, due_date, due_time) VALUES (?, ?, ?)")
        .bind(h)
        .bind(date)
        .bind(time)
        .execute(db)
        .await
        .unwrap();
}

#[test]
fn a_handle_is_an_opaque_digest_of_the_note_id() {
    let id = "5f0c7a52-6f6e-4d7e-9a49-0b8e1c2d3e4f";
    let h = handle(id);
    assert!(is_handle(&h), "{h}");
    assert_eq!(h, handle(id), "the same note always has the same handle");
    assert_ne!(h, handle("another-note"));
    assert!(!h.contains(id) && h != marks::mark_key(id, "2026-12-10") && h != marks::mark_key(id, ""));
    let bad: [&str; 6] = [id, "", &h.to_uppercase(), &h[1..], &format!("{h}0"), &format!("{}g", &h[1..])];
    for bad in bad {
        assert!(!is_handle(bad), "{bad}");
    }
}

#[tokio::test]
async fn the_table_has_only_a_handle_and_a_deadline() {
    let db = db().await;
    let columns = |table: &'static str| {
        let db = db.clone();
        async move {
            let mut cols: Vec<String> = sqlx::query_scalar(&format!("SELECT name FROM pragma_table_info('{table}')"))
                .fetch_all(&db)
                .await
                .unwrap();
            cols.sort();
            cols
        }
    };
    assert_eq!(columns(TABLE).await, ["due_date", "due_time", "handle"]);
    // Regular notes are unchanged: no flag column on them.
    assert!(columns("notes").await.iter().all(|c| !c.contains("public")));
    assert!(!include_str!("../../migrations/0001_init.sql").contains(TABLE));
}

#[tokio::test]
async fn the_table_follows_every_change_of_a_note() {
    let db = db().await;
    let (mut data, dek) = vault_with("correct horse");
    let id = vault::create(&mut data, &dek, "t", "c", None, work(Some("2026-12-10"), Some("17:00"), Some("todo"))).unwrap().id;
    sync_from(&db, &data, &dek).await;
    assert!(rows(&db).await.is_empty(), "off by default");

    vault::set_public_reminder(&mut data, &dek, &id, true).unwrap();
    sync_from(&db, &data, &dek).await;
    assert_eq!(rows(&db).await, [row(&id, "2026-12-10", Some("17:00"))]);

    for (json, want) in [
        (r#"{"due_time": "18:30"}"#, Some(row(&id, "2026-12-10", Some("18:30")))),
        (r#"{"due_date": "2026-12-12"}"#, Some(row(&id, "2026-12-12", Some("18:30")))),
        (r#"{"due_time": null}"#, Some(row(&id, "2026-12-12", None))),
        (r#"{"status": "done"}"#, None),
        (r#"{"status": "in_progress"}"#, Some(row(&id, "2026-12-12", None))),
        (r#"{"due_date": null}"#, None),
        // The flag stayed sealed while the deadline was cleared.
        (r#"{"due_date": "2026-12-13"}"#, Some(row(&id, "2026-12-13", None))),
    ] {
        vault::set_fields(&mut data, &dek, &id, &patch(json)).unwrap();
        sync_from(&db, &data, &dek).await;
        assert_eq!(rows(&db).await, want.into_iter().collect::<Vec<_>>(), "{json}");
    }

    vault::update(&mut data, &dek, &id, "new title", "new body").unwrap();
    sync_from(&db, &data, &dek).await;
    assert_eq!(rows(&db).await, [row(&id, "2026-12-13", None)], "a title or content edit keeps it");

    vault::set_public_reminder(&mut data, &dek, &id, false).unwrap();
    sync_from(&db, &data, &dek).await;
    assert!(rows(&db).await.is_empty(), "flag off");

    vault::set_public_reminder(&mut data, &dek, &id, true).unwrap();
    sync_from(&db, &data, &dek).await;
    assert_eq!(rows(&db).await.len(), 1);
    vault::delete(&mut data, &id).unwrap();
    sync_from(&db, &data, &dek).await;
    assert!(rows(&db).await.is_empty(), "deleted");
}

#[tokio::test]
async fn a_read_of_the_vault_repairs_a_stale_table() {
    let db = db().await;
    let (mut data, dek) = vault_with("correct horse");
    let due = work(Some("2026-12-10"), Some("17:00"), None);
    let mut make = |flag: bool, w: NoteWork| {
        let id = vault::create(&mut data, &dek, "t", "c", None, w).unwrap().id;
        vault::set_public_reminder(&mut data, &dek, &id, flag).unwrap();
        id
    };
    let missing = make(true, due.clone());
    let redated = make(true, due.clone());
    let done = make(true, work(Some("2026-12-10"), None, Some("done")));
    let off = make(false, due.clone());
    for h in [handle("gone"), handle(&done), handle(&off)] {
        insert_row(&db, &h, "2026-12-10", None).await;
    }
    insert_row(&db, &handle(&redated), "2026-12-01", Some("08:00")).await;

    sync_from(&db, &data, &dek).await;
    let mut want = vec![row(&missing, "2026-12-10", Some("17:00")), row(&redated, "2026-12-10", Some("17:00"))];
    want.sort();
    assert_eq!(rows(&db).await, want);
}

#[tokio::test]
async fn a_new_password_or_a_merge_keeps_the_rows_of_its_notes() {
    let db = db().await;
    let (mut data, dek) = vault_with("correct horse");
    let id = vault::create(&mut data, &dek, "t", "c", None, work(Some("2026-12-10"), None, None)).unwrap().id;
    vault::set_public_reminder(&mut data, &dek, &id, true).unwrap();
    sync_from(&db, &data, &dek).await;
    let (new_dek, _) = vault::rotate(&mut data, &dek, "battery staple", CHEAP).unwrap();
    sync_from(&db, &data, &new_dek).await;
    assert_eq!(rows(&db).await, [row(&id, "2026-12-10", None)], "the handle does not depend on the vault");

    // That vault, from a backup of another device, merged into this one.
    let (mut mine, my_dek) = vault_with("mine password");
    sync_from(&db, &mine, &my_dek).await;
    assert!(rows(&db).await.is_empty(), "the note is not in this vault yet");
    vault::import(&mut mine, data);
    assert_eq!(vault::merge_old(&mut mine, &my_dek, "battery staple").unwrap(), 1);
    sync_from(&db, &mine, &my_dek).await;
    assert_eq!(rows(&db).await, [row(&id, "2026-12-10", None)]);
}

#[tokio::test]
async fn an_unchanged_vault_writes_nothing() {
    let db = db().await;
    let (mut data, dek) = vault_with("correct horse");
    let id = vault::create(&mut data, &dek, "t", "c", None, work(Some("2026-12-10"), Some("17:00"), None)).unwrap().id;
    vault::set_public_reminder(&mut data, &dek, &id, true).unwrap();
    sync_from(&db, &data, &dek).await;
    let changes = || async { sqlx::query_scalar::<_, i64>("SELECT total_changes()").fetch_one(&db).await.unwrap() };
    let before = changes().await;
    sync_from(&db, &data, &dek).await;
    assert_eq!(changes().await, before);
}

#[tokio::test]
async fn a_deadline_reminded_before_it_went_public_stays_reminded() {
    let db = db().await;
    let (mut data, dek) = vault_with("correct horse");
    let id = vault::create(&mut data, &dek, "t", "c", None, work(Some("2026-12-10"), Some("17:00"), None)).unwrap().id;
    let other = vault::create(&mut data, &dek, "t", "c", None, work(Some("2026-12-11"), None, None)).unwrap().id;
    marks::insert_mark(&db, &marks::mark_key(&id, "2026-12-10 17:00")).await.unwrap();
    vault::set_public_reminder(&mut data, &dek, &id, true).unwrap();
    vault::set_public_reminder(&mut data, &dek, &other, true).unwrap();
    sync_from(&db, &data, &dek).await;
    let marked = marks::marked_keys(&db).await.unwrap();
    assert!(marked.contains(&public_mark(&handle(&id), "2026-12-10 17:00")));
    assert!(!marked.contains(&public_mark(&handle(&other), "2026-12-11")), "never reminded: no mark");
}

#[tokio::test]
async fn the_table_is_emptied_only_when_this_device_has_no_vault() {
    let db = db().await;
    insert_row(&db, &handle("n1"), "2026-12-10", None).await;
    forget_without_vault(&db, None).await;
    forget_without_vault(&db, Some(true)).await;
    assert_eq!(rows(&db).await.len(), 1, "unknown or a vault: kept");
    forget_without_vault(&db, Some(false)).await;
    assert!(rows(&db).await.is_empty());
}

#[tokio::test]
async fn the_database_holds_no_title_content_project_or_id_of_a_public_note() {
    let db = db().await;
    let (mut data, dek) = vault_with("correct horse");
    let tag = uuid::Uuid::new_v4().simple().to_string();
    let (title, content, project) = (format!("TITLE{tag}"), format!("BODY{tag}"), format!("PROJ{tag}"));
    let w = work(Some("2026-12-10"), Some("17:00"), Some("todo"));
    let id = vault::create(&mut data, &dek, &title, &content, Some(project.clone()), w).unwrap().id;
    vault::set_public_reminder(&mut data, &dek, &id, true).unwrap();
    sync_from(&db, &data, &dek).await;
    marks::insert_mark(&db, &public_mark(&handle(&id), "2026-12-10 17:00")).await.unwrap();

    let tables: Vec<String> =
        sqlx::query_scalar("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")
            .fetch_all(&db)
            .await
            .unwrap();
    let mut hits = Vec::new();
    for t in tables {
        let cols: Vec<String> =
            sqlx::query_scalar(&format!("SELECT name FROM pragma_table_info('{t}')")).fetch_all(&db).await.unwrap();
        for c in cols {
            for marker in [&title, &content, &project, &id] {
                let n: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM \"{t}\" WHERE CAST(\"{c}\" AS TEXT) LIKE ?"))
                    .bind(format!("%{marker}%"))
                    .fetch_one(&db)
                    .await
                    .unwrap();
                if n > 0 {
                    hits.push(format!("{t}.{c}: {marker}"));
                }
            }
        }
    }
    assert!(hits.is_empty(), "{hits:?}");
    assert_eq!(rows(&db).await, [row(&id, "2026-12-10", Some("17:00"))], "a handle and the deadline only");
}

#[test]
fn only_this_module_names_the_table() {
    // So the backup, the MCP tools and the remote controller never read or carry it.
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }
    let mut files = Vec::new();
    walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    let allowed = ["note_reminder_public.rs", "note_reminder_public_tests.rs", "note_reminders_public_kind_tests.rs"];
    let naming: Vec<String> = files
        .iter()
        .filter(|p| std::fs::read_to_string(p).unwrap_or_default().contains(TABLE))
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert!(naming.iter().all(|f| allowed.contains(&f.as_str())), "{naming:?}");
    assert!(naming.iter().any(|f| f == "note_reminder_public.rs"));
}

/// The body of `fn name` in `src`, up to its closing brace.
fn body(src: &str, name: &str) -> String {
    let src = src.replace("\r\n", "\n");
    let start = src.find(&format!("fn {name}(")).unwrap_or_else(|| panic!("{name} not found"));
    let rest = &src[start..];
    rest[..rest.find("\n}\n").unwrap_or(rest.len())].to_string()
}

fn before(body: &str, first: &str, then: &str) -> bool {
    matches!((body.find(first), body.find(then)), (Some(a), Some(b)) if a < b)
}

#[test]
fn the_commands_answer_the_vault_windows_only() {
    let src = include_str!("note_reminder_public.rs");
    let commands: Vec<&str> = src
        .split("#[tauri::command]")
        .skip(1)
        .map(|c| c.split("pub async fn ").nth(1).unwrap().split('(').next().unwrap())
        .collect();
    assert_eq!(commands, ["secret_note_set_public_reminder", "secret_note_reminder_target"]);
    for name in &commands {
        let b = body(src, name);
        assert!(before(&b, "local_only(&webview)?;", "features::require(db.inner(), FEATURE)"), "{b}");
        assert!(before(&b, "features::require(db.inner(), FEATURE)", "unlocked("), "{b}");
        assert!(!crate::remote::command::is_allowed_action(name), "{name} must not reach the phone");
    }
    assert!(before(&body(src, "secret_note_reminder_target"), "is_handle(&handle)", "unlocked("));
    let reminders = include_str!("note_reminders.rs");
    for name in ["note_reminders_list", "note_reminder_fire"] {
        assert!(body(reminders, name).contains("local_only(&webview)?;"), "{name}");
        assert!(!crate::remote::command::is_allowed_action(name), "{name}");
    }
}

#[test]
fn every_vault_change_brings_the_table_in_line() {
    let src = include_str!("secret_vault.rs");
    for name in [
        "secret_vault_setup",
        "unlock_with",
        "secret_vault_change_password",
        "secret_vault_merge_old",
        "secret_note_create",
        "secret_note_update",
        "secret_note_set_fields",
        "secret_note_set_project",
        "secret_note_delete",
        "secret_notes_reorder",
        "secret_note_from_note",
    ] {
        assert!(body(src, name).contains("changed_synced("), "{name}");
    }
    assert!(body(include_str!("note_reminder_public.rs"), "secret_note_set_public_reminder").contains("changed_synced("));
    assert!(body(src, "secret_notes_list").contains("note_reminder_public::sync("));
    assert!(body(src, "secret_vault_status").contains("forget_without_vault("));
    // A new note with the flag is sealed with it in the same write.
    let create = body(src, "secret_note_create");
    assert!(before(&create, "vault::create(", "vault::set_public_reminder(") && create.matches("unlocked(").count() == 1);
}

#[test]
fn a_clicked_handle_finds_its_note_after_unlock() {
    let (mut data, dek) = vault_with("correct horse");
    let id = vault::create(&mut data, &dek, "t", "c", None, NoteWork::default()).unwrap().id;
    let metas = vault::list(&data, &dek).unwrap();
    assert_eq!(target(&metas, &handle(&id)), Some(id.clone()));
    assert_eq!(target(&metas, &handle("deleted-or-other-vault")), None);
    assert_eq!(target(&metas, &id), None, "a raw id is not a handle");
}

/// A vault read rewrites the table while another connection holds the write lock: it waits
/// for that writer instead of failing the sync.
#[tokio::test]
async fn reconciling_waits_for_a_concurrent_writer() {
    let app = crate::db::test_support::AppDb::open().await;
    // One stale row, so the rewrite has a row to delete.
    insert_row(&app.db, &handle("gone"), "2026-12-10", None).await;
    app.under_concurrent_writer(reconcile(&app.db, &[])).await.unwrap();
    assert!(rows(&app.db).await.is_empty());
    app.close().await;
}
