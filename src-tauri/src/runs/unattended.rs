//! AC-23: limits on a turn nobody is watching: the one a schedule fired
//! (`schedules::runner`) or Remote Control started (`remote::handler`). The
//! quota stop (`quota_stop`) caps a whole plan; these cap one turn, so a loop
//! (fix the test, still red, fix again…) cannot burn the quota all night.
//!
//! - Model calls: the sidecar gets [`MAX_TURNS_ENV`]. Claude hands it to the
//!   SDK as `maxTurns`; Codex counts the turn's model requests and interrupts
//!   it. Either reports `_puppeteer_limit_reached` when the limit stopped it.
//! - Time: the drain keeps the turn's clock and kills the sidecar when it runs
//!   out (no graceful Stop yet: AC-13). At [`WRAP_UP_AT_PERCENT`] of it the turn
//!   in flight is steered once to wrap up ([`send_wrap_up`]), so the kill finds
//!   a summary of what was done and what is left rather than half a change.
//!
//! Either way the run ends `failed`, with `end_reason` [`TIME_END_REASON`] /
//! [`TURNS_END_REASON`] (the schedule's last-run chip names the limit), the
//! reason in its log and on its `run:done` (the native notification), and
//! nothing resumes it: a resumed turn would get the whole limit again. Dollar
//! budgets are left out: on a subscription the cost is only an estimate,
//! turns and minutes are not.
//!
//! The phone Controller cannot set either, so it cannot lift the limits of
//! the runs it starts.

use crate::commands::settings::get_setting as setting;
use crate::db::Db;
use crate::runs::generation::RegistryGen;
use crate::runs::RunRegistry;
use std::time::Duration;
use tokio::process::Command;
use tokio::time::Instant;

/// Model calls one unattended turn may make; "0" = no limit.
pub const MAX_TURNS_SETTING: &str = "unattended_max_turns";
/// Minutes one unattended turn may run; "0" = no limit.
pub const MAX_MINUTES_SETTING: &str = "unattended_max_minutes";
pub const DEFAULT_MAX_TURNS: u32 = 200;
pub const DEFAULT_MAX_MINUTES: u32 = 60;
/// How both sidecars receive the model-call limit.
pub const MAX_TURNS_ENV: &str = "PUPPETEER_MAX_TURNS";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_turns: u32,
    pub max_minutes: u32,
}

/// A setting's value: unset, blank or not a whole number → `default`.
fn parse(value: Option<&str>, default: u32) -> u32 {
    value
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

pub async fn load(db: &Db) -> Limits {
    Limits {
        max_turns: parse(setting(db, MAX_TURNS_SETTING).await.as_deref(), DEFAULT_MAX_TURNS),
        max_minutes: parse(setting(db, MAX_MINUTES_SETTING).await.as_deref(), DEFAULT_MAX_MINUTES),
    }
}

/// The limits of a turn being started: none for one somebody watches.
pub async fn for_run(db: &Db, unattended: bool) -> Option<Limits> {
    if unattended {
        Some(load(db).await)
    } else {
        None
    }
}

impl Limits {
    /// Hand the sidecar the model-call limit (nothing when it is off).
    pub fn apply_env(&self, cmd: &mut Command) {
        if self.max_turns > 0 {
            cmd.env(MAX_TURNS_ENV, self.max_turns.to_string());
        }
    }

    /// The minutes the drain's clock gives the turn (None when it is off).
    pub fn time_limit(&self) -> Option<u32> {
        (self.max_minutes > 0).then_some(self.max_minutes)
    }
}

/// Share of an unattended turn's time after which it is asked to wrap up.
pub const WRAP_UP_AT_PERCENT: u64 = 80;
/// The steer [`send_wrap_up`] hands the turn.
pub const WRAP_UP_TEXT: &str =
    "Time is almost up: stop starting new work, finish what is in progress and summarise what you did and what is left.";

/// When a turn started at `start` with `minutes` to run is asked to wrap up;
/// None without a clock.
pub fn wrap_up_instant(start: Instant, minutes: Option<u32>) -> Option<Instant> {
    minutes.map(|m| start + Duration::from_secs(u64::from(m) * 60 * WRAP_UP_AT_PERCENT / 100))
}

/// The drain's marks for a turn spawned now with `minutes` to run:
/// (wrap up, out of time). Both None without a clock.
pub fn clock(minutes: Option<u32>) -> (Option<Instant>, Option<Instant>) {
    let start = Instant::now();
    (wrap_up_instant(start, minutes), minutes.map(|m| start + Duration::from_secs(u64::from(m) * 60)))
}

/// Steer the turn in flight to wrap up, the way a user's steer goes (the drain
/// logs it on the engine's `_puppeteer_steered`). Never waits for the write; in
/// flight until its verdict (`steer_unwaited`), so a closing `result` waits for it.
/// Nothing is sent to an idle session (a steer there would start a turn) or to
/// one a Stop is ending, nor to another generation's. True when the steer was queued.
pub async fn send_wrap_up(registry: &RunRegistry, run_id: &str, generation: u64) -> bool {
    let mut reg = registry.lock().await;
    let Some(handle) = reg.own_mut(run_id, generation).filter(|h| h.turn_gate.busy && !h.turn_gate.stopping) else {
        return false;
    };
    let Some(input) = handle.stdin.as_ref() else { return false };
    let id = uuid::Uuid::new_v4().to_string();
    let line = serde_json::json!({ "type": "steer", "id": id, "text": WRAP_UP_TEXT, "images": [] });
    let queued = input.queue(format!("{line}\n")).is_ok();
    if queued {
        handle.turn_gate.steer_unwaited.wrap_up_sent(id);
        tracing::info!(event = "unattended_wrap_up_sent", run_id = %run_id);
    }
    queued
}

/// The log line (and notification body) of a turn the model-call limit stopped.
pub fn turns_reason(limit: u64) -> String {
    format!(
        "Stopped: an unattended turn may make at most {limit} model calls (Settings › AI › Sessions). It was not resumed."
    )
}

/// The log line (and notification body) of a turn the clock stopped.
pub fn time_reason(minutes: u32) -> String {
    format!(
        "Stopped: an unattended turn may run at most {minutes} minutes (Settings › AI › Sessions). It was not resumed."
    )
}

/// `runs.end_reason` of a run the clock stopped.
pub const TIME_END_REASON: &str = "unattended_time";
/// `runs.end_reason` of a run the model-call limit stopped.
pub const TURNS_END_REASON: &str = "unattended_turns";

/// Why a limit stopped the turn: the log line and the run's `end_reason`,
/// carried together until the drain's final write. A later turn that succeeds
/// drops it, so a run that ends `done` gets no stale reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LimitStop {
    pub text: String,
    pub end_reason: &'static str,
}

impl LimitStop {
    pub fn time(minutes: u32) -> Self {
        Self { text: time_reason(minutes), end_reason: TIME_END_REASON }
    }

    pub fn turns(limit: u64) -> Self {
        Self { text: turns_reason(limit), end_reason: TURNS_END_REASON }
    }
}

/// The turn's time ran out: kill its sidecar's process group, so the drain
/// sees the process go and ends the run. False when the run is not live here
/// in that `generation`.
pub async fn stop_sidecar(registry: &RunRegistry, run_id: &str, generation: u64) -> bool {
    let pgid = registry.lock().await.own(run_id, generation).and_then(|h| h.pgid);
    pgid.is_some_and(crate::runs::sidecar::kill_process_group)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn db() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        db
    }

    fn env_of(cmd: &Command) -> Option<String> {
        cmd.as_std()
            .get_envs()
            .find(|(k, _)| *k == MAX_TURNS_ENV)
            .and_then(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
    }

    #[tokio::test]
    async fn defaults_apply_until_set_and_zero_turns_a_limit_off() {
        let db = db().await;
        assert_eq!(load(&db).await, Limits { max_turns: 200, max_minutes: 60 });
        crate::commands::settings::set_setting(&db, MAX_TURNS_SETTING, " 50 ").await.unwrap();
        crate::commands::settings::set_setting(&db, MAX_MINUTES_SETTING, "0").await.unwrap();
        let limits = load(&db).await;
        assert_eq!(limits, Limits { max_turns: 50, max_minutes: 0 });
        assert_eq!(limits.time_limit(), None);
        // Blank or not a whole number: the default again.
        crate::commands::settings::set_setting(&db, MAX_TURNS_SETTING, "").await.unwrap();
        crate::commands::settings::set_setting(&db, MAX_MINUTES_SETTING, "-5").await.unwrap();
        assert_eq!(load(&db).await, Limits { max_turns: 200, max_minutes: 60 });
    }

    #[tokio::test]
    async fn only_an_unattended_turn_gets_limits() {
        let db = db().await;
        assert_eq!(for_run(&db, false).await, None);
        let limits = for_run(&db, true).await.unwrap();
        assert_eq!(limits.time_limit(), Some(60));

        let mut cmd = Command::new("true");
        limits.apply_env(&mut cmd);
        assert_eq!(env_of(&cmd).as_deref(), Some("200"));
        // Model calls not limited: no env, the SDK default applies.
        let mut cmd = Command::new("true");
        Limits { max_turns: 0, max_minutes: 60 }.apply_env(&mut cmd);
        assert_eq!(env_of(&cmd), None);
    }

    #[test]
    fn reasons_name_the_limit() {
        assert!(turns_reason(200).starts_with("Stopped: an unattended turn may make at most 200 model calls"));
        assert!(time_reason(60).starts_with("Stopped: an unattended turn may run at most 60 minutes"));
        for reason in [turns_reason(1), time_reason(1)] {
            assert!(reason.contains("Settings › AI › Sessions") && reason.ends_with("It was not resumed."), "{reason}");
        }
    }

    #[test]
    fn limit_stops_carry_their_end_reason() {
        assert_eq!(LimitStop::time(60), LimitStop { text: time_reason(60), end_reason: "unattended_time" });
        assert_eq!(LimitStop::turns(200), LimitStop { text: turns_reason(200), end_reason: "unattended_turns" });
    }

    #[test]
    fn wrap_up_comes_at_80_percent_of_the_clock_only() {
        let start = Instant::now();
        assert_eq!(wrap_up_instant(start, Some(60)), Some(start + Duration::from_secs(48 * 60)));
        assert_eq!(wrap_up_instant(start, Some(1)), Some(start + Duration::from_secs(48)));
        assert_eq!(wrap_up_instant(start, None), None);
        assert_eq!(clock(None), (None, None));
        let (wrap_up, out_of_time) = clock(Some(10));
        assert_eq!(out_of_time.unwrap() - wrap_up.unwrap(), Duration::from_secs(2 * 60));
    }

    // The drain arms the wrap-up next to the out-of-time kill, in the same
    // `select!`, and ahead of it (`sidecar.rs`).
    #[test]
    fn the_drain_steers_a_wrap_up_before_its_out_of_time_arm() {
        let src = include_str!("sidecar.rs");
        assert!(src.contains("let (mut wrap_up_at, mut time_limit_at) = super::unattended::clock(time_limit);"));
        let wrap_up = src.find("_ = super::deadline::sleep_until(wrap_up_at) => {").expect("wrap-up arm");
        let out_of_time = src.find("_ = super::deadline::sleep_until(time_limit_at) => {").expect("out-of-time arm");
        assert!(wrap_up < out_of_time, "wrap-up arm comes first");
        let between = &src[wrap_up..out_of_time];
        assert!(!between.contains("tokio::select!") && !between.contains("loop {"), "same select!");
        assert!(between.contains("wrap_up_at = None;"), "sent once");
        assert!(between.contains("super::unattended::send_wrap_up(&registry, &run_id, generation).await;"));
        let select = src[..wrap_up].rfind("tokio::select! {").unwrap();
        assert!(src[select..wrap_up].contains("_ = flush_tick.tick() =>"), "inside the drain's select!");
    }

    // The stand-in sidecar is `true`, which Windows does not ship.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_wrap_up_steers_only_a_busy_turn() {
        use crate::runs::stdin_writer::SidecarInput;
        use crate::runs::{RunHandles, TurnGate};
        use std::sync::Arc;
        use tokio::io::AsyncBufReadExt;
        use tokio::sync::Mutex as TokioMutex;

        let registry = crate::runs::new_registry();
        let (writer, reader) = tokio::io::duplex(4096);
        let input = SidecarInput::spawn(writer, Box::new(|_| {}));
        let child = Command::new("true").kill_on_drop(true).spawn().unwrap();
        registry.lock().await.insert(
            "r".to_string(),
            RunHandles {
                proc: None,
                pgid: None,
                child,
                stdin: Some(input),
                session_id: Arc::new(TokioMutex::new(None)),
                log_buf: Arc::new(TokioMutex::new(crate::runs::LogBuf::new())),
                broker_run: None,
                ssh_access: None,
                claude_account_id: None,
                codex_account_id: None,
                turn_gate: TurnGate::default(),
                generation: 0,
            },
        );

        // Idle (the turn ended before 80 %): a steer would start a turn.
        assert!(!send_wrap_up(&registry, "r", 0).await);
        assert!(!send_wrap_up(&registry, "other", 0).await);
        registry.lock().await.get_mut("r").unwrap().turn_gate.stopping = true;
        registry.lock().await.get_mut("r").unwrap().turn_gate.busy = true;
        assert!(!send_wrap_up(&registry, "r", 0).await, "a Stop is ending the turn");
        registry.lock().await.get_mut("r").unwrap().turn_gate.stopping = false;
        assert!(!send_wrap_up(&registry, "r", 1).await, "another generation's turn");
        assert!(send_wrap_up(&registry, "r", 0).await);

        let mut lines = tokio::io::BufReader::new(reader).lines();
        let line = tokio::time::timeout(Duration::from_secs(5), lines.next_line()).await.unwrap().unwrap().unwrap();
        let mut v: serde_json::Value = serde_json::from_str(&line).unwrap();
        // Named, so its verdict ends its time in flight (`steer_unwaited`).
        let id = v.as_object_mut().unwrap().remove("id").unwrap();
        assert!(uuid::Uuid::parse_str(id.as_str().unwrap()).is_ok());
        assert_eq!(v, serde_json::json!({ "type": "steer", "text": WRAP_UP_TEXT, "images": [] }));
        assert!(registry.lock().await.get("r").unwrap().turn_gate.steer_unwaited.wrap_up_in_flight());
        // Only the one line was written.
        registry.lock().await.clear();
        assert_eq!(lines.next_line().await.unwrap(), None);
    }

    // The stand-in sidecar is `sleep`, which Windows does not ship.
    #[cfg(unix)]
    #[tokio::test]
    async fn out_of_time_kills_the_live_sidecar_only() {
        use crate::runs::{RunHandles, TurnGate};
        use std::sync::Arc;
        use tokio::sync::Mutex as TokioMutex;

        let registry = crate::runs::new_registry();
        let mut cmd = Command::new("sleep");
        cmd.arg("30");
        crate::runs::sidecar::detach_process_group(&mut cmd);
        let child = cmd.spawn().unwrap();
        registry.lock().await.insert(
            "r".to_string(),
            RunHandles {
                proc: None,
                pgid: child.id(),
                child,
                stdin: None,
                session_id: Arc::new(TokioMutex::new(None)),
                log_buf: Arc::new(TokioMutex::new(crate::runs::LogBuf::new())),
                broker_run: None,
                ssh_access: None,
                claude_account_id: None,
                codex_account_id: None,
                turn_gate: TurnGate::default(),
                generation: 0,
            },
        );

        assert!(!stop_sidecar(&registry, "other", 0).await);
        // Another generation's process is left running and registered.
        assert!(!stop_sidecar(&registry, "r", 1).await);
        assert!(registry.lock().await.get_mut("r").unwrap().child.try_wait().unwrap().is_none());
        assert!(stop_sidecar(&registry, "r", 0).await);
        let status = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            registry.lock().await.get_mut("r").unwrap().child.wait().await.unwrap()
        })
        .await
        .expect("the sidecar was killed");
        assert!(!status.success());
        // Left registered: the drain, not this, ends the run (`failed`, not `cancelled`).
        assert!(registry.lock().await.contains_key("r"));
    }
}
