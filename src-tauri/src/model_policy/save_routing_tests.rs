//! The routing half of saving the list: the preview names the rows that move,
//! the save writes them as a `model_off` version with the list and the
//! defaults, or writes nothing.

use super::*;
use crate::commands::models::fixtures::{memory_db, set};
use crate::runs::routing::active::{self, ActiveModels};
use crate::runs::routing::policy::{self, v1_table, KindRule};
use crate::runs::routing::tier::{Effort, Model, Tier};
use crate::runs::routing::update::{AUTO_SETTING, NOTICE_SETTING, PROPOSAL_SETTING};

const HAIKU_OFF: &str = r#"{"claude":["claude-sonnet-4-6","claude-opus-4-8"],"codex":null}"#;

/// A seeded table and a translate model on Haiku, which the list turns off.
async fn db() -> Db {
    let db = memory_db().await;
    policy::ensure_seeded(&db).await.unwrap();
    set(&db, "translate_model", "claude-haiku-4-5").await;
    db
}

async fn setting(db: &Db, key: &str) -> Option<String> {
    sqlx::query_scalar("SELECT value FROM settings WHERE key = ?").bind(key).fetch_optional(db).await.unwrap()
}

async fn count(db: &Db) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM routing_policies").fetch_one(db).await.unwrap()
}

#[tokio::test]
async fn a_dry_run_reports_the_routing_moves_and_writes_nothing() {
    let db = db().await;
    set(&db, PROPOSAL_SETTING, r#"{"based_on":1,"created_at":"t","changes":[]}"#).await;
    let moves = save(&db, HAIKU_OFF, true).await.unwrap();
    let after = ActiveModels::from_parts(&EnabledModels::parse(Some(HAIKU_OFF)), &[]);
    assert_eq!(moves.routing, active::reconcile(&v1_table(), &after).1);
    let search = moves.routing.iter().find(|c| c.kind == "search").expect("search moves");
    assert_eq!(search.floor, Some(Tier::new(Model::Sonnet, Effort::Low)));
    assert_eq!(moves.routing_version, None);
    assert_eq!(count(&db).await, 1);
    assert_eq!(setting(&db, SETTING).await, None);
    assert_eq!(setting(&db, "translate_model").await.as_deref(), Some("claude-haiku-4-5"));
    assert!(setting(&db, PROPOSAL_SETTING).await.is_some());
    assert_eq!(setting(&db, NOTICE_SETTING).await, None);
}

#[tokio::test]
async fn a_save_writes_the_list_the_defaults_and_the_model_off_version_together() {
    let db = db().await;
    set(&db, AUTO_SETTING, "false").await;
    let dry = save(&db, HAIKU_OFF, true).await.unwrap();
    let saved = save(&db, HAIKU_OFF, false).await.unwrap();
    assert_eq!((&saved.defaults, &saved.routing), (&dry.defaults, &dry.routing));
    assert_eq!(saved.defaults.len(), 1, "{:?}", saved.defaults);
    assert_eq!(setting(&db, "translate_model").await.as_deref(), Some(saved.defaults[0].to.as_str()));
    assert_eq!(setting(&db, SETTING).await, Some(EnabledModels::parse(Some(HAIKU_OFF)).to_json()));

    let (version, source, table, text, changes): (i64, String, String, String, String) = sqlx::query_as(
        "SELECT version, source, table_json, text, changes_json FROM routing_policies ORDER BY version DESC LIMIT 1",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!((saved.routing_version, source.as_str()), (Some(version), "model_off"));
    assert_eq!(count(&db).await, 2);
    assert_eq!(serde_json::from_str::<Vec<Change>>(&changes).unwrap(), saved.routing);
    assert!(!serde_json::from_str::<Vec<KindRule>>(&table).unwrap().iter().any(|r| {
        r.tier.into_iter().chain(r.floor).any(|t| t.model == Model::Haiku)
    }));
    assert!(text.contains("Steps: model sonnet < opus;") && !text.contains("haiku"), "{text}");
    // The table moved, the user chose nothing: automatic updates stay off; they saw the preview, so no notice.
    assert_eq!(setting(&db, AUTO_SETTING).await.as_deref(), Some("false"));
    assert_eq!(setting(&db, NOTICE_SETTING).await, None);

    assert_eq!(save(&db, HAIKU_OFF, false).await.unwrap(), ModelMoves::default(), "nothing left to move");
    assert_eq!(count(&db).await, 2);
}

#[tokio::test]
async fn a_failed_version_write_leaves_the_list_and_the_defaults_as_they_were() {
    let db = db().await;
    sqlx::query("INSERT INTO projects (id, name, path, created_at, default_model_claude) VALUES ('p1', 'a', '/a', 'c', 'claude-haiku-4-5')")
        .execute(&db)
        .await
        .unwrap();
    // The version is the last write of the transaction: fail it.
    sqlx::query(
        "CREATE TRIGGER no_model_off BEFORE INSERT ON routing_policies WHEN NEW.source = 'model_off' \
         BEGIN SELECT RAISE(ABORT, 'blocked'); END",
    )
    .execute(&db)
    .await
    .unwrap();
    assert!(save(&db, HAIKU_OFF, false).await.is_err());
    assert_eq!(setting(&db, SETTING).await, None);
    assert_eq!(setting(&db, "translate_model").await.as_deref(), Some("claude-haiku-4-5"));
    let project: Option<String> =
        sqlx::query_scalar("SELECT default_model_claude FROM projects WHERE id = 'p1'").fetch_one(&db).await.unwrap();
    assert_eq!(project.as_deref(), Some("claude-haiku-4-5"));
    assert_eq!(count(&db).await, 1);
}

#[tokio::test]
async fn a_list_that_turns_off_no_model_in_the_table_makes_no_version() {
    // A Codex list on a table with no Codex tier; every Claude family still named.
    for list in [
        r#"{"claude":null,"codex":["gpt-a"]}"#,
        r#"{"claude":["claude-haiku-4-5","claude-sonnet-4-6","claude-opus-4-8"],"codex":null}"#,
    ] {
        let db = db().await;
        assert!(save(&db, list, true).await.unwrap().routing.is_empty(), "{list}");
        let saved = save(&db, list, false).await.unwrap();
        assert_eq!((saved.routing.len(), saved.routing_version), (0, None), "{list}");
        assert_eq!(count(&db).await, 1, "{list}");
    }
}
