//! The write half of a new policy version, on a connection the caller holds:
//! a caller that already runs its own transaction (saving the model list)
//! writes the version inside it, so both land or neither does.

use chrono::Utc;
use sqlx::SqliteConnection;

use super::Change;
use crate::runs::routing::policy::{self, KindRule};
use crate::runs::routing::tier::Model;

/// Write the next version: its texts (Claude, with rule 3 naming `families`;
/// Codex when the table has a Codex section) built from `table`, stored whole.
/// The caller owns BEGIN / COMMIT; open it IMMEDIATE, as this reads before it writes.
pub(crate) async fn insert_version(
    conn: &mut SqliteConnection,
    source: &str,
    table: &[KindRule],
    changes: &[Change],
    families: &[Model],
) -> Result<i64, String> {
    let version: i64 = sqlx::query_scalar("SELECT COALESCE(MAX(version), 0) + 1 FROM routing_policies")
        .fetch_one(&mut *conn)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::query(
        "INSERT INTO routing_policies (version, created_at, source, table_json, text, changes_json, codex_text) \
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(version)
    .bind(Utc::now().to_rfc3339())
    .bind(source)
    .bind(serde_json::to_string(table).map_err(|e| e.to_string())?)
    .bind(policy::policy_text(version, table, families))
    .bind(serde_json::to_string(changes).map_err(|e| e.to_string())?)
    .bind(policy::codex_policy_text(version, table))
    .execute(&mut *conn)
    .await
    .map_err(|e| e.to_string())?;
    Ok(version)
}

#[cfg(test)]
mod tests {
    use super::super::{create_version, current_table, tests::db};
    use super::*;

    async fn text(db: &crate::db::Db, version: i64) -> String {
        sqlx::query_scalar("SELECT text FROM routing_policies WHERE version = ?").bind(version).fetch_one(db).await.unwrap()
    }

    /// Every source goes through here, so each new version names the families on when it is made.
    #[tokio::test]
    async fn a_new_version_names_the_families_on_now() {
        let db = db().await;
        let (_, table) = current_table(&db).await.unwrap();
        let all_on = create_version(&db, "auto", &table, &[]).await.unwrap();
        assert_eq!(text(&db, all_on).await, policy::policy_text(all_on, &table, &Model::ALL));

        let enabled = r#"{"claude":["claude-sonnet-5-5","claude-opus-5-5"],"codex":null}"#;
        crate::commands::settings::set_setting(&db, crate::model_policy::SETTING, enabled).await.unwrap();
        let version = create_version(&db, "manual", &table, &[]).await.unwrap();
        assert!(text(&db, version).await.contains("Steps: model sonnet < opus; effort low < medium < high."));

        // On the caller's own transaction, with the families it hands in.
        let mut tx = db.begin().await.unwrap();
        let next = insert_version(&mut tx, "model_off", &table, &[], &[Model::Opus]).await.unwrap();
        tx.commit().await.unwrap();
        assert_eq!(next, version + 1);
        assert!(text(&db, next).await.contains("Steps: model opus; effort low"));
    }
}
