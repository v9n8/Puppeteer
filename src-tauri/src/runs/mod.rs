pub mod account_snapshot;
pub mod account_switch;
#[cfg(test)]
mod agent_context_budget_tests;
pub mod auto_mode_unchecked;
pub mod auto_send;
pub mod auto_title;
pub mod bg_tasks;
pub mod bin_locations;
pub mod bookmarks;
pub mod broker;
#[cfg(test)]
mod busy_db_tests;
pub mod cancel_row;
pub mod claim;
pub mod claude_fallback;
pub mod claude_prompt;
pub(crate) mod claude_bin;
pub mod codex_bin;
pub mod codex_fallback;
pub mod codex_mode_origin;
pub mod codex_plan_approve;
pub mod codex_plan_busy;
pub mod codex_plan_mode;
pub mod codex_ran_mode;
pub mod codex_shim;
pub mod codex_turn_env;
pub mod codex_turn_state;
pub mod compact_window;
pub mod current_state;
pub mod db_retry;
pub mod deadline;
pub mod disk_space;
pub mod drain_end;
pub mod drain_watch;
pub mod edit_records;
pub mod effort_levels;
pub mod final_write;
pub mod finishing;
pub mod fork;
pub mod fork_core;
pub mod fork_mirrored;
pub mod generation;
pub mod git_bash;
pub mod host_session_env;
pub mod image_assets;
pub mod interrupted;
pub mod keep_awake;
pub mod language_prompt;
pub(crate) mod launch_cancel;
pub mod limit_detect;
pub mod limit_resume;
pub mod live_records;
pub mod liveness;
pub mod log_buf;
pub mod log_changed;
pub mod log_flusher;
pub mod log_reads;
mod log_tail;
pub mod mcp_blocked;
pub mod mirrored_guard;
pub mod model_usage;
#[cfg(test)]
mod model_usage_cut_tests;
pub mod noise_events;
pub mod old_snapshot_store;
pub mod permission;
pub mod plan_review_mark;
pub mod plan_usage_live;
pub mod plan_usage_order;
pub mod plan_usage_samples;
pub mod precompact;
pub mod pricing;
pub mod process_tree;
pub mod project_trust;
pub mod prompt_blocks;
pub mod queued_lost;
pub mod queued_turn;
pub mod quota_stop;
pub mod quotes;
pub mod resume_env;
pub mod rewind;
pub mod rewind_fork;
pub mod routing;
pub mod session_tool_watch;
pub mod session_watcher;
pub mod shell_env;
pub mod side_chat;
pub mod side_chat_prompt;
pub mod server_protection;
pub mod side_of;
pub mod sidecar;
pub mod sidecar_path;
pub mod slash_title;
#[cfg(test)]
pub(crate) mod stand_in;
pub mod slow_ops;
pub mod ssh_access;
pub mod stale_running;
pub mod standing_prompt;
pub mod start_failed;
pub mod stdin_writer;
pub mod steer_outcome;
pub mod steer_quotes;
pub mod steer_turns;
pub mod steer_unwaited;
pub mod step_marks;
pub mod subagent_env;
pub mod sync_gate;
pub mod task_output;
pub mod todo_tools;
pub mod transcript;
pub mod transcript_continuation;
pub mod turn_cut;
pub mod turn_marks;
pub mod turn_refused;
pub mod turn_sender;
pub mod turn_timing;
pub mod turns;
pub mod unattended;
pub mod unread;
pub mod usage_cost;
pub(crate) mod usage_insert;
pub mod user_hooks;
pub mod verify_on_stop;
pub mod warm_context;
pub mod warm_idle;
pub mod warm_reconfigure;

use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex, PoisonError};
use tokio::process::Child;
use tokio::sync::{oneshot, watch, Mutex};

pub struct RunHandles {
    /// Process-group id of the sidecar (its pid at spawn; it leads its own
    /// group, see `detach_process_group`). Kept separately because
    /// `child.id()` turns None once the child is reaped, while descendants (the
    /// CLI, MCP servers) may still be alive and holding its stdout open.
    pub pgid: Option<u32>,
    pub child: Child,
    /// The sidecar's input: a per-run writer task (see `stdin_writer`) that
    /// writes queued lines whole and in order. None once input is closed —
    /// dropping it (`take`) closes the pipe after already-queued lines. No lock
    /// is ever held across a write, and a timeout never closes it.
    pub stdin: Option<stdin_writer::SidecarInput>,
    /// Claude session id captured from the first `system.init` event. Held here
    /// so the drain task can update it in place; `resume_run` reads from the DB.
    #[allow(dead_code)]
    pub session_id: Arc<Mutex<Option<String>>>,
    /// Live log buffer shared with the stdout-drain task and `send_user_message`,
    /// so user follow-up messages are persisted to the log file alongside the
    /// stream from the subprocess. Holds only what is not in the file yet.
    pub log_buf: Arc<Mutex<LogBuf>>,
    /// Registration of this run in the app-wide singleton broker (Claude
    /// runs only; None for codex). The broker outlives every run; this guard only
    /// records that the run is alive — so its `Ask` modal can be routed — and, on
    /// Drop, removes that record from `BrokerRuns`. Held here so it lives exactly
    /// as long as the run: when the registry drops the `RunHandles`, the run is
    /// automatically deregistered. No socket is created or torn down per run.
    #[allow(dead_code)]
    pub broker_run: Option<BrokerRunGuard>,
    /// ssh-transparent-connect: per-run transparent-SSH resources (Claude runs
    /// whose project maps VPS servers; None otherwise — including all codex runs).
    /// Like `broker_run`, this guard's only job is lifetime: on Drop it kills the
    /// per-run ssh-agent and removes the temp config dir. Held here so the
    /// existing registry teardown cleans it up for free.
    #[allow(dead_code)]
    pub ssh_access: Option<ssh_access::SshAccessGuard>,
    /// Background-process registration of the sidecar's tree. Dropped with the
    /// handles: from then on whatever the run started that is still alive is
    /// listed as a leftover until it exits or the user stops it.
    #[allow(dead_code)]
    pub proc: Option<crate::procs::ProcGuard>,
    /// The Claude account the sidecar was spawned on (resolved id; None for
    /// the global login and for Codex). A switch to another one replaces the
    /// process (`account_switch`).
    pub claude_account_id: Option<String>,
    /// The Codex account the sidecar was spawned on (resolved id; None for
    /// the shared `~/.codex` login and for Claude). A switch to another one
    /// replaces the process (`account_switch`).
    pub codex_account_id: Option<String>,
    /// The turn in flight and the follow-ups waiting for it to end.
    pub turn_gate: TurnGate,
    /// Which spawn of the run this process is (`generation`): its drain only
    /// touches an entry of its own generation.
    pub generation: u64,
}

/// D4-15: a follow-up sent while a turn runs waits here instead of going to
/// the sidecar at once (where Claude could fold it into the running turn and
/// Codex would start a second turn over it). It is handed over when that
/// turn's `result` comes back, its Rewind turn recorded right then, so it
/// runs as a turn of its own and its `turn` matches what Rewind cuts.
#[derive(Default)]
pub struct TurnGate {
    /// A prompt went to the sidecar, or the engine began a turn of its own (a
    /// Claude wake-up), and no `result` has ended it yet.
    pub busy: bool,
    pub queued: std::collections::VecDeque<QueuedPrompt>,
    /// When the prompt of the turn in flight reached the sidecar's input; the
    /// drain takes it at the turn's `result` for its `turn_timing` (AC-09).
    pub prompt_at: Option<std::time::Instant>,
    /// A Stop asked the engine to interrupt the turn and waits for it to end
    /// (`commands::runs::graceful_stop`): nothing more starts in this session,
    /// and the run ends `cancelled`.
    pub stopping: bool,
    /// Wakes that Stop when the turn's `result` arrives.
    pub stop_ack: Option<oneshot::Sender<()>>,
    /// The background tasks the session keeps alive (`bg_tasks`), from the
    /// latest `background_tasks_changed`.
    pub bg_tasks: Vec<bg_tasks::BgTask>,
    /// When a turn of this process last ended (RFC 3339); whether the session
    /// waits for input now is `bg_tasks::snapshot`'s call.
    pub turn_ended_at: Option<String>,
    /// Steers handed to the sidecar whose sender waits for the engine's verdict
    /// (`steer_outcome`).
    pub steer_waiters: steer_outcome::SteerWaiters,
    /// Steers no one waits for any more: timed out, or the unattended wrap-up (`steer_unwaited`).
    pub steer_unwaited: steer_unwaited::SteerUnwaited,
    /// Quotes of steers held until their verdict, and the steers logged as taken (`steer_quotes`).
    pub steer_quotes: steer_quotes::SteerQuotes,
    /// Claude steers taken and not yet run, and the `result` held open for
    /// one (`steer_turns`).
    pub steer_turns: steer_turns::SteerTurns,
    /// The busy an approved Codex plan holds until its implementing turn
    /// shows itself (`codex_plan_busy`).
    pub plan_busy: codex_plan_busy::PlanBusy,
}

impl TurnGate {
    /// A turn ended. True when a Stop is waiting for it, which is told so; the
    /// drain then closes the session instead of starting a queued follow-up.
    pub fn stop_turn_ended(&mut self) -> bool {
        if let Some(ack) = self.stop_ack.take() {
            let _ = ack.send(());
        }
        self.stopping
    }
}

pub struct QueuedPrompt {
    pub text: String,
    pub images: Vec<crate::commands::runs::ImageAttachment>,
    /// The prompt's structured quotes (`runs::quotes`), named on its log record.
    pub quote_set: Option<String>,
    /// Who sent it (none: the app), marked as the Conductor origin when it starts (`turn_sender`).
    pub sender: Option<turn_sender::Sender>,
}

pub type RunRegistry = Arc<Mutex<HashMap<String, RunHandles>>>;

pub fn new_registry() -> RunRegistry {
    Arc::new(Mutex::new(HashMap::new()))
}

/// Per-run context the singleton broker needs to serve a request for that run:
/// the working directory (surfaced as the `Ask` modal's `cwd`) and the run's
/// project (MCP credentials are only served for it); never holds a token. `Clone` so the resolver can copy it out under a short
/// lock without holding the map locked across the await.
#[derive(Clone, Default)]
pub struct BrokerRunCtx {
    pub cwd: Option<String>,
    pub project_id: Option<String>,
    /// The mode this run is in: the spawn's, then each mode a live Codex
    /// session reports switching to ([`set_broker_mode`]); a mode other than
    /// Bypass is set as soon as a prompt line asks for it. `bypassPermissions`
    /// lets an `Ask` through without the modal (a `Deny` still denies).
    pub permission_mode: String,
    /// SHA-256 of the run's git proxy credential (`broker::proxy::creds`); the
    /// credential itself is only in the run's env, and dies with this entry.
    pub proxy_digest: Option<[u8; 32]>,
    /// SHA-256 of the run's broker secret (`broker::run_secret`), which every
    /// socket / pipe request naming this run must carry; the secret itself is
    /// only in the run's env, and dies with this entry.
    pub run_secret_digest: Option<[u8; 32]>,
    /// The run's own folders (its cwd, then the extra folders it was given):
    /// a broker exec may write output files only under these.
    pub roots: Vec<std::path::PathBuf>,
    /// Closed when the run's [`BrokerRunGuard`] drops, so an `Ask` still waiting
    /// for the user is denied at the run's end. Set by `register` (any value
    /// passed in is replaced); None only for a context put in the map without a
    /// guard (tests).
    pub ended: Option<watch::Receiver<()>>,
}

impl BrokerRunCtx {
    /// Whether this entry is the one the registration owning `ended` put in the
    /// map: a resume registers the same run id again, and the older guard or
    /// approver must not act on the newer entry.
    pub(crate) fn registered_by(&self, ended: &watch::Receiver<()>) -> bool {
        self.ended.as_ref().is_some_and(|own| own.same_channel(ended))
    }
}

/// Live runs known to the singleton broker, keyed by `run_id`. Presence in this
/// map == "this run is alive, its `Ask` modal can be shown". Absence == the run
/// ended → the broker fail-closed denies every request naming it. A plain `std::sync::Mutex` (not tokio) so
/// `BrokerRunGuard::drop` can deregister synchronously from any context.
pub type BrokerRuns = Arc<StdMutex<HashMap<String, BrokerRunCtx>>>;

pub fn new_broker_runs() -> BrokerRuns {
    Arc::new(StdMutex::new(HashMap::new()))
}

/// RAII registration of one run in `BrokerRuns`. Constructing it inserts the
/// run's context; dropping it removes the run. Stored in `RunHandles` so the
/// existing registry teardown (cancel_run / drain end) deregisters the run for
/// free — no extra cleanup call sites.
pub struct BrokerRunGuard {
    runs: BrokerRuns,
    run_id: String,
    /// The end signal this guard put in its entry: tells its own entry apart
    /// from a newer registration of the same run id.
    registration: watch::Receiver<()>,
    /// Dropped after `drop` ran (fields drop last), so the run's waiting `Ask`s
    /// wake only once it is gone from `BrokerRuns`.
    _ended: watch::Sender<()>,
}

impl BrokerRunGuard {
    /// Register `run_id` (with its context) as alive and return the guard.
    pub fn register(runs: BrokerRuns, run_id: String, mut ctx: BrokerRunCtx) -> Self {
        let (ended_tx, ended_rx) = watch::channel(());
        ctx.ended = Some(ended_rx.clone());
        if let Ok(mut map) = runs.lock() {
            map.insert(run_id.clone(), ctx);
            // A new registration (a resume of the run) asks again: the older
            // one's guard no longer owns the entry, so it will not forget what
            // was allowed for it.
            broker::approver::run_memory::forget(&run_id);
        }
        Self { runs, run_id, registration: ended_rx, _ended: ended_tx }
    }
}

/// The live run `run_id` is now in `mode`. Codex asks no approval for the
/// `puppeteer_github` server, so the broker's `Ask` is the only prompt a `gh`
/// write gets: a session started in Bypass and switched to another mode must
/// ask again. A run the broker does not know (ended) stays unknown.
pub fn set_broker_mode(runs: &BrokerRuns, run_id: &str, mode: &str) {
    if let Ok(mut map) = runs.lock() {
        if let Some(ctx) = map.get_mut(run_id) {
            ctx.permission_mode = mode.to_string();
        }
    }
}

impl Drop for BrokerRunGuard {
    fn drop(&mut self) {
        // A panic elsewhere must not keep the run registered.
        let mut map = self.runs.lock().unwrap_or_else(PoisonError::into_inner);
        // A newer registration of this run id (a resume) owns the entry now:
        // its context, its remembered answers and its tool children stay.
        if !map.get(&self.run_id).is_some_and(|ctx| ctx.registered_by(&self.registration)) {
            return;
        }
        map.remove(&self.run_id);
        // "Allow for this run" ends with the run, under the map lock, so an
        // approver that checks the run is still its own before it remembers
        // cannot write after this.
        broker::approver::run_memory::forget(&self.run_id);
        // So do the tool children the broker spawned for it.
        broker::exec::children::kill_all(&self.run_id);
    }
}

/// Pending broker `Ask` approvals, keyed by a fresh `request_id`. A `ModalApprover`
/// registers a oneshot sender here before emitting the permission event; the
/// unchanged `respond_permission` command resolves it when the user answers.
///
/// One global map is enough because keys are UUIDs (globally unique across runs).
/// An entry does not outlive its run: the run's end (its `BrokerRunGuard` drops)
/// wakes every `Ask` still waiting, which denies and removes its entry on the way
/// out (`PendingPromptGuard`). The map never holds a token.
pub type BrokerApprovals = Arc<Mutex<HashMap<String, oneshot::Sender<BrokerAnswer>>>>;

pub use broker::approver::run_memory::BrokerAnswer;
pub use log_buf::LogBuf;

pub fn new_broker_approvals() -> BrokerApprovals {
    Arc::new(Mutex::new(HashMap::new()))
}
