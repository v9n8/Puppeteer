//! The Codex fallback model: [`SETTING`] names a model the Codex sidecar runs a
//! turn on once more when Codex servers are overloaded (`sidecar-codex/
//! model-fallback.mjs`), like `claude_fallback_model` for Claude. Global only
//! and empty by default, which is off. Read at spawn, on start and resume alike
//! (`runs::codex_turn_env`); side tasks (no tools) never get it.
//!
//! The variable is removed when the setting is empty, so a value in the app's
//! own environment never turns the retry on behind the user's back, and when the
//! model is turned off in Settings › Model or the run's project (V3-64): off is
//! the setting's own "no fallback", so nothing replaces it.

use tokio::process::Command;

use crate::db::Db;
use crate::model_policy;

pub const SETTING: &str = "codex_fallback_model";
pub const ENV: &str = "PUPPETEER_CODEX_FALLBACK_MODEL";

/// The saved model id, trimmed; `None` when unset, empty or unreadable.
async fn stored(db: &Db) -> Option<String> {
    let value = sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = ?")
        .bind(SETTING)
        .fetch_optional(db)
        .await
        .unwrap_or_else(|e| {
            tracing::warn!(event = "codex_fallback_model_read_failed", error = %e);
            None
        })?;
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

/// Hand a Codex turn of `project_id` the fallback model, or remove the variable.
pub async fn apply(db: &Db, cmd: &mut Command, project_id: &str) {
    let Some(model) = stored(db).await else {
        cmd.env_remove(ENV);
        return;
    };
    if model_policy::is_disabled("codex", &model, &model_policy::load_enabled_for(db, project_id).await) {
        tracing::info!(event = "codex_fallback_off", model = %model, project_id);
        cmd.env_remove(ENV);
        return;
    }
    cmd.env(ENV, model);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::settings::set_setting;

    async fn db() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        db
    }

    /// [`ENV`] as the spawn sees it, from a command that inherited a value:
    /// `Some(None)` = removed.
    async fn spawn_env(db: &Db, project_id: &str) -> Option<Option<String>> {
        let mut cmd = Command::new("x");
        cmd.env(ENV, "inherited");
        apply(db, &mut cmd, project_id).await;
        cmd.as_std()
            .get_envs()
            .find(|(k, _)| *k == ENV)
            .map(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
    }

    #[tokio::test]
    async fn the_setting_reaches_the_env_and_empty_removes_it() {
        let db = db().await;
        assert_eq!(spawn_env(&db, "p1").await, Some(None), "no row: off");
        for off in ["", "   "] {
            set_setting(&db, SETTING, off).await.unwrap();
            assert_eq!(spawn_env(&db, "p1").await, Some(None), "{off:?}: off");
        }
        set_setting(&db, SETTING, " gpt-5.1-codex-mini ").await.unwrap();
        assert_eq!(spawn_env(&db, "p1").await, Some(Some("gpt-5.1-codex-mini".into())));
    }

    #[tokio::test]
    async fn an_off_codex_fallback_removes_the_env() {
        let db = db().await;
        sqlx::query(
            "INSERT INTO projects (id, name, path, created_at, enabled_models) VALUES \
             ('own', 'own', '/own', 'c', '{\"codex\":[\"gpt-5.5\"]}'), ('free', 'free', '/free', 'c', NULL)",
        )
        .execute(&db)
        .await
        .unwrap();
        set_setting(&db, SETTING, "gpt-5.4").await.unwrap();
        // The project's own list turns it off for its turns only.
        assert_eq!(spawn_env(&db, "own").await, Some(None));
        assert_eq!(spawn_env(&db, "free").await, Some(Some("gpt-5.4".into())));
        // The global list turns it off everywhere.
        set_setting(&db, crate::model_policy::SETTING, r#"{"codex":["gpt-5.5"]}"#).await.unwrap();
        assert_eq!(spawn_env(&db, "free").await, Some(None));
    }
}
