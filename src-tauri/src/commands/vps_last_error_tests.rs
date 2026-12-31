//! The stored reason of a server's last failed test: read back by every list, written only by
//! the test (never swallowed), and dropped when an edit points the server somewhere else.

use super::*;

async fn db_with_failed_server() -> Db {
    let db = crate::db::test_support::memory_db().await;
    for sql in [
        "INSERT INTO servers (id, label, host, port, username, auth_method, created_at, status, \
         last_checked_at, last_error_code, last_error_detail) \
         VALUES ('v1', 'prod', 'example.com', 22, 'root', 'agent', 'c', 'offline', 't', 'auth', 'root@example.com: Permission denied'), \
                ('v2', 'old', 'example.org', 22, 'root', 'agent', 'c', NULL, NULL, NULL, NULL)",
        "INSERT INTO project_servers (project_id, server_id, role, created_at) VALUES ('p1', 'v1', 'production', 'c')",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    db
}

#[tokio::test]
async fn lists_carry_the_stored_error() {
    let db = db_with_failed_server().await;
    let want = (Some("auth".to_string()), Some("root@example.com: Permission denied".to_string()));

    let all = list_servers(&db).await.unwrap();
    let v1 = all.iter().find(|s| s.id == "v1").unwrap();
    assert_eq!((v1.last_error_code.clone(), v1.last_error_detail.clone()), want);
    let v2 = all.iter().find(|s| s.id == "v2").unwrap();
    assert_eq!((v2.last_error_code.clone(), v2.last_error_detail.clone()), (None, None));
    let json = serde_json::to_value(v2).unwrap();
    assert!(json["last_error_code"].is_null() && json["last_error_detail"].is_null(), "{json}");

    let linked = project_servers_of(&db, "p1").await.unwrap();
    assert_eq!((linked[0].last_error_code.clone(), linked[0].last_error_detail.clone()), want);
    let one = fetch_server(&db, "v1").await.unwrap();
    assert_eq!((one.last_error_code, one.last_error_detail), want);
}

fn edit(host: &str, port: i64, username: &str, label: &str) -> UpdateServerPayload {
    UpdateServerPayload {
        id: "v1".into(),
        label: label.into(),
        host: host.into(),
        port: Some(port),
        username: username.into(),
        auth_method: "agent".into(),
        private_key_path: None,
        private_key_source_path: None,
        tags: None,
        passphrase: None,
        protected: None,
    }
}

/// A result and its reason (and the fix the UI builds from host / port / user) only hold for the target tested.
#[tokio::test]
async fn editing_the_target_clears_the_stored_error() {
    let db = db_with_failed_server().await;
    crate::commands::settings::set_setting(&db, "feature.infra_access.vps", "true").await.unwrap();

    let kept = update_server(&db, edit(" example.com ", 22, "root", "renamed")).await.unwrap();
    assert_eq!(kept.last_error_code.as_deref(), Some("auth"), "a label edit keeps the reason");
    assert!(kept.last_error_detail.is_some());
    assert_eq!((kept.status.as_deref(), kept.last_checked_at.as_deref()), (Some("offline"), Some("t")), "and the result");

    for (host, port, user) in [("example.net", 22, "root"), ("example.com", 2222, "root"), ("example.com", 22, "deploy")] {
        sqlx::query("UPDATE servers SET host = 'example.com', port = 22, username = 'root', last_error_code = 'auth', \
                     last_error_detail = 'd', status = 'online', last_checked_at = 't' WHERE id = 'v1'")
            .execute(&db)
            .await
            .unwrap();
        let got = update_server(&db, edit(host, port, user, "prod")).await.unwrap();
        assert_eq!((got.last_error_code, got.last_error_detail), (None, None), "{user}@{host}:{port}");
        assert_eq!((got.status, got.last_checked_at), (None, None), "not checked yet, as a new server: {user}@{host}:{port}");
    }
}

/// The test command writes through `save_test_result` (with the server it probed), which logs a failed write.
#[test]
fn the_test_result_write_is_not_swallowed() {
    let src = include_str!("vps_servers.rs");
    let cmd = &src[src.find("pub async fn test_vps_connection(").unwrap()..];
    let cmd = &cmd[..cmd.find("\n}\n").unwrap()];
    assert!(cmd.contains("save_test_result(db.inner(), &server, result)"), "{cmd}");
    assert!(!cmd.contains("let _ ="), "{cmd}");
}

/// The server's stdout is only checked for the marker: `detail` is built from stderr alone.
#[test]
fn stdout_never_reaches_the_detail() {
    let src = include_str!("vps_servers.rs");
    let probe = &src[src.find("async fn run_ssh_probe(").unwrap()..];
    let probe = &probe[..probe.find("\n}\n").unwrap()];
    assert_eq!(probe.matches("output.stdout").count(), 1, "{probe}");
    assert!(probe.contains("stdout.contains(\"puppeteer-ok\")"), "{probe}");
    assert!(probe.contains("let stderr = String::from_utf8_lossy(&output.stderr);"), "{probe}");
    assert!(probe.contains("failure_detail(&stderr)") && !probe.contains("failure_detail(&stdout)"), "{probe}");
}

/// A backup import that changes an existing server, tags included, also drops its stored reason.
#[test]
fn a_restore_that_changes_a_server_clears_its_stored_error() {
    let src = include_str!("settings_backup.rs");
    let update = &src[src.find("\"UPDATE servers SET host = ?").unwrap()..];
    let update = &update[..update.find("WHERE").unwrap()];
    assert!(update.contains("last_error_code = NULL, last_error_detail = NULL"), "{update}");
}
