//! The Slack source of a job: every Slack API call of a refresh (`auth.test`,
//! `conversations.info`, `conversations.replies`, `users.info`, file downloads)
//! starts here. It returns a [`FetchedThread`] and stores nothing itself: rows
//! go through the job's writers (`Job::save_identity` / `save_channel` /
//! `save_user`).

use super::api::{AuthInfo, SlackClient, SlackError};
use super::fetched::{ts_key, FetchedMessage, FetchedThread, FetchedUser, LateSteps};
use super::files::{parse_remote_file, Downloader};
use super::job::{coded, Fail, Job};
use super::link::{canonical_url, parse_thread_link_any, ThreadLink};
use super::store::SlackReaction;
use super::{token, CodedError};
use async_trait::async_trait;
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

/// Max messages kept per thread (`truncated` warning beyond).
pub const MAX_MESSAGES: usize = 1000;

/// Errors any Slack call can surface as fatal: auth, rate limit, network.
fn common_fatal(e: &SlackError) -> Option<CodedError> {
    match e {
        SlackError::Api { code, .. }
            if matches!(
                code.as_str(),
                "invalid_auth"
                    | "not_authed"
                    | "token_revoked"
                    | "token_expired"
                    | "account_inactive"
            ) =>
        {
            Some(CodedError::new("invalid_auth", code.clone()))
        }
        SlackError::RateLimited => Some(CodedError::new("rate_limited", "rate limited by Slack")),
        SlackError::Network(d) => Some(CodedError::new("network", d.clone())),
        _ => None,
    }
}

/// `dm_on`: reading DM threads is on (`dm`), so a missing `im:` / `mpim:` scope is
/// reported as such instead of as an unsupported DM.
fn replies_error(e: SlackError, dm_on: bool) -> CodedError {
    if let Some(c) = common_fatal(&e) {
        return c;
    }
    match e {
        SlackError::Api { code, needed } => match code.as_str() {
            "missing_scope" => {
                let needed = needed.unwrap_or_default();
                if !dm_on && (needed.contains("im:") || needed.contains("mpim:")) {
                    CodedError::new("dm_unsupported", super::link::DM_UNSUPPORTED_MESSAGE)
                } else {
                    CodedError::new("missing_scope", needed)
                }
            }
            "thread_not_found" | "message_not_found" => CodedError::new("thread_not_found", code),
            "not_in_channel" => CodedError::new("not_in_channel", code),
            "channel_not_found" => CodedError::new("channel_not_found", code),
            _ => CodedError::new("slack_error", code),
        },
        other => CodedError::new("slack_error", other.to_string()),
    }
}

fn str_at(v: &Value, ptr: &str) -> Option<String> {
    v.pointer(ptr)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// A message as returned by `conversations.replies`, reduced to what we keep,
/// plus its embedded `user_profile` (display name or real name, real name,
/// image_72) when present.
fn parse_message(v: &Value) -> Option<(FetchedMessage, Option<FetchedUser>)> {
    let ts = str_at(v, "/ts")?;
    let subtype = str_at(v, "/subtype");
    if matches!(
        subtype.as_deref(),
        Some("channel_join") | Some("channel_leave")
    ) {
        return None;
    }
    let reactions = v
        .get("reactions")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|r| {
                    Some(SlackReaction {
                        name: str_at(r, "/name")?,
                        count: r.get("count").and_then(Value::as_i64).unwrap_or(1),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let files = v
        .get("files")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|f| parse_remote_file(f, &ts)).collect())
        .unwrap_or_default();
    let user_id = str_at(v, "/user");
    let profile = match (&user_id, v.get("user_profile")) {
        (Some(uid), Some(p)) => {
            let real = str_at(p, "/real_name");
            Some(FetchedUser {
                user_id: uid.clone(),
                display_name: str_at(p, "/display_name").or_else(|| real.clone()),
                real_name: real,
                avatar_url: str_at(p, "/image_72"),
                is_bot: false,
            })
        }
        _ => None,
    };
    let msg = FetchedMessage {
        user_id,
        bot_id: str_at(v, "/bot_id"),
        author_name: str_at(v, "/username").or_else(|| str_at(v, "/bot_profile/name")),
        author_icon_url: str_at(v, "/bot_profile/icons/image_72")
            .or_else(|| str_at(v, "/icons/image_72")),
        subtype,
        text: v
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        edited_ts: str_at(v, "/edited/ts"),
        reactions,
        files,
        ts,
    };
    Some((msg, profile))
}

/// The Slack steps left after the messages are stored.
pub(super) struct SlackSource {
    client: SlackClient,
    auth: AuthInfo,
}

/// Fetch the thread of `url` from Slack. The job has already set `fetching`.
pub(super) async fn fetch(
    job: &mut Job<'_>,
    url: Option<&str>,
    legacy: bool,
    project_id: Option<&str>,
) -> Result<(FetchedThread, SlackSource), Fail> {
    let mut link = match url.map(parse_thread_link_any) {
        Some(Ok(l)) => l,
        _ if legacy => {
            return Err(coded(
                "legacy_no_url",
                "legacy snapshot has no parsable Slack thread_url",
            ))
        }
        Some(Err(e)) => return Err(Fail::Error(e.into())),
        None => return Err(coded("invalid_link", super::link::INVALID_LINK_MESSAGE)),
    };
    // RT-27: a DM thread is read only while reading DMs is on for its project.
    let dm_on = super::dm::allowed(job.db(), project_id).await;
    if link.is_dm() && !dm_on {
        return Err(coded("dm_unsupported", super::dm::DM_OFF_MESSAGE));
    }
    job.ensure_key(&link).await?;

    // 1. Token + auth.test.
    job.set_phase("auth");
    let ctx = job.ctx;
    let found = token::sources(job.db(), &ctx.lookup, project_id).await?;
    if found.is_empty() {
        let code = token::missing_token_code(job.db(), &ctx.lookup, project_id).await?;
        return Err(coded(code, token::missing_token_detail(code)));
    }
    let (client, auth) = token::resolve(
        &found,
        &link.host,
        &ctx.http,
        &ctx.token_http,
        &ctx.auth_cache,
    )
    .await?;
    // Remember whose token this is (who "me" is in a thread).
    job.save_identity(&auth).await;

    // 2. Channel name + DM guard.
    let channel_name = channel_info(job, &client, &auth, &link.channel_id, dm_on).await?;

    // 3. Messages (3b: the link pointed at a reply).
    job.set_phase("messages");
    let (mut raw, mut truncated) = client
        .conversations_replies_all(&link.channel_id, &link.thread_ts, MAX_MESSAGES)
        .await
        .map_err(|e| replies_error(e, dm_on))?;
    let root = raw
        .first()
        .and_then(|m| m.get("thread_ts"))
        .and_then(Value::as_str)
        .map(str::to_string);
    if let Some(root) = root.filter(|r| *r != link.thread_ts && super::link::is_slack_ts(r)) {
        link = ThreadLink {
            canonical_url: canonical_url(&link.host, &link.channel_id, &root),
            thread_ts: root,
            ..link
        };
        job.ensure_key(&link).await?;
        (raw, truncated) = client
            .conversations_replies_all(&link.channel_id, &link.thread_ts, MAX_MESSAGES)
            .await
            .map_err(|e| replies_error(e, dm_on))?;
    }
    let mut parsed: Vec<(FetchedMessage, Option<FetchedUser>)> =
        raw.iter().filter_map(parse_message).collect();
    parsed.sort_by_key(|(m, _)| ts_key(&m.ts));
    let users_ok = auth.has_scope("users:read") != Some(false);
    let mut messages = Vec::with_capacity(parsed.len());
    let mut users = Vec::new();
    for (m, profile) in parsed {
        messages.push(m);
        // Embedded profiles fill the gaps only when users.info is not available.
        if let (false, Some(p)) = (users_ok, profile) {
            users.push(p);
        }
    }
    let fetched = FetchedThread {
        team_id: auth.team_id.clone(),
        team_name: auth.team.clone(),
        channel_name,
        link,
        messages,
        users,
        users_always: false,
        files_ok: auth.has_scope("files:read") != Some(false),
        truncated,
        keep_missing: false,
    };
    Ok((fetched, SlackSource { client, auth }))
}

async fn channel_info(
    job: &mut Job<'_>,
    client: &SlackClient,
    auth: &AuthInfo,
    channel_id: &str,
    dm_on: bool,
) -> Result<Option<String>, Fail> {
    if auth.lacks_all(&["channels:read", "groups:read"]) {
        job.warn("channel_name_unavailable");
        return Ok(None);
    }
    match client.conversations_info(channel_id).await {
        Ok(info) => {
            if info.is_im || info.is_mpim {
                if !dm_on {
                    return Err(coded("dm_unsupported", super::dm::DM_OFF_MESSAGE));
                }
                if let Some(e) = super::dm::scope_error(auth, info.is_mpim) {
                    return Err(Fail::Error(e));
                }
            }
            job.save_channel(&auth.team_id, channel_id, info.name.as_deref(), info.kind())
                .await?;
            Ok(info.name)
        }
        Err(e) => {
            if let Some(fatal) = common_fatal(&e) {
                return Err(Fail::Error(fatal));
            }
            match e {
                SlackError::Api { code, .. } if code == "channel_not_found" => {
                    Err(coded("channel_not_found", code))
                }
                _ => {
                    job.warn("channel_name_unavailable");
                    Ok(None)
                }
            }
        }
    }
}

#[async_trait]
impl LateSteps for SlackSource {
    async fn fetch_users(&self, job: &mut Job<'_>, ids: &[String]) -> Result<(), Fail> {
        if self.auth.has_scope("users:read") == Some(false) {
            job.warn("users_scope");
            return Ok(());
        }
        let team = self.auth.team_id.as_str();
        let total = ids.len();
        for (i, uid) in ids.iter().enumerate() {
            match self.client.users_info(uid).await {
                Ok(u) => {
                    let display = u
                        .display_name
                        .clone()
                        .or(u.real_name.clone())
                        .or(u.name.clone());
                    job.save_user(
                        team,
                        &FetchedUser {
                            user_id: uid.clone(),
                            display_name: display,
                            real_name: u.real_name.clone(),
                            avatar_url: u.avatar_url.clone(),
                            is_bot: u.is_bot,
                        },
                    )
                    .await?;
                }
                Err(SlackError::Api { code, .. }) if code == "missing_scope" => {
                    job.warn("users_scope");
                    break;
                }
                Err(SlackError::Api { code, .. }) if code == "user_not_found" => {
                    job.save_user(
                        team,
                        &FetchedUser {
                            user_id: uid.clone(),
                            display_name: Some(uid.clone()),
                            real_name: None,
                            avatar_url: None,
                            is_bot: false,
                        },
                    )
                    .await?;
                }
                Err(e) => {
                    tracing::warn!(event = "slack_users_info_failed", error = %e);
                }
            }
            job.progress(i + 1, Some(total));
        }
        Ok(())
    }

    fn can_fetch_channels(&self) -> bool {
        !self.auth.lacks_all(&["channels:read", "groups:read"])
    }

    async fn fetch_channels(&self, job: &mut Job<'_>, ids: &[String]) -> Result<(), Fail> {
        for c in ids {
            if let Ok(info) = self.client.conversations_info(c).await {
                job.save_channel(&self.auth.team_id, c, info.name.as_deref(), info.kind())
                    .await?;
            }
        }
        Ok(())
    }

    fn downloader(&self) -> Arc<dyn Downloader> {
        Arc::new(self.client.clone())
    }
}

#[async_trait]
impl Downloader for SlackClient {
    fn check_host(&self, url: &str) -> Result<(), &'static str> {
        if self.token_allowed(url) {
            Ok(())
        } else {
            Err("file host is not a Slack host")
        }
    }

    async fn get(&self, url: &str) -> Result<reqwest::Response, String> {
        match self.get_download(url).await {
            Ok(r) => Ok(r),
            Err(SlackError::RateLimited) => Err("rate limited".into()),
            Err(e) => Err(e.to_string()),
        }
    }

    fn idle_timeout(&self) -> Duration {
        self.download_idle_timeout()
    }
}
