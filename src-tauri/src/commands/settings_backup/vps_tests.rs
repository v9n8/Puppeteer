use super::*;
use crate::db::test_support::memory_db;

/// `memory_db`'s seeded project `p1` linked to every server; `(id, label, trashed)`.
async fn db_with(servers: &[(&str, &str, bool)]) -> Db {
    let db = memory_db().await;
    for &(id, label, trashed) in servers {
        sqlx::query(
            "INSERT INTO servers \
             (id, label, host, port, username, auth_method, created_at, deleted_at) \
             VALUES (?, ?, 'example.com', 22, 'root', 'agent', 'c', ?)",
        )
        .bind(id)
        .bind(label)
        .bind(trashed.then_some("2026-12-25T00:00:00+00:00"))
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO project_servers (project_id, server_id, role, created_at) \
             VALUES ('p1', ?, 'production', 'c')",
        )
        .bind(id)
        .execute(&db)
        .await
        .unwrap();
    }
    db
}

async fn is_trashed(db: &Db, id: &str) -> bool {
    sqlx::query_scalar::<_, i64>("SELECT deleted_at IS NOT NULL FROM servers WHERE id = ?")
        .bind(id)
        .fetch_one(db)
        .await
        .unwrap()
        != 0
}

#[tokio::test]
async fn export_skips_trashed_servers_and_their_links() {
    let db = db_with(&[("v1", "prod", false), ("v2", "old", true)]).await;
    let rows = sqlx::query(EXPORT_SERVERS_SQL)
        .fetch_all(&db)
        .await
        .unwrap();
    let ids: Vec<String> = rows.iter().map(|r| r.get("id")).collect();
    assert_eq!(ids, ["v1"], "no row, so no passphrase or key either");
    let projects = super::super::collect_projects(&db).await.unwrap();
    // `memory_db` also seeds `p2`, so pick `p1` by id rather than by position.
    let p1 = projects.iter().find(|p| p.id == "p1").unwrap();
    let links: Vec<&str> = p1.servers.iter().map(|l| l.server.as_str()).collect();
    assert_eq!(links, ["prod"]);
}

#[tokio::test]
async fn import_revives_a_trashed_server_and_prefers_a_live_one() {
    let db = db_with(&[
        ("v1", "prod", true),
        ("v2", "dup", true),
        ("v3", "dup", false),
    ])
    .await;

    let local = local_server(&db, "prod").await.unwrap().unwrap();
    assert_eq!((local.id.as_str(), local.trashed), ("v1", true));
    assert_eq!(
        live_server_id(&db, "prod").await.unwrap(),
        None,
        "a link never lands on it"
    );
    assert!(revive(&db, "v1").await.unwrap());
    assert!(!revive(&db, "v1").await.unwrap(), "already back");
    assert!(!is_trashed(&db, "v1").await);
    assert_eq!(
        live_server_id(&db, "prod").await.unwrap().as_deref(),
        Some("v1")
    );

    let local = local_server(&db, "dup").await.unwrap().unwrap();
    assert_eq!(
        (local.id.as_str(), local.trashed),
        ("v3", false),
        "the live one wins"
    );
    assert!(
        is_trashed(&db, "v2").await,
        "and the one in the Trash stays there"
    );
    assert_eq!(
        live_server_id(&db, "dup").await.unwrap().as_deref(),
        Some("v3")
    );
    assert!(local_server(&db, "none").await.unwrap().is_none());
}

/// The event needs an AppHandle (no mock runtime here): check the import sends it on a revive.
#[test]
fn import_revive_emits_trash_changed() {
    // A Windows checkout has CRLF line endings.
    let src = include_str!("../settings_backup.rs").replace("\r\n", "\n");
    let import = &src[src.find("async fn import_vps(").unwrap()..];
    let import = &import[..import.find("\n}\n").unwrap()];
    let revive = import.find("vps::revive(db, &id)").unwrap();
    assert!(import[revive..].contains("if revived {\n"));
    assert!(import[revive..].contains("crate::commands::trash::emit_changed(app);"));
}

async fn set_protected_flag(db: &Db, id: &str, flag: i64) {
    sqlx::query("UPDATE servers SET protected = ? WHERE id = ?").bind(flag).bind(id).execute(db).await.unwrap();
}

async fn protected_flag(db: &Db, id: &str) -> i64 {
    sqlx::query_scalar("SELECT protected FROM servers WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
}

fn entry_json(protected: Option<&str>) -> String {
    let field = protected.map(|v| format!(r#","protected":{v}"#)).unwrap_or_default();
    format!(r#"{{"id":"v1","label":"prod","host":"example.com","port":22,"username":"root","auth_method":"agent"{field}}}"#)
}

#[tokio::test]
async fn the_flag_survives_an_export_and_import() {
    let from = db_with(&[("v1", "prod", false)]).await;
    set_protected_flag(&from, "v1", 1).await;
    let row = sqlx::query(EXPORT_SERVERS_SQL).fetch_one(&from).await.unwrap();
    assert_eq!(protected_of(&row), Some(true));
    let entry: super::super::VpsEntry = serde_json::from_str(&entry_json(Some("true"))).unwrap();
    let json = serde_json::to_value(&entry).unwrap();
    assert_eq!(json["protected"], true, "a new export always writes the field");

    let to = db_with(&[("v1", "prod", false)]).await;
    let outcome = import_protected(&to, "v1", entry.protected, Upsert::Unchanged).await.unwrap();
    assert_eq!((outcome, protected_flag(&to, "v1").await), (Upsert::Updated, 1));
    let again = import_protected(&to, "v1", entry.protected, Upsert::Unchanged).await.unwrap();
    assert_eq!(again, Upsert::Unchanged, "nothing changed the second time");
    let created = import_protected(&to, "v1", Some(true), Upsert::Created).await.unwrap();
    assert_eq!(created, Upsert::Created);
}

#[tokio::test]
async fn an_older_bundle_never_turns_protection_off() {
    let old: super::super::VpsEntry = serde_json::from_str(&entry_json(None)).unwrap();
    assert_eq!(old.protected, None);
    let db = db_with(&[("v1", "prod", false), ("v2", "new", false)]).await;
    set_protected_flag(&db, "v1", 1).await;
    let kept = import_protected(&db, "v1", old.protected, Upsert::Unchanged).await.unwrap();
    assert_eq!((kept, protected_flag(&db, "v1").await), (Upsert::Unchanged, 1), "stays protected");
    // A server the bundle creates starts at the column default.
    import_protected(&db, "v2", old.protected, Upsert::Created).await.unwrap();
    assert_eq!(protected_flag(&db, "v2").await, 0);
    // A bundle that says false is the user's own choice: it is applied.
    let off: super::super::VpsEntry = serde_json::from_str(&entry_json(Some("false"))).unwrap();
    import_protected(&db, "v1", off.protected, Upsert::Unchanged).await.unwrap();
    assert_eq!(protected_flag(&db, "v1").await, 0);
    assert!(serde_json::from_str::<super::super::VpsEntry>(&entry_json(Some("\"yes\""))).is_err());
}

#[test]
fn import_writes_the_flag_before_the_passphrase() {
    let src = include_str!("../settings_backup.rs").replace("\r\n", "\n");
    let import = &src[src.find("async fn import_vps(").unwrap()..];
    let import = &import[..import.find("\n}\n").unwrap()];
    let write = import.find("outcome = vps::import_protected(db, &id, entry.protected, outcome).await?;").unwrap();
    assert!(write < import.find("secrets::set_server_secret(&id, pass)").unwrap());
}
