//! Pure command-validation logic for the Remote Control host agent.
//!
//! These functions hold ZERO I/O so they are directly unit-testable and cover
//! the security-critical AC:
//! - allow-list — only listed actions accepted; others rejected.
//! - explicit scope: a remote `respond_permission` must name its
//!   scope explicitly: `allow_once`/`deny_once`, or `allow_always`/`deny_always`
//!   (the desktop's per-project "remember" path). Anything else is rejected.
//! - A remote `start_run` / `set_run_meta` may set any permission mode the
//!   desktop can, except `bypassPermissions` / `dontAsk`
//!   ([`crate::remote::permission_ceiling`]).
//! - idempotency — a `request_id` is answered at most once.
//! - rate-limit 30 commands/minute per Controller.

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

/// CMD_RATE_LIMIT — max commands a Controller may send per minute.
pub const CMD_RATE_LIMIT: u32 = 30;
/// The rate-limit window.
pub const CMD_RATE_WINDOW: Duration = Duration::from_secs(60);

/// The actions a Controller is allowed to invoke. `list_runs` is a
/// read-only browse of run metadata (added for full desktop parity — the trust
/// boundary is device approval, not per-run share).
pub const ALLOW_LIST: [&str; 30] = [
    "respond_permission",
    "start_run",
    "request_history",
    "cancel_run",
    "send_chat_message",
    "set_run_meta",
    "list_runs",
    "list_projects",
    "list_slash_commands",
    "list_engine_models",
    "list_project_files",
    "list_plan_usage",
    // Navigation between runs; refused unless the client advertised multi_run.
    "open_run",
    "close_run",
    // The phone showed a turn's end on screen: the run is read (FX-22).
    "mark_run_read",
    // Re-send every still-open permission prompt (the phone's Inbox after a
    // screen lock, when the live frames went nowhere).
    "list_pending",
    // Save a long composer paste as a `.txt` file on the Host (RT-26, `paste.rs`).
    "save_pasted_text",
    // Notes and project switches; refused unless the client advertised
    // `data` (see DATA_ACTIONS).
    "note_list",
    "note_search",
    "note_add",
    "note_update",
    "note_delete",
    "project_toggles_get",
    "project_toggle_set",
    "note_get",
    // Web Push; refused unless the client advertised `push` (see PUSH_ACTIONS).
    "push_config",
    "push_visibility",
    "push_subscribe",
    "push_unsubscribe",
    "push_test",
];

/// The data actions: allow-listed, but only for a Controller that advertised
/// [`crate::remote::protocol::FEATURE_DATA`].
pub const DATA_ACTIONS: [&str; 8] = [
    "note_list",
    "note_search",
    "note_add",
    "note_update",
    "note_delete",
    "project_toggles_get",
    "project_toggle_set",
    "note_get",
];

/// Whether `action` is one of the [`DATA_ACTIONS`].
pub fn is_data_action(action: &str) -> bool {
    DATA_ACTIONS.contains(&action)
}

/// Whether a session may run `action` given its negotiated `data` flag. Every
/// non-data action is unaffected by the flag.
pub fn data_action_permitted(action: &str, data_enabled: bool) -> bool {
    data_enabled || !is_data_action(action)
}

/// The Web Push actions: allow-listed, but only for a Controller that
/// advertised [`crate::remote::protocol::FEATURE_PUSH`].
pub const PUSH_ACTIONS: [&str; 5] = [
    "push_config",
    "push_visibility",
    "push_subscribe",
    "push_unsubscribe",
    "push_test",
];

/// Whether `action` is one of the [`PUSH_ACTIONS`].
pub fn is_push_action(action: &str) -> bool {
    PUSH_ACTIONS.contains(&action)
}

/// Whether a session may run `action` given its negotiated `push` flag.
pub fn push_action_permitted(action: &str, push_enabled: bool) -> bool {
    push_enabled || !is_push_action(action)
}

/// Whether `action` is in the frozen allow-list.
pub fn is_allowed_action(action: &str) -> bool {
    ALLOW_LIST.contains(&action)
}

/// Actions that only READ Host state — they cannot start, stop, answer or
/// reconfigure anything, so they are not what the per-minute command cap exists to limit.
///
/// Browsing costs the Controller several of these per screen (open a run: list
/// + history + meta + usage + files). Charging them to the 30/min command
/// budget would make normal navigation trip the abuse limiter.
pub const READ_ONLY_ACTIONS: [&str; 17] = [
    "request_history",
    "list_runs",
    "list_projects",
    "list_slash_commands",
    "list_engine_models",
    "list_project_files",
    "list_plan_usage",
    // Navigation: changes only what this session streams, never run state.
    "open_run",
    "close_run",
    // Clears a run's unread dot, once per turn end (like opening it).
    "mark_run_read",
    "list_pending",
    // Data browsing. Their writes (add / update / delete / set) stay on the
    // 30/min command budget.
    "note_list",
    "note_search",
    "project_toggles_get",
    "note_get",
    // Push: reading the VAPID key, and the phone saying it went to / came back
    // from the background (fires on every app switch). Subscribing, removing
    // and test sends stay on the command budget.
    "push_config",
    "push_visibility",
];

/// Whether `action` only reads state (and so uses the browse budget).
pub fn is_read_only_action(action: &str) -> bool {
    READ_ONLY_ACTIONS.contains(&action)
}

/// Cap for read-only browse traffic, per minute. Generous enough for fluid
/// navigation, still bounded so a broken client cannot spin the Host.
pub const READ_RATE_LIMIT: u32 = 120;

/// The two per-Controller budgets, picked by action class.
///
/// Keeping them separate means a burst of browsing can never starve the budget
/// that actually guards run execution.
pub struct CommandRateLimiter {
    mutating: RateLimiter,
    read_only: RateLimiter,
}

impl CommandRateLimiter {
    pub fn new(now: Instant) -> Self {
        CommandRateLimiter {
            mutating: RateLimiter::new(now),
            read_only: RateLimiter::with_limits(READ_RATE_LIMIT, CMD_RATE_WINDOW, now),
        }
    }

    /// Charge `action` to its bucket. `false` means over cap (block + audit).
    pub fn allow(&mut self, action: &str, now: Instant) -> bool {
        if is_read_only_action(action) {
            self.read_only.allow(now)
        } else {
            self.mutating.allow(now)
        }
    }
}

/// Map a remote permission decision string onto the internal
/// `respond_permission` decision (`allow`/`deny`) plus its `remember` flag.
///
/// A Controller must be explicit about scope: `allow_once`/`deny_once` answer
/// this request only; `allow_always`/`deny_always` take the same "remember"
/// path as the desktop's Always buttons (standing per-project choice + the
/// engine's session cache). Plain `allow`/`deny` and anything else are refused.
pub fn map_remote_decision(decision: &str) -> Result<(&'static str, bool), RejectReason> {
    match decision {
        "allow_once" => Ok(("allow", false)),
        "deny_once" => Ok(("deny", false)),
        "allow_always" => Ok(("allow", true)),
        "deny_always" => Ok(("deny", true)),
        _ => Err(RejectReason::BadDecision),
    }
}

/// Machine-readable rejection reasons written to the audit log (never a secret).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectReason {
    /// Action not in the allow-list.
    NotAllowed,
    /// Decision string was not a recognized one-time decision.
    BadDecision,
    /// `request_id` already answered.
    Duplicate,
    /// Over the per-minute command cap.
    RateLimited,
    /// Malformed payload (missing/blank required field).
    Malformed,
    /// The command was valid, but the Host could not start, resume or reach the
    /// Session (launch, resume, send, stop or a permission answer failed). The
    /// error itself stays in the debug log, never in the reason.
    SendFailed,
    /// The command was valid, but the Host failed on its own side, away from
    /// any Session: a database or disk write, or a push service it cannot use.
    /// The error itself stays in the log, never in the reason.
    HostFailed,
    /// Command carried a run_id that is not the single bound session run.
    WrongRun,
    /// A data action named a note / project / switch that does not exist, or
    /// history was asked for a run that has no log.
    NotFound,
    /// Always (allow_always / deny_always) where the desktop has none: a bare
    /// MCP, AskUserQuestion or ExitPlanMode prompt, a once-only or a broker prompt.
    RememberNotAllowed,
    /// `save_pasted_text`: the text is over the paste file's size cap; or an
    /// image attachment is over the per-image or per-turn cap.
    TooLarge,
    /// An attachment is not one of the image types the engines accept.
    BadMime,
    /// More image attachments than one turn may carry.
    TooManyImages,
    /// A launch or selection in a mode a paired device may not use
    /// ([`crate::remote::permission_ceiling`]).
    PermissionModeNotAllowed,
    /// The same `client_msg_id` is still being delivered; retry later
    /// ([`crate::remote::msg_claims`]).
    InFlight,
    /// A prompt for a session synced from the CLI: the app never writes into
    /// it, the user forks it on the desktop ([`crate::runs::mirrored_guard`]).
    MirroredForkRequired,
}

impl RejectReason {
    /// Stable wire/audit string.
    pub fn as_str(self) -> &'static str {
        match self {
            RejectReason::NotAllowed => "action_not_allowed",
            RejectReason::BadDecision => "bad_decision",
            RejectReason::Duplicate => "duplicate_request",
            RejectReason::RateLimited => "rate_limited",
            RejectReason::Malformed => "malformed",
            RejectReason::SendFailed => "send_failed",
            RejectReason::HostFailed => "host_failed",
            RejectReason::WrongRun => "wrong_run",
            RejectReason::NotFound => "not_found",
            RejectReason::RememberNotAllowed => "remember_not_allowed",
            RejectReason::TooLarge => "too_large",
            RejectReason::BadMime => "bad_mime",
            RejectReason::TooManyImages => "too_many_images",
            RejectReason::PermissionModeNotAllowed => "permission_mode_not_allowed",
            RejectReason::InFlight => "in_flight",
            RejectReason::MirroredForkRequired => crate::runs::mirrored_guard::MIRRORED_FORK_REQUIRED_CODE,
        }
    }
}

/// How many distinct `request_id`s one connection remembers. Beyond this the
/// OLDEST claim is forgotten so a long-lived session cannot grow without bound.
///
/// A forgotten id is only reachable by a Controller re-sending a response for a
/// permission request that is already 512 requests old — by then the sidecar has
/// long since timed the request out, so the re-send is refused downstream
/// anyway. The cap trades an unreachable edge of idempotency for a hard memory bound.
pub const IDEMPOTENCY_CAPACITY: usize = 512;

/// Idempotency guard for `respond_permission`.
///
/// Records every `request_id` already answered so a duplicate (arriving from the
/// same Controller, or racing an answer the Owner already gave at the Host) is
/// dropped rather than re-applied. Bounded to [`IDEMPOTENCY_CAPACITY`] entries,
/// evicting oldest-first.
pub struct IdempotencyGuard {
    seen: HashSet<String>,
    /// Claim order, oldest at the front — the eviction queue.
    order: VecDeque<String>,
    capacity: usize,
}

impl Default for IdempotencyGuard {
    fn default() -> Self {
        Self::with_capacity(IDEMPOTENCY_CAPACITY)
    }
}

impl IdempotencyGuard {
    pub fn new() -> Self {
        Self::default()
    }

    /// Construct with an explicit capacity (used by tests).
    pub fn with_capacity(capacity: usize) -> Self {
        IdempotencyGuard {
            seen: HashSet::new(),
            order: VecDeque::new(),
            capacity: capacity.max(1),
        }
    }

    /// Try to claim `request_id`. Returns `true` on the FIRST call for that id
    /// (proceed), `false` on every later call (duplicate — drop).
    pub fn claim(&mut self, request_id: &str) -> bool {
        if !self.seen.insert(request_id.to_string()) {
            return false;
        }
        self.order.push_back(request_id.to_string());
        while self.order.len() > self.capacity {
            if let Some(oldest) = self.order.pop_front() {
                self.seen.remove(&oldest);
            }
        }
        true
    }

    /// Release a claim when delivery to the local permission resolver failed.
    ///
    /// A request is only idempotently complete after the sidecar/broker accepts
    /// the response. Keeping a failed claim would turn a transient delivery
    /// error into a permanent `duplicate_request` and make Deny/Allow impossible
    /// to retry.
    pub fn release(&mut self, request_id: &str) {
        if self.seen.remove(request_id) {
            self.order.retain(|id| id != request_id);
        }
    }

    /// Whether `request_id` has already been answered. Only the unit tests ask.
    #[cfg(test)]
    pub fn is_seen(&self, request_id: &str) -> bool {
        self.seen.contains(request_id)
    }
}

/// Fixed-window rate limiter, 30 commands/minute per Controller.
///
/// Fixed window (reset on the minute boundary from first hit) is sufficient for
/// an anti-abuse cap and is trivial to reason about. Every REJECTED command
/// still gets audited by the caller.
pub struct RateLimiter {
    max: u32,
    window: Duration,
    window_start: Instant,
    count: u32,
}

impl RateLimiter {
    /// A limiter with the frozen defaults (30/min).
    pub fn new(now: Instant) -> Self {
        RateLimiter {
            max: CMD_RATE_LIMIT,
            window: CMD_RATE_WINDOW,
            window_start: now,
            count: 0,
        }
    }

    /// Construct with explicit limits (the read-only limiter and tests).
    pub fn with_limits(max: u32, window: Duration, now: Instant) -> Self {
        RateLimiter {
            max,
            window,
            window_start: now,
            count: 0,
        }
    }

    /// Record one command attempt at `now`. Returns `true` if it is within the
    /// cap (allow), `false` if the cap is exceeded (block + audit).
    pub fn allow(&mut self, now: Instant) -> bool {
        if now.duration_since(self.window_start) >= self.window {
            self.window_start = now;
            self.count = 0;
        }
        if self.count >= self.max {
            return false;
        }
        self.count += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- allow-list ----
    #[test]
    fn allow_list_accepts_exactly_the_allowed_actions() {
        for a in [
            "respond_permission",
            "start_run",
            "request_history",
            "cancel_run",
            "send_chat_message",
            "set_run_meta",
            "list_runs",
            "list_projects",
            "list_slash_commands",
            "list_engine_models",
            "list_project_files",
            "list_plan_usage",
            "open_run",
            "close_run",
            "list_pending",
            "save_pasted_text",
        ] {
            assert!(is_allowed_action(a), "{a} should be allowed");
        }
    }

    // ---- Data features (notes / project switches) ----
    #[test]
    fn data_actions_are_allow_listed() {
        for a in [
            "note_list",
            "note_search",
            "note_add",
            "note_update",
            "note_delete",
            "project_toggles_get",
            "project_toggle_set",
            "note_get",
        ] {
            assert!(is_allowed_action(a), "{a} should be allowed");
            assert!(is_data_action(a), "{a} is a data action");
        }
        for a in DATA_ACTIONS {
            assert!(is_allowed_action(a), "{a} must be allow-listed");
        }
        // Lookalikes, and the todo actions removed with the Tasks feature, stay refused.
        for a in ["todo_list", "note_reorder", "secret_notes_list", "mcp_set_env", "Note_list"] {
            assert!(!is_allowed_action(a), "{a} must be rejected");
        }
    }

    #[test]
    fn data_actions_need_the_data_flag() {
        for a in DATA_ACTIONS {
            assert!(!data_action_permitted(a, false), "{a} needs the data flag");
            assert!(data_action_permitted(a, true));
        }
        // Run actions do not depend on the flag.
        for a in ["respond_permission", "start_run", "list_runs", "open_run"] {
            assert!(!is_data_action(a));
            assert!(data_action_permitted(a, false));
        }
    }

    // ---- Web Push ----
    #[test]
    fn push_actions_are_allow_listed_and_gated() {
        for a in PUSH_ACTIONS {
            assert!(is_allowed_action(a), "{a} must be allow-listed");
            assert!(!push_action_permitted(a, false), "{a} needs the push flag");
            assert!(push_action_permitted(a, true));
            assert!(!is_data_action(a), "{a} is not a data action");
        }
        for a in ["respond_permission", "note_list", "list_runs"] {
            assert!(push_action_permitted(a, false), "{a} does not depend on push");
        }
        for a in ["push_send", "push_list", "Push_test", "push_set_events"] {
            assert!(!is_allowed_action(a), "{a} must be rejected");
        }
    }

    #[test]
    fn push_reads_and_writes_use_the_right_budget() {
        assert!(is_read_only_action("push_config"));
        assert!(is_read_only_action("push_visibility"));
        for a in ["push_subscribe", "push_unsubscribe", "push_test"] {
            assert!(!is_read_only_action(a), "{a} is on the command budget");
        }
    }

    #[test]
    fn data_reads_and_writes_use_the_right_budget() {
        for a in ["note_list", "note_search", "project_toggles_get", "note_get"] {
            assert!(is_read_only_action(a), "{a} only reads");
        }
        for a in [
            "note_add",
            "note_update",
            "note_delete",
            "project_toggle_set",
        ] {
            assert!(!is_read_only_action(a), "{a} changes state");
        }
    }

    #[test]
    fn allow_list_rejects_anything_else() {
        for a in [
            "",
            "open_terminal",
            "read_file",
            "delete_run", // removed in the single-run redesign
            "RESPOND_PERMISSION", // case-sensitive
            "start_run ",         // trailing space is a different string
            // The removed remote desktop's commands are unknown actions now.
            "ipc_hello",
            "ipc_invoke",
            "ipc_listen",
            "ipc_unlisten",
        ] {
            assert!(!is_allowed_action(a), "{a} must be rejected");
        }
    }

    // ---- explicit-scope decisions only ----
    #[test]
    fn remote_decision_maps_once_variants() {
        assert_eq!(map_remote_decision("allow_once"), Ok(("allow", false)));
        assert_eq!(map_remote_decision("deny_once"), Ok(("deny", false)));
    }

    #[test]
    fn remote_decision_maps_always_variants_to_remember() {
        assert_eq!(map_remote_decision("allow_always"), Ok(("allow", true)));
        assert_eq!(map_remote_decision("deny_always"), Ok(("deny", true)));
    }

    #[test]
    fn remote_decision_rejects_bare_and_unknown() {
        // Even plain allow/deny must name their scope from remote.
        assert_eq!(map_remote_decision("allow"), Err(RejectReason::BadDecision));
        assert_eq!(map_remote_decision("deny"), Err(RejectReason::BadDecision));
        assert_eq!(map_remote_decision("ask"), Err(RejectReason::BadDecision));
        assert_eq!(map_remote_decision(""), Err(RejectReason::BadDecision));
    }

    // ---- idempotency ----
    #[test]
    fn idempotency_claims_once_then_drops_duplicates() {
        let mut g = IdempotencyGuard::new();
        assert!(g.claim("p_9"), "first claim proceeds");
        assert!(!g.claim("p_9"), "second claim is a duplicate");
        assert!(!g.claim("p_9"), "still a duplicate");
        assert!(g.is_seen("p_9"));
        assert!(g.claim("p_10"), "a different id is independent");
    }

    #[test]
    fn failed_delivery_can_release_idempotency_claim_for_retry() {
        let mut g = IdempotencyGuard::new();
        assert!(g.claim("p_retry"));
        g.release("p_retry");
        assert!(!g.is_seen("p_retry"));
        assert!(g.claim("p_retry"), "a failed delivery must remain retryable");
    }

    #[test]
    fn idempotency_evicts_oldest_past_capacity() {
        let mut g = IdempotencyGuard::with_capacity(3);
        for id in ["a", "b", "c"] {
            assert!(g.claim(id));
        }
        // "d" pushes "a" out of the window.
        assert!(g.claim("d"));
        assert!(!g.is_seen("a"), "oldest claim is evicted");
        for id in ["b", "c", "d"] {
            assert!(g.is_seen(id), "{id} must still be remembered");
        }
        // Within the window duplicates are still refused.
        assert!(!g.claim("b"));
    }

    #[test]
    fn idempotency_memory_is_bounded_under_churn() {
        let mut g = IdempotencyGuard::with_capacity(8);
        for i in 0..1_000 {
            assert!(g.claim(&format!("p_{i}")), "every fresh id is claimable");
        }
        assert_eq!(g.seen.len(), 8);
        assert_eq!(g.order.len(), 8);
    }

    #[test]
    fn release_keeps_eviction_queue_in_sync() {
        let mut g = IdempotencyGuard::with_capacity(2);
        assert!(g.claim("a"));
        g.release("a");
        // Without pruning the queue, "a" would still occupy a slot and evict "b"
        // as soon as "c" arrived.
        assert!(g.claim("b"));
        assert!(g.claim("c"));
        assert!(g.is_seen("b"), "b must survive — a's slot was reclaimed");
        assert!(g.is_seen("c"));
    }

    // ---- rate-limit 30/min ----
    #[test]
    fn rate_limiter_allows_up_to_max_then_blocks() {
        let t0 = Instant::now();
        let mut rl = RateLimiter::new(t0);
        for i in 0..CMD_RATE_LIMIT {
            assert!(rl.allow(t0), "command {i} within cap should pass");
        }
        // 31st command inside the same window is blocked.
        assert!(!rl.allow(t0), "over-cap command must be blocked");
        assert!(!rl.allow(t0), "still blocked");
    }

    // ---- Split budgets: browsing must not starve execution ----
    #[test]
    fn read_only_actions_are_classified_apart_from_mutating_ones() {
        for a in READ_ONLY_ACTIONS {
            assert!(is_read_only_action(a), "{a} is a read");
            assert!(is_allowed_action(a), "{a} must still be allow-listed");
        }
        for a in [
            "respond_permission",
            "start_run",
            "cancel_run",
            "send_chat_message",
            "set_run_meta",
        ] {
            assert!(!is_read_only_action(a), "{a} mutates run state");
        }
    }

    #[test]
    fn browsing_cannot_exhaust_the_command_budget() {
        let t0 = Instant::now();
        let mut rl = CommandRateLimiter::new(t0);
        // Saturate the browse budget.
        for _ in 0..READ_RATE_LIMIT {
            assert!(rl.allow("list_runs", t0));
        }
        assert!(!rl.allow("list_runs", t0), "browse budget is capped");
        // The command budget is untouched — this is the whole point.
        for _ in 0..CMD_RATE_LIMIT {
            assert!(rl.allow("start_run", t0), "commands still flow");
        }
        assert!(!rl.allow("start_run", t0), "command rate limit still enforced at 30/min");
    }

    #[test]
    fn an_exhausted_command_budget_does_not_block_browsing() {
        let t0 = Instant::now();
        let mut rl = CommandRateLimiter::new(t0);
        for _ in 0..CMD_RATE_LIMIT {
            assert!(rl.allow("send_chat_message", t0));
        }
        assert!(!rl.allow("send_chat_message", t0));
        assert!(rl.allow("request_history", t0), "reads use their own bucket");
    }

    #[test]
    fn rate_limiter_resets_after_window() {
        let t0 = Instant::now();
        let mut rl = RateLimiter::with_limits(3, Duration::from_secs(60), t0);
        assert!(rl.allow(t0));
        assert!(rl.allow(t0));
        assert!(rl.allow(t0));
        assert!(!rl.allow(t0), "cap reached");
        // Advance past the window → counter resets.
        let t1 = t0 + Duration::from_secs(61);
        assert!(rl.allow(t1), "new window allows again");
        assert!(rl.allow(t1));
    }

    // ---- reasons ----
    #[test]
    fn send_failed_is_its_own_wire_reason() {
        assert_eq!(RejectReason::SendFailed.as_str(), "send_failed");
        assert_ne!(RejectReason::SendFailed.as_str(), RejectReason::Malformed.as_str());
    }

    /// The source from `marker` up to the next tracing call, `return;` or the end
    /// of the fn, so a neighbouring branch never counts.
    fn branch<'a>(src: &'a str, marker: &str) -> &'a str {
        let tail = &src[src.find(marker).expect(marker)..];
        let next_trace = tail[1..].find("tracing::").map(|i| i + 1);
        let end = [next_trace, tail.find("return;"), tail.find("\n}\n")]
            .into_iter()
            .flatten()
            .min()
            .unwrap_or(tail.len());
        &tail[..end]
    }

    // The handlers need an AppHandle to run, so read their source: every failure
    // to start, resume or deliver into a Session refuses as send_failed, and the
    // ones a phone turn waits on also ack it.
    #[test]
    fn delivery_failures_refuse_as_send_failed() {
        let handler = include_str!("handler.rs").replace("\r\n", "\n");
        let ceiling = include_str!("permission_ceiling.rs").replace("\r\n", "\n");
        for (src, event, acks) in [
            (&handler, "remote_respond_permission_failed", false),
            (&handler, "remote_start_run_session_create_failed", true),
            (&handler, "remote_resume_run_failed", true),
            (&handler, "remote_start_run_send_failed", true),
            (&handler, "remote_start_run_failed", true),
            (&handler, "remote_cancel_run_failed", false),
            (&handler, "remote_send_chat_failed", true),
            // refuse() acks whatever reason it is given.
            (&ceiling, "remote_permission_mode_lookup_failed", false),
        ] {
            let block = branch(src, &format!("event = \"{event}\""));
            assert!(block.contains("RejectReason::SendFailed"), "{event}");
            assert!(!block.contains("Malformed") && !block.contains("\"malformed\""), "{event}");
            if acks {
                assert!(block.contains("command_ack(ctx, cmd, false, Some(\"send_failed\"))"), "{event}");
            }
        }
    }

    // An empty resume / follow-up is a bad payload, and the phone waits on its
    // ack; history of a run with no log is a missing thing, not a bad payload.
    #[test]
    fn empty_turns_ack_malformed_and_missing_logs_are_not_found() {
        let src = include_str!("handler.rs").replace("\r\n", "\n");
        let empty = branch(&src, "// A resume/follow-up needs message content");
        assert!(empty.contains("RejectReason::Malformed).await;\n            command_ack(ctx, cmd, false, Some(RejectReason::Malformed.as_str())).await;"));
        let history = branch(&src, "let Some(path) = resolve_run_log(&ctx.db, &run_id).await else {");
        assert!(history.contains("RejectReason::NotFound") && !history.contains("Malformed"));
    }

    #[test]
    fn host_failed_is_its_own_wire_reason() {
        assert_eq!(RejectReason::HostFailed.as_str(), "host_failed");
        for other in [RejectReason::Malformed, RejectReason::SendFailed] {
            assert_ne!(RejectReason::HostFailed.as_str(), other.as_str());
        }
    }

    // The data handler needs an AppHandle to run, so read its source: a DB or
    // shared-logic failure is the Host's, not a bad request; the ack keeps "failed".
    #[test]
    fn data_failures_refuse_as_host_failed() {
        let src = include_str!("data.rs").replace("\r\n", "\n");
        let block = branch(&src, "event = \"remote_data_action_failed\"");
        assert!(block.contains("reject(ctx, action, None, RejectReason::HostFailed).await;"));
        assert!(block.contains("command_ack(ctx, cmd, false, Some(\"failed\")).await;"));
        assert!(!block.contains("Malformed"));
    }

    // The gates need an AppHandle to run, so read their source: a refused run
    // scope or rate limit also acks its reason, so a phone turn never waits 22 s.
    #[test]
    fn gate_refusals_ack_their_reason() {
        let src = include_str!("handler.rs").replace("\r\n", "\n");
        for (marker, reason) in [
            ("if !ctx.may_touch(rid).await {", "WrongRun"),
            ("if !rl.allow(action, Instant::now()) {", "RateLimited"),
        ] {
            let block = branch(&src, marker);
            assert!(block.contains(&format!("reject(ctx, action, run_id.as_deref(), RejectReason::{reason}).await;")), "{reason}");
            assert!(block.contains(&format!("command_ack(ctx, &cmd, false, Some(RejectReason::{reason}.as_str())).await;")), "{reason}");
        }
    }
}
