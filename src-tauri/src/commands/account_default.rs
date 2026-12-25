//! The account that takes over when the default Claude / Codex account is
//! deleted: the oldest `ready` one, else the oldest one, so schedules and
//! workers that follow the default do not land on a signed-out login while a
//! signed-in one is there. The change is announced (`accounts:default_changed`,
//! a toast in the main window) and traced, so no default moves unseen.

use serde::Serialize;
use sqlx::SqliteConnection;
use tauri::{AppHandle, Emitter};

use super::accounts_sync::AccountKind;
use crate::runs::account_switch::Engine;

pub const DEFAULT_CHANGED_EVENT: &str = "accounts:default_changed";

/// Both engines write this status for a signed-in account.
const STATUS_READY: &str = "ready";

/// The account that would become the default.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub(crate) struct NextDefault {
    pub id: String,
    pub label: String,
    pub status: String,
}

/// What a delete did to the default, as the UI reads it. The ids are only for the log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DefaultChanged {
    engine: AccountKind,
    from_label: String,
    to_label: Option<String>,
    to_status: Option<String>,
    #[serde(skip)]
    from_id: String,
    #[serde(skip)]
    to_id: Option<String>,
}

impl DefaultChanged {
    #[cfg(test)]
    pub(crate) fn to_id(&self) -> Option<&str> {
        self.to_id.as_deref()
    }
}

fn table(engine: Engine) -> &'static str {
    match engine {
        Engine::Claude => "claude_accounts",
        Engine::Codex => "codex_accounts",
    }
}

fn kind(engine: Engine) -> AccountKind {
    match engine {
        Engine::Claude => AccountKind::Claude,
        Engine::Codex => AccountKind::Codex,
    }
}

/// The account that takes over from `excluding_id`: the oldest `ready` one,
/// else the oldest one; `None` when no other account exists. Reads only, so a
/// preview can show it before the delete.
pub(crate) async fn next_default<'e, E: sqlx::SqliteExecutor<'e>>(
    conn: E,
    engine: Engine,
    excluding_id: &str,
) -> Result<Option<NextDefault>, String> {
    // A fixed table name, never built from input; `id` breaks a tie on `created_at`.
    sqlx::query_as(&format!(
        "SELECT id, label, status FROM {} WHERE id <> ? ORDER BY (status = ?) DESC, created_at, id LIMIT 1",
        table(engine)
    ))
    .bind(excluding_id)
    .bind(STATUS_READY)
    .fetch_optional(conn)
    .await
    .map_err(|e| e.to_string())
}

/// Inside the delete's transaction, once the default row `from_id` is gone:
/// make `next_default` the default. With no account left there is none.
pub(crate) async fn take_over(
    conn: &mut SqliteConnection,
    engine: Engine,
    from_id: &str,
    from_label: String,
) -> Result<DefaultChanged, String> {
    let next = next_default(&mut *conn, engine, from_id).await?;
    if let Some(next) = &next {
        sqlx::query(&format!("UPDATE {} SET is_default = 1 WHERE id = ?", table(engine)))
            .bind(&next.id)
            .execute(&mut *conn)
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(DefaultChanged {
        engine: kind(engine),
        from_label,
        to_label: next.as_ref().map(|n| n.label.clone()),
        to_status: next.as_ref().map(|n| n.status.clone()),
        from_id: from_id.to_string(),
        to_id: next.map(|n| n.id),
    })
}

/// Logs the committed change (ids, never labels: a label may be an email).
pub(crate) fn trace_default_changed(change: &DefaultChanged) {
    tracing::info!(
        event = "account_default_promoted",
        engine = ?change.engine,
        from = %change.from_id,
        to = change.to_id.as_deref().unwrap_or("none"),
        to_status = change.to_status.as_deref().unwrap_or("none"),
    );
}

/// Best effort: the delete already succeeded; a missed event only skips the toast.
pub(crate) fn emit_default_changed(app: &AppHandle, change: &DefaultChanged) {
    if let Err(e) = app.emit(DEFAULT_CHANGED_EVENT, change) {
        tracing::warn!(event = "account_default_emit_failed", error = %e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn db() -> crate::db::Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        db
    }

    async fn row(db: &crate::db::Db, engine: Engine, id: &str, status: &str, created_at: &str) {
        let dir = if engine == Engine::Claude { "config_dir" } else { "home_dir" };
        sqlx::query(&format!(
            "INSERT INTO {} (id, label, {dir}, status, created_at) VALUES (?, ?, ?, ?, ?)",
            table(engine)
        ))
        .bind(id)
        .bind(format!("L-{id}"))
        .bind(format!("dir-{id}"))
        .bind(status)
        .bind(created_at)
        .execute(db)
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn the_oldest_ready_account_comes_first_then_the_oldest() {
        for engine in [Engine::Claude, Engine::Codex] {
            let db = db().await;
            assert_eq!(next_default(&db, engine, "a").await.unwrap(), None, "{engine:?}: no account");
            row(&db, engine, "a", "ready", "1").await;
            assert_eq!(next_default(&db, engine, "a").await.unwrap(), None, "{engine:?}: only the excluded one");
            row(&db, engine, "b", "needs_login", "2").await;
            let next = next_default(&db, engine, "a").await.unwrap().unwrap();
            assert_eq!((next.id.as_str(), next.status.as_str()), ("b", "needs_login"), "{engine:?}: no ready one");
            row(&db, engine, "d", "ready", "4").await;
            row(&db, engine, "c", "ready", "3").await;
            let next = next_default(&db, engine, "a").await.unwrap().unwrap();
            assert_eq!(next, NextDefault { id: "c".into(), label: "L-c".into(), status: "ready".into() }, "{engine:?}");
        }
    }

    #[test]
    fn payload_has_the_shape_the_ui_reads() {
        let change = DefaultChanged {
            engine: AccountKind::Codex,
            from_label: "A".into(),
            to_label: Some("B".into()),
            to_status: Some("needs_login".into()),
            from_id: "a".into(),
            to_id: Some("b".into()),
        };
        assert_eq!(
            serde_json::to_value(&change).unwrap(),
            serde_json::json!({ "engine": "codex", "from_label": "A", "to_label": "B", "to_status": "needs_login" })
        );
        let none = DefaultChanged { engine: AccountKind::Claude, to_label: None, to_status: None, to_id: None, ..change };
        assert_eq!(
            serde_json::to_value(&none).unwrap(),
            serde_json::json!({ "engine": "claude", "from_label": "A", "to_label": null, "to_status": null })
        );
    }
}
