use super::*;
use crate::commands::vps_servers::{list_servers, update_server, CreateServerPayload, UpdateServerPayload};
use crate::db::test_support::{db_before, memory_db, migrate_where};

/// The migration that adds the column, found by its name (its number is taken at merge time).
fn migration_name() -> String {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    let names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.ends_with("_server_protected.sql"))
        .collect();
    assert_eq!(names.len(), 1, "one migration adds servers.protected: {names:?}");
    names[0].clone()
}

async fn flag_of(db: &Db, id: &str) -> i64 {
    sqlx::query_scalar("SELECT protected FROM servers WHERE id = ?")
        .bind(id)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn db_with(servers: &[(&str, i64)]) -> Db {
    let db = memory_db().await;
    for &(id, flag) in servers {
        sqlx::query(
            "INSERT INTO servers (id, label, host, port, username, auth_method, created_at, protected) \
             VALUES (?, ?, 'example.com', 22, 'root', 'agent', 'c', ?)",
        )
        .bind(id)
        .bind(id)
        .bind(flag)
        .execute(&db)
        .await
        .unwrap();
    }
    db
}

#[tokio::test]
async fn the_migration_keeps_old_rows_and_leaves_them_unprotected() {
    let name = migration_name();
    let db = db_before(&name).await;
    sqlx::query(
        "INSERT INTO servers (id, label, host, port, username, auth_method, created_at) \
         VALUES ('v1', 'prod', 'example.com', 2222, 'deploy', 'agent', 'c')",
    )
    .execute(&db)
    .await
    .unwrap();
    migrate_where(&db, |_| true).await;
    let (label, port, flag): (String, i64, i64) =
        sqlx::query_as("SELECT label, port, protected FROM servers WHERE id = 'v1'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!((label.as_str(), port, flag), ("prod", 2222, 0));
}

const CREATE: &str = r#"{"label":"Prod","host":"example.com","username":"root","auth_method":"agent""#;
const UPDATE: &str = r#"{"id":"v1","label":"Prod","host":"example.com","username":"root","auth_method":"agent""#;

#[test]
fn payloads_take_only_a_bool_and_a_missing_flag_is_none() {
    let create = |tail: &str| serde_json::from_str::<CreateServerPayload>(&format!("{CREATE}{tail}}}"));
    let update = |tail: &str| serde_json::from_str::<UpdateServerPayload>(&format!("{UPDATE}{tail}}}"));
    assert_eq!(create("").unwrap().protected, None);
    assert_eq!(update("").unwrap().protected, None);
    assert_eq!(create(r#","protected":true"#).unwrap().protected, Some(true));
    assert_eq!(update(r#","protected":false"#).unwrap().protected, Some(false));
    for bad in [r#","protected":"yes""#, r#","protected":1"#, r#","protected":[true]"#] {
        assert!(create(bad).is_err(), "create {bad}");
        assert!(update(bad).is_err(), "update {bad}");
    }
}

#[tokio::test]
async fn a_missing_flag_keeps_the_stored_value() {
    let db = db_with(&[("on", 1), ("off", 0)]).await;
    assert!(!set_flag(&db, "on", None).await.unwrap());
    assert!(!set_flag(&db, "off", None).await.unwrap());
    assert_eq!((flag_of(&db, "on").await, flag_of(&db, "off").await), (1, 0));

    assert!(set_flag(&db, "off", Some(true)).await.unwrap(), "turned on");
    assert!(!set_flag(&db, "off", Some(true)).await.unwrap(), "already on");
    assert!(set_flag(&db, "on", Some(false)).await.unwrap(), "turned off");
    assert_eq!((flag_of(&db, "on").await, flag_of(&db, "off").await), (0, 1));
    assert!(!set_flag(&db, "missing", Some(true)).await.unwrap(), "no such server");
}

#[tokio::test]
async fn the_list_carries_the_flag() {
    let db = db_with(&[("a-on", 1), ("b-off", 0)]).await;
    let flags: Vec<(String, bool)> =
        list_servers(&db).await.unwrap().into_iter().map(|s| (s.id, s.protected)).collect();
    assert_eq!(flags, [("a-on".to_string(), true), ("b-off".to_string(), false)]);
}

#[tokio::test]
async fn trash_and_restore_keep_the_flag() {
    let db = db_with(&[("v1", 1)]).await;
    assert!(crate::trash_kinds::vps_server::trash(&db, "v1").await.unwrap());
    assert_eq!(flag_of(&db, "v1").await, 1);
    crate::trash_kinds::vps_server::restore(&db, "v1").await.unwrap();
    assert_eq!(flag_of(&db, "v1").await, 1, "a restored server is still protected");
}

/// The create command needs a Tauri `State`; check in the source that it binds
/// the flag (missing = off).
#[test]
fn create_writes_the_flag() {
    let src = include_str!("vps_servers.rs").replace("\r\n", "\n");
    let at = &src[src.find("pub async fn create_vps_server(").unwrap()..];
    let create = &at[..at.find("\n}\n").unwrap()];
    assert!(create.contains("tags, status, last_checked_at, created_at, protected)"), "{create}");
    assert!(create.contains(".bind(payload.protected.unwrap_or(false))"), "{create}");
}

fn edit(auth_method: &str, key_source: Option<&str>, protected: Option<bool>) -> UpdateServerPayload {
    UpdateServerPayload {
        id: "v1".into(),
        label: "prod".into(),
        host: "example.com".into(),
        port: Some(22),
        username: "root".into(),
        auth_method: auth_method.into(),
        private_key_path: None,
        private_key_source_path: key_source.map(str::to_string),
        tags: None,
        passphrase: None,
        protected,
    }
}

/// An update writes the flag with the other fields: missing keeps it, and a
/// save that fails (here an unreadable key file) leaves it as it was.
#[tokio::test]
async fn an_update_writes_the_flag_with_the_other_fields() {
    let db = db_with(&[("v1", 1)]).await;
    crate::commands::settings::set_setting(&db, "feature.infra_access.vps", "true").await.unwrap();
    update_server(&db, edit("agent", None, None)).await.unwrap();
    assert_eq!(flag_of(&db, "v1").await, 1, "missing = kept");
    let missing = std::env::temp_dir().join(format!("no-such-key-{}", uuid::Uuid::new_v4()));
    let failed = update_server(&db, edit("key", Some(missing.to_str().unwrap()), Some(false))).await;
    assert!(failed.is_err());
    assert_eq!(flag_of(&db, "v1").await, 1, "a failed save keeps the flag");
    assert!(!update_server(&db, edit("agent", None, Some(false))).await.unwrap().protected);
    assert_eq!(flag_of(&db, "v1").await, 0);
    assert!(update_server(&db, edit("agent", None, Some(true))).await.unwrap().protected);
}
