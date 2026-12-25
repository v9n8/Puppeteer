//! Settings › Channels: where each Slack token comes from. Every MCP server that
//! declares `SLACK_MCP_XOXP_TOKEN` is listed, even one that is off or holds no
//! usable token, so the screen can say why it does not work. Listing never calls
//! Slack (the workspace name comes from the `auth.test` cache only); Validate
//! asks `auth.test` for one server, and only when that server could lend its
//! token (on app-wide, token present). The token never leaves this module except
//! towards Slack.

use super::api::HttpConfig;
use super::store::internal;
use super::token::{self, AuthCache, SecretLookup};
use super::CodedError;
use crate::db::Db;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChannelProject {
    pub id: String,
    pub name: String,
}

/// One Slack MCP server as a channel source. No token field, on purpose.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SlackChannelSource {
    pub server_id: String,
    pub server_name: String,
    /// The server's app-wide switch.
    pub enabled: bool,
    /// The stored value looks like a Slack token.
    pub has_token: bool,
    /// Workspace name from the `auth.test` cache; `None` until a check ran.
    pub team: Option<String>,
    /// Live projects that switched the server on, in sidebar order.
    pub projects: Vec<ChannelProject>,
    /// On for every live project (there is at least one).
    pub all_projects: bool,
}

/// A successful Validate. No token field, on purpose.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SlackChannelCheck {
    pub server_id: String,
    pub team: String,
    pub team_id: String,
    pub host: String,
}

/// Every MCP server that declares the Slack token key, oldest first. No network call.
pub async fn list(db: &Db, lookup: &SecretLookup, cache: &AuthCache) -> Result<Vec<SlackChannelSource>, CodedError> {
    let rows: Vec<(String, String, bool, Option<String>)> =
        sqlx::query_as("SELECT id, name, enabled, env_keys FROM mcp_servers WHERE deleted_at IS NULL ORDER BY created_at ASC, id ASC")
            .fetch_all(db)
            .await
            .map_err(internal)?;
    let servers: Vec<(String, String, bool)> = rows
        .into_iter()
        .filter(|(_, _, _, keys)| token::declares_token(keys.as_deref()))
        .map(|(id, name, enabled, _)| (id, name, enabled))
        .collect();
    if servers.is_empty() {
        return Ok(Vec::new());
    }
    let links: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT ps.server_id, p.id, p.name FROM project_mcp_servers ps \
         JOIN projects p ON p.id = ps.project_id \
         WHERE p.deleted_at IS NULL ORDER BY p.position ASC, p.name COLLATE NOCASE ASC",
    )
    .fetch_all(db)
    .await
    .map_err(internal)?;
    let live: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM projects WHERE deleted_at IS NULL")
        .fetch_one(db)
        .await
        .map_err(internal)?;
    let mut by_server: HashMap<String, Vec<ChannelProject>> = HashMap::new();
    for (server_id, id, name) in links {
        by_server.entry(server_id).or_default().push(ChannelProject { id, name });
    }

    // The secret-store read may block (first access), keep it off the runtime.
    let lookup = lookup.clone();
    let cache = cache.clone();
    let found = tokio::task::spawn_blocking(move || {
        servers
            .into_iter()
            .map(|(id, name, enabled)| {
                let src = token::usable_source(id.clone(), name.clone(), lookup(&id));
                let team = src
                    .as_ref()
                    .and_then(|s| cache.get(&s.cache_key()))
                    .map(|a| a.team)
                    .filter(|t| !t.is_empty());
                let projects = by_server.remove(&id).unwrap_or_default();
                let all_projects = live > 0 && projects.len() as i64 == live;
                SlackChannelSource {
                    server_id: id,
                    server_name: name,
                    enabled,
                    has_token: src.is_some(),
                    team,
                    projects,
                    all_projects,
                }
            })
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|e| {
        // A panic in the secret-store read: say so rather than list no source.
        tracing::warn!(event = "slack_channel_list_failed", error = %e);
        internal(e)
    })?;
    Ok(found)
}

/// Ask `auth.test` for server `id`'s token within `timeout`; a fresh answer refreshes
/// the cache. A server that is off or holds no usable token is refused without a call.
pub async fn validate(
    db: &Db,
    lookup: &SecretLookup,
    cfg: &Arc<HttpConfig>,
    http: &reqwest::Client,
    cache: &AuthCache,
    id: &str,
    timeout: Duration,
) -> Result<SlackChannelCheck, CodedError> {
    let row: Option<(String, bool, Option<String>)> =
        sqlx::query_as("SELECT name, enabled, env_keys FROM mcp_servers WHERE id = ? AND deleted_at IS NULL")
            .bind(id)
            .fetch_optional(db)
            .await
            .map_err(internal)?;
    let Some((name, enabled, keys)) = row else {
        return Err(CodedError::new("unknown_server", "no such MCP server"));
    };
    if !token::declares_token(keys.as_deref()) {
        return Err(CodedError::new("not_slack", "the MCP server holds no Slack token key"));
    }
    if !enabled {
        return Err(CodedError::new("server_off", "the MCP server is switched off app-wide"));
    }
    let lookup = lookup.clone();
    let server_id = id.to_string();
    let src = tokio::task::spawn_blocking(move || {
        let raw = lookup(&server_id);
        token::usable_source(server_id, name, raw)
    })
    .await
    .map_err(internal)?
    .ok_or_else(|| CodedError::new("no_token", "no Slack token configured"))?;

    match tokio::time::timeout(timeout, src.client(cfg, http).auth_test()).await {
        Ok(Ok(info)) => {
            cache.put(src.cache_key(), info.clone());
            Ok(SlackChannelCheck { server_id: src.server_id, team: info.team, team_id: info.team_id, host: info.host })
        }
        Ok(Err(e)) => {
            tracing::warn!(event = "slack_channel_validate_failed", server_id = %id, error = %e);
            let err = token::auth_error(e);
            // A refused token no longer tells which workspace it belongs to.
            if err.code == "invalid_auth" {
                cache.remove(&src.cache_key());
            }
            Err(err)
        }
        Err(_) => {
            tracing::warn!(event = "slack_channel_validate_timeout", server_id = %id);
            Err(CodedError::new("network", "request timed out"))
        }
    }
}

#[cfg(test)]
#[path = "channel_info_tests.rs"]
mod tests;
