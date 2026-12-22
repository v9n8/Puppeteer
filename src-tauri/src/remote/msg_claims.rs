//! Deduplicate phone turns and pastes by `client_msg_id` (`start_run`,
//! `send_chat_message`, `save_pasted_text`).
//!
//! On a weak network the Host can deliver a turn and lose the ack; the phone keeps the
//! draft and the user sends it again with the same id. The Host remembers each id per
//! bound session and answers the re-send with the first result instead of applying it
//! twice. Claims live in the agent's deps, so they survive both a phone reconnect and a
//! Host↔relay redial (the moments an ack goes missing), and only in memory.
//!
//! A claim is held by a [`Claim`] guard while the command runs: [`Claim::deliver`] marks
//! it done; any other exit (refusal, error, early return) drops the guard, which forgets
//! the id so a re-send runs normally.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::remote::command::RejectReason;
use crate::remote::handler::{accept, reject, send_payload, HandlerCtx};
use crate::remote::protocol::{CmdPayload, StreamPayload};

/// Ids remembered per agent run; beyond this the oldest is forgotten.
pub const CLAIM_CAPACITY: usize = 512;
/// How long a claim is remembered after its last change.
pub const CLAIM_TTL: Duration = Duration::from_secs(24 * 3600);
/// Longest accepted `client_msg_id`.
pub const MAX_ID_LEN: usize = 64;

const PASTE: &str = "save_pasted_text";

/// A std mutex: never held across an `.await`, and [`Claim`]'s `Drop` can lock it.
pub type SharedClaims = Arc<Mutex<MessageClaims>>;

/// `(session tag, client_msg_id)`.
type Key = (String, String);

/// What [`MessageClaims::begin`] found for an id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Begin {
    /// Unknown: now claimed, the caller applies the command.
    Fresh,
    /// Claimed and still being delivered.
    InFlight,
    /// Delivered; the created run id / paste path, if any.
    Delivered(Option<String>),
}

#[derive(Debug, Clone)]
enum State {
    InFlight,
    Delivered(Option<String>),
}

/// Bounded, expiring claims keyed by session and id.
pub struct MessageClaims {
    map: HashMap<Key, (State, Instant)>,
    /// Insertion order, oldest first: the eviction queue.
    order: VecDeque<Key>,
    capacity: usize,
    ttl: Duration,
}

impl Default for MessageClaims {
    fn default() -> Self {
        Self::with_limits(CLAIM_CAPACITY, CLAIM_TTL)
    }
}

impl MessageClaims {
    pub fn with_limits(capacity: usize, ttl: Duration) -> Self {
        MessageClaims { map: HashMap::new(), order: VecDeque::new(), capacity: capacity.max(1), ttl }
    }

    fn key(session: &str, id: &str) -> Key {
        (session.to_string(), id.to_string())
    }

    /// Claim `id` for `session`, or report the claim already there.
    pub fn begin(&mut self, session: &str, id: &str, now: Instant) -> Begin {
        let ttl = self.ttl;
        self.map.retain(|_, (_, at)| now.saturating_duration_since(*at) < ttl);
        let map = &self.map;
        self.order.retain(|k| map.contains_key(k));
        let key = Self::key(session, id);
        match self.map.get(&key) {
            Some((State::InFlight, _)) => return Begin::InFlight,
            Some((State::Delivered(r), _)) => return Begin::Delivered(r.clone()),
            None => {}
        }
        self.map.insert(key.clone(), (State::InFlight, now));
        self.order.push_back(key);
        while self.order.len() > self.capacity {
            if let Some(oldest) = self.order.pop_front() {
                self.map.remove(&oldest);
            }
        }
        Begin::Fresh
    }

    /// Mark a claimed id delivered with its result. A claim evicted meanwhile stays gone.
    pub fn deliver(&mut self, session: &str, id: &str, result: Option<String>, now: Instant) {
        if let Some(entry) = self.map.get_mut(&Self::key(session, id)) {
            *entry = (State::Delivered(result), now);
        }
    }

    /// Forget a claim whose delivery failed, so a re-send runs.
    pub fn release(&mut self, session: &str, id: &str) {
        let key = Self::key(session, id);
        if self.map.remove(&key).is_some() {
            self.order.retain(|k| *k != key);
        }
    }
}

/// 1–[`MAX_ID_LEN`] chars of `[A-Za-z0-9_-]`.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn lock(shared: &SharedClaims) -> MutexGuard<'_, MessageClaims> {
    shared.lock().unwrap_or_else(|e| e.into_inner())
}

/// A held claim. Bind it to a name (never `_`): dropping it undelivered releases it.
pub struct Claim {
    /// `None` for a command without an id (old controller) or without a bound session.
    shared: Option<SharedClaims>,
    key: Key,
    done: bool,
}

impl Claim {
    fn noop() -> Self {
        Claim { shared: None, key: Key::default(), done: true }
    }

    /// The command was applied; a re-send gets `result` back.
    pub fn deliver(mut self, result: Option<String>) {
        self.done = true;
        if let Some(shared) = &self.shared {
            lock(shared).deliver(&self.key.0, &self.key.1, result, Instant::now());
        }
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        if !self.done {
            if let Some(shared) = &self.shared {
                lock(shared).release(&self.key.0, &self.key.1);
            }
        }
    }
}

/// What to do with a command's `client_msg_id`.
pub(crate) enum Gate {
    /// Apply the command, holding the claim.
    Go(Claim),
    /// Refuse it (`malformed` id or `in_flight`); nothing claimed.
    Refuse(RejectReason),
    /// Already delivered: answer with the first result, apply nothing.
    Duplicate(Option<String>),
}

/// Decide for `id` in `session` (the bound session's tag; empty = no dedupe).
pub(crate) fn gate(shared: &SharedClaims, session: &str, id: Option<&str>, now: Instant) -> Gate {
    let Some(id) = id else { return Gate::Go(Claim::noop()) };
    if !valid_id(id) {
        return Gate::Refuse(RejectReason::Malformed);
    }
    if session.is_empty() {
        return Gate::Go(Claim::noop());
    }
    match lock(shared).begin(session, id, now) {
        Begin::Fresh => {}
        Begin::InFlight => return Gate::Refuse(RejectReason::InFlight),
        Begin::Delivered(r) => return Gate::Duplicate(r),
    }
    Gate::Go(Claim { shared: Some(shared.clone()), key: MessageClaims::key(session, id), done: false })
}

/// The ack for a refused or duplicate command; the result goes in `path` for a paste,
/// else in `run_id`. `None` when the command asked for no ack.
fn ack_for(
    cmd: &CmdPayload,
    action: &str,
    accepted: bool,
    reason: RejectReason,
    result: Option<String>,
) -> Option<StreamPayload> {
    let paste = action == PASTE;
    Some(StreamPayload::CommandAck {
        command_id: cmd.command_id.clone()?,
        action: action.to_string(),
        accepted,
        reason: Some(reason.as_str().to_string()),
        run_id: if paste { None } else { result.clone() },
        item_id: None,
        path: if paste { result } else { None },
    })
}

/// Claim the command's `client_msg_id` before applying it. `None`: already answered
/// (malformed id, in flight, or a duplicate) and audited; the caller returns.
pub(super) async fn claim(ctx: &HandlerCtx, cmd: &CmdPayload, action: &str) -> Option<Claim> {
    let id = cmd.client_msg_id.as_deref();
    let (accepted, reason, result) = match gate(&ctx.msg_claims, &ctx.push_session_tag, id, Instant::now()) {
        Gate::Go(claim) => return Some(claim),
        Gate::Refuse(reason) => {
            reject(ctx, action, cmd.run_id.as_deref(), reason).await;
            (false, reason, None)
        }
        Gate::Duplicate(result) => {
            let created = if action == PASTE { None } else { result.as_deref() };
            let run_id = cmd.run_id.as_deref().or(created);
            accept(ctx, action, run_id, Some(RejectReason::Duplicate.as_str())).await;
            (true, RejectReason::Duplicate, result)
        }
    };
    if let Some(payload) = ack_for(cmd, action, accepted, reason, result) {
        send_payload(ctx, payload).await;
    }
    None
}

#[cfg(test)]
#[path = "msg_claims_tests.rs"]
mod tests;
