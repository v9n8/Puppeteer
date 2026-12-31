//! VPS servers in the Trash: the kind file keeps the links and passphrase
//! until a purge, which removes them with the row.

use super::*;
use crate::commands::vps_servers::list_servers;
use crate::secrets;
use crate::db::test_support::memory_db;
use crate::trash_kinds::{list_trash_items_inner, purge_item_inner, restore_item_inner};

/// Two live servers mapped to `memory_db`'s seeded `p1`; unique ids because the
/// passphrase store is shared by every test of the binary.
async fn two_servers(db: &Db) -> (String, String) {
    let (a, b) = (
        uuid::Uuid::new_v4().to_string(),
        uuid::Uuid::new_v4().to_string(),
    );
    for (id, label) in [(&a, "prod"), (&b, "stage")] {
        sqlx::query(
            "INSERT INTO servers (id, label, host, port, username, auth_method, created_at) \
             VALUES (?, ?, 'example.com', 22, 'root', 'agent', 'c')",
        )
        .bind(id)
        .bind(label)
        .execute(db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO project_servers (project_id, server_id, role, created_at) \
             VALUES ('p1', ?, 'production', 'c')",
        )
        .bind(id)
        .execute(db)
        .await
        .unwrap();
    }
    secrets::set_server_secret(&a, "pass").unwrap();
    (a, b)
}

async fn live_ids(db: &Db) -> Vec<String> {
    list_servers(db)
        .await
        .unwrap()
        .into_iter()
        .map(|s| s.id)
        .collect()
}

async fn count(db: &Db, sql: &str, id: &str) -> i64 {
    sqlx::query_scalar(sql)
        .bind(id)
        .fetch_one(db)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_trashed_server_is_listed_and_comes_back() {
    let db = memory_db().await;
    let (a, b) = two_servers(&db).await;
    assert!(trash(&db, &a).await.unwrap());
    assert!(!trash(&db, &a).await.unwrap(), "already in the Trash");
    assert!(!trash(&db, "missing").await.unwrap());
    assert_eq!(
        live_ids(&db).await,
        [b.clone()],
        "the Servers list hides it"
    );

    let listed = list_trash_items_inner(&db).await.unwrap();
    assert_eq!(listed.len(), 1);
    let item = &listed[0];
    assert_eq!(
        (item.kind, item.id.as_str(), item.name.as_str()),
        (TrashKind::VpsServer, a.as_str(), "prod")
    );
    assert_eq!(item.detail.as_deref(), Some("root@example.com:22"));
    assert_eq!(
        (item.project_id.as_deref(), item.project_name.as_deref()),
        (None, None)
    );

    restore_item_inner(&db, TrashKind::VpsServer, &a)
        .await
        .unwrap();
    assert_eq!(live_ids(&db).await, [a.clone(), b], "both back, by label");
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM project_servers WHERE server_id = ?",
            &a
        )
        .await,
        1
    );
    assert!(secrets::has_server_secret(&a), "the passphrase stayed");
    assert_eq!(
        restore_item_inner(&db, TrashKind::VpsServer, &a).await,
        Err(shared::NOT_IN_TRASH.to_string())
    );
}

#[tokio::test]
async fn purge_refuses_live_and_removes_row_links_and_secret() {
    let db = memory_db().await;
    let app_data = std::env::temp_dir();
    let (a, _) = two_servers(&db).await;
    assert_eq!(
        purge_item_inner(&db, &app_data, TrashKind::VpsServer, &a).await,
        Err(shared::NOT_IN_TRASH.to_string()),
        "a live server is never purged"
    );
    assert!(secrets::has_server_secret(&a));

    assert!(trash(&db, &a).await.unwrap());
    let done = purge_item_inner(&db, &app_data, TrashKind::VpsServer, &a)
        .await
        .unwrap();
    assert_eq!(
        done,
        PurgeOutcome::default(),
        "no key folder, so nothing left over"
    );
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM servers WHERE id = ?", &a).await,
        0
    );
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM project_servers WHERE server_id = ?",
            &a
        )
        .await,
        0
    );
    assert!(!secrets::has_server_secret(&a));
    assert!(list_trash_items_inner(&db).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_purge_racing_a_restore_keeps_the_live_server() {
    let db = memory_db().await;
    let (a, _) = two_servers(&db).await;
    // The kind's Trash check already passed, then an Undo brought the server back.
    assert_eq!(
        crate::commands::vps_servers::hard_delete_server(&db, &a).await,
        Err(shared::NOT_IN_TRASH.to_string())
    );
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM servers WHERE id = ?", &a).await,
        1
    );
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM project_servers WHERE server_id = ?",
            &a
        )
        .await,
        1
    );
    assert!(secrets::has_server_secret(&a));
}

#[tokio::test]
async fn a_trashed_server_takes_no_project_toggle() {
    use crate::commands::vps_servers::{set_project_server_enabled, unmap_server_role};
    let db = memory_db().await;
    let (a, b) = two_servers(&db).await;
    crate::commands::settings::set_setting(&db, "feature.infra_access.vps", "true")
        .await
        .unwrap();
    let links = "SELECT COUNT(*) FROM project_servers WHERE server_id = ?";
    sqlx::query("DELETE FROM project_servers WHERE server_id = ?")
        .bind(&b)
        .execute(&db)
        .await
        .unwrap();
    assert!(trash(&db, &a).await.unwrap());
    assert!(trash(&db, &b).await.unwrap());

    let not_found = Err("Server not found".to_string());
    assert_eq!(
        set_project_server_enabled(&db, "p1", &a, false).await,
        not_found
    );
    assert_eq!(
        unmap_server_role(&db, "p1", &a, "production").await,
        not_found
    );
    assert_eq!(
        count(&db, links, &a).await,
        1,
        "off and unmap keep the link a restore brings back"
    );
    assert_eq!(
        set_project_server_enabled(&db, "p1", &b, true).await,
        not_found
    );
    assert_eq!(
        count(&db, links, &b).await,
        0,
        "on maps nothing to grant SSH on restore"
    );
}

#[tokio::test]
async fn purge_drops_only_that_servers_command_log() {
    let db = memory_db().await;
    let app_data = std::env::temp_dir();
    let (a, b) = two_servers(&db).await;
    for (id, server) in [("a1", &a), ("a2", &a), ("b1", &b)] {
        sqlx::query(
            "INSERT INTO server_commands (id, server_id, command, ok, duration_ms, created_at) \
             VALUES (?, ?, 'uptime', 1, 5, '2026-12-01T00:00:00.000Z')",
        )
        .bind(format!("{id}-{server}"))
        .bind(server)
        .execute(&db)
        .await
        .unwrap();
    }
    let log = "SELECT COUNT(*) FROM server_commands WHERE server_id = ?";
    assert!(purge_item_inner(&db, &app_data, TrashKind::VpsServer, &a).await.is_err());
    assert_eq!(count(&db, log, &a).await, 2, "a refused purge keeps the log");
    assert!(trash(&db, &a).await.unwrap());
    assert_eq!(count(&db, log, &a).await, 2, "the Trash keeps the log");

    purge_item_inner(&db, &app_data, TrashKind::VpsServer, &a)
        .await
        .unwrap();
    assert_eq!(count(&db, log, &a).await, 0, "the purge drops its log");
    assert_eq!(count(&db, log, &b).await, 1, "another server's log stays");
}
