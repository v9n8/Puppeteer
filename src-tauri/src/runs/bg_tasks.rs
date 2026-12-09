//! Background tasks a Claude session keeps alive after its turn (BG-01): a
//! backgrounded Bash, a Monitor, a background subagent. While one lives the
//! sidecar stays up (the CLI wakes the session when it ends, see
//! `sidecar::result_should_close_stdin`), so `runs.status` stays `running`
//! although the turn is over. This tells the two apart for the webview and the
//! conductor: which tasks are alive, and whether the last turn has ended.

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter, State};

use super::generation::RegistryGen;
use super::{RunHandles, RunRegistry};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BgTask {
    pub task_id: String,
    pub task_type: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subagent_type: Option<String>,
    /// When the app first saw the task (RFC 3339, set by `merge_started`): the
    /// CLI does not say when it started one, and the webview counts the time
    /// it has run from here, also after a reload.
    pub started_at: String,
}

/// The tasks of a `background_tasks_changed` event: its `tasks` array is the
/// whole live set (replace, never merge). `ambient` ones are left out, as the
/// drain's count leaves them out: they watch passively and never end.
pub fn blocking_tasks(tasks: &Value) -> Vec<BgTask> {
    let text = |task: &Value, key: &str| task.get(key).and_then(Value::as_str).map(str::to_string);
    tasks.as_array().map_or_else(Vec::new, |all| {
        all.iter()
            .filter(|task| task.get("ambient").and_then(Value::as_bool) != Some(true))
            .filter_map(|task| {
                Some(BgTask {
                    task_id: text(task, "task_id")?,
                    task_type: text(task, "task_type").unwrap_or_default(),
                    description: text(task, "description").unwrap_or_default(),
                    subagent_type: text(task, "subagent_type"),
                    started_at: String::new(),
                })
            })
            .collect()
    })
}

/// The next live set with each task's `started_at`: kept from `prev` for a
/// task still in it (same `task_id`), `now` for one new to it, or back after
/// it left (each event replaces the whole set, so the times live here).
pub fn merge_started(prev: &[BgTask], next: Vec<BgTask>, now: &str) -> Vec<BgTask> {
    next.into_iter()
        .map(|mut task| {
            task.started_at = prev
                .iter()
                .find(|p| p.task_id == task.task_id)
                .map_or_else(|| now.to_string(), |p| p.started_at.clone());
            task
        })
        .collect()
}

/// What `run:bg_tasks:{run_id}` and `get_background_tasks` carry.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BgSnapshot {
    pub run_id: String,
    /// The session's last turn has ended and the live session takes a new
    /// prompt at once: a follow-up starts a turn now instead of waiting.
    pub turn_done: bool,
    pub tasks: Vec<BgTask>,
    /// When that turn ended (RFC 3339, like `runs.finished_at`).
    pub turn_ended_at: Option<String>,
}

/// Over, not stopping, and its input still open: a session whose input is
/// closed is on its way out, and a follow-up must wait for its exit.
fn turn_done(busy: bool, stopping: bool, input_open: bool, turn_ended_at: Option<&str>) -> bool {
    !busy && !stopping && input_open && turn_ended_at.is_some()
}

pub fn snapshot(run_id: &str, handles: &RunHandles) -> BgSnapshot {
    let gate = &handles.turn_gate;
    BgSnapshot {
        run_id: run_id.to_string(),
        turn_done: turn_done(gate.busy, gate.stopping, handles.stdin.is_some(), gate.turn_ended_at.as_deref()),
        tasks: gate.bg_tasks.clone(),
        turn_ended_at: gate.turn_ended_at.clone(),
    }
}

/// Tell the webview when the run's snapshot changed since `last`, which the
/// drain of sidecar `generation` keeps between calls.
pub async fn publish(app: &AppHandle, registry: &RunRegistry, run_id: &str, generation: u64, last: &mut Option<BgSnapshot>) {
    let Some(snap) = registry.lock().await.own_mut(run_id, generation).and_then(|h| due(run_id, h, last)) else {
        return;
    };
    let _ = app.emit(&format!("run:bg_tasks:{run_id}"), &snap);
    *last = Some(snap);
}

/// The snapshot to send, None when the webview has it already (`last`). One
/// sent outside the drain (`codex_plan_busy`) makes `last` stale: forgotten.
fn due(run_id: &str, handles: &mut RunHandles, last: &mut Option<BgSnapshot>) -> Option<BgSnapshot> {
    if handles.turn_gate.plan_busy.take_emitted() {
        *last = None;
    }
    let snap = snapshot(run_id, handles);
    (last.as_ref() != Some(&snap)).then_some(snap)
}

/// The snapshot of a live run, for a webview that (re)loaded after the event
/// went out; None when the run is not live.
#[tauri::command]
pub async fn get_background_tasks(
    registry: State<'_, RunRegistry>,
    run_id: String,
) -> Result<Option<BgSnapshot>, String> {
    Ok(registry.lock().await.get(&run_id).map(|h| snapshot(&run_id, h)))
}

/// The line that asks the sidecar to stop one task (`Query.stopTask`).
fn stop_task_line(task_id: &str) -> String {
    format!("{}\n", serde_json::json!({ "type": "stop_task", "taskId": task_id }))
}

/// Ask the session to stop one of its background tasks. The CLI then drops it
/// from the set, and the drain ends the session through its usual path once
/// none is left (`done`, not `cancelled`: nobody stopped the session).
async fn stop_task(registry: &RunRegistry, run_id: &str, task_id: &str) -> Result<(), String> {
    let reg = registry.lock().await;
    let handles = reg.get(run_id).ok_or_else(|| "run not active".to_string())?;
    if !handles.turn_gate.bg_tasks.iter().any(|t| t.task_id == task_id) {
        return Err(format!("background task {task_id} is not running"));
    }
    let input = handles.stdin.as_ref().ok_or_else(|| "run is not accepting input".to_string())?;
    input.queue(stop_task_line(task_id))
}

#[tauri::command]
pub async fn stop_background_task(
    registry: State<'_, RunRegistry>,
    run_id: String,
    task_id: String,
) -> Result<(), String> {
    stop_task(&registry, &run_id, &task_id).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ambient_tasks_are_left_out() {
        let tasks = json!([
            { "task_id": "a", "task_type": "local_bash", "description": "grep foo" },
            { "task_id": "w", "task_type": "monitor", "description": "artifact watch", "ambient": true },
            { "task_id": "s", "task_type": "local_agent", "description": "review", "subagent_type": "general-purpose", "ambient": false },
        ]);
        let got = blocking_tasks(&tasks);
        assert_eq!(got.iter().map(|t| t.task_id.as_str()).collect::<Vec<_>>(), ["a", "s"]);
        assert_eq!(got[1].subagent_type.as_deref(), Some("general-purpose"));
        assert_eq!(got[0].subagent_type, None);
    }

    #[test]
    fn each_event_replaces_the_set() {
        let first = blocking_tasks(&json!([
            { "task_id": "a", "task_type": "local_bash", "description": "one" },
            { "task_id": "b", "task_type": "local_bash", "description": "two" },
        ]));
        assert_eq!(first.len(), 2);
        // The next event names only what is still alive.
        let second = blocking_tasks(&json!([{ "task_id": "b", "task_type": "local_bash", "description": "two" }]));
        assert_eq!(second.iter().map(|t| t.task_id.as_str()).collect::<Vec<_>>(), ["b"]);
        assert!(blocking_tasks(&json!([])).is_empty());
        assert!(blocking_tasks(&Value::Null).is_empty());
    }

    #[test]
    fn a_task_without_an_id_cannot_be_stopped_so_it_is_skipped() {
        let got = blocking_tasks(&json!([{ "task_type": "local_bash", "description": "?" }, { "task_id": "x" }]));
        assert_eq!(
            got,
            [BgTask { task_id: "x".into(), task_type: String::new(), description: String::new(), subagent_type: None, started_at: String::new() }]
        );
    }

    fn ids_and_times(tasks: &[BgTask]) -> Vec<(&str, &str)> {
        tasks.iter().map(|t| (t.task_id.as_str(), t.started_at.as_str())).collect()
    }

    #[test]
    fn a_new_task_starts_now_and_a_known_one_keeps_its_time() {
        let first = merge_started(&[], blocking_tasks(&json!([{ "task_id": "a" }])), "t1");
        assert_eq!(ids_and_times(&first), [("a", "t1")]);
        let second = merge_started(&first, blocking_tasks(&json!([{ "task_id": "a" }, { "task_id": "b" }])), "t2");
        assert_eq!(ids_and_times(&second), [("a", "t1"), ("b", "t2")]);
    }

    #[test]
    fn a_task_that_left_and_came_back_starts_again() {
        let one = merge_started(&[], blocking_tasks(&json!([{ "task_id": "a" }, { "task_id": "b" }])), "t1");
        let gone = merge_started(&one, blocking_tasks(&json!([{ "task_id": "b" }])), "t2");
        assert_eq!(ids_and_times(&gone), [("b", "t1")]);
        let back = merge_started(&gone, blocking_tasks(&json!([{ "task_id": "a" }, { "task_id": "b" }])), "t3");
        assert_eq!(ids_and_times(&back), [("a", "t3"), ("b", "t1")]);
    }

    #[test]
    fn the_turn_is_done_only_when_the_live_session_waits_for_input() {
        let at = Some("2026-11-24T10:59:33+00:00");
        assert!(turn_done(false, false, true, at));
        // A turn runs (a follow-up, or a wake-up the CLI started itself).
        assert!(!turn_done(true, false, true, at));
        // A Stop waits for the turn to end.
        assert!(!turn_done(false, true, true, at));
        // The input is closed: the session is ending, a follow-up waits for its exit.
        assert!(!turn_done(false, false, false, at));
        // No turn of this process has ended yet (a resume before its first prompt).
        assert!(!turn_done(false, false, true, None));
    }

    #[test]
    fn the_snapshot_serializes_as_the_webview_reads_it() {
        let snap = BgSnapshot {
            run_id: "r1".into(),
            turn_done: true,
            tasks: vec![BgTask {
                task_id: "a".into(),
                task_type: "local_bash".into(),
                description: "grep".into(),
                subagent_type: None,
                started_at: "2026-11-27T09:00:00+00:00".into(),
            }],
            turn_ended_at: Some("t".into()),
        };
        assert_eq!(
            serde_json::to_value(&snap).unwrap(),
            json!({ "run_id": "r1", "turn_done": true, "turn_ended_at": "t",
                    "tasks": [{ "task_id": "a", "task_type": "local_bash", "description": "grep",
                                "started_at": "2026-11-27T09:00:00+00:00" }] })
        );
    }
}

#[cfg(test)]
pub(crate) mod stop_tests {
    use super::*;
    use crate::runs::stdin_writer::SidecarInput;
    use crate::runs::TurnGate;
    use std::sync::Arc;
    use tokio::sync::Mutex;

    pub(crate) use crate::runs::stand_in::Echo;

    async fn live(tasks: &[&str]) -> (RunRegistry, Echo) {
        let bg_tasks = tasks
            .iter()
            .map(|id| BgTask {
                task_id: id.to_string(),
                task_type: "local_bash".into(),
                description: String::new(),
                subagent_type: None,
                started_at: String::new(),
            })
            .collect();
        let registry = crate::runs::new_registry();
        let out = insert_live(&registry, "r1", TurnGate { bg_tasks, ..Default::default() }).await;
        (registry, out)
    }

    /// Register a live run whose "sidecar" echoes like `cat`: what reaches it
    /// comes back on the returned stdout.
    pub(crate) async fn insert_live(registry: &RunRegistry, run_id: &str, turn_gate: TurnGate) -> Echo {
        let (mut child, stdout) = crate::runs::stand_in::spawn_echo().await;
        let input = child.stdin.take().map(|w| SidecarInput::spawn(w, Box::new(|_| {})));
        registry.lock().await.insert(
            run_id.to_string(),
            RunHandles {
                proc: None,
                pgid: None,
                child,
                stdin: input,
                session_id: Arc::new(Mutex::new(None)),
                log_buf: Arc::new(Mutex::new(crate::runs::LogBuf::new())),
                broker_run: None,
                ssh_access: None,
                claude_account_id: None,
                codex_account_id: None,
                turn_gate,
                generation: 0,
            },
        );
        stdout
    }

    #[tokio::test]
    async fn a_live_task_is_asked_to_stop_through_the_sidecar_input() {
        let (registry, mut out) = live(&["bwdxa3p57"]).await;
        stop_task(&registry, "r1", "bwdxa3p57").await.unwrap();
        let line = tokio::time::timeout(std::time::Duration::from_secs(5), out.next_line()).await.unwrap().unwrap().unwrap();
        assert_eq!(serde_json::from_str::<Value>(&line).unwrap(), serde_json::json!({ "type": "stop_task", "taskId": "bwdxa3p57" }));
    }

    #[tokio::test]
    async fn refusals_say_why() {
        let (registry, _out) = live(&["a"]).await;
        assert_eq!(stop_task(&registry, "gone", "a").await.unwrap_err(), "run not active");
        assert_eq!(stop_task(&registry, "r1", "b").await.unwrap_err(), "background task b is not running");
        registry.lock().await.get_mut("r1").unwrap().stdin.take();
        assert_eq!(stop_task(&registry, "r1", "a").await.unwrap_err(), "run is not accepting input");
    }

    // A Codex follow-up that waited for a turn and then was refused at its
    // start: no `result` comes, but the session takes a prompt again.
    #[tokio::test]
    async fn a_refused_queued_turn_frees_the_live_session() {
        let db = sqlx::sqlite::SqlitePoolOptions::new().connect("sqlite::memory:").await.unwrap();
        let registry = crate::runs::new_registry();
        let ended = Some("2026-12-01T09:00:00+00:00".to_string());
        let _out = insert_live(&registry, "r1", TurnGate { busy: true, turn_ended_at: ended, ..Default::default() }).await;
        let busy = snapshot("r1", registry.lock().await.get("r1").unwrap());
        assert!(!busy.turn_done);
        assert_eq!(crate::runs::queued_turn::start_queued_prompt(&db, &registry, "r1", 0).await, (false, 0));
        let free = snapshot("r1", registry.lock().await.get("r1").unwrap());
        assert!(free.turn_done, "the change the webview must be told of");

        // The drain tells it: the refused turn's handler publishes once no
        // queued follow-up took its place.
        let src = concat!(include_str!("sidecar.rs"), include_str!("sidecar/drain_tick.rs"), include_str!("sidecar/drain_line.rs"), include_str!("sidecar/drain_result.rs"), include_str!("sidecar/drain_tail.rs")).replace("\r\n", "\n");
        let arm = &src[src.find("(Some(_), \"_puppeteer_turn_failed\") => {").unwrap()..];
        let arm = &arm[..arm.find("\n                            }\n").unwrap()];
        let start = arm.find("start_queued_turn(").unwrap();
        assert!(arm[start..].contains("super::bg_tasks::publish(&app, &registry, &run_id, generation, &mut bg_last).await;"), "{arm}");
    }

    // An approved Codex plan sent its busy snapshot from the answer path: the
    // drain's memo may hold that very snapshot, or an older one, so its next
    // publish sends what it reads whatever the memo says.
    #[tokio::test]
    async fn a_snapshot_sent_outside_the_drain_is_sent_again() {
        let registry = crate::runs::new_registry();
        let ended = Some("2026-12-09T09:00:00+00:00".to_string());
        let _out = insert_live(&registry, "rv09-due", TurnGate { turn_ended_at: ended, ..Default::default() }).await;
        let mut reg = registry.lock().await;
        let h = reg.get_mut("rv09-due").unwrap();
        let mut last = due("rv09-due", h, &mut None);
        assert!(last.as_ref().is_some_and(|s| s.turn_done));
        assert_eq!(due("rv09-due", h, &mut last), None, "unchanged: not sent again");
        drop(reg);

        crate::runs::codex_plan_busy::approved(&registry, "rv09-due", 0, "plan-1").await;
        let mut reg = registry.lock().await;
        let h = reg.get_mut("rv09-due").unwrap();
        let mut last = Some(snapshot("rv09-due", h));
        let again = due("rv09-due", h, &mut last).expect("the memo is forgotten");
        assert!(!again.turn_done);
        last = Some(again);
        assert_eq!(due("rv09-due", h, &mut last), None, "the flag is spent");
    }
}
