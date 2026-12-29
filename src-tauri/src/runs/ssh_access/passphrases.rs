//! The VPS passphrases a run start needs, read on the blocking pool: a Keychain read can wait behind
//! a macOS prompt, and on an async worker it would stall every task queued there. A failed task reads
//! as "no passphrase" (logged): the key is then not loaded, the same fail-soft as a missing one.

use std::collections::HashMap;

/// Per id, in order, whether a passphrase is stored (the value is never read).
pub(super) async fn have(ids: Vec<String>) -> Vec<bool> {
    let n = ids.len();
    tokio::task::spawn_blocking(move || have_now(&ids)).await.unwrap_or_else(|e| {
        tracing::warn!(event = "ssh_passphrase_check_failed", error = %e);
        vec![false; n]
    })
}

/// The stored passphrase of one server, read at the last moment before `ssh-add`.
pub(super) async fn get(id: String) -> Option<String> {
    tokio::task::spawn_blocking(move || get_now(&id)).await.unwrap_or_else(|e| {
        tracing::warn!(event = "ssh_passphrase_read_failed", error = %e);
        None
    })
}

/// The stored passphrases of `ids`, by id (ids without one are left out). For one run start only.
pub(super) async fn get_all(ids: Vec<String>) -> HashMap<String, String> {
    tokio::task::spawn_blocking(move || get_all_now(ids)).await.unwrap_or_else(|e| {
        tracing::warn!(event = "ssh_passphrase_read_failed", error = %e);
        HashMap::new()
    })
}

fn get_all_now(ids: Vec<String>) -> HashMap<String, String> {
    ids.into_iter().filter_map(|id| get_now(&id).map(|p| (id, p))).collect()
}

fn have_now(ids: &[String]) -> Vec<bool> {
    ids.iter().map(|id| crate::secrets::has_server_secret(id)).collect()
}

fn get_now(id: &str) -> Option<String> {
    crate::secrets::get_server_secret(id).passphrase
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    /// Ids fresh per test: the secret store is shared by the test binary.
    fn three_ids() -> Vec<String> {
        (0..3).map(|_| uuid::Uuid::new_v4().to_string()).collect()
    }

    #[tokio::test]
    async fn each_answer_belongs_to_its_own_id() {
        let ids = three_ids();
        crate::secrets::set_server_secret(&ids[1], "pass").unwrap();
        let flags = have(ids.clone()).await;
        let (one, none) = (get(ids[1].clone()).await, get(ids[0].clone()).await);
        let all = get_all(ids.clone()).await;
        crate::secrets::delete_server_secret(&ids[1]).unwrap();
        assert_eq!(flags, [false, true, false]);
        assert_eq!((one.as_deref(), none), (Some("pass"), None));
        assert_eq!(all, HashMap::from([(ids[1].clone(), "pass".to_string())]));
    }

    /// `mapped_servers_for_project` pairs the flags with its rows by position.
    #[tokio::test]
    async fn only_the_server_with_a_passphrase_is_flagged() {
        let db: Db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        for sql in [
            "CREATE TABLE servers (id TEXT PRIMARY KEY, label TEXT, host TEXT, port INTEGER, username TEXT, \
             auth_method TEXT, private_key_path TEXT, deleted_at TEXT)",
            "CREATE TABLE project_servers (project_id TEXT, server_id TEXT, role TEXT)",
        ] {
            sqlx::query(sql).execute(&db).await.unwrap();
        }
        let ids = three_ids();
        for (id, label) in ids.iter().zip(["a", "b", "c"]) {
            sqlx::query("INSERT INTO servers VALUES (?, ?, 'h', 22, 'u', 'key', '/k', NULL)").bind(id).bind(label).execute(&db).await.unwrap();
            sqlx::query("INSERT INTO project_servers VALUES ('p1', ?, 'production')").bind(id).execute(&db).await.unwrap();
        }
        crate::secrets::set_server_secret(&ids[1], "pass").unwrap();
        let mapped = super::super::mapped_servers_for_project(&db, "p1").await;
        crate::secrets::delete_server_secret(&ids[1]).unwrap();
        let flags: Vec<(String, bool)> = mapped.unwrap().into_iter().map(|m| (m.server_id, m.server.has_passphrase)).collect();
        assert_eq!(flags, [(ids[0].clone(), false), (ids[1].clone(), true), (ids[2].clone(), false)]);
    }
}
