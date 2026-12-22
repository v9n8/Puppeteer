//! The Discord arm of a job: GET the thread (≤ 7 other requests + ≤ 11 message pages, one at
//! a time) and hand a [`FetchedThread`] to the job, the only writer. Nothing is written before
//! the job's upsert, so every error leaves the stored messages as they were.
//!
//! Order: token → `/applications/@me` (Message Content intent, before any message request) →
//! guild → thread → parent → the parent's starter message (text / announcement parents) →
//! pages `after=<cursor>` (oldest first, ≤ 1,000 messages) → roles / guild channels only when
//! a mention needs them. Attachments come from the CDN without the token ([`DiscordCdn`]).

use super::api::{self, App, Channel, DiscordApi, DiscordError, Endpoint, Guild, Role};
use super::markdown::Names;
use super::message::{self, Message};
use super::{bot, link, team_key, DiscordDeps, CDN_HOSTS, INVALID_LINK, NOT_A_THREAD};
use crate::slack_threads::fetched::{FetchedThread, FetchedUser, LateSteps};
use crate::slack_threads::files::Downloader;
use crate::slack_threads::job::{coded, Fail, Job};
use crate::slack_threads::slack_fetch::MAX_MESSAGES;
use crate::slack_threads::untrusted::{one_line, NAME_MAX_CHARS};
use async_trait::async_trait;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

/// Message pages of 100: 10 hold 1,000 messages; the 11th makes up for system messages (joins,
/// pins, stubs) that are dropped. With the ≤ 7 other requests, a fetch stays within 18.
const MAX_PAGES: usize = 11;
const PAGE: usize = 100;

fn fail(e: DiscordError) -> Fail {
    Fail::Error(e.coded())
}

pub(in crate::slack_threads) async fn fetch(
    job: &mut Job<'_>,
    url: Option<&str>,
) -> Result<(FetchedThread, Box<dyn LateSteps>), Fail> {
    let parsed = url.map(link::parse).and_then(Result::ok);
    let Some(l) = parsed else {
        return Err(coded(INVALID_LINK, "thread has no parsable Discord link"));
    };
    let (guild, thread) = (l.guild, l.channel);
    let key = bot::thread_link(guild, thread);
    job.ensure_key(&key).await?;

    job.set_phase("auth");
    let deps = job.ctx.discord.clone();
    let token = deps.tokens.get().await.map_err(|_| bot::store_unavailable())?.ok_or_else(bot::no_token)?;
    let mut api = DiscordApi::new(&deps, &token);
    drop(token);
    let app: App = api.get_json(Endpoint::App).await.map_err(fail)?;
    if !app.content_intent() {
        return Err(Fail::Error(bot::intent_off()));
    }
    let g: Guild = api.get_json(Endpoint::Guild(guild)).await.map_err(|e| Fail::Error(bot::guild_error(e)))?;
    let t: Channel = api.get_json(Endpoint::Channel(thread)).await.map_err(fail)?;
    if t.guild_id != Some(guild) {
        return Err(coded(INVALID_LINK, "the thread is not in the link's server"));
    }
    if !t.is_thread() {
        return Err(coded(NOT_A_THREAD, "the link is not a thread"));
    }
    let parent = match t.parent_id {
        Some(p) => Some(api.get_json::<Channel>(Endpoint::Channel(p)).await.map_err(fail)?),
        None => None,
    };

    job.set_phase("messages");
    let mut raw: Vec<Message> = Vec::new();
    // A thread started from a message: that message (same id) lives in the parent.
    if let Some(p) = parent.as_ref().filter(|p| [api::TEXT, api::ANNOUNCEMENT].contains(&p.kind)) {
        match api.get_json::<Message>(Endpoint::Message { channel: p.id, id: thread }).await {
            Ok(m) => raw.push(m),
            Err(DiscordError::NotFound(_)) => {}
            Err(e) => return Err(fail(e)),
        }
    }
    let (pages, truncated) = pages(&mut api, job, thread, raw.len()).await?;
    raw.extend(pages);
    let mut seen = HashSet::new();
    raw.retain(|m| m.is_kept() && seen.insert(m.id));
    raw.sort_by_key(|m| m.id);
    let truncated = truncated || raw.len() > MAX_MESSAGES;
    raw.truncate(MAX_MESSAGES);

    let names = names(&mut api, guild, &t, parent.as_ref(), &raw).await;
    let messages = raw.iter().map(|m| message::to_fetched(m, &names, &deps.cdn_base)).collect();
    let users = users(&raw, &deps.cdn_base);
    let thread_name = one_line(t.name.as_deref().unwrap_or(""), NAME_MAX_CHARS);
    let channel_name = match parent.as_ref().and_then(|p| p.name.as_deref()) {
        Some(p) => format!("{} › {thread_name}", one_line(p, NAME_MAX_CHARS)),
        None => thread_name,
    };
    let fetched = FetchedThread {
        team_id: team_key(guild),
        team_name: one_line(&g.name, NAME_MAX_CHARS),
        channel_name: Some(channel_name),
        link: key,
        messages,
        users,
        users_always: true,
        files_ok: true,
        truncated,
        keep_missing: false,
    };
    let cdn = DiscordCdn::new(&deps).map_err(|_| coded(super::NETWORK, "could not build the download client"))?;
    Ok((fetched, Box::new(DiscordSteps { cdn: Arc::new(cdn) })))
}

/// Pages oldest first: `after` = the largest id seen (a page may come in any order). Paging
/// stops at a page that is not full, or once 1,000 messages are *kept* (system messages do not
/// count) or the page cap is reached: both truncated.
async fn pages(api: &mut DiscordApi, job: &Job<'_>, thread: u64, before: usize) -> Result<(Vec<Message>, bool), Fail> {
    let mut out = Vec::new();
    let mut after = 0u64;
    let mut seen = HashSet::new();
    let mut kept = before;
    for page_no in 0..MAX_PAGES {
        let page: Vec<Message> = api.get_json(Endpoint::Messages { channel: thread, after }).await.map_err(fail)?;
        let full = page.len() >= PAGE;
        after = page.iter().map(|m| m.id).fold(after, u64::max);
        kept += page.iter().filter(|m| m.is_kept() && seen.insert(m.id)).count();
        out.extend(page);
        job.progress(before + out.len(), None);
        if !full {
            return Ok((out, false));
        }
        if kept >= MAX_MESSAGES || page_no + 1 == MAX_PAGES {
            return Ok((out, true));
        }
    }
    Ok((out, false))
}

/// `<#id>` ids in a text.
fn channel_mentions(text: &str) -> Vec<u64> {
    text.match_indices("<#")
        .filter_map(|(i, _)| {
            let rest = &text[i + 2..];
            let end = rest.find('>')?;
            rest[..end].parse().ok()
        })
        .collect()
}

/// Who and what the mentions name. Roles and guild channels are asked only when a text needs
/// them; a failed lookup leaves the ids as they are (`@<id>`, `#<id>`).
async fn names(api: &mut DiscordApi, guild: u64, t: &Channel, parent: Option<&Channel>, raw: &[Message]) -> Names {
    let mut n = Names::default();
    for m in raw {
        for a in m.mentions.iter().chain(m.author.iter().filter(|_| m.webhook_id.is_none())) {
            n.users.insert(a.id, a.shown_name());
        }
    }
    for c in std::iter::once(t).chain(parent) {
        if let Some(name) = &c.name {
            n.channels.insert(c.id, name.clone());
        }
    }
    let texts = || raw.iter().map(|m| m.content.as_str()).chain(raw.iter().flat_map(|m| m.embeds.iter().filter_map(|e| e.description.as_deref())));
    if texts().any(|s| s.contains("<@&")) {
        if let Ok(roles) = api.get_json::<Vec<Role>>(Endpoint::Roles(guild)).await {
            n.roles = roles.into_iter().map(|r| (r.id, r.name)).collect();
        }
    }
    if texts().flat_map(channel_mentions).any(|id| !n.channels.contains_key(&id)) {
        if let Ok(chans) = api.get_json::<Vec<Channel>>(Endpoint::GuildChannels(guild)).await {
            for c in chans {
                if let Some(name) = c.name {
                    n.channels.entry(c.id).or_insert(name);
                }
            }
        }
    }
    n
}

/// Authors (not webhooks) and mentioned users, each once.
fn users(raw: &[Message], cdn_base: &str) -> Vec<FetchedUser> {
    let mut by_id: HashMap<u64, FetchedUser> = HashMap::new();
    for m in raw {
        for a in m.mentions.iter() {
            by_id.entry(a.id).or_insert_with(|| message::user_of(a, cdn_base));
        }
        if let Some(u) = m.user(cdn_base) {
            by_id.insert(u.user_id.parse().unwrap_or(0), u);
        }
    }
    let mut out: Vec<FetchedUser> = by_id.into_values().filter(|u| u.user_id != "0").collect();
    out.sort_by(|a, b| a.user_id.cmp(&b.user_id));
    out
}

/// Nothing to look up after the messages: names came with them.
struct DiscordSteps {
    cdn: Arc<DiscordCdn>,
}

#[async_trait]
impl LateSteps for DiscordSteps {
    fn downloader(&self) -> Arc<dyn Downloader> {
        self.cdn.clone()
    }
}

/// Attachments: CDN hosts over https only (or the tests' origin), never the token; redirects
/// only to those hosts; errors without the (signed) URL.
pub struct DiscordCdn {
    client: reqwest::Client,
    test_origin: Option<String>,
    idle: Duration,
}

/// Whether an attachment may be fetched from `url`.
pub fn cdn_allowed(url: &str, test_origin: Option<&str>) -> bool {
    let Ok(u) = reqwest::Url::parse(url) else {
        return false;
    };
    if test_origin.is_some_and(|o| u.origin().ascii_serialization() == o) {
        return true;
    }
    u.scheme() == "https"
        && u.port().is_none()
        && u.username().is_empty()
        && u.host_str().is_some_and(|h| CDN_HOSTS.contains(&h.to_ascii_lowercase().as_str()))
}

impl DiscordCdn {
    /// Fails closed: no fallback client (a default one would follow redirects anywhere).
    pub fn new(deps: &DiscordDeps) -> Result<Self, reqwest::Error> {
        let origin = deps.test_origin.clone();
        let client = reqwest::Client::builder()
            .connect_timeout(deps.connect_timeout)
            .timeout(Duration::from_secs(30 * 60))
            .redirect(reqwest::redirect::Policy::custom(move |attempt| {
                if attempt.previous().len() >= 5 || !cdn_allowed(attempt.url().as_str(), origin.as_deref()) {
                    attempt.stop()
                } else {
                    attempt.follow()
                }
            }))
            .build()?;
        Ok(DiscordCdn { client, test_origin: deps.test_origin.clone(), idle: deps.download_idle })
    }
}

#[async_trait]
impl Downloader for DiscordCdn {
    fn check_host(&self, url: &str) -> Result<(), &'static str> {
        if cdn_allowed(url, self.test_origin.as_deref()) {
            Ok(())
        } else {
            Err("file host is not a Discord CDN host")
        }
    }

    async fn get(&self, url: &str) -> Result<reqwest::Response, String> {
        self.client.get(url).send().await.map_err(|e| api::net_kind(&e).to_string())
    }

    fn idle_timeout(&self) -> Duration {
        self.idle
    }
}
