//! Quota fallback of a translation turn.
//!
//! A turn the plan quota refuses (`runs::limit_detect`: Claude's rejected
//! `rate_limit_event` / usage-limit result, Codex's `limit_blocked`) is never
//! shown as a translation. Its engine + account is remembered as blocked until
//! the reset, and the turn is retried ONCE on the other engine (its translation
//! model, its default account) under the same turn id, so the popover and every
//! channel caller keep listening. An engine+account remembered as blocked, or
//! whose plan window is full, is skipped before spawning. With both engines
//! blocked the turn ends with a coded error naming the earliest reset.
//!
//! The drain hands a blocked turn over through a per-turn oneshot hook (like
//! `result_sinks`): `submit_with` returns as soon as the prompt is written,
//! long before the turn's `result` arrives.

use super::target::{apply_engine, other_engine, TranslateSettings};
use super::{send_to, TranslateState, TurnEvent, TurnRouting, ERR_EMPTY_RESULT, ERR_FAILED};
use crate::db::Db;
use crate::runs::limit_detect;
use chrono::{DateTime, Local, Utc};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use tauri::{AppHandle, Emitter};
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::oneshot;

/// A quota-blocked turn handed back by the drain: its channel and the reset, if known.
pub(super) struct QuotaBlocked {
    pub(super) tx: Option<UnboundedSender<TurnEvent>>,
    pub(super) reset: Option<DateTime<Utc>>,
}

pub(super) type QuotaHook = oneshot::Sender<QuotaBlocked>;

/// How long an engine+account stays blocked when the engine gave no reset time.
const UNKNOWN_RESET_BLOCK: chrono::Duration = chrono::Duration::minutes(15);

/// An engine+account that may not take a turn before `until`. `known`: the
/// reset came from the engine or its plan window, not [`UNKNOWN_RESET_BLOCK`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Block {
    pub(super) until: DateTime<Utc>,
    pub(super) known: bool,
}

impl Block {
    fn at(reset: Option<DateTime<Utc>>, now: DateTime<Utc>) -> Block {
        match reset {
            Some(until) if until > now => Block { until, known: true },
            _ => Block { until: now + UNKNOWN_RESET_BLOCK, known: false },
        }
    }
}

// ── Drain side ──────────────────────────────────────────────────────────────

/// Feed a `rate_limit_event` / `result` of the front turn to its quota facts.
pub(super) fn observe(r: &mut TurnRouting, v: &Value) {
    limit_detect::apply(&mut r.quota, r.engine, v);
}

/// End the front `turn` at its `result`: the event to deliver (already sent to
/// `tx`), or `None` when the turn was quota-blocked and its hook took it over.
pub(super) fn turn_end(r: &mut TurnRouting, turn: u64, mut tx: Option<UnboundedSender<TurnEvent>>) -> Option<TurnEvent> {
    let quota = std::mem::take(&mut r.quota);
    let hook = r.quota_hooks.remove(&turn);
    let ev = if quota.blocked() {
        if let Some(hook) = hook {
            let reset = limit_detect::detect(&quota, r.engine, None, None);
            match hook.send(QuotaBlocked { tx, reset }) {
                Ok(()) => return None,
                // The watcher is gone: end the turn here.
                Err(back) => tx = back.tx,
            }
        }
        // The limit text is the engine's message, not a translation.
        TurnEvent::Error(r.error.take().unwrap_or_else(|| ERR_FAILED.to_string()))
    } else if let Some(err) = r.error.take() {
        TurnEvent::Error(err)
    } else {
        let text = r.final_text.trim().to_string();
        if text.is_empty() {
            TurnEvent::Error(ERR_EMPTY_RESULT.to_string())
        } else {
            TurnEvent::Done(text)
        }
    };
    send_to(tx.as_ref(), &ev);
    Some(ev)
}

// ── Memory ──────────────────────────────────────────────────────────────────

/// Blocked engine+accounts, in memory only: engine, account id and reset — never
/// a prompt or a token. Keyed `<engine>:<account id>`.
fn memory() -> &'static Mutex<HashMap<String, Block>> {
    static MEMORY: OnceLock<Mutex<HashMap<String, Block>>> = OnceLock::new();
    MEMORY.get_or_init(Default::default)
}

fn key(engine: &str, account: Option<&str>) -> String {
    format!("{engine}:{}", account.unwrap_or(""))
}

pub(super) fn remember(engine: &str, account: Option<&str>, reset: Option<DateTime<Utc>>, now: DateTime<Utc>) -> Block {
    let block = Block::at(reset, now);
    memory().lock().unwrap_or_else(|e| e.into_inner()).insert(key(engine, account), block);
    block
}

/// The remembered block of engine+account, forgotten once its reset has passed.
pub(super) fn remembered(engine: &str, account: Option<&str>, now: DateTime<Utc>) -> Option<Block> {
    let mut map = memory().lock().unwrap_or_else(|e| e.into_inner());
    let k = key(engine, account);
    match map.get(&k).copied() {
        Some(b) if b.until > now => Some(b),
        Some(_) => {
            map.remove(&k);
            None
        }
        None => None,
    }
}

/// Whether `s`'s engine+account may not take a turn now: remembered as
/// blocked, else its plan window is full. A snapshot that can't be read counts
/// as not blocked (the turn itself will tell).
async fn blocked(db: &Db, s: &TranslateSettings, now: DateTime<Utc>) -> Option<Block> {
    if let Some(b) = remembered(&s.engine, s.account_id.as_deref(), now) {
        return Some(b);
    }
    let status = crate::commands::stats::budget_status_for(db, &s.engine, s.account_id.as_deref())
        .await
        .ok()
        .filter(|st| st.source == "plan")?;
    let window = crate::runs::limit_resume::window_of(&status);
    window.full.then(|| Block::at(window.reset, now))
}

/// `s` moved to the other engine, with its translation model and default account.
async fn other(db: &Db, s: &TranslateSettings) -> Result<TranslateSettings, String> {
    let mut o = s.clone();
    o.cli_default_model = false;
    apply_engine(db, &mut o, Some(other_engine(&s.engine)), None, None).await?;
    Ok(o)
}

/// The engine the next turn will run on, so the prewarm warms that one.
pub(super) async fn pick_for_prewarm(db: &Db, s: TranslateSettings) -> TranslateSettings {
    let now = Utc::now();
    if blocked(db, &s, now).await.is_none() {
        return s;
    }
    match other(db, &s).await {
        Ok(o) if blocked(db, &o, now).await.is_none() => o,
        _ => s,
    }
}

/// Coded for `lib/backendError.ts`: the earliest known reset as local `HH:MM`.
pub(super) fn both_blocked_error(a: Block, b: Option<Block>) -> String {
    match earliest_known(a, b) {
        Some(at) => format!(
            "translate_quota_exhausted: Claude and Codex are both out of quota. Try again after '{}'.",
            at.with_timezone(&Local).format("%H:%M")
        ),
        None => "translate_quota_exhausted_no_reset: Claude and Codex are both out of quota.".to_string(),
    }
}

/// Coded: `engine` is out of quota and the other engine could not take the
/// turn. Its own start error is only logged — the quota is what the user can act on.
pub(super) fn blocked_error(engine: &str, block: Block) -> String {
    let (name, other) = if engine == "codex" { ("Codex", "Claude") } else { ("Claude", "Codex") };
    if block.known {
        format!(
            "translate_quota_blocked: {name} is out of quota and {other} could not start. Try again after '{}'.",
            block.until.with_timezone(&Local).format("%H:%M")
        )
    } else {
        format!("translate_quota_blocked_no_reset: {name} is out of quota and {other} could not start.")
    }
}

fn log_fallback_failed(turn: u64, blocked: &str, error: &str) {
    tracing::warn!(event = "translate_quota_fallback_failed", turn = turn, blocked = blocked, error = %error);
}

pub(super) fn earliest_known(a: Block, b: Option<Block>) -> Option<DateTime<Utc>> {
    [Some(a), b].into_iter().flatten().filter(|x| x.known).map(|x| x.until).min()
}

// ── Turns ───────────────────────────────────────────────────────────────────

/// The side effects of a translation turn, behind one seam so the tests can
/// count attempts without a sidecar.
#[async_trait::async_trait]
pub(super) trait Turns: Clone + Send + Sync + 'static {
    /// Write `prompt` as `turn` on `s`'s engine; the drain sends a quota block to `hook`.
    async fn write(
        &self,
        s: &TranslateSettings,
        prompt: &str,
        turn: u64,
        tx: Option<UnboundedSender<TurnEvent>>,
        sink: Option<oneshot::Sender<Value>>,
        hook: QuotaHook,
    ) -> Result<(), String>;
    /// `turn` now runs on `used` because `blocked` is out of quota.
    fn note_fallback(&self, turn: u64, used: &str, blocked: &str);
    /// End `turn` with `err`.
    fn fail(&self, turn: u64, tx: Option<&UnboundedSender<TurnEvent>>, err: String);
}

/// The real turns: the warm sidecar of `state`, and its `translate:*` events.
#[derive(Clone)]
pub(super) struct Live {
    pub(super) app: AppHandle,
    pub(super) state: TranslateState,
}

#[async_trait::async_trait]
impl Turns for Live {
    async fn write(
        &self,
        s: &TranslateSettings,
        prompt: &str,
        turn: u64,
        tx: Option<UnboundedSender<TurnEvent>>,
        sink: Option<oneshot::Sender<Value>>,
        hook: QuotaHook,
    ) -> Result<(), String> {
        super::write_turn(&self.app, &self.state, s, prompt, turn, tx, sink, hook).await
    }

    fn note_fallback(&self, turn: u64, used: &str, blocked: &str) {
        tracing::info!(event = "translate_quota_fallback", turn = turn, used = used, blocked = blocked);
        if self.state.emit_events {
            let _ = self.app.emit(
                "translate:fallback",
                serde_json::json!({ "turn": turn, "used": used, "blocked": blocked }),
            );
        }
    }

    fn fail(&self, turn: u64, tx: Option<&UnboundedSender<TurnEvent>>, err: String) {
        let ev = TurnEvent::Error(err);
        send_to(tx, &ev);
        if self.state.emit_events {
            super::emit_turn_event(&self.app, turn, &ev);
        }
    }
}

/// Start `turn`: on `s`, or straight on the other engine when `s` is blocked.
/// Both blocked → the coded error, nothing written. At most two writes per
/// turn in all (this one and [`watch`]'s retry).
pub(super) async fn start<T: Turns>(
    t: T,
    db: &Db,
    s: TranslateSettings,
    prompt: String,
    turn: u64,
    tx: Option<UnboundedSender<TurnEvent>>,
    sink: Option<oneshot::Sender<Value>>,
) -> Result<(), String> {
    let now = Utc::now();
    let (s, prev) = match blocked(db, &s, now).await {
        None => (s, None),
        Some(first) => {
            let o = match other(db, &s).await {
                Ok(o) => o,
                Err(e) => {
                    log_fallback_failed(turn, &s.engine, &e);
                    return Err(blocked_error(&s.engine, first));
                }
            };
            if let Some(second) = blocked(db, &o, now).await {
                return Err(both_blocked_error(first, Some(second)));
            }
            t.note_fallback(turn, &o.engine, &s.engine);
            (o, Some(first))
        }
    };
    let (hook, rx) = oneshot::channel();
    if let Err(e) = t.write(&s, &prompt, turn, tx, sink, hook).await {
        // A failed first write is not about quota: its own error, as before.
        let Some(first) = prev else { return Err(e) };
        let blocked = other_engine(&s.engine);
        log_fallback_failed(turn, blocked, &e);
        return Err(blocked_error(blocked, first));
    }
    tokio::spawn(watch(t, db.clone(), s, prompt, turn, rx, prev));
    Ok(())
}

/// Wait for `turn`'s quota block on `s`. `prev`: the block that already moved
/// the turn off the other engine — then this was the last attempt. A dropped
/// hook means the turn ended without a quota block.
async fn watch<T: Turns>(
    t: T,
    db: Db,
    mut s: TranslateSettings,
    prompt: String,
    turn: u64,
    mut rx: oneshot::Receiver<QuotaBlocked>,
    mut prev: Option<Block>,
) {
    loop {
        let Ok(QuotaBlocked { tx, reset }) = rx.await else { return };
        let now = Utc::now();
        let block = remember(&s.engine, s.account_id.as_deref(), reset, now);
        if prev.is_some() {
            t.fail(turn, tx.as_ref(), both_blocked_error(block, prev));
            return;
        }
        let o = match other(&db, &s).await {
            Ok(o) => o,
            Err(e) => {
                log_fallback_failed(turn, &s.engine, &e);
                return t.fail(turn, tx.as_ref(), blocked_error(&s.engine, block));
            }
        };
        if let Some(second) = blocked(&db, &o, now).await {
            return t.fail(turn, tx.as_ref(), both_blocked_error(block, Some(second)));
        }
        t.note_fallback(turn, &o.engine, &s.engine);
        let (hook, next) = oneshot::channel();
        if let Err(e) = t.write(&o, &prompt, turn, tx.clone(), None, hook).await {
            log_fallback_failed(turn, &s.engine, &e);
            return t.fail(turn, tx.as_ref(), blocked_error(&s.engine, block));
        }
        (s, rx, prev) = (o, next, Some(block));
    }
}

#[cfg(test)]
#[path = "translate_fallback_tests.rs"]
mod tests;
