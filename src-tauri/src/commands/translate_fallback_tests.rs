//! The quota fallback of a translation turn, on a fake `Turns` (no sidecar).

use super::*;
use std::sync::Arc;
use std::time::Duration;

type Log<T> = Arc<Mutex<Vec<T>>>;

/// Records every write (engine, account, turn), keeps each write's hook so a
/// test can fire it, and records fallback notes and failures.
#[derive(Clone, Default)]
struct Fake {
    writes: Log<(String, Option<String>, u64)>,
    hooks: Log<Option<QuotaHook>>,
    notes: Log<(u64, String, String)>,
    fails: Log<(u64, String)>,
    /// Writes on this engine fail (e.g. its CLI is missing).
    broken: Option<&'static str>,
}

#[async_trait::async_trait]
impl Turns for Fake {
    async fn write(
        &self,
        s: &TranslateSettings,
        _prompt: &str,
        turn: u64,
        _tx: Option<UnboundedSender<TurnEvent>>,
        _sink: Option<oneshot::Sender<Value>>,
        hook: QuotaHook,
    ) -> Result<(), String> {
        if self.broken == Some(s.engine.as_str()) {
            return Err("Failed to spawn sidecar".into());
        }
        self.writes.lock().unwrap().push((s.engine.clone(), s.account_id.clone(), turn));
        self.hooks.lock().unwrap().push(Some(hook));
        Ok(())
    }
    fn note_fallback(&self, turn: u64, used: &str, blocked: &str) {
        self.notes.lock().unwrap().push((turn, used.into(), blocked.into()));
    }
    fn fail(&self, turn: u64, _tx: Option<&UnboundedSender<TurnEvent>>, err: String) {
        self.fails.lock().unwrap().push((turn, err));
    }
}

impl Fake {
    /// The drain reports write `i` as quota-blocked.
    fn block(&self, i: usize, reset: Option<DateTime<Utc>>) {
        let hook = self.hooks.lock().unwrap()[i].take().expect("hook");
        assert!(hook.send(QuotaBlocked { tx: None, reset }).is_ok());
    }
    /// Write `i` ended normally: its hook is dropped.
    fn finish(&self, i: usize) {
        self.hooks.lock().unwrap()[i].take();
    }
    fn engines(&self) -> Vec<String> {
        self.writes.lock().unwrap().iter().map(|w| w.0.clone()).collect()
    }
}

/// Poll until `done` holds (the watcher runs on its own task).
async fn until(done: impl Fn() -> bool) {
    for _ in 0..200 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out");
}

/// A database with a default Claude and Codex account of fresh ids (the quota
/// memory is process-wide), on `engine`. Returns (db, claude id, codex id).
async fn setup(engine: &str) -> (Db, String, String) {
    let db = crate::slack_threads::tests::memory_db().await;
    let tag = uuid::Uuid::new_v4().to_string();
    let dir = std::env::temp_dir().join(format!("puppeteer-ux173-{tag}"));
    let (claude, codex) = (format!("cl-{tag}"), format!("cx-{tag}"));
    sqlx::query("INSERT INTO claude_accounts (id, label, config_dir, is_default, created_at) VALUES (?, ?, ?, 1, 'c')")
        .bind(&claude)
        .bind(&claude)
        .bind(dir.join("claude").to_string_lossy().to_string())
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO codex_accounts (id, label, home_dir, is_default, created_at) VALUES (?, ?, ?, 1, 'c')")
        .bind(&codex)
        .bind(&codex)
        .bind(dir.join("codex").to_string_lossy().to_string())
        .execute(&db)
        .await
        .unwrap();
    crate::commands::settings::set_setting(&db, "translate_engine", engine).await.unwrap();
    (db, claude, codex)
}

async fn settings(db: &Db) -> TranslateSettings {
    super::super::target::load_settings(db).await.unwrap()
}

#[tokio::test]
async fn a_blocked_claude_turn_moves_once_to_codex_on_the_same_turn() {
    let (db, _, codex) = setup("claude").await;
    let t = Fake::default();
    start(t.clone(), &db, settings(&db).await, "p".into(), 7, None, None).await.unwrap();
    assert_eq!(t.engines(), ["claude"]);
    t.block(0, Some(Utc::now() + chrono::Duration::hours(1)));
    until(|| t.writes.lock().unwrap().len() == 2).await;
    assert_eq!(t.writes.lock().unwrap()[1], ("codex".to_string(), Some(codex), 7));
    assert_eq!(*t.notes.lock().unwrap(), [(7, "codex".to_string(), "claude".to_string())]);
    t.finish(1);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(t.writes.lock().unwrap().len(), 2);
    assert!(t.fails.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_blocked_codex_turn_moves_to_claude_with_its_default_account() {
    let (db, claude, _) = setup("codex").await;
    let t = Fake::default();
    start(t.clone(), &db, settings(&db).await, "p".into(), 3, None, None).await.unwrap();
    t.block(0, None);
    until(|| t.writes.lock().unwrap().len() == 2).await;
    assert_eq!(t.writes.lock().unwrap()[1], ("claude".to_string(), Some(claude), 3));
    assert_eq!(*t.notes.lock().unwrap(), [(3, "claude".to_string(), "codex".to_string())]);
}

#[tokio::test]
async fn both_engines_blocked_end_with_the_earliest_reset_and_no_third_turn() {
    let (db, _, _) = setup("claude").await;
    let t = Fake::default();
    start(t.clone(), &db, settings(&db).await, "p".into(), 9, None, None).await.unwrap();
    let (late, early) = (Utc::now() + chrono::Duration::hours(3), Utc::now() + chrono::Duration::hours(1));
    t.block(0, Some(late));
    until(|| t.writes.lock().unwrap().len() == 2).await;
    t.block(1, Some(early));
    until(|| !t.fails.lock().unwrap().is_empty()).await;
    let want = format!(
        "translate_quota_exhausted: Claude and Codex are both out of quota. Try again after '{}'.",
        early.with_timezone(&Local).format("%H:%M")
    );
    assert_eq!(*t.fails.lock().unwrap(), [(9, want)]);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(t.writes.lock().unwrap().len(), 2);
}

#[test]
fn the_error_names_the_earliest_known_reset() {
    let at = |h: u32, m: u32| Local::now().date_naive().and_hms_opt(h, m, 0).unwrap().and_local_timezone(Local).unwrap().with_timezone(&Utc);
    let known = |until| Block { until, known: true };
    let a = known(at(16, 0));
    let b = known(at(14, 30));
    assert_eq!(earliest_known(a, Some(b)), Some(at(14, 30)));
    assert!(both_blocked_error(a, Some(b)).ends_with("Try again after '14:30'."));
    // A guessed block (no reset from the engine) is never shown as a time.
    let guess = Block { until: at(10, 0), known: false };
    assert_eq!(earliest_known(a, Some(guess)), Some(at(16, 0)));
    assert_eq!(
        both_blocked_error(guess, None),
        "translate_quota_exhausted_no_reset: Claude and Codex are both out of quota."
    );
}

#[tokio::test]
async fn a_remembered_block_skips_the_engine_until_its_reset() {
    let (db, claude, _) = setup("claude").await;
    let now = Utc::now();
    remember("claude", Some(&claude), Some(now + chrono::Duration::hours(1)), now);
    let t = Fake::default();
    start(t.clone(), &db, settings(&db).await, "p".into(), 1, None, None).await.unwrap();
    assert_eq!(t.engines(), ["codex"]);
    assert_eq!(*t.notes.lock().unwrap(), [(1, "codex".to_string(), "claude".to_string())]);
    // Codex now blocked too: this was the last attempt, no retry back to Claude.
    t.block(0, None);
    until(|| !t.fails.lock().unwrap().is_empty()).await;
    assert_eq!(t.writes.lock().unwrap().len(), 1);
    assert!(t.fails.lock().unwrap()[0].1.starts_with("translate_quota_exhausted: "));

    // A reset that has passed is forgotten: Claude is tried again.
    let (db, claude, _) = setup("claude").await;
    remember("claude", Some(&claude), Some(now - chrono::Duration::seconds(1)), now - chrono::Duration::hours(1));
    let t = Fake::default();
    start(t.clone(), &db, settings(&db).await, "p".into(), 2, None, None).await.unwrap();
    assert_eq!(t.engines(), ["claude"]);
    assert!(t.notes.lock().unwrap().is_empty());
    assert_eq!(remembered("claude", Some(&claude), Utc::now()), None);
}

#[tokio::test]
async fn a_full_plan_window_skips_the_engine_before_spawning() {
    let (db, claude, _) = setup("claude").await;
    let snapshot = serde_json::json!({
        "captured_at": Utc::now().to_rfc3339(),
        "rate_limits_available": true,
        "windows": { "five_hour": {
            "utilization": 100.0,
            "resets_at": (Utc::now() + chrono::Duration::hours(2)).to_rfc3339(),
        } },
    });
    let key = crate::commands::stats::claude_plan_usage_key(Some(&claude));
    crate::commands::settings::set_setting(&db, &key, &snapshot.to_string()).await.unwrap();
    let t = Fake::default();
    let s = settings(&db).await;
    assert_eq!(pick_for_prewarm(&db, s.clone()).await.engine, "codex");
    start(t.clone(), &db, s, "p".into(), 4, None, None).await.unwrap();
    assert_eq!(t.engines(), ["codex"]);
}

#[tokio::test]
async fn both_engines_blocked_up_front_write_nothing() {
    let (db, claude, codex) = setup("claude").await;
    let now = Utc::now();
    remember("claude", Some(&claude), None, now);
    remember("codex", Some(&codex), Some(now + chrono::Duration::hours(1)), now);
    let t = Fake::default();
    let err = start(t.clone(), &db, settings(&db).await, "p".into(), 5, None, None).await.unwrap_err();
    assert!(err.starts_with("translate_quota_exhausted: "), "{err}");
    assert!(t.writes.lock().unwrap().is_empty());
    assert!(t.notes.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_turn_that_ends_normally_is_never_retried() {
    let (db, _, _) = setup("claude").await;
    let t = Fake::default();
    start(t.clone(), &db, settings(&db).await, "p".into(), 6, None, None).await.unwrap();
    t.finish(0);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(t.engines(), ["claude"]);
    assert!(t.notes.lock().unwrap().is_empty() && t.fails.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_fallback_engine_that_cannot_start_ends_with_the_quota_error() {
    // Blocked by the turn itself: the retry on Codex cannot start.
    let (db, _, _) = setup("claude").await;
    let t = Fake { broken: Some("codex"), ..Default::default() };
    start(t.clone(), &db, settings(&db).await, "p".into(), 11, None, None).await.unwrap();
    let reset = Utc::now() + chrono::Duration::hours(1);
    t.block(0, Some(reset));
    until(|| !t.fails.lock().unwrap().is_empty()).await;
    let want = format!(
        "translate_quota_blocked: Claude is out of quota and Codex could not start. Try again after '{}'.",
        reset.with_timezone(&Local).format("%H:%M")
    );
    assert_eq!(*t.fails.lock().unwrap(), [(11, want)]);
    assert_eq!(t.engines(), ["claude"]);

    // Blocked up front: the command itself fails with the quota error.
    let (db, claude, _) = setup("claude").await;
    remember("claude", Some(&claude), None, Utc::now());
    let t = Fake { broken: Some("codex"), ..Default::default() };
    let err = start(t.clone(), &db, settings(&db).await, "p".into(), 12, None, None).await.unwrap_err();
    assert_eq!(err, "translate_quota_blocked_no_reset: Claude is out of quota and Codex could not start.");
    assert!(t.writes.lock().unwrap().is_empty());

    // A failed write that is not a fallback keeps its own error.
    let (db, _, _) = setup("claude").await;
    let t = Fake { broken: Some("claude"), ..Default::default() };
    let err = start(t, &db, settings(&db).await, "p".into(), 13, None, None).await.unwrap_err();
    assert_eq!(err, "Failed to spawn sidecar");
}
