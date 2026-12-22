use super::*;
use crate::runs::steer_outcome::{self, SteerVerdict};
use crate::runs::steer_quotes;

#[derive(Debug, Deserialize)]
pub struct SendUserMessagePayload {
    pub run_id: String,
    pub content: String,
    /// Images pasted into the composer for this follow-up turn.
    #[serde(default)]
    pub images: Vec<ImageAttachment>,
    /// Proceed even when the global budget is exceeded (user confirmed).
    #[serde(default)]
    pub override_budget: bool,
    /// Structured quotes the prompt carries (UX-29). The text already holds
    /// them as a blockquote; these only describe them (`runs::quotes`).
    #[serde(default)]
    pub quotes: Vec<crate::runs::quotes::QuoteInput>,
    /// Id naming them on the prompt's log record, chosen by the composer so its
    /// echo of the message can show them before the log is read back. A new one
    /// is made when it is missing or not a UUID.
    #[serde(default)]
    pub quote_set: Option<String>,
}

#[tauri::command]
pub async fn send_user_message(
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    payload: SendUserMessagePayload,
) -> Result<Option<i64>, String> {
    crate::runs::codex_mode_origin::send(db.inner(), registry.inner(), payload).await
}

/// A run's engine and the account of that engine it is on (`None`: the global
/// `~/.claude` / shared `~/.codex` login), as the budget guardrail reads them.
async fn run_engine_account(db: &Db, run_id: &str) -> Result<(String, Option<String>), String> {
    use sqlx::Row;
    let row = sqlx::query("SELECT engine, claude_account_id, codex_account_id FROM runs WHERE id = ?")
        .bind(run_id)
        .fetch_one(db)
        .await
        .map_err(|e| e.to_string())?;
    let engine: String = row.get("engine");
    let account_id: Option<String> =
        row.get(if engine == "codex" { "codex_account_id" } else { "claude_account_id" });
    Ok((engine, account_id))
}

/// Core of [`send_user_message`] over concrete refs so the Remote Control host
/// agent (FR-009 `send_chat_message`) can reuse it without a Tauri `State`.
///
/// `stamp_activity`: whether this turn counts as user activity and floats the
/// run in History. False for agent-sent turns (Conductor follow-ups and wakes),
/// so sessions don't reshuffle while the user isn't touching them.
pub(crate) async fn send_user_message_inner(
    db: &sqlx::SqlitePool,
    registry: &RunRegistry,
    payload: SendUserMessagePayload,
    stamp_activity: bool,
) -> Result<Option<i64>, String> {
    // A follow-up turn consumes tokens like any other, so gate it too — against
    // the guardrail for this run's engine and its assigned account.
    let (engine, account_id) = run_engine_account(db, &payload.run_id).await?;
    crate::commands::stats::enforce_budget(
        db,
        &engine,
        account_id.as_deref(),
        payload.override_budget,
    )
    .await?;

    let text = payload.content.trim();
    // A turn must carry text or at least one image.
    if text.is_empty() && payload.images.is_empty() {
        return Err("empty message".to_string());
    }
    crate::runs::auto_send::cancel_pending(db, &payload.run_id).await;
    let quote_set = (!payload.quotes.is_empty()).then(|| {
        payload
            .quote_set
            .as_deref()
            .and_then(|s| uuid::Uuid::parse_str(s).ok())
            .unwrap_or_else(uuid::Uuid::new_v4)
            .to_string()
    });
    // A turn is running: the message waits for it to end and starts then as a
    // turn of its own (`TurnGate`, `queued_turn::QueuedStarts`). Not logged
    // yet and no turn number: both come when it starts.
    let held = {
        let mut reg = registry.lock().await;
        let handle = reg
            .get_mut(&payload.run_id)
            .ok_or_else(|| "run not active".to_string())?;
        if handle.stdin.is_none() {
            return Err(FOLLOW_UP_REFUSED.to_string());
        }
        if handle.turn_gate.stopping {
            return Err(STOPPING_REFUSED.to_string());
        }
        let gate = &mut handle.turn_gate;
        if gate.busy && crate::runs::auto_send::is_automatic() {
            return Err(crate::runs::auto_send::RUNNING.to_string());
        }
        if gate.busy {
            gate.queued.push_back(QueuedPrompt {
                text: text.to_string(),
                images: payload.images.clone(),
                quote_set: quote_set.clone(),
                sender: crate::runs::turn_sender::current(),
            });
        }
        std::mem::replace(&mut gate.busy, true)
    };
    let turn = if held {
        None
    } else {
        let res = send_prompt(db, registry, &payload.run_id, text, &payload.images, quote_set.as_deref()).await;
        if res.is_err() {
            if let Some(handle) = registry.lock().await.get_mut(&payload.run_id) {
                handle.turn_gate.busy = false;
            }
        }
        res?
    };
    // The prompt went out (or waits for its turn): describe its quotes. A
    // failure here costs the cards, not the message.
    if let Some(set) = &quote_set {
        if let Err(e) = crate::runs::quotes::save(db, &payload.run_id, set, payload.quotes).await {
            tracing::warn!(event = "run_quotes_save_failed", run_id = %payload.run_id, error = %e);
        }
    }
    // Any turn ends a snooze (TU-11), an agent-driven one too: a running session
    // must not sit hidden in the Snoozed tab. The archive stays (CA-08).
    crate::runs::snooze::unsnooze_on_activity(db, &payload.run_id).await;
    // The turn is now the run's newest activity. Stamped here rather than only on
    // `run:done` so the History row moves the moment the user hits send, even for
    // a turn that then runs for minutes.
    if stamp_activity {
        crate::commands::run_archive::unarchive_on_activity(db, &payload.run_id).await;
        let _ = sqlx::query("UPDATE runs SET last_activity_at = ? WHERE id = ?")
            .bind(chrono::Utc::now().to_rfc3339())
            .bind(&payload.run_id)
            .execute(db)
            .await;
    }
    Ok(turn)
}

pub(crate) const FOLLOW_UP_REFUSED: &str = "run does not accept follow-up input";

/// Hand the sidecar a prompt that starts a turn now. Every later turn, a
/// resumed run's first included: it gets its turn number for Rewind first,
/// and the returned turn is the one the prompt's log line carries.
pub(crate) async fn send_prompt(
    db: &sqlx::SqlitePool,
    registry: &RunRegistry,
    run_id: &str,
    text: &str,
    images: &[ImageAttachment],
    quote_set: Option<&str>,
) -> Result<Option<i64>, String> {
    let (log_buf, generation) = {
        let reg = registry.lock().await;
        let handle = reg.get(run_id).ok_or_else(|| "run not active".to_string())?;
        (handle.log_buf.clone(), handle.generation)
    };
    let turn = crate::runs::turns::before_turn(db, run_id).await;
    let send_line = crate::runs::codex_turn_state::prompt_line(run_id, generation, text, images_payload(images)).await;
    // For the persisted log we record the equivalent stream-json user message so
    // the history view renders it (parseStreamLog only understands stream-json).
    let log_line = quoted_prompt_log_line(text, images, turn, quote_set);
    crate::runs::codex_plan_mode::tighten_broker_before_prompt(registry, run_id, &send_line).await;
    let outcome = write_run_stdin(registry, run_id, &send_line, FOLLOW_UP_REFUSED).await?;
    crate::runs::turn_sender::written(run_id, outcome).await;
    crate::conductor::nudge_delivery::prompt_written(run_id, text);
    mark_prompt_sent(registry, run_id).await;
    log_buf.lock().await.push_str(&log_line);
    // Every window following the run shows it, not only the one that sent it.
    crate::runs::live_records::push_prompt(run_id, &log_line);
    Ok(turn)
}

/// Switch of [`steer_run`].
pub const STEER_FEATURE: &str = "sessions.steer";

const STEER_REFUSED: &str = "run does not accept steering";

/// Steer (D4-06): hand the turn in flight more instructions without starting a
/// new turn. Claude folds it in between tool calls (priority `next`), Codex
/// takes it through `turn/steer`. With no turn in flight nothing is written:
/// `NoTurn` (session up) or `Ended` (session over) has the sender send it as a
/// normal follow-up instead. A turn that ends once the line went out is the
/// engine's call: Claude runs it as the next prompt, in a session kept open
/// for it (`runs::steer_turns`), Codex refuses it with a
/// warning in the log (`Refused`), and the sender gets the message back.
///
/// Not a turn for Rewind: no turn number is taken and the log line carries no
/// `turn` ([`steer_log_line`]), so "Rewind to here" is never offered on it.
///
/// Returns once the engine answered on this steer (`runs::steer_outcome`), so
/// only the window that sent it learns whether it landed. `steer_id` (a UUID
/// the window chose, else one is made) names it in a `run:steer_late` event
/// when the engine takes it after the answer gave up (`runs::steer_unwaited`).
///
/// Its quotes stay in the host: held until the verdict and saved when the
/// engine takes it, before its log record names them (`runs::steer_quotes`).
#[tauri::command]
pub async fn steer_run(
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    payload: SendUserMessagePayload,
    steer_id: Option<String>,
) -> Result<SteerAck, String> {
    steer_run_as(db.inner(), registry.inner(), payload, steer_id.as_deref()).await
}

/// What became of a steer ([`steer_run`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SteerOutcome {
    /// The engine took it into the turn in flight.
    Steered,
    /// The session is up but no turn runs: nothing was written.
    NoTurn,
    /// The session is over (no entry, or its input closed): nothing was written.
    Ended,
    /// The engine refused it (the turn had ended): nothing was sent on.
    Refused,
}

/// What [`steer_run`] answers: the verdict, and what the steer's log record names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SteerAck {
    pub outcome: SteerOutcome,
    /// The id the steer went out under: the sender's when it was a UUID not
    /// already in use, else a new one.
    pub steer_id: String,
    /// The quote set the steer's log record names. Some only for `steered`
    /// whose quotes were saved; None otherwise (no quotes, storage failed, not taken).
    pub quote_set: Option<String>,
}

#[cfg(test)]
pub(crate) async fn steer_run_inner(db: &Db, registry: &RunRegistry, payload: SendUserMessagePayload) -> Result<SteerOutcome, String> {
    steer_run_as(db, registry, payload, None).await.map(|a| a.outcome)
}

/// [`steer_run_inner`] under the id `steer_id`, when it is a UUID.
pub(crate) async fn steer_run_as(
    db: &Db,
    registry: &RunRegistry,
    payload: SendUserMessagePayload,
    steer_id: Option<&str>,
) -> Result<SteerAck, String> {
    crate::features::require(db, STEER_FEATURE).await?;
    // It extends a turn that consumes tokens: same guardrail as a follow-up.
    let (engine, account_id) = run_engine_account(db, &payload.run_id).await?;
    crate::commands::stats::enforce_budget(db, &engine, account_id.as_deref(), payload.override_budget).await?;

    let text = payload.content.trim();
    if text.is_empty() && payload.images.is_empty() {
        return Err("empty message".to_string());
    }
    crate::runs::auto_send::cancel_pending(db, &payload.run_id).await;
    let mut id = steer_id.and_then(|s| uuid::Uuid::parse_str(s).ok()).unwrap_or_else(uuid::Uuid::new_v4).to_string();
    let ack = |outcome: SteerOutcome, id: &str| SteerAck { outcome, steer_id: id.to_string(), quote_set: None };
    let quotes = steer_quotes::candidate(db, &payload.run_id, payload.quote_set.as_deref(), payload.quotes).await;
    let (verdict, generation) = {
        let mut reg = registry.lock().await;
        let Some(handle) = reg.get_mut(&payload.run_id) else { return Ok(ack(SteerOutcome::Ended, &id)) };
        // Claude would run a steer that lands after the interrupt as a new turn.
        if handle.turn_gate.stopping {
            return Err(STOPPING_REFUSED.to_string());
        }
        if handle.stdin.is_none() {
            return Ok(ack(SteerOutcome::Ended, &id));
        }
        // Nothing to join: Claude would start a turn the log never shows as a
        // prompt, Codex would refuse it.
        if !handle.turn_gate.busy {
            return Ok(ack(SteerOutcome::NoTurn, &id));
        }
        // An id already waiting keeps its waiter: the repeat gets a fresh one,
        // so the first sender still hears its own verdict. One already logged
        // as taken would read as that steer's repeat.
        if handle.turn_gate.steer_waiters.contains_key(&id) || steer_quotes::id_in_use(&handle.turn_gate, &id) {
            id = uuid::Uuid::new_v4().to_string();
        }
        let verdict = steer_outcome::expect(&mut handle.turn_gate, &id);
        if let Some(quotes) = quotes {
            steer_quotes::register(&mut handle.turn_gate, &id, quotes, db);
        }
        (verdict, handle.generation)
    };
    let send_line = format!(
        "{}\n",
        serde_json::json!({ "type": "steer", "id": id, "text": text, "images": images_payload(&payload.images) })
    );
    // Not logged here: the engine may still refuse it. The drain logs it on the
    // sidecar's `_puppeteer_steered` ([`steered_log_line`]).
    if let Err(e) = write_run_stdin(registry, &payload.run_id, &send_line, STEER_REFUSED).await {
        steer_outcome::forget(registry, &payload.run_id, &id).await;
        // The session ended between the check and the write (its entry gone,
        // its input closed, or the sidecar exited before `drain_end` ran).
        let ended = e == "run not active" || e == STEER_REFUSED || crate::runs::stdin_writer::is_closed_input(&e);
        return if ended { Ok(ack(SteerOutcome::Ended, &id)) } else { Err(e) };
    }
    let _ = sqlx::query("UPDATE runs SET last_activity_at = ? WHERE id = ?")
        .bind(chrono::Utc::now().to_rfc3339())
        .bind(&payload.run_id)
        .execute(db)
        .await;
    Ok(match steer_outcome::wait(registry, &payload.run_id, generation, &id, verdict).await {
        SteerVerdict::Taken => SteerAck {
            quote_set: steer_quotes::named(registry, &payload.run_id, generation, &id).await,
            ..ack(SteerOutcome::Steered, &id)
        },
        SteerVerdict::Refused => ack(SteerOutcome::Refused, &id),
    })
}

#[cfg(test)]
#[path = "steer_tests.rs"]
mod steer_tests;

#[tauri::command]
pub async fn end_run_input(registry: State<'_, RunRegistry>, run_id: String) -> Result<(), String> {
    let mut reg = registry.lock().await;
    let handle = reg
        .get_mut(&run_id)
        .ok_or_else(|| "run not active".to_string())?;
    // Dropping the run's input handle closes the pipe (after any queued lines),
    // which tells the sidecar to exit after finishing the current turn.
    handle.stdin.take();
    Ok(())
}
