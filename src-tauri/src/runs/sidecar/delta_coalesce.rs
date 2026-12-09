//! Coalesces a turn's streaming deltas before they reach the webview.
//!
//! With `includePartialMessages` the engine sends one `stream_event` per few
//! tokens, and the drain emitted each as its own `run:event` (dozens to
//! hundreds a second). Consecutive deltas of the same content block are held
//! for at most `WINDOW` and go out as one event: the first delta's envelope
//! with only its string grown, so the webview applies it exactly like the
//! small ones. Anything else flushes the held batch first, so order is kept.
//!
//! The pure part (`DeltaCoalescer`) takes `now` as an argument. The drain
//! (`runs::sidecar`) owns one `DeltaStream` per run: it flushes on the batch
//! deadline, before its periodic live-record flush, before every line that is
//! not a mergeable delta, and after its loop ends.

use serde_json::Value;
use tauri::{AppHandle, Emitter};
use tokio::time::{Duration, Instant};

/// How long the first delta of a batch may wait for more.
pub(super) const WINDOW: Duration = Duration::from_millis(50);

/// Mergeable delta types and the string field each one grows.
const MERGEABLE: [(&str, &str); 3] =
    [("text_delta", "text"), ("thinking_delta", "thinking"), ("input_json_delta", "partial_json")];

/// Deltas merge only within one content block of one thread.
#[derive(PartialEq, Debug)]
struct Key {
    index: u64,
    delta_type: &'static str,
    parent: Option<String>,
}

struct Batch {
    /// The first delta's full event; only its string field grows.
    event: Value,
    key: Key,
    first_at: Instant,
}

#[derive(Default)]
pub(super) struct DeltaCoalescer {
    pending: Option<Batch>,
}

fn key_of(v: &Value) -> Option<Key> {
    if v.get("type")?.as_str()? != "stream_event" {
        return None;
    }
    let event = v.get("event")?;
    if event.get("type")?.as_str()? != "content_block_delta" {
        return None;
    }
    let index = event.get("index")?.as_u64()?;
    let delta = event.get("delta")?;
    let kind = delta.get("type")?.as_str()?;
    let &(delta_type, field) = MERGEABLE.iter().find(|(t, _)| *t == kind)?;
    delta.get(field)?.as_str()?;
    let parent = v.get("parent_tool_use_id").and_then(Value::as_str).map(str::to_string);
    Some(Key { index, delta_type, parent })
}

fn field(delta_type: &str) -> &'static str {
    MERGEABLE.iter().find(|(t, _)| *t == delta_type).map_or("text", |&(_, f)| f)
}

impl DeltaCoalescer {
    /// Takes one event and returns what must go out now, in order: a held
    /// batch that this event cannot join (other block, other thread, not a
    /// delta, or past its deadline), then the event itself unless it is a
    /// delta that is now held.
    pub(super) fn push(&mut self, v: &Value, now: Instant) -> Vec<Value> {
        let mut out = Vec::new();
        let Some(key) = key_of(v) else {
            out.extend(self.take());
            out.push(v.clone());
            return out;
        };
        if let Some(batch) = self.pending.as_mut().filter(|b| b.key == key && now < b.first_at + WINDOW) {
            let f = field(key.delta_type);
            let piece = v["event"]["delta"][f].as_str().unwrap_or_default();
            if let Some(Value::String(s)) = batch.event.pointer_mut(&format!("/event/delta/{f}")) {
                s.push_str(piece);
            }
            return out;
        }
        out.extend(self.take());
        self.pending = Some(Batch { event: v.clone(), key, first_at: now });
        out
    }

    /// The held batch, if any; the coalescer is empty afterwards.
    pub(super) fn take(&mut self) -> Option<Value> {
        self.pending.take().map(|b| b.event)
    }

    /// When the held batch must go out (`None` while nothing is held).
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.pending.as_ref().map(|b| b.first_at + WINDOW)
    }
}

/// Is this drain line a delta the coalescer may hold?
pub(super) fn mergeable(parsed: &Option<Value>) -> bool {
    parsed.as_ref().is_some_and(|v| key_of(v).is_some())
}

/// A run's `run:event` channel with its coalescer.
pub(super) struct DeltaStream {
    app: AppHandle,
    channel: String,
    coalescer: DeltaCoalescer,
}

impl DeltaStream {
    pub(super) fn new(app: &AppHandle, run_id: &str) -> Self {
        Self { app: app.clone(), channel: format!("run:event:{run_id}"), coalescer: DeltaCoalescer::default() }
    }

    /// Emits the held batch, if any.
    pub(super) fn flush(&mut self) {
        if let Some(v) = self.coalescer.take() {
            let _ = self.app.emit(&self.channel, v);
        }
    }

    /// Sends one event through the coalescer. Any event that is not a
    /// mergeable delta passes through unchanged, right after the held batch,
    /// so a drain-side emitter that must stay ordered with the deltas can use
    /// this too.
    pub(super) fn emit(&mut self, v: &Value, now: Instant) {
        for e in self.coalescer.push(v, now) {
            let _ = self.app.emit(&self.channel, e);
        }
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        self.coalescer.deadline()
    }
}

#[cfg(test)]
#[path = "delta_coalesce_tests.rs"]
mod tests;
