//! Where a backed-up thread comes from and whether it is translated (DV-91),
//! flattened into the thread entry of a settings backup (`settings_backup.rs`
//! is over the file-size cap, so the logic lives here). A backup written before
//! DV-91 has neither key: the thread is a Slack one and takes the Slack
//! translate default.

use crate::slack_threads::sources::{translate_default_from, TRANSLATE_DEFAULT_PREFIX};
use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;

#[derive(Serialize, Deserialize, Default, Debug, Clone, PartialEq, Eq)]
pub(crate) struct ThreadOrigin {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    translate: Option<bool>,
}

impl ThreadOrigin {
    /// The stored values of thread `id` (export).
    pub(crate) async fn load(db: &crate::db::Db, id: &str) -> Result<Self, sqlx::Error> {
        let row: Option<(String, i64)> =
            sqlx::query_as("SELECT source, translate FROM slack_threads WHERE id = ?")
                .bind(id)
                .fetch_optional(db)
                .await?;
        Ok(row
            .map(|(source, translate)| ThreadOrigin {
                source: Some(source),
                translate: Some(translate != 0),
            })
            .unwrap_or_default())
    }

    /// Write onto the thread row `id` just inserted by the import. A source this
    /// build does not know is stored as is: no prop turns it on, so it stays
    /// hidden.
    pub(crate) async fn apply(&self, conn: &mut SqliteConnection, id: &str) -> Result<(), sqlx::Error> {
        let source = self.source.as_deref().unwrap_or("slack");
        let translate = match self.translate {
            Some(on) => on,
            None => {
                let stored: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
                    .bind(format!("{TRANSLATE_DEFAULT_PREFIX}{source}"))
                    .fetch_optional(&mut *conn)
                    .await?;
                translate_default_from(source, stored.as_deref())
            }
        };
        sqlx::query("UPDATE slack_threads SET source = ?, translate = ? WHERE id = ?")
            .bind(source)
            .bind(translate)
            .bind(id)
            .execute(&mut *conn)
            .await?;
        Ok(())
    }
}
