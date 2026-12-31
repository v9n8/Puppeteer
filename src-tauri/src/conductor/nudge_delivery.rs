//! When an auto-resume nudge counts as delivered (CO-11).
//!
//! Writing the nudge into the conductor's stdin is not enough: a sidecar can
//! take it and go down before its turn starts (seen with a full disk, the
//! resumed CLI ran its `SessionStart` hook and exited). So the "already
//! reported" mark moves only once the turn the nudge opened shows activity;
//! until then the nudge waits here. That turn is told by the prompt written
//! last (CO-15): `TurnGate` lets one prompt into the engine at a time, so a
//! user's message sent just before the nudge, or the nudge queued behind
//! one, cannot pass for it. A sidecar that exits first gets the same workers
//! sent once more; a second loss is reported to the user, never retried again.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};

use super::turn_key::{self, TurnKey};
use super::worker_results::WorkerResult;
use crate::commands::account_delete_impact::engine_name;
use crate::runs::account_switch::Engine;

/// A nudge sent whose turn has not started yet.
#[derive(Default)]
struct Unstarted {
    /// The newest `finished_at` it names: the mark once its turn starts.
    mark: String,
    /// Its sidecar exited before the turn started and the nudge is being sent
    /// again: the last try.
    resending: bool,
    /// That resend reached `sending`. A wake can return before it (skipped by
    /// CO-10, server down…); the nudge is then dropped, or the next lost nudge
    /// would be taken for a lost resend (`resend_done`).
    resent: bool,
    /// The workers it names (id, `finished_at`, unfinished): read only once
    /// its turn starts (CO-14), or a lost nudge would let an idle worker's
    /// exit, the same turn, pass as already read.
    named: Vec<(String, String, bool)>,
    /// The latest prompt written to the conductor's engine is this nudge: the
    /// next turn to begin is the nudge's.
    written: bool,
    /// Its cards, while it waits in `TurnGate` behind a running turn.
    held: Option<Held>,
}

/// Cards of a nudge queued behind a running turn. Drawn when it would go in,
/// they would stand alone in the middle of that turn, and the nudge, logged
/// only once it starts, would show as raw text. So they go into the log when
/// the nudge is written, right before its line (`attachNudge` pairs that order).
struct Held {
    log_buf: Arc<tokio::sync::Mutex<crate::runs::LogBuf>>,
    record: String,
    cards: Vec<WorkerResult>,
}

/// What a nudge whose turn started has reported.
#[derive(Debug, PartialEq)]
pub struct Delivered {
    pub mark: String,
    pub named: Vec<(String, String, bool)>,
}

static UNSTARTED: LazyLock<Mutex<HashMap<String, Unstarted>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn with<R>(f: impl FnOnce(&mut HashMap<String, Unstarted>) -> R) -> R {
    f(&mut UNSTARTED.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Per (conductor, worker): the turn whose card is in that conductor's log
/// (CO-26). Kept past the nudge that drew it: an idle worker's exit with no
/// turn since is the same turn, and gets no second card; nor does a
/// worker a lost nudge already drew, when the resend names it again.
static CARDED: LazyLock<Mutex<HashMap<(String, String), TurnKey>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// A nudge naming `results` is about to be sent. Returns those that still
/// need their cards: all of them, less the turns whose card is drawn already.
pub fn sending(conductor_run_id: &str, results: &[WorkerResult]) -> Vec<WorkerResult> {
    with(|m| {
        let entry = m.entry(conductor_run_id.to_string()).or_default();
        entry.named = results.iter().map(|r| (r.id.clone(), r.finished_at.clone(), r.status == super::nudge_reports::UNFINISHED)).collect();
        entry.written = false;
        entry.resent = entry.resending;
        if let Some(last) = results.last() {
            entry.mark = last.finished_at.clone();
        }
    });
    uncarded(conductor_run_id, results)
}

/// Those of `results` whose turn has no card in the conductor's log yet.
pub fn uncarded(conductor_run_id: &str, results: &[WorkerResult]) -> Vec<WorkerResult> {
    let carded = CARDED.lock().unwrap_or_else(|e| e.into_inner());
    results
        .iter()
        .filter(|r| carded.get(&(conductor_run_id.to_string(), r.id.clone())) != Some(&turn_key::of(&r.id, &r.finished_at)))
        .cloned()
        .collect()
}

/// The cards of `results` were written into the conductor's log.
pub fn carded(conductor_run_id: &str, results: &[WorkerResult]) {
    let mut carded = CARDED.lock().unwrap_or_else(|e| e.into_inner());
    for r in results {
        carded.insert((conductor_run_id.to_string(), r.id.clone()), turn_key::of(&r.id, &r.finished_at));
    }
}

/// A deleted run, conductor or worker, has no card to keep apart.
pub fn forget_cards(run_id: &str) {
    CARDED.lock().unwrap_or_else(|e| e.into_inner()).retain(|(conductor, worker), _| conductor != run_id && worker != run_id);
}

/// A prompt went into `run_id`'s engine (`send_prompt`, or `QueuedStarts`):
/// a worker's turn begins, and a conductor with a nudge waiting learns
/// whether it is the nudge.
pub fn prompt_written(run_id: &str, text: &str) {
    turn_key::prompted(run_id);
    with(|m| {
        if let Some(entry) = m.get_mut(run_id) {
            entry.written = text.starts_with(super::worker_results::NUDGE_OPENING);
            if entry.written {
                draw_held(run_id, entry);
            }
        }
    })
}

/// The queued nudge's cards, for `prompt_written` once it is written.
pub fn hold(conductor_run_id: &str, log_buf: Arc<tokio::sync::Mutex<crate::runs::LogBuf>>, record: String, results: &[WorkerResult]) {
    with(|m| {
        let Some(entry) = m.get_mut(conductor_run_id) else { return };
        entry.held = Some(Held { log_buf, record, cards: results.to_vec() });
        // Its turn came before this ran: drawn late, but drawn.
        if entry.written {
            draw_held(conductor_run_id, entry);
        }
    })
}

fn draw_held(conductor_run_id: &str, entry: &mut Unstarted) {
    let Some(held) = entry.held.take() else { return };
    // `send_prompt` logs the nudge's line right after this. The drain that
    // starts the queued nudge is the one that would hold the buffer, so it is
    // free here; if not, the cards go in as soon as it is.
    super::card_log::noted(conductor_run_id, held.record.clone());
    match held.log_buf.try_lock() {
        Ok(mut buf) => buf.push_str(&held.record),
        Err(_) => {
            if let Ok(rt) = tokio::runtime::Handle::try_current() {
                let (log_buf, record) = (held.log_buf.clone(), held.record.clone());
                rt.spawn(async move { log_buf.lock().await.push_str(&record) });
            }
        }
    }
    carded(conductor_run_id, &held.cards);
}

/// Whether the turn beginning now is a waiting nudge's.
pub fn is_written(conductor_run_id: &str) -> bool {
    with(|m| m.get(conductor_run_id).is_some_and(|u| u.written))
}

/// The nudge's turn started: the nudge was delivered. Returns what it
/// reported, or `None` when no nudge's turn began.
pub fn started(conductor_run_id: &str) -> Option<Delivered> {
    with(|m| {
        if !m.get(conductor_run_id).is_some_and(|u| u.written) {
            return None;
        }
        m.remove(conductor_run_id).map(|u| Delivered { mark: u.mark, named: u.named })
    })
}

#[derive(Debug, PartialEq)]
pub enum Lost {
    /// No nudge was waiting.
    No,
    /// The nudge never started a turn: send it once more.
    Resend,
    /// The resend did not start one either: stop and tell the user.
    GaveUp,
}

/// The conductor's sidecar exited. A nudge still waiting here never started
/// its turn.
pub fn exited(conductor_run_id: &str) -> Lost {
    with(|m| match m.get_mut(conductor_run_id) {
        None => Lost::No,
        Some(entry) if !entry.resending => {
            entry.resending = true;
            // The prompt went down with that process, and the queued one with
            // its cards: the resend draws them.
            entry.written = false;
            entry.held = None;
            Lost::Resend
        }
        Some(_) => {
            m.remove(conductor_run_id);
            Lost::GaveUp
        }
    })
}

/// The wake that followed a `Lost::Resend` returned. A resend it never sent
/// is forgotten: the mark stays, so the next wake names the same workers.
pub fn resend_done(conductor_run_id: &str) {
    with(|m| {
        if m.get(conductor_run_id).is_some_and(|u| u.resending && !u.resent) {
            m.remove(conductor_run_id);
        }
    })
}

/// Forget the nudge waiting for `conductor_run_id`, without a resend or a
/// word: the conductor was stopped (Stop / Cancel, or a quota stop) before the
/// nudge's turn began, and a stopped conductor stays stopped; or its session
/// was dropped. The mark stays, so a next wake names the same workers.
pub fn forget(conductor_run_id: &str) {
    with(|m| m.remove(conductor_run_id));
}

/// Live runs a Stop / Cancel was asked for (`turn_cut::on_cancel`: the
/// user's, Remote Control's, a quota stop, the Conductor's on a worker), until
/// their exit is settled. Known from the ask, not the row: a message sent right
/// after the Stop can resume the run, its row `running` again, before the exit
/// is settled.
static STOP_ASKED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

/// A Stop was asked for `run_id` while it was live. The caller holds the
/// registry lock, so the exit this note is for has not been sent yet.
pub fn stop_asked(run_id: &str) {
    STOP_ASKED.lock().unwrap_or_else(|e| e.into_inner()).insert(run_id.to_string());
}

/// Whether a Stop was asked for `run_id` and its exit is not settled yet.
pub fn is_stop_asked(run_id: &str) -> bool {
    STOP_ASKED.lock().unwrap_or_else(|e| e.into_inner()).contains(run_id)
}

/// Whether a Stop ended this exit of `run_id`; each note is read once.
pub fn take_stop_asked(run_id: &str) -> bool {
    STOP_ASKED.lock().unwrap_or_else(|e| e.into_inner()).remove(run_id)
}

/// The wake failed before its turn could start (resume or send refused).
/// Forgets the nudge, as a failed first send always did: the mark stays and
/// the next wake names the same workers. Returns true when it was the resend,
/// which the caller reports instead of trying again.
pub fn failed(conductor_run_id: &str) -> bool {
    with(|m| m.remove(conductor_run_id)).is_some_and(|u| u.resending)
}

/// Tell the user a nudge was lost twice: the conductor does not know these
/// workers finished. Logged like the other wake failures, and shown as an OS
/// notification, since the conductor's sidecar is gone and has no live log to
/// write into.
pub async fn report_lost(app: &tauri::AppHandle, conductor_run_id: &str, why: &str) {
    tracing::warn!(event = "conductor_nudge_lost", run_id = %conductor_run_id, reason = %why);
    let lang = crate::runs::language_prompt::app_language(&super::wake::db_from(app)).await;
    let (title, body) = lost_notice(lang, conductor_run_id);
    use tauri_plugin_notification::NotificationExt;
    if let Err(error) = app.notification().builder().title(title).body(body).show() {
        tracing::warn!(event = "conductor_nudge_lost_notify_failed", run_id = %conductor_run_id, %error);
    }
}

/// Title and body of the "nudge lost twice" notification in `lang`.
fn lost_notice(lang: &str, conductor_run_id: &str) -> (String, String) {
    let id: String = conductor_run_id.chars().take(8).collect();
    if lang == "vi" {
        (
            "Conductor bỏ lỡ cập nhật của Worker".into(),
            format!(
                "Conductor {id} chưa được báo là một Worker đã xong: tự tiếp tục (auto-resume) lỗi hai lần. Mở Conductor và nhờ nó đọc lại các Worker."
            ),
        )
    } else {
        (
            "Conductor missed a worker update".into(),
            format!(
                "Conductor {id} was not told that a worker finished: its auto-resume failed twice. Open it and ask it to read its workers."
            ),
        )
    }
}

/// Tell the user a wake was refused by the session checks (its model left
/// the account's list, or no model is left): a retry cannot help, so this is
/// shown at once rather than after a second lost nudge.
pub async fn report_refused(app: &tauri::AppHandle, conductor_run_id: &str, why: &str) {
    tracing::warn!(event = "conductor_wake_refused", run_id = %conductor_run_id, reason = %why);
    let lang = crate::runs::language_prompt::app_language(&super::wake::db_from(app)).await;
    let (title, body) = refused_notice(lang, conductor_run_id, why);
    use tauri_plugin_notification::NotificationExt;
    if let Err(error) = app.notification().builder().title(title).body(body).show() {
        tracing::warn!(event = "conductor_wake_refused_notify_failed", run_id = %conductor_run_id, %error);
    }
}

/// Title and body of the "wake refused" notification in `lang`. The backend's
/// reason stays in English (its translations live in the UI's `errors.json`),
/// minus its code, with the engine named as the UI names it.
fn refused_notice(lang: &str, conductor_run_id: &str, why: &str) -> (String, String) {
    let id: String = conductor_run_id.chars().take(8).collect();
    let detail = refusal_detail(why);
    if lang == "vi" {
        ("Conductor không tiếp tục được".into(), format!("Conductor {id} chưa được báo là một Worker đã xong: {detail}"))
    } else {
        ("Conductor could not resume".into(), format!("Conductor {id} was not told that a worker finished: {detail}"))
    }
}

/// The refusals a wake can get (`session_selection::is_refusal`) whose reason
/// quotes an engine id: the wake-path subset of `param: 'engine'` in `backendError.ts`.
const ENGINE_QUOTED: [&str; 3] = ["session_engine_locked", "session_no_model", "session_account_missing"];

/// `why` minus its code; an engine id it quotes (`'claude'`) becomes the
/// engine's name (`Claude`). A quoted model id is left as it is.
fn refusal_detail(why: &str) -> String {
    let Some((code, detail)) = why.split_once(": ") else { return why.to_string() };
    if !ENGINE_QUOTED.contains(&code) {
        return detail.to_string();
    }
    [("claude", Engine::Claude), ("codex", Engine::Codex)]
        .into_iter()
        .fold(detail.to_string(), |text, (id, engine)| text.replace(&format!("'{id}'"), engine_name(engine)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_wake_names_the_reason_without_its_code() {
        let text = refused_notice("en", "abcdef123456", "session_no_model: No model is available for 'claude' on this account.").1;
        assert_eq!(text, "Conductor abcdef12 was not told that a worker finished: No model is available for Claude on this account.");
    }

    #[test]
    fn a_refused_wake_names_the_engine_and_keeps_a_model_id() {
        let cases = [
            ("session_engine_locked: This session runs on 'codex'. Start a new session to use another engine.", "This session runs on Codex. Start a new session to use another engine."),
            ("session_account_missing: The 'claude' account saved on this run no longer exists.", "The Claude account saved on this run no longer exists."),
            ("session_model_unavailable: Model 'codex' is not available for this account and project.", "Model 'codex' is not available for this account and project."),
            ("no code at all", "no code at all"),
        ];
        for (why, want) in cases {
            assert_eq!(refusal_detail(why), want, "{why}");
        }
    }

    #[test]
    fn the_lost_notice_follows_the_app_language() {
        let (title, body) = lost_notice("en", "abcdef123456");
        assert_eq!(title, "Conductor missed a worker update");
        assert_eq!(
            body,
            "Conductor abcdef12 was not told that a worker finished: its auto-resume failed twice. Open it and ask it to read its workers."
        );
        let (title, body) = lost_notice("vi", "abcdef123456");
        assert_eq!(title, "Conductor bỏ lỡ cập nhật của Worker");
        assert!(body.starts_with("Conductor abcdef12 chưa được báo là một Worker đã xong"), "{body}");
    }

    #[test]
    fn a_refused_notice_follows_the_app_language() {
        let why = "session_no_model: No model is available for 'claude' on this account.";
        assert_eq!(refused_notice("en", "abcdef123456", why).0, "Conductor could not resume");
        let (title, body) = refused_notice("vi", "abcdef123456", why);
        assert_eq!(title, "Conductor không tiếp tục được");
        assert_eq!(body, "Conductor abcdef12 chưa được báo là một Worker đã xong: No model is available for Claude on this account.");
    }

    /// A refused OS notification is logged, not dropped with `let _ =`.
    #[test]
    fn a_refused_os_notification_is_logged() {
        let src = include_str!("nudge_delivery.rs");
        let dropped = src.split(concat!("let _", " =")).skip(1).any(|rest| rest.split(';').next().unwrap_or("").contains(".show()"));
        assert!(!dropped, "an OS notification error is dropped");
    }
    use crate::conductor::worker_results::NUDGE_OPENING;

    fn wr(id: &str, at: &str) -> WorkerResult {
        WorkerResult {
            id: id.into(),
            title: String::new(),
            status: "done".into(),
            finished_at: at.into(),
            duration_ms: None,
            total_tokens: None,
            retried: None,
        }
    }

    fn waiting(id: &str) -> bool {
        with(|m| m.contains_key(id))
    }

    #[test]
    fn a_started_turn_hands_back_what_the_nudge_reported_once() {
        sending("nd-start", &[wr("w1", "a"), wr("w2", "b")]);
        assert_eq!(started("nd-start"), None, "not written yet");
        prompt_written("nd-start", NUDGE_OPENING);
        let named = vec![("w1".into(), "a".into(), false), ("w2".into(), "b".into(), false)];
        assert_eq!(started("nd-start"), Some(Delivered { mark: "b".into(), named }));
        assert!(!waiting("nd-start"));
        assert_eq!(started("nd-start"), None);
        assert_eq!(exited("nd-start"), Lost::No);
    }

    #[test]
    fn a_nudge_lost_before_its_turn_is_resent_once_then_given_up() {
        sending("nd-lost", &[wr("w1", "a")]);
        prompt_written("nd-lost", NUDGE_OPENING);
        assert_eq!(exited("nd-lost"), Lost::Resend);
        assert!(waiting("nd-lost"), "the mark still waits for the resend");
        assert!(!is_written("nd-lost"), "the written nudge went down with its process");
        sending("nd-lost", &[wr("w1", "a")]);
        assert_eq!(exited("nd-lost"), Lost::GaveUp);
        assert!(!waiting("nd-lost"));
        assert_eq!(exited("nd-lost"), Lost::No, "no third try");
    }

    #[test]
    fn a_resend_draws_only_the_cards_not_drawn_yet() {
        let first = [wr("w1", "a")];
        assert_eq!(sending("nd-cards", &first).len(), 1);
        carded("nd-cards", &first);
        assert_eq!(exited("nd-cards"), Lost::Resend);
        // A worker that finished meanwhile joins the resend.
        let again = sending("nd-cards", &[wr("w1", "a"), wr("w2", "b")]);
        assert_eq!(again.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), ["w2"]);
        prompt_written("nd-cards", NUDGE_OPENING);
        assert_eq!(started("nd-cards").map(|d| d.mark).as_deref(), Some("b"));
    }

    /// CO-15: the user's message written before the nudge (the nudge then
    /// waits in `TurnGate`) opens the next turn; that turn delivers nothing.
    #[test]
    fn a_turn_opened_by_another_prompt_does_not_deliver_the_nudge() {
        sending("nd-user", &[wr("w1", "a")]);
        prompt_written("nd-user", "check the build please");
        assert!(!is_written("nd-user"));
        assert_eq!(started("nd-user"), None);
        assert!(waiting("nd-user"));
        // The queued nudge goes out when that turn ends.
        prompt_written("nd-user", &format!("{NUDGE_OPENING} Finished now:"));
        assert_eq!(started("nd-user").map(|d| d.mark).as_deref(), Some("a"));
    }

    /// The drain's first main-thread activity of a turn (both engines) reaches
    /// `confirm` through the wake channel only when that turn is the nudge's.
    #[test]
    fn a_turn_start_is_signalled_only_for_the_nudges_turn() {
        let cst = crate::conductor::ConductorState::new();
        cst.register_session("nd-init", "project", 3);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        cst.set_wake_sender(tx);
        cst.main_turn_began("nd-init");
        sending("nd-init", &[wr("w1", "a")]);
        cst.main_turn_began("nd-init");
        assert!(rx.try_recv().is_err(), "nothing written yet");
        prompt_written("nd-init", NUDGE_OPENING);
        cst.main_turn_began("nd-init");
        assert!(matches!(rx.try_recv(), Ok(crate::conductor::WakeEvent::TurnStarted(id)) if id == "nd-init"));
    }

    /// The drain needs a running sidecar, so its part is checked in the
    /// source: it reports each turn's first main-thread activity.
    #[test]
    fn the_drain_reports_a_turns_first_activity() {
        let drain = concat!(include_str!("../runs/sidecar.rs"), include_str!("../runs/sidecar/drain_tick.rs"), include_str!("../runs/sidecar/drain_line.rs"), include_str!("../runs/sidecar/drain_result.rs"), include_str!("../runs/sidecar/drain_tail.rs")).replace("\r\n", "\n");
        let gate = &drain[drain.find("if !*gate_marked &&").unwrap()..];
        assert!(gate[..gate.find("// End the turn").unwrap()].contains("cst.main_turn_began(&run_id);"));
    }

    fn message(run_id: &str, text: &str) -> crate::commands::runs::SendUserMessagePayload {
        crate::commands::runs::SendUserMessagePayload {
            run_id: run_id.into(),
            content: text.into(),
            images: Vec::new(),
            override_budget: true,
            quotes: Vec::new(),
            quote_set: None,
        }
    }

    /// `send_prompt` marks the nudge as the prompt written last only once the
    /// engine has it: a message the user sent first (the nudge then waits
    /// behind it) or a send the engine never got does not count.
    #[cfg(unix)]
    #[tokio::test]
    async fn only_a_nudge_the_engine_got_opens_the_next_turn() {
        use crate::commands::runs::send_user_message_inner;
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let dir = std::env::temp_dir().join(format!("puppeteer-nd-send-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p', 'p', ?, 'c')")
            .bind(dir.to_string_lossy().to_string())
            .execute(&db)
            .await
            .unwrap();
        for id in ["nd-send", "nd-queued", "nd-closed"] {
            sqlx::query("INSERT INTO runs (id, project_id, type, status, created_at) VALUES (?, 'p', 'session', 'running', 'c')")
                .bind(id)
                .execute(&db)
                .await
                .unwrap();
        }
        let registry = crate::runs::new_registry();
        let nudge = format!("{NUDGE_OPENING} Finished now:");
        let insert = |id: &'static str| crate::runs::bg_tasks::stop_tests::insert_live(&registry, id, Default::default());

        let mut out = insert("nd-send").await;
        sending("nd-send", &[wr("w1", "a")]);
        send_user_message_inner(&db, &registry, message("nd-send", &nudge), false).await.unwrap();
        let got = tokio::time::timeout(std::time::Duration::from_secs(2), out.next_line()).await.unwrap().unwrap().unwrap();
        assert!(got.contains("A worker you spawned"), "the engine got it");
        assert!(is_written("nd-send"));

        let _queued = insert("nd-queued").await;
        sending("nd-queued", &[wr("w1", "a")]);
        send_user_message_inner(&db, &registry, message("nd-queued", "check the build"), false).await.unwrap();
        send_user_message_inner(&db, &registry, message("nd-queued", &nudge), false).await.unwrap();
        assert!(!is_written("nd-queued"), "the nudge waits behind the user's turn");

        // Its engine is gone while its input still looks open: the write fails.
        let _closed = insert("nd-closed").await;
        let mut reg = registry.lock().await;
        let child = &mut reg.get_mut("nd-closed").unwrap().child;
        child.kill().await.unwrap();
        child.wait().await.unwrap();
        drop(reg);
        sending("nd-closed", &[wr("w1", "a")]);
        assert!(send_user_message_inner(&db, &registry, message("nd-closed", &nudge), false).await.is_err());
        assert!(!is_written("nd-closed"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// m3: a resend whose wake returned before sending it (skipped by CO-10,
    /// server down…) is forgotten, so the next lost nudge is resent again
    /// rather than given up. A resend that went out stays the last try.
    #[test]
    fn a_resend_that_never_went_out_is_not_the_last_try() {
        sending("nd-skip", &[wr("w1", "a")]);
        prompt_written("nd-skip", NUDGE_OPENING);
        assert_eq!(exited("nd-skip"), Lost::Resend);
        resend_done("nd-skip");
        assert!(!waiting("nd-skip"));

        sending("nd-skip", &[wr("w2", "b")]);
        prompt_written("nd-skip", NUDGE_OPENING);
        assert_eq!(exited("nd-skip"), Lost::Resend);
        sending("nd-skip", &[wr("w2", "b")]);
        resend_done("nd-skip");
        assert!(waiting("nd-skip"));
        assert_eq!(exited("nd-skip"), Lost::GaveUp);
    }

    #[test]
    fn a_failed_wake_forgets_the_nudge_and_flags_only_the_resend() {
        sending("nd-fail", &[wr("w1", "a")]);
        assert!(!failed("nd-fail"), "a failed first send is retried by the next wake");
        assert!(!waiting("nd-fail"));
        sending("nd-fail", &[wr("w1", "a")]);
        assert_eq!(exited("nd-fail"), Lost::Resend);
        assert!(failed("nd-fail"), "a failed resend is the last try");
        assert_eq!(exited("nd-fail"), Lost::No);
        assert!(!failed("nd-fail"));
    }
}
