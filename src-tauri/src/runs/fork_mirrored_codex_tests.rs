//! Fork and side chat of a Codex thread synced from the CLI (SE-21): the copy
//! carries the thread with the turns its rollout counts up to the copy's last
//! prompt and end mark, and starts a new thread when that count is in doubt.
//! Rollouts follow the shape the Codex CLI writes (anonymised).

use super::*;
use serde_json::json;
use std::fs;

const THREAD: &str = "thread-1";

// ── rollout lines ──

fn event(turn: u32, sec: u32, payload: Value) -> String {
    line(json!({ "timestamp": ts(turn, sec), "type": "event_msg", "payload": payload }))
}

fn started(n: u32) -> String {
    event(n, 0, json!({ "type": "task_started" }))
}

fn asked(n: u32, sec: u32, text: &str) -> String {
    event(n, sec, json!({ "type": "user_message", "message": text }))
}

fn completed(n: u32) -> String {
    event(n, 9, json!({ "type": "task_complete", "duration_ms": 3000 }))
}

/// A finished turn in the event vocabulary.
fn codex_turn(n: u32) -> String {
    let reply = event(n, 2, json!({ "type": "agent_message", "message": format!("answer number {n}") }));
    format!("{}{}{reply}{}", started(n), asked(n, 1, &question(n)), completed(n))
}

fn codex_turns(n: u32) -> String {
    (1..=n).map(codex_turn).collect()
}

/// A user or agent item in the item vocabulary of newer CLIs.
fn item(n: u32, sec: u32, kind: &str, text: &str) -> String {
    event(n, sec, json!({ "type": "item_completed", "item": { "type": kind, "content": [{ "type": "text", "text": text }] } }))
}

// ── a synced Codex card ──

/// A Codex CLI thread whose rollout holds `body`, imported as a synced card: its run id and rollout.
async fn codex_card(fx: &Fx, body: &str) -> (String, PathBuf) {
    let rollout = fx.root.join("rollout-thread-1.jsonl");
    let meta = json!({ "timestamp": ts(0, 0), "type": "session_meta", "payload": { "cwd": fx.cwd, "id": THREAD, "model": "gpt-x" } });
    fs::write(&rollout, format!("{}{body}", line(meta))).unwrap();
    let imported =
        crate::commands::codex_sessions::upsert_codex_session_file(&fx.db, "p1", "p", &fx.cwd, Some(&fx.cwd), THREAD, &rollout, true).await;
    let Ok(SyncOutcome::Imported(id)) = imported else { panic!("not imported") };
    (id, rollout)
}

/// What the CLI appends to the rollout after the import.
fn grow(rollout: &Path, text: &str) {
    use std::io::Write;
    let mut f = OpenOptions::new().append(true).open(rollout).unwrap();
    f.write_all(text.as_bytes()).unwrap();
}

/// The record of a copy that carries the thread: the card's thread and rollout (as stored), `keep` turns.
async fn carried(fx: &Fx, id: &str, keep: u32) -> ForkStart {
    let rollout: Option<String> =
        sqlx::query_scalar("SELECT transcript_path FROM runs WHERE id = ?").bind(id).fetch_one(&fx.db).await.unwrap();
    assert!(rollout.is_some(), "the card keeps its rollout");
    ForkStart { session_id: Some(THREAD.into()), transcript_path: rollout, keep_turns: Some(keep), ..Default::default() }
}

// ── the thread comes along ──

#[tokio::test]
async fn a_side_chat_of_a_synced_codex_thread_carries_it() {
    let fx = Fx::new().await;
    let (id, rollout) = codex_card(&fx, &codex_turns(3)).await;
    let before = fingerprint(&rollout);

    let side = fx.side(&id).await.unwrap();
    assert!(side.conversation);
    let copy = fx.log(&side.id);
    assert!(copy.starts_with(&fx.log(&id)));
    assert_eq!(pending_of(&copy), carried(&fx, &id, 3).await);
    assert_eq!(fingerprint(&rollout), before, "the rollout is only read");
}

#[tokio::test]
async fn a_fork_of_a_synced_codex_thread_carries_it() {
    let fx = Fx::new().await;
    let (id, _) = codex_card(&fx, &codex_turns(3)).await;

    let out = fx.fork(&id, None).await.unwrap();
    assert!(out.conversation && !out.run.mirrored);
    let copy = fx.log(&out.run.id);
    assert!(copy.starts_with(&fx.log(&id)));
    assert_eq!(pending_of(&copy), carried(&fx, &id, 3).await);
}

#[tokio::test]
async fn a_fork_at_a_turn_keeps_the_thread_up_to_that_turn() {
    let fx = Fx::new().await;
    let (id, rollout) = codex_card(&fx, &codex_turns(3)).await;
    let second = prompt_in(&fx.log(&id), &question(2));
    // The CLI went on after the pick.
    grow(&rollout, &codex_turn(4));

    let out = fx.fork(&id, Some(second)).await.unwrap();
    assert!(out.conversation);
    let copy = fx.log(&out.run.id);
    assert!(copy.contains(&question(2)) && !copy.contains(&question(3)));
    assert_eq!(pending_of(&copy), carried(&fx, &id, 2).await);
}

#[tokio::test]
async fn a_turn_the_cli_is_in_is_left_out_of_the_thread() {
    let fx = Fx::new().await;
    let open = format!("{}{}", started(3), asked(3, 1, &question(3)));
    let (id, _) = codex_card(&fx, &format!("{}{open}", codex_turns(2))).await;
    assert!(fx.log(&id).contains(&question(3)), "the open turn is synced");

    let out = fx.fork(&id, None).await.unwrap();
    let side = fx.side(&id).await.unwrap();
    for (conversation, copy) in [(out.conversation, fx.log(&out.run.id)), (side.conversation, fx.log(&side.id))] {
        assert!(conversation);
        assert!(copy.contains(&question(2)) && !copy.contains(&question(3)));
        assert_eq!(pending_of(&copy), carried(&fx, &id, 2).await);
    }
}

#[tokio::test]
async fn a_steer_and_a_framing_message_do_not_add_turns() {
    let fx = Fx::new().await;
    let first = [
        started(1),
        item(1, 1, "UserMessage", &question(1)),
        item(1, 2, "UserMessage", "<session-framing>F</session-framing>"),
        item(1, 3, "UserMessage", "and a steer"),
        item(1, 4, "AgentMessage", "ok"),
        completed(1),
    ]
    .concat();
    let (id, _) = codex_card(&fx, &format!("{first}{}", codex_turn(2))).await;
    let prompts = fx.log(&id).lines().filter(|l| serde_json::from_str::<Value>(l).is_ok_and(|v| is_prompt(&v))).count();
    assert_eq!(prompts, 3, "two questions and the steer; the framing is dropped");

    let out = fx.fork(&id, None).await.unwrap();
    assert!(out.conversation);
    assert_eq!(pending_of(&fx.log(&out.run.id)), carried(&fx, &id, 2).await);
}

#[tokio::test]
async fn a_compact_after_the_last_prompt_stays_in_the_thread() {
    let fx = Fx::new().await;
    let compact = line(json!({ "timestamp": ts(2, 1), "type": "compacted", "payload": { "message": "summary" } }));
    let (id, _) = codex_card(&fx, &format!("{}{}{compact}{}", codex_turn(1), started(2), completed(2))).await;

    let out = fx.fork(&id, None).await.unwrap();
    // One prompt, but the compact is a turn of the thread after it.
    assert!(out.conversation);
    assert_eq!(pending_of(&fx.log(&out.run.id)), carried(&fx, &id, 2).await);
}

// ── a card continued in the app ──

#[tokio::test]
async fn a_fork_of_a_codex_card_continued_in_the_app_keeps_its_log_count() {
    let fx = Fx::new().await;
    let (id, _) = codex_card(&fx, &codex_turns(2)).await;
    // The app ran turn 3: its log holds the thread's own init, and the rollout did
    // not grow since the import, so the sync keeps the log.
    let app = log_of(&[
        log_prompt("app question", ms(&ts(3, 0))),
        json!({ "type": "system", "subtype": "init", "session_id": THREAD }),
        json!({ "type": "assistant", "message": { "role": "assistant", "content": [{ "type": "text", "text": "app answer" }] } }),
        json!({ "type": "result", "subtype": "success", "session_id": THREAD }),
    ]);
    let mut f = OpenOptions::new().append(true).open(log_path(&fx.cwd, &id)).unwrap();
    std::io::Write::write_all(&mut f, app.as_bytes()).unwrap();
    drop(f);

    let out = fx.fork(&id, None).await.unwrap();
    // As before the rollout count: the log's own records carry the thread, its
    // prompts counted (two synced, one the app sent).
    assert!(out.conversation);
    let (source, copy) = (fx.log(&id), fx.log(&out.run.id));
    assert!(source.contains("app question"), "the sync kept the log");
    assert!(copy.starts_with(&source));
    assert_eq!(pending_of(&copy), carried(&fx, &id, 3).await);
}

// ── a new thread when the count is in doubt ──

#[test]
fn the_turn_count_falls_back_when_in_doubt() {
    // The prompt is stamped at second 1 of its turn, the end mark at second 9.
    let count = |rollout: &str, prompt: u32, end: Option<u32>| {
        codex_keep_turns(rollout.as_bytes(), ms(&ts(prompt, 1)), end.map(|n| ms(&ts(n, 9)))).unwrap()
    };
    let three = codex_turns(3);
    assert_eq!(count(&three, 2, Some(2)), Some(2));
    assert_eq!(count(&three, 3, Some(3)), Some(3));
    assert_eq!(count(&three, 3, None), Some(3));
    // An older CLI writes an event and an item for one prompt: one turn.
    let twice = format!("{}{}{}{}", started(1), asked(1, 1, &question(1)), item(1, 1, "UserMessage", &question(1)), completed(1));
    assert_eq!(count(&twice, 1, Some(1)), Some(1));

    // A CLI that writes no `task_started`: its turns are not told apart.
    assert_eq!(count(&format!("{}{}", asked(1, 1, &question(1)), completed(1)), 1, Some(1)), None);
    // The thread was rolled back.
    let rolled = format!("{three}{}", event(4, 0, json!({ "type": "thread_rolled_back", "num_turns": 1 })));
    assert_eq!(count(&rolled, 3, Some(3)), None);
    // No user message at the prompt's time, no turn end at the end mark's time.
    assert_eq!(count(&three, 5, Some(3)), None);
    assert_eq!(count(&three, 3, Some(5)), None);
    // Two turns hold a user message at the prompt's time.
    let two = format!("{}{}{}{}", codex_turn(1), started(2), asked(1, 1, "again"), completed(2));
    assert_eq!(count(&two, 1, None), None);
}

#[test]
fn a_last_prompt_without_a_time_carries_nothing() {
    let untimed = json!({ "type": "user", "message": { "role": "user", "content": "b" } });
    let log = log_of(&[log_prompt("a", 1), synced_end(2), untimed]);
    assert_eq!(last_prompt_and_end(log.as_bytes()).unwrap(), (None, Some(2)));
}

#[tokio::test]
async fn a_synced_codex_thread_whose_rollout_is_gone_starts_a_new_one() {
    let fx = Fx::new().await;
    let (id, rollout) = codex_card(&fx, &codex_turns(2)).await;
    fs::remove_file(&rollout).unwrap();

    let out = fx.fork(&id, None).await.unwrap();
    assert!(!out.conversation);
    assert_eq!(pending_of(&fx.log(&out.run.id)), ForkStart::default());
}
