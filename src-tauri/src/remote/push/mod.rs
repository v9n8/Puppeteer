//! Web Push from the Host to the phone controller PWA
//! (`docs/remote-mobile-push-spec.md`).
//!
//! The Host is its own application server: it signs with a VAPID key kept in
//! the Keychain and POSTs encrypted, count-only messages straight to each
//! browser's push service — the relay is not involved. A dispatcher task, alive
//! while Remote Control runs, listens on the [`RemoteBus`], collapses bursts of
//! prompts / finished runs into one notification per device, and stays quiet
//! while a phone Controller is connected and on screen — holding those bursts
//! back until it leaves rather than dropping them. With "away only" on, it also
//! stays quiet while the user sits at the computer ([`presence`]).

pub mod actions;
pub mod coalesce;
pub mod commands;
pub mod crypto;
pub mod presence;
pub mod send;
pub mod store;

use crate::db::Db;
use crate::remote::{RemoteBus, RemoteRunEvent};
use coalesce::{
    compose, kind_of_attention, kind_of_done, suppressed, BurstCounts, Coalescer, DeskGate, Holder, PushKind, PushMessage,
    Stamp, COALESCE_WINDOW,
};
use p256::SecretKey;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{mpsc, Notify};

/// Per-request timeout towards a push service.
const SEND_TIMEOUT: Duration = Duration::from_secs(10);

/// Push runtime state, held in [`crate::remote::RemoteState`].
#[derive(Clone)]
pub struct PushHub {
    /// A phone Controller is connected.
    phone_connected: Arc<AtomicBool>,
    /// Whether the connected phone is on screen (`push_visibility`).
    /// Reset to true on every authentication: a freshly opened app is visible.
    visible: Arc<AtomicBool>,
    /// When the phone was last heard from (any command, incl. its visibility
    /// heartbeat) — "on screen" goes stale without it.
    last_heard: Arc<Mutex<Instant>>,
    /// Woken when the phone may have stopped looking, to hand out held bursts.
    release: Arc<Notify>,
    /// "Only notify when I'm away" ([`store::away_only`]).
    away_only: Arc<AtomicBool>,
    /// Woken when the deliverer should look again at a prompt waiting for the
    /// user to leave (separate from `release`, which the dispatcher consumes).
    desk_release: Arc<Notify>,
    client: reqwest::Client,
    task: Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>,
}

impl Default for PushHub {
    fn default() -> Self {
        PushHub {
            phone_connected: Arc::new(AtomicBool::new(false)),
            visible: Arc::new(AtomicBool::new(true)),
            last_heard: Arc::new(Mutex::new(Instant::now())),
            release: Arc::new(Notify::new()),
            away_only: Arc::new(AtomicBool::new(true)),
            desk_release: Arc::new(Notify::new()),
            client: reqwest::Client::builder()
                .timeout(SEND_TIMEOUT)
                // A push service never redirects; following one would undo
                // the endpoint vetting.
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap_or_default(),
            task: Arc::new(Mutex::new(None)),
        }
    }
}

/// While bursts are held, how often to re-check whether the phone has gone
/// quiet (no event announces that).
const HOLD_RECHECK: Duration = Duration::from_secs(15);

impl PushHub {
    pub fn client(&self) -> &reqwest::Client {
        &self.client
    }

    /// The phone said something.
    pub fn touch(&self) {
        *self.last_heard.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
    }

    pub fn set_visible(&self, visible: bool) {
        self.visible.store(visible, Ordering::SeqCst);
        self.touch();
        if !visible {
            self.release.notify_one();
        }
    }

    /// A Controller authenticated.
    pub fn controller_attached(&self) {
        self.phone_connected.store(true, Ordering::SeqCst);
        self.visible.store(true, Ordering::SeqCst);
        self.touch();
    }

    /// The Controller's room is gone.
    pub fn controller_detached(&self) {
        self.phone_connected.store(false, Ordering::SeqCst);
        self.release.notify_one();
    }

    /// Whether pushes are held back right now (a phone is open on screen).
    pub fn is_suppressed(&self) -> bool {
        let since = self.last_heard.lock().unwrap_or_else(|e| e.into_inner()).elapsed();
        suppressed(self.phone_connected.load(Ordering::SeqCst), self.visible.load(Ordering::SeqCst), since)
    }

    /// Switched off: a prompt waiting for the user to leave goes out now.
    pub fn set_away_only(&self, on: bool) {
        self.away_only.store(on, Ordering::SeqCst);
        if !on {
            self.desk_release.notify_one();
        }
    }

    /// Start the dispatcher (no-op if running). Runs alongside the relay agent.
    pub fn start(&self, db: Db, bus: RemoteBus) {
        let mut task = self.task.lock().unwrap_or_else(|e| e.into_inner());
        if task.as_ref().is_some_and(|t| !t.is_finished()) {
            return;
        }
        let hub = self.clone();
        *task = Some(tokio::spawn(dispatch(hub, db, bus)));
    }

    pub fn stop(&self) {
        self.controller_detached();
        self.stop_dispatch();
    }

    /// Stop the dispatcher only (Web Push switched off while the agent runs):
    /// whether a phone is attached stays known for when it is switched back on.
    pub fn stop_dispatch(&self) {
        if let Some(t) = self.task.lock().unwrap_or_else(|e| e.into_inner()).take() {
            t.abort();
        }
    }
}

/// The VAPID key, generated and stored in the Keychain on first use. Read on the
/// blocking pool: a Keychain prompt must not stall an async worker.
pub async fn vapid_key() -> Result<SecretKey, String> {
    tokio::task::spawn_blocking(load_vapid_key).await.unwrap_or_else(|e| Err(e.to_string()))
}

fn load_vapid_key() -> Result<SecretKey, String> {
    let b64 = crate::secrets::get_or_create_remote_vapid_key(|| {
        tracing::info!(event = "remote_push_vapid_generated");
        crypto::b64url(&crypto::generate_secret_key().to_bytes())
    })
    .map_err(|e| e.to_string())?;
    crypto::b64url_decode(&b64)
        .and_then(|b| SecretKey::from_slice(&b).ok())
        .ok_or_else(|| "stored VAPID key is unreadable".to_string())
}

/// The VAPID key only if one exists (the dispatcher never mints one: without
/// it there can be no subscription to send to).
async fn existing_vapid_key() -> Option<SecretKey> {
    tokio::task::spawn_blocking(load_existing_vapid_key).await.unwrap_or_else(|e| {
        tracing::warn!(event = "remote_push_vapid_read_failed", error = %e);
        None
    })
}

fn load_existing_vapid_key() -> Option<SecretKey> {
    crate::secrets::get_remote_vapid_key()
        .and_then(|b64| crypto::b64url_decode(&b64))
        .and_then(|b| SecretKey::from_slice(&b).ok())
}

/// The public key a browser subscribes with (`applicationServerKey`).
pub fn vapid_public_key(key: &SecretKey) -> String {
    crypto::b64url(&crypto::public_bytes(&key.public_key()))
}

/// The VAPID `sub` claim for this Host.
pub async fn subject(db: &Db) -> String {
    let contact = crate::remote::get_setting(db, store::KEY_PUSH_CONTACT).await;
    let relay = crate::remote::get_setting(db, crate::remote::KEY_RELAY_URL).await;
    send::vapid_subject(contact.as_deref(), relay.as_deref())
}

/// A remote session's tag on the subscriptions it made: a hash of its
/// session secret (never the secret itself).
pub fn session_tag(session_secret: &str) -> String {
    use sha2::{Digest, Sha256};
    if session_secret.is_empty() {
        return String::new();
    }
    hex::encode(&Sha256::digest(session_secret.as_bytes())[..12])
}

/// Drop the devices a remote session subscribed (it was ended or kicked).
pub async fn forget_session(db: &Db, session_secret: &str) {
    let n = store::remove_session(db, &session_tag(session_secret)).await;
    if n > 0 {
        tracing::info!(event = "remote_push_session_devices_removed", count = n);
    }
}

/// Which bus events count, and as what. A Conductor worker finishing never
/// counts, like the desktop notification: only the conductor's own turn does.
/// A side chat's finished turn comes flagged the same way (`worker`).
/// A stuck worker does (`kind_of_attention`). A schedule that did not start
/// counts as failed.
fn kind_of(ev: &RemoteRunEvent) -> Option<PushKind> {
    match ev {
        RemoteRunEvent::PermissionRequest { .. } => Some(PushKind::Pending),
        RemoteRunEvent::Done { worker: true, .. } => None,
        RemoteRunEvent::Done { status, end_reason, .. } => kind_of_done(status, end_reason.as_deref()),
        RemoteRunEvent::Attention { kind, active, .. } => kind_of_attention(kind.as_deref(), *active),
        RemoteRunEvent::ScheduleFailed => Some(PushKind::Failed),
        _ => None,
    }
}

async fn sleep_until(at: Option<Instant>) {
    match at {
        Some(d) => tokio::time::sleep_until(tokio::time::Instant::from_std(d)).await,
        None => std::future::pending::<()>().await,
    }
}

/// Counts bus events into bursts and decides when they go out. Never does I/O
/// itself: sends (and the desk check, which blocks) are handed to [`deliver`],
/// so a slow push service can never make this receiver lag (and lose prompts /
/// finished runs).
async fn dispatch(hub: PushHub, db: Db, bus: RemoteBus) {
    let mut rx = bus.subscribe();
    hub.away_only.store(store::away_only(&db).await, Ordering::SeqCst);
    let (tx, work) = mpsc::unbounded_channel::<(BurstCounts, Stamp)>();
    // Ends by itself once `tx` is dropped with this task.
    tokio::spawn(deliver(hub.clone(), db, work));
    let mut co = Coalescer::new(COALESCE_WINDOW);
    let mut holder = Holder::default();
    // Kept across iterations: the bus is busy (every output line wakes this
    // loop), so a deadline recomputed each pass would never arrive.
    let mut recheck: Option<Instant> = None;
    // When the coalescer last closed a burst. A prompt is tracked before its
    // bus event, so a prompt requested before this is almost always in a burst
    // already handed out or held (see `DeskGate`). Not always: when its event
    // and the deadline are ready together, `select!` may pick the deadline
    // first, and the prompt joins the next burst. That costs at most one extra
    // push, never a lost one.
    let mut closed_at: Stamp = chrono::Utc::now();
    loop {
        let due = co.deadline();
        if holder.is_holding() {
            recheck.get_or_insert_with(|| Instant::now() + HOLD_RECHECK);
        } else {
            recheck = None;
        }
        let ready = tokio::select! {
            ev = rx.recv() => {
                match ev {
                    Ok(ev) => {
                        if let Some(kind) = kind_of(&ev) {
                            co.note(kind, Instant::now());
                        }
                    }
                    Err(RecvError::Lagged(n)) => {
                        tracing::warn!(event = "remote_push_bus_lagged", missed = n);
                    }
                    Err(RecvError::Closed) => break,
                }
                None
            }
            _ = sleep_until(due) => {
                closed_at = chrono::Utc::now();
                co.take_due(Instant::now()).and_then(|counts| holder.on_due(counts, hub.is_suppressed()))
            }
            _ = hub.release.notified() => holder.release(hub.is_suppressed()),
            _ = sleep_until(recheck) => {
                recheck = None;
                holder.release(hub.is_suppressed())
            }
        };
        if let Some(counts) = ready {
            let _ = tx.send((counts, closed_at));
        }
    }
}

/// Sends the bursts the dispatcher hands over, one at a time, unless the user
/// is at the computer ([`DeskGate`]). A prompt kept back is looked at again
/// every [`HOLD_RECHECK`] (no event announces that the user left).
async fn deliver(hub: PushHub, db: Db, mut work: mpsc::UnboundedReceiver<(BurstCounts, Stamp)>) {
    let mut gate = DeskGate::default();
    let mut recheck: Option<Instant> = None;
    loop {
        if gate.is_waiting() {
            recheck.get_or_insert_with(|| Instant::now() + HOLD_RECHECK);
        } else {
            recheck = None;
        }
        let ready = tokio::select! {
            counts = work.recv() => match counts {
                Some((counts, closed_at)) => gate.pass(counts, closed_at, desk_in_use(&hub).await),
                None => break,
            },
            _ = hub.desk_release.notified() => release_waiting(&hub, &mut gate).await,
            _ = sleep_until(recheck) => {
                recheck = None;
                release_waiting(&hub, &mut gate).await
            }
        };
        if let Some(counts) = ready {
            flush(&hub, &db, counts).await;
        }
    }
}

/// Whether the user is at the computer, for "away only". Off → never. The
/// check blocks (window server / D-Bus); a check that panicked counts as away.
async fn desk_in_use(hub: &PushHub) -> bool {
    if !hub.away_only.load(Ordering::SeqCst) {
        return false;
    }
    tokio::task::spawn_blocking(presence::desktop_in_use).await.unwrap_or(false)
}

/// Answered on the desktop: forget it without asking the OS. A phone on screen
/// shows prompts live, so it keeps waiting.
async fn release_waiting(hub: &PushHub, gate: &mut DeskGate) -> Option<BurstCounts> {
    let open: Vec<Stamp> = crate::runs::permission::all_pending().iter().map(|p| p.requested_at).collect();
    if open.is_empty() {
        gate.forget();
        return None;
    }
    if hub.is_suppressed() {
        return None;
    }
    gate.release(desk_in_use(hub).await, &open)
}

/// Send one burst to every device that opted into what happened, all at once.
async fn flush(hub: &PushHub, db: &Db, counts: BurstCounts) {
    let Some(vapid) = existing_vapid_key().await else { return };
    // A row subscribed with another key can never verify: drop, not retry.
    store::remove_other_keys(db, &vapid_public_key(&vapid)).await;
    let subs = match store::list(db).await {
        Ok(s) if !s.is_empty() => s,
        _ => return,
    };
    let global = store::events(db).await;
    let (open_pending, open_desk) = crate::remote::side_scope::open_prompt_counts(&crate::runs::permission::all_pending());
    let subject = subject(db).await;
    let sends = subs.iter().filter_map(|sub| {
        let msg = compose(counts, open_pending, open_desk, sub.events.and(global))?;
        let (vapid, subject) = (&vapid, &subject);
        Some(async move { send::deliver(db, hub.client(), vapid, subject, sub, &msg).await })
    });
    futures_util::future::join_all(sends).await;
}

/// Send the test notification to one device.
pub async fn send_test(hub: &PushHub, db: &Db, sub: &store::Subscription) -> send::Outcome {
    let vapid = match vapid_key().await {
        Ok(k) => k,
        Err(e) => return send::Outcome::Failed(e),
    };
    let subject = subject(db).await;
    send::deliver(db, hub.client(), &vapid, &subject, sub, &PushMessage::test()).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_a_phone_on_screen_holds_pushes_back() {
        let hub = PushHub::default();
        assert!(!hub.is_suppressed(), "nobody connected");
        hub.controller_attached();
        assert!(hub.is_suppressed(), "a phone just opened the app");
        hub.set_visible(false);
        assert!(!hub.is_suppressed(), "the phone went to the background");
        hub.set_visible(true);
        hub.controller_detached();
        assert!(!hub.is_suppressed(), "the phone disconnected");
    }

    #[tokio::test]
    async fn leaving_the_screen_wakes_the_dispatcher() {
        let hub = PushHub::default();
        hub.controller_attached();
        hub.set_visible(false);
        // A stored permit: the dispatcher sees it even if it was busy.
        tokio::time::timeout(Duration::from_millis(100), hub.release.notified()).await.unwrap();
        hub.controller_detached();
        tokio::time::timeout(Duration::from_millis(100), hub.release.notified()).await.unwrap();
    }

    #[tokio::test]
    async fn switching_away_only_off_wakes_the_deliverer() {
        let hub = PushHub::default();
        assert!(hub.away_only.load(Ordering::SeqCst), "on by default");
        hub.set_away_only(true);
        assert!(
            tokio::time::timeout(Duration::from_millis(50), hub.desk_release.notified()).await.is_err(),
            "switching on wakes nothing"
        );
        hub.set_away_only(false);
        assert!(!hub.away_only.load(Ordering::SeqCst));
        tokio::time::timeout(Duration::from_millis(100), hub.desk_release.notified()).await.unwrap();
    }

    #[tokio::test]
    async fn with_away_only_off_the_user_never_counts_as_at_the_desk() {
        let hub = PushHub::default();
        hub.set_away_only(false);
        assert!(!desk_in_use(&hub).await);
        // Off: a waiting prompt goes out, bursts pass unchanged.
        let mut gate = DeskGate::default();
        let now = chrono::Utc::now();
        gate.pass(BurstCounts { new_pending: 1, ..Default::default() }, now, true);
        let open = [now - chrono::Duration::seconds(5)];
        assert_eq!(gate.release(desk_in_use(&hub).await, &open), Some(BurstCounts { new_pending: 1, ..Default::default() }));
        let c = BurstCounts { new_pending: 0, done: 1, failed: 1, stuck: 1 };
        assert_eq!(gate.pass(c, now, desk_in_use(&hub).await), Some(c));
    }

    #[test]
    fn session_tags_hash_the_secret() {
        let t = session_tag("secret-1");
        assert_eq!(t.len(), 24);
        assert!(!t.contains("secret"));
        assert_eq!(t, session_tag("secret-1"));
        assert_ne!(t, session_tag("secret-2"));
        assert_eq!(session_tag(""), "");
    }

    #[test]
    fn prompts_and_finished_runs_count_but_nothing_else() {
        let req = RemoteRunEvent::PermissionRequest {
            run_id: "r".into(),
            request_id: "q".into(),
            tool: "Bash".into(),
            input: serde_json::Value::Null,
            cwd: None,
            once_only: true,
        };
        assert_eq!(kind_of(&req), Some(PushKind::Pending));
        let done = |status: &str| RemoteRunEvent::Done {
            run_id: "r".into(),
            status: status.into(),
            worker: false,
            end_reason: None,
        };
        assert_eq!(kind_of(&done("done")), Some(PushKind::Done));
        assert_eq!(kind_of(&done("failed")), Some(PushKind::Failed));
        assert_eq!(kind_of(&done("cancelled")), None);
        let out = RemoteRunEvent::Output { run_id: "r".into(), line: "x".into(), is_stderr: false };
        assert_eq!(kind_of(&out), None);
        let resolved = RemoteRunEvent::PermissionResolved { run_id: "r".into(), request_id: "q".into() };
        assert_eq!(kind_of(&resolved), None);
    }

    #[test]
    fn workers_never_count_and_a_quota_stop_counts_as_failed() {
        let done = |status: &str, worker: bool, end_reason: Option<&str>| RemoteRunEvent::Done {
            run_id: "r".into(),
            status: status.into(),
            worker,
            end_reason: end_reason.map(Into::into),
        };
        // A Conductor worker finishing or failing: nothing, whatever the status.
        assert_eq!(kind_of(&done("done", true, None)), None);
        assert_eq!(kind_of(&done("failed", true, None)), None);
        assert_eq!(kind_of(&done("cancelled", true, Some("quota"))), None);
        // Stopped by the quota stop: failed. Stopped by the user: nothing.
        assert_eq!(kind_of(&done("cancelled", false, Some("quota"))), Some(PushKind::Failed));
        assert_eq!(kind_of(&done("cancelled", false, None)), None);
        // The conductor's own turn: as before.
        assert_eq!(kind_of(&done("done", false, None)), Some(PushKind::Done));
    }

    #[test]
    fn only_a_watchdog_notice_that_the_sidecar_is_gone_counts_as_stuck() {
        let attention = |key: &str, kind: Option<&str>, active: bool| RemoteRunEvent::Attention {
            run_id: "r".into(),
            key: key.into(),
            kind: kind.map(Into::into),
            active,
        };
        assert_eq!(kind_of(&attention("unresponsive", Some("unresponsive"), true)), Some(PushKind::Stuck));
        assert_eq!(kind_of(&attention("not_started", Some("not_started"), true)), Some(PushKind::Stuck));
        assert_eq!(kind_of(&attention("quiet", Some("quiet"), true)), None);
        assert_eq!(kind_of(&attention("tool:t1", Some("long_tool"), true)), None);
        assert_eq!(kind_of(&attention("unmonitored", Some("unmonitored"), true)), None);
        assert_eq!(kind_of(&attention("unresponsive", None, false)), None, "a clear sends nothing");

        // One episode: one stuck in the burst, nothing for the clear.
        let t0 = Instant::now();
        let mut co = Coalescer::new(COALESCE_WINDOW);
        for ev in [attention("unresponsive", Some("unresponsive"), true), attention("unresponsive", None, false)] {
            if let Some(kind) = kind_of(&ev) {
                co.note(kind, t0);
            }
        }
        assert_eq!(co.take_due(t0 + COALESCE_WINDOW), Some(BurstCounts { stuck: 1, ..Default::default() }));
    }

    #[test]
    fn a_schedule_that_did_not_start_counts_as_failed() {
        assert_eq!(kind_of(&RemoteRunEvent::ScheduleFailed), Some(PushKind::Failed));
        let t0 = Instant::now();
        let mut co = Coalescer::new(COALESCE_WINDOW);
        for ev in [
            RemoteRunEvent::ScheduleFailed,
            RemoteRunEvent::Done { run_id: "r".into(), status: "failed".into(), worker: false, end_reason: None },
        ] {
            if let Some(kind) = kind_of(&ev) {
                co.note(kind, t0);
            }
        }
        assert_eq!(co.take_due(t0 + COALESCE_WINDOW), Some(BurstCounts { failed: 2, ..Default::default() }));
    }

    #[test]
    fn one_burst_counts_quota_stops_and_the_conductor_but_no_worker() {
        let done = |status: &str, worker: bool, end_reason: Option<&str>| RemoteRunEvent::Done {
            run_id: "r".into(),
            status: status.into(),
            worker,
            end_reason: end_reason.map(Into::into),
        };
        let t0 = Instant::now();
        let mut co = Coalescer::new(COALESCE_WINDOW);
        for ev in [
            // Three workers end, then their conductor's turn does.
            done("done", true, None),
            done("failed", true, None),
            done("done", true, None),
            done("done", false, None),
            // The quota stop cancels two sessions; the user stops a third.
            done("cancelled", false, Some(crate::runs::quota_stop::END_REASON)),
            done("cancelled", false, Some(crate::runs::quota_stop::END_REASON)),
            done("cancelled", false, None),
        ] {
            if let Some(kind) = kind_of(&ev) {
                co.note(kind, t0);
            }
        }
        assert_eq!(co.take_due(t0 + COALESCE_WINDOW), Some(BurstCounts { new_pending: 0, done: 1, failed: 2, stuck: 0 }));
    }
}
