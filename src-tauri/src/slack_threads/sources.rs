//! Thread sources (DV-91): the feature prop behind each `slack_threads.source`,
//! the gates of the thread commands, the per-source "translate new threads"
//! default and the reply check. Rows of a source whose prop is off are hidden
//! everywhere (commands, job worker, MCP tools).

use super::store::{self, SlackThreadSummary};
use super::CodedError;
use crate::db::Db;
use crate::features::{self, ModuleState};

/// `(source, feature prop)`, in display order. A new source adds a row here.
pub const SOURCES: &[(&str, &str)] = &[
    ("slack", "integrations.slack"),
    ("discord", "integrations.discord"),
    ("telegram", "integrations.telegram"),
];

/// Settings key prefix of the per-source translate default (`"true"` / `"false"`).
pub const TRANSLATE_DEFAULT_PREFIX: &str = "threads.translate_default.";

/// The prop that switches `source` on; `None` for a source this build does not know.
pub fn prop_of(source: &str) -> Option<&'static str> {
    SOURCES.iter().find(|(s, _)| *s == source).map(|(_, p)| *p)
}

/// The sources whose prop is on in `tree`.
pub fn enabled_in(tree: &[ModuleState]) -> Vec<&'static str> {
    SOURCES
        .iter()
        .filter(|(_, prop)| features::effective(tree, prop))
        .map(|(s, _)| *s)
        .collect()
}

/// The sources switched on now. A failed read is tried once more (a busy pool
/// times out now and then); the second failure is returned.
pub async fn enabled_sources(db: &Db) -> Result<Vec<&'static str>, String> {
    let mut last = String::new();
    for attempt in 1..=2 {
        match features::commands::load(db).await {
            Ok(tree) => return Ok(enabled_in(&tree)),
            Err(e) => {
                tracing::warn!(event = "features_load_failed", id = "thread_sources", attempt, error = %e);
                last = e;
            }
        }
    }
    Err(last)
}

/// Gate of a command shared by every source (list, get, rename, …): allowed
/// while one of the source props is on. Returns the enabled sources, so the
/// command can hide the rows of the others.
pub async fn require_shared(db: &Db) -> Result<Vec<&'static str>, String> {
    shared_gate(enabled_sources(db).await)
}

pub(super) fn shared_gate(read: Result<Vec<&'static str>, String>) -> Result<Vec<&'static str>, String> {
    match read {
        Ok(on) if on.is_empty() => {
            let props: Vec<&str> = SOURCES.iter().map(|(_, p)| *p).collect();
            Err(format!("feature_disabled: {}", props.join(", ")))
        }
        Ok(on) => Ok(on),
        Err(e) => Err(format!("database_busy: {e}")),
    }
}

/// Gate of a Slack-only command (add by link, refresh, reply, token checks).
pub async fn require_slack(db: &Db) -> Result<(), String> {
    features::require(db, super::FEATURE).await
}

/// Source of a thread that is not in the Trash.
const LIVE_SOURCE_SQL: &str = "SELECT source FROM slack_threads WHERE id = ? AND deleted_at IS NULL";

/// A missing row, a row in the Trash and a row of an off source answer the
/// same `not_found`, so a hidden row cannot be read or changed by id.
pub async fn require_visible(db: &Db, id: &str, enabled: &[&str]) -> Result<(), CodedError> {
    let source: Option<String> = sqlx::query_scalar(LIVE_SOURCE_SQL)
        .bind(id)
        .fetch_optional(db)
        .await
        .map_err(store::internal)?;
    match source {
        Some(s) if enabled.contains(&s.as_str()) => Ok(()),
        _ => Err(store::not_found(id)),
    }
}

/// [`require_visible`] for a downloaded file (by `slack_files.id`).
pub async fn require_visible_file(db: &Db, file_id: &str, enabled: &[&str]) -> Result<(), CodedError> {
    let source: Option<String> = sqlx::query_scalar(
        "SELECT t.source FROM slack_files f JOIN slack_threads t ON t.id = f.thread_id \
         WHERE f.id = ? AND t.deleted_at IS NULL",
    )
    .bind(file_id)
    .fetch_optional(db)
    .await
    .map_err(store::internal)?;
    match source {
        Some(s) if enabled.contains(&s.as_str()) => Ok(()),
        _ => Err(CodedError::new("not_found", "no such Slack file")),
    }
}

/// Keep the summaries of enabled sources.
pub fn keep_enabled(rows: Vec<SlackThreadSummary>, enabled: &[&str]) -> Vec<SlackThreadSummary> {
    rows.into_iter().filter(|t| enabled.contains(&t.source.as_str())).collect()
}

/// The ids among `ids` whose row exists outside the Trash and belongs to an
/// enabled source (order kept). Hidden or missing ids are skipped silently.
pub async fn visible_ids(db: &Db, ids: &[String], enabled: &[&str]) -> Result<Vec<String>, CodedError> {
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let source: Option<String> = sqlx::query_scalar(LIVE_SOURCE_SQL)
            .bind(id)
            .fetch_optional(db)
            .await
            .map_err(store::internal)?;
        if source.is_some_and(|s| enabled.contains(&s.as_str())) {
            out.push(id.clone());
        }
    }
    Ok(out)
}

/// Whether new threads of `source` are translated: the stored `"true"` /
/// `"false"` wins, else Slack is translated and every other source is not.
pub fn translate_default_from(source: &str, stored: Option<&str>) -> bool {
    match stored.map(str::trim) {
        Some("true") => true,
        Some("false") => false,
        _ => source == "slack",
    }
}

/// [`translate_default_from`] over the stored setting. A failed read falls back
/// to the built-in default (logged).
pub async fn translate_default(db: &Db, source: &str) -> bool {
    let key = format!("{TRANSLATE_DEFAULT_PREFIX}{source}");
    let stored: Option<String> = match sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(&key)
        .fetch_optional(db)
        .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(event = "thread_translate_default_read_failed", source, error = %e);
            None
        }
    };
    translate_default_from(source, stored.as_deref())
}

/// Replying from the app is Slack-only for now; other sources answer
/// `reply_unsupported` before any token lookup or network call.
pub fn check_reply(source: &str) -> Result<(), CodedError> {
    if source == "slack" {
        Ok(())
    } else {
        Err(CodedError::new(
            "reply_unsupported",
            format!("replying is not supported for {source} threads"),
        ))
    }
}
