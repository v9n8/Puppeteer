//! A module locked off for this release (`Module::unavailable`): off with every
//! prop whatever is stored, and the stored values are kept so that clearing the
//! flag brings the user's choices back.

use super::*;
use crate::commands::settings::set_setting;

/// Every Remote switch stored on, as a machine that used Remote before keeps them.
const REMOTE_ON: &[(&str, &str)] = &[
    ("feature.remote", "true"),
    ("feature.remote.remote_control", "true"),
    ("feature.remote.web_push", "true"),
];

fn rows(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

async fn db_with(pairs: &[(&str, &str)]) -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    for (key, value) in pairs {
        set_setting(&db, key, value).await.unwrap();
    }
    db
}

async fn value(db: &Db, key: &str) -> Option<String> {
    sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(key)
        .fetch_optional(db)
        .await
        .unwrap()
}

#[test]
fn remote_stays_off_whatever_is_stored() {
    let tree = resolve(&rows(REMOTE_ON));
    let remote = tree.iter().find(|m| m.module == "remote").unwrap();
    assert!(!remote.enabled);
    assert!(remote.unavailable);
    assert!(!remote.locked, "locked means always on: no core chip");
    assert_eq!(remote.props.len(), 2);
    for p in &remote.props {
        assert!(!p.effective, "{}", p.id);
        assert!(p.unavailable, "{}", p.id);
        assert_eq!(p.reason_key, Some("features.reason.unavailable"), "{}", p.id);
        assert_eq!(p.stored, Some(true), "{}: the saved choice is kept", p.id);
    }
    for id in ["remote", crate::remote::FEATURE, crate::remote::PUSH_FEATURE] {
        assert!(!effective(&tree, id), "{id}");
    }
    // Every other module is untouched by the flag.
    assert!(tree.iter().filter(|m| m.module != "remote").all(|m| !m.unavailable));
    assert!(tree.iter().flat_map(|m| &m.props).filter(|p| !p.id.starts_with("remote.")).all(|p| !p.unavailable));
}

#[test]
fn only_remote_is_unavailable() {
    let unavailable: Vec<&str> = MODULES.iter().filter(|m| m.unavailable).map(|m| m.id).collect();
    assert_eq!(unavailable, ["remote"]);
}

#[test]
fn a_backup_with_remote_on_changes_nothing() {
    // What `on_features_changed` compares after an import or a write.
    let (before, after) = (resolve(&HashMap::new()), resolve(&rows(REMOTE_ON)));
    for id in ["remote", crate::remote::FEATURE, crate::remote::PUSH_FEATURE] {
        assert_eq!(effective(&before, id), effective(&after, id), "{id}");
    }
    assert!(turned_off(&before, &after).is_empty() && turned_off(&after, &before).is_empty());
}

#[test]
fn reset_and_the_upgrade_seed_write_no_remote_row() {
    let defaults = default_rows();
    let remote: Vec<&String> = defaults.keys().filter(|k| matches!(owner(k), Some((m, _)) if m.id == "remote")).collect();
    assert!(remote.is_empty(), "{remote:?}");
}

#[tokio::test]
async fn gates_refuse_remote_and_keep_the_stored_rows() {
    let mut stored = REMOTE_ON.to_vec();
    stored.push((crate::remote::KEY_ENABLED, "true"));
    let db = db_with(&stored).await;
    for id in [crate::remote::FEATURE, crate::remote::PUSH_FEATURE] {
        assert_eq!(require(&db, id).await, Err(format!("feature_disabled: {id}")));
        assert!(!is_on(&db, id).await, "{id}");
    }
    for (key, v) in &stored {
        assert_eq!(value(&db, key).await.as_deref(), Some(*v), "{key}");
    }
}
