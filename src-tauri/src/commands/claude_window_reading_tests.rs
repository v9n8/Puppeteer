//! Which model a Claude log still needs a window for, whose login the CLI is asked under,
//! and how the window lands in the run's log.

use super::*;
use std::fs;
use crate::commands::sessions::encode_project_dir;
use serde_json::json;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};
use tokio::sync::Notify;

pub(super) const OPUS: &str = "claude-opus-5-5";
pub(super) const SONNET: &str = "claude-sonnet-5-5";

fn user(text: &str) -> Value {
    json!({"type": "user", "message": {"role": "user", "content": text}})
}

/// A main-thread reply as the mirror writes it: the transcript's message, no `parent_tool_use_id`.
pub(super) fn reply(model: Option<&str>, input: u64) -> Value {
    let mut message = json!({"role": "assistant", "content": [{"type": "text", "text": "ok"}],
        "usage": {"input_tokens": input, "output_tokens": 0}});
    if let Some(model) = model {
        message["model"] = json!(model);
    }
    json!({"type": "assistant", "message": message})
}

fn subagent(model: &str) -> Value {
    let mut r = reply(Some(model), 100);
    r["parent_tool_use_id"] = json!("toolu_1");
    r
}

pub(super) fn init(model: &str) -> Value {
    json!({"type": "system", "subtype": "init", "session_id": "s1", "model": model})
}

pub(super) fn window(model: &str, max: Value) -> Value {
    json!({"type": "context_usage", "engine": "claude", "model": model, "maxTokens": max, "totalTokens": null})
}

pub(super) fn ours(model: &str, max: u64) -> Value {
    serde_json::from_str(&window_line(model, max)).unwrap()
}

pub(super) fn lines(values: &[Value]) -> String {
    values.iter().map(|l| format!("{l}\n")).collect()
}

/// The model the log still lacks any window for.
fn wanted(values: &[Value]) -> Option<String> {
    wanted_model(lines(values).as_bytes()).unwrap().filter(|w| w.ours.is_none()).map(|w| w.model)
}

pub(super) fn with(base: &[Value], more: &[Value]) -> Vec<Value> {
    base.iter().chain(more).cloned().collect()
}

#[test]
fn the_line_is_the_shared_fixture_and_escapes_the_model() {
    let fixture = include_str!("../../../src/lib/__tests__/fixtures/claude-cli-window-line.jsonl");
    assert_eq!(window_line(OPUS, 400_000), fixture.trim_end());
    let odd = window_line("a\"b\\c\nd", 7);
    assert!(!odd.contains('\n'), "{odd}");
    let v: Value = serde_json::from_str(&odd).unwrap();
    assert_eq!(v["model"], "a\"b\\c\nd");
    assert_eq!(v["maxTokens"], 7);
    // The fold takes the line as the window it measures.
    assert_eq!(wanted(&[reply(Some(OPUS), 5), ours(OPUS, 400_000)]), None);
}

#[test]
fn the_wanted_model_is_the_newest_main_reply() {
    assert_eq!(wanted(&[]), None);
    assert_eq!(wanted(&[user("hi")]), None);
    // A reply that measured nothing is not one.
    assert_eq!(wanted(&[reply(Some(OPUS), 0)]), None);
    assert_eq!(wanted(&[user("hi"), reply(Some(SONNET), 5), reply(Some(OPUS), 5)]).as_deref(), Some(OPUS));
    // A subagent, a `<synthetic>` reply, one without usage, without a model or with a blank one: no move.
    let skipped = [subagent(SONNET), reply(Some("<synthetic>"), 5), reply(Some(SONNET), 0), reply(None, 5), reply(Some(" "), 5)];
    assert_eq!(wanted(&with(&[reply(Some(OPUS), 5)], &skipped)).as_deref(), Some(OPUS));
    // A null parent is the main thread; cache reads alone measure.
    let mut main = reply(Some(SONNET), 5);
    main["parent_tool_use_id"] = Value::Null;
    assert_eq!(wanted(&[reply(Some(OPUS), 5), main]).as_deref(), Some(SONNET));
    let cached = json!({"type": "assistant", "message": {"model": SONNET, "usage": {"cache_read_input_tokens": 9}}});
    assert_eq!(wanted(&[reply(Some(OPUS), 5), cached]).as_deref(), Some(SONNET));
    // No probe can take a model this long.
    assert_eq!(wanted(&[reply(Some(&"m".repeat(201)), 5)]), None);
    assert_eq!(wanted(&[reply(Some(&"m".repeat(200)), 5)]), Some("m".repeat(200)));
    // Lines that are no JSON or no UTF-8 are skipped.
    let mut bytes = lines(&[reply(Some(OPUS), 5)]).into_bytes();
    bytes.extend_from_slice(b"{\"type\":\"assistant\" torn\n\xff\xfe assistant\n");
    assert_eq!(wanted_model(&bytes[..]).unwrap().map(|w| w.model).as_deref(), Some(OPUS));
}

#[test]
fn a_window_measured_for_that_model_needs_no_line() {
    let base = [user("hi"), reply(Some(OPUS), 5)];
    let mut live = window(OPUS, json!(1_000_000));
    live["totalTokens"] = json!(72_102);
    live["categories"] = json!([{"name": "Messages", "tokens": 70_000}]);
    for record in [live, ours(OPUS, 400_000)] {
        assert_eq!(wanted(&with(&base, &[record.clone()])), None, "{record}");
    }
    // A record before the reply on the same model is the window too.
    assert_eq!(wanted(&[window(OPUS, json!(5)), reply(Some(OPUS), 5)]), None);
    let unusable = [json!(0), json!(-1), json!(1.5), json!("400000"), Value::Null, json!(9_007_199_254_740_992_u64)];
    for max in unusable {
        assert_eq!(wanted(&with(&base, &[window(OPUS, max.clone())])).as_deref(), Some(OPUS), "{max}");
    }
    let mut codex = window(OPUS, json!(5));
    codex["engine"] = json!("codex");
    let mut no_max = window(OPUS, json!(5));
    no_max.as_object_mut().unwrap().remove("maxTokens");
    let said = json!({"type": "user", "message": {"role": "user", "content": format!("why is {} here?", window_line(OPUS, 5))}});
    for other in [codex, no_max, window(" ", json!(5)), window(SONNET, json!(5)), said] {
        assert_eq!(wanted(&with(&base, &[other.clone()])).as_deref(), Some(OPUS), "{other}");
    }
}

#[test]
fn a_model_switch_wants_the_new_model() {
    let measured = [reply(Some(OPUS), 5), window(OPUS, json!(400_000))];
    assert_eq!(wanted(&measured), None);
    let switched = with(&measured, &[reply(Some(SONNET), 5)]);
    assert_eq!(wanted(&switched).as_deref(), Some(SONNET));
    assert_eq!(wanted(&with(&switched, &[ours(SONNET, 400_000)])), None);
    // An init names the window's model, over the replies.
    assert_eq!(wanted(&[init(SONNET), reply(Some(OPUS), 5)]).as_deref(), Some(SONNET));
    assert_eq!(wanted(&[init(SONNET), reply(Some(OPUS), 5), window(SONNET, json!(5))]), None);
    assert_eq!(wanted(&[init(SONNET), reply(Some(OPUS), 5), window(OPUS, json!(5))]).as_deref(), Some(SONNET));
    // Another init model drops the window; the same one keeps it.
    assert_eq!(wanted(&[init(OPUS), window(OPUS, json!(5)), init(SONNET)]).as_deref(), Some(SONNET));
    assert_eq!(wanted(&[init(OPUS), window(OPUS, json!(5)), init(OPUS)]), None);
    assert_eq!(wanted(&[init(OPUS), window(OPUS, json!(5)), init(SONNET), init(OPUS)]).as_deref(), Some(OPUS));
}

#[test]
fn a_fork_marker_or_a_codex_init_starts_a_new_window() {
    let source = [reply(Some(OPUS), 5), window(OPUS, json!(400_000))];
    let fork = json!({"type": crate::runs::fork::MARKER, "session_id": "s0"});
    assert_eq!(wanted(&with(&source, &[fork.clone()])), None);
    assert_eq!(wanted(&with(&source, &[fork, reply(Some(OPUS), 5)])).as_deref(), Some(OPUS));
    let codex = json!({"type": "system", "subtype": "init", "engine": "codex", "model": "gpt-x"});
    let live = json!({"type": "system", "subtype": "init", "contextStreamId": null, "model": OPUS});
    for phase in [codex, live] {
        assert_eq!(wanted(&with(&source, &[phase.clone()])), None, "{phase}");
        assert_eq!(wanted(&with(&source, &[phase.clone(), reply(Some(OPUS), 5)])).as_deref(), Some(OPUS), "{phase}");
    }
}

#[test]
fn the_config_dir_comes_from_the_transcript_path() {
    let root = PathBuf::from(if cfg!(windows) { r"C:\x" } else { "/x" });
    let home = root.join("home").join(".claude");
    let global = root.join("env-claude");
    let acct = root.join("app").join("claude-accounts").join("a1");
    let accounts = [root.join("app").join("claude-accounts").join("a0"), acct.clone()];
    // Puppeteer started with `CLAUDE_CONFIG_DIR=<global>`: `~/.claude` is another login.
    let of = |p: &Path| config_dir_of(p.to_str().unwrap(), Some(&home), Some(&global), &accounts);
    let file = |dir: &Path| dir.join("projects").join("-proj").join("s1.jsonl");
    assert_eq!(of(&file(&home)), Some(ConfigDir::Home));
    assert_eq!(of(&file(&global)), Some(ConfigDir::Default));
    assert_eq!(of(&file(&acct)), Some(ConfigDir::Account(acct.clone())));
    // Started without it: `~/.claude` is the login the CLI reads as is.
    assert_eq!(config_dir_of(file(&home).to_str().unwrap(), Some(&home), Some(&home), &accounts), Some(ConfigDir::Default));
    assert_eq!(config_dir_of(file(&home).to_str().unwrap(), None, None, &accounts), None);
    // A registered dir with a trailing separator is the same dir.
    let sep = PathBuf::from(format!("{}{}", acct.display(), std::path::MAIN_SEPARATOR));
    let found = config_dir_of(file(&acct).to_str().unwrap(), Some(&home), Some(&global), &[sep.clone()]);
    assert_eq!(found, Some(ConfigDir::Account(sep)));
    for bad in [
        file(&root.join("other")),
        acct.join("s1.jsonl"),
        acct.join("projects").join("s1.jsonl"),
        acct.join("history").join("-proj").join("s1.jsonl"),
        acct.join("projects").join("-proj").join("s1.json"),
        acct.join("projects").join("-proj").join("s1").join("subagents").join("a.jsonl"),
        PathBuf::from("projects").join("-proj").join("s1.jsonl"),
    ] {
        assert_eq!(of(&bad), None, "{}", bad.display());
    }
    assert_eq!(of(Path::new("")), None);
    assert_eq!(of(Path::new("  ")), None);
}

#[test]
fn the_cache_keeps_a_window_six_hours_and_a_failure_ten_minutes() {
    let mut cache = Cache::default();
    let now = Instant::now();
    let key = (ConfigDir::Default, OPUS.to_string());
    let failed = (ConfigDir::Default, SONNET.to_string());
    assert_eq!(cache.get(&key, now), None);
    cache.put(key.clone(), Ok(400_000), now);
    cache.put(failed.clone(), Err("timed out".into()), now);
    assert_eq!(cache.get(&key, now + Duration::from_secs(6 * 3600 - 1)), Some(Ok(400_000)));
    assert_eq!(cache.get(&key, now + Duration::from_secs(6 * 3600)), None);
    assert_eq!(cache.get(&failed, now + Duration::from_secs(599)), Some(Err("timed out".into())));
    assert_eq!(cache.get(&failed, now + Duration::from_secs(600)), None);
    // Another login is another key: `~/.claude` apart from the dir Puppeteer was started with.
    assert_eq!(cache.get(&(ConfigDir::Account("/a".into()), OPUS.to_string()), now), None);
    assert_eq!(cache.get(&(ConfigDir::Home, OPUS.to_string()), now), None);
}

#[test]
fn a_failed_append_is_cut_back() {
    let dir = std::env::temp_dir().join(format!("puppeteer-claude-window-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("run.log");
    fs::write(&path, "abc\n").unwrap();
    let mut file = OpenOptions::new().read(true).write(true).open(&path).unwrap();
    let half = |f: &mut File, b: &[u8]| -> io::Result<()> {
        f.write_all(&b[..b.len() / 2])?;
        Err(io::Error::other("disk full"))
    };
    let err = append_cut_back(&mut file, b"0123456789\n", half).unwrap_err();
    assert_eq!(err.to_string(), "disk full");
    assert_eq!(fs::read(&path).unwrap(), b"abc\n");
    append_cut_back(&mut file, b"x\n", |f, b| f.write_all(b)).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"abc\nx\n");
    // Never creates a log.
    let missing = dir.join("none.log");
    assert!(open_needing(&missing, false).unwrap().is_none());
    assert!(!missing.exists());
    let _ = fs::remove_dir_all(&dir);
}

/// The check and the append use one handle: a rebuild that replaces the log in between
/// keeps its own bytes (its sync decides again on them).
#[cfg(unix)]
#[test]
fn a_log_replaced_after_the_check_gets_no_line() {
    let dir = std::env::temp_dir().join(format!("puppeteer-claude-window-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("run.log");
    fs::write(&path, lines(&[reply(Some(OPUS), 5)])).unwrap();
    let (mut file, wanted) = open_needing(&path, false).unwrap().unwrap();
    assert_eq!(wanted, Wanted { model: OPUS.into(), ours: None });
    let rebuilt = lines(&[reply(Some(OPUS), 5), reply(Some(SONNET), 5)]);
    fs::write(dir.join("next.log"), &rebuilt).unwrap();
    fs::rename(dir.join("next.log"), &path).unwrap();
    append_line(&mut file, &window_line(OPUS, 400_000)).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), rebuilt);
    let _ = fs::remove_dir_all(&dir);
}

// ── The run log ───────────────────────────────────────────────────────────

pub(super) struct Fixture {
    pub(super) root: PathBuf,
    /// A Claude account's config dir, unique per test: its cache keys are this test's own.
    pub(super) acct: PathBuf,
    pub(super) cwd: String,
    pub(super) db: Db,
}

impl Fixture {
    pub(super) async fn new() -> Self {
        let root = std::env::temp_dir().join(format!("puppeteer-claude-window-{}", uuid::Uuid::new_v4()));
        let cwd = root.join("proj").to_str().unwrap().to_string();
        fs::create_dir_all(crate::data_root::get().runs_dir(&cwd)).unwrap();
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', ?, 'c')")
            .bind(&cwd)
            .execute(&db)
            .await
            .unwrap();
        let fx = Self { acct: root.join("acct"), root, cwd, db };
        fx.account("a1", &fx.acct).await;
        fx
    }

    pub(super) async fn account(&self, id: &str, dir: &Path) {
        sqlx::query("INSERT INTO claude_accounts (id, label, config_dir, created_at) VALUES (?, ?, ?, 'c')")
            .bind(id)
            .bind(id)
            .bind(dir.to_str().unwrap())
            .execute(&self.db)
            .await
            .unwrap();
    }

    pub(super) fn store(&self, acct: &Path) -> PathBuf {
        let store = acct.join("projects").join(encode_project_dir(&self.cwd));
        fs::create_dir_all(&store).unwrap();
        store
    }

    /// A finished Claude run of session `id`, its transcript in `acct`'s store, its log `log`.
    pub(super) async fn run(&self, id: &str, acct: &Path, mirrored: i64, log: &str) {
        let transcript = self.store(acct).join(format!("{id}.jsonl"));
        fs::write(&transcript, "{}\n").unwrap();
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, engine, session_id, transcript_path, created_at, mirrored)
             VALUES (?, 'p1', 'session', 'done', 'claude', ?, ?, 'c', ?)",
        )
        .bind(id)
        .bind(id)
        .bind(transcript.to_str().unwrap())
        .bind(mirrored)
        .execute(&self.db)
        .await
        .unwrap();
        fs::write(self.log(id), log).unwrap();
    }

    pub(super) fn log(&self, id: &str) -> PathBuf {
        crate::data_root::get().run_log(&self.cwd, id)
    }

    pub(super) fn read(&self, id: &str) -> String {
        fs::read_to_string(self.log(id)).unwrap()
    }

    pub(super) fn key(&self, model: &str) -> Key {
        (ConfigDir::Account(self.acct.clone()), model.to_string())
    }

    pub(super) fn clean(&self, ids: &[&str]) {
        for id in ids {
            let _ = fs::remove_file(self.log(id));
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub(super) type Asked = Arc<std::sync::Mutex<Vec<(ConfigDir, Vec<String>)>>>;

/// A probe answering `window` for every model, after `gate` when there is one.
pub(super) fn probe_answering(window: Result<u64, String>, gate: Option<Arc<Notify>>) -> (Probe, Asked) {
    let asked = Asked::default();
    let seen = asked.clone();
    let probe: Probe = Arc::new(move |ask: ProbeAsk| -> Pin<Box<dyn Future<Output = Answers> + Send>> {
        seen.lock().unwrap().push((ask.config.clone(), ask.models.clone()));
        let (window, gate) = (window.clone(), gate.clone());
        Box::pin(async move {
            if let Some(gate) = gate {
                gate.notified().await;
            }
            ask.models.into_iter().map(|m| (m, window.clone())).collect()
        })
    });
    (probe, asked)
}

pub(super) fn reader_with(probe: Probe) -> (Arc<Reader>, UnboundedReceiver<(String, String)>) {
    let (tx, rx) = unbounded_channel();
    let announce: Announce = Arc::new(move |project: &str, run: &str| {
        let _ = tx.send((project.to_string(), run.to_string()));
    });
    (Arc::new(Reader::new(probe, announce)), rx)
}

pub(super) fn asked_count(asked: &Asked) -> usize {
    asked.lock().unwrap().len()
}

pub(super) const OLD_LOG: &str = "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"hi\"}}\n";

pub(super) fn opus_log() -> String {
    format!("{OLD_LOG}{}\n", reply(Some(OPUS), 5))
}

#[tokio::test]
async fn ensure_appends_one_line_after_the_untouched_log_once() {
    let fx = Fixture::new().await;
    // The log does not end with a newline: one is added before the line.
    let old = format!("{OLD_LOG}{}", reply(Some(OPUS), 5));
    fx.run("r-append", &fx.acct, 1, &old).await;
    let (probe, asked) = probe_answering(Ok(1_000_000), None);
    let (reader, _rx) = reader_with(probe);
    reader.seed(fx.key(OPUS), Ok(400_000));
    assert!(reader.ensure(&fx.db, None, "r-append").await);
    let after = fs::read(fx.log("r-append")).unwrap();
    assert_eq!(after, format!("{old}\n{}\n", window_line(OPUS, 400_000)).into_bytes());
    // Twice changes nothing, nor does a line after ours.
    assert!(!reader.ensure(&fx.db, None, "r-append").await);
    assert_eq!(fs::read(fx.log("r-append")).unwrap(), after);
    let turn_end = format!("{}{{\"type\":\"_puppeteer_turn_end\"}}\n", String::from_utf8(after).unwrap());
    fs::write(fx.log("r-append"), &turn_end).unwrap();
    assert!(!reader.ensure(&fx.db, None, "r-append").await);
    assert_eq!(fx.read("r-append"), turn_end);
    // Our line for the old model last, the newest reply on another: the sync's check reads
    // the whole log and appends the new model's window.
    let stale = format!("{OLD_LOG}{}\n{}\n", reply(Some(SONNET), 5), window_line(OPUS, 400_000));
    fs::write(fx.log("r-append"), &stale).unwrap();
    reader.seed(fx.key(SONNET), Ok(1_000_000));
    assert!(reader.ensure(&fx.db, None, "r-append").await);
    assert_eq!(fx.read("r-append"), format!("{stale}{}\n", window_line(SONNET, 1_000_000)));
    assert_eq!(asked_count(&asked), 0);
    fx.clean(&["r-append"]);
}

#[tokio::test]
async fn after_sync_returns_before_the_probe_then_appends_and_announces() {
    let fx = Fixture::new().await;
    fx.run("r-bg", &fx.acct, 1, &opus_log()).await;
    let gate = Arc::new(Notify::new());
    let (probe, asked) = probe_answering(Ok(1_000_000), Some(gate.clone()));
    let (reader, mut rx) = reader_with(probe);
    let out = reader.after_sync(&fx.db, None, Ok(SyncOutcome::Updated("r-bg".into()))).await;
    assert!(matches!(out, Ok(SyncOutcome::Updated(ref id)) if id == "r-bg"));
    assert_eq!(fx.read("r-bg"), opus_log());
    gate.notify_one();
    let announced = tokio::time::timeout(Duration::from_secs(20), rx.recv()).await.unwrap();
    assert_eq!(announced, Some(("p1".to_string(), "r-bg".to_string())));
    assert_eq!(fx.read("r-bg"), format!("{}{}\n", opus_log(), window_line(OPUS, 1_000_000)));
    assert_eq!(*asked.lock().unwrap(), [(ConfigDir::Account(fx.acct.clone()), vec![OPUS.to_string()])]);
    // Nothing synced, nothing done; the outcome comes back as it was.
    assert!(matches!(reader.after_sync(&fx.db, None, Ok(SyncOutcome::Skipped)).await, Ok(SyncOutcome::Skipped)));
    assert!(matches!(reader.after_sync(&fx.db, None, Err("boom".into())).await, Err(e) if e == "boom"));
    fx.clean(&["r-bg"]);
}

#[tokio::test]
async fn a_cached_window_is_appended_inside_after_sync() {
    let fx = Fixture::new().await;
    fx.run("r-hit", &fx.acct, 1, &opus_log()).await;
    let (probe, asked) = probe_answering(Ok(1_000_000), None);
    let (reader, mut rx) = reader_with(probe);
    reader.seed(fx.key(OPUS), Ok(400_000));
    let out = reader.after_sync(&fx.db, None, Ok(SyncOutcome::Imported("r-hit".into()))).await;
    assert!(matches!(out, Ok(SyncOutcome::Imported(_))));
    assert_eq!(fx.read("r-hit"), format!("{}{}\n", opus_log(), window_line(OPUS, 400_000)));
    assert!(rx.try_recv().is_err());
    assert_eq!(asked_count(&asked), 0);
    fx.clean(&["r-hit"]);
}

#[tokio::test]
async fn two_runs_on_one_key_spawn_one_probe() {
    let fx = Fixture::new().await;
    fx.run("r-a", &fx.acct, 1, &opus_log()).await;
    fx.run("r-b", &fx.acct, 1, &opus_log()).await;
    let gate = Arc::new(Notify::new());
    let (probe, asked) = probe_answering(Ok(1_000_000), Some(gate.clone()));
    let (reader, _rx) = reader_with(probe);
    let (inline_a, task_a) = reader.ensure_or_spawn(&fx.db, None, "r-a").await;
    let (inline_b, task_b) = reader.ensure_or_spawn(&fx.db, None, "r-b").await;
    assert!(!inline_a && !inline_b);
    gate.notify_one();
    task_a.unwrap().await.unwrap();
    task_b.unwrap().await.unwrap();
    assert_eq!(asked_count(&asked), 1);
    for id in ["r-a", "r-b"] {
        assert_eq!(fx.read(id), format!("{}{}\n", opus_log(), window_line(OPUS, 1_000_000)), "{id}");
    }
    fx.clean(&["r-a", "r-b"]);
}

#[tokio::test]
async fn a_failed_probe_appends_nothing_and_is_not_retried() {
    let fx = Fixture::new().await;
    fx.run("r-fail", &fx.acct, 1, &opus_log()).await;
    let (probe, asked) = probe_answering(Err("not logged in".into()), None);
    let (reader, mut rx) = reader_with(probe);
    let (inline, task) = reader.ensure_or_spawn(&fx.db, None, "r-fail").await;
    assert!(!inline);
    task.unwrap().await.unwrap();
    assert_eq!(asked_count(&asked), 1);
    let (inline, task) = reader.ensure_or_spawn(&fx.db, None, "r-fail").await;
    assert!(!inline && task.is_none());
    assert!(reader.after_sync(&fx.db, None, Ok(SyncOutcome::Updated("r-fail".into()))).await.is_ok());
    assert_eq!(asked_count(&asked), 1);
    assert_eq!(fx.read("r-fail"), opus_log());
    assert!(rx.try_recv().is_err());
    fx.clean(&["r-fail"]);
}

#[tokio::test]
async fn a_run_without_a_known_store_or_a_log_is_not_probed() {
    let fx = Fixture::new().await;
    let unknown = fx.root.join("unknown");
    fx.run("r-unknown", &unknown, 1, &opus_log()).await;
    fx.run("r-nolog", &fx.acct, 1, &opus_log()).await;
    fs::remove_file(fx.log("r-nolog")).unwrap();
    fx.run("r-blank", &fx.acct, 1, &opus_log()).await;
    sqlx::query("UPDATE runs SET transcript_path = ' ' WHERE id = 'r-blank'").execute(&fx.db).await.unwrap();
    fx.run("r-codex", &fx.acct, 1, &opus_log()).await;
    sqlx::query("UPDATE runs SET engine = 'codex' WHERE id = 'r-codex'").execute(&fx.db).await.unwrap();
    let (probe, asked) = probe_answering(Ok(1_000_000), None);
    let (reader, _rx) = reader_with(probe);
    for id in ["r-unknown", "r-nolog", "r-blank", "r-codex"] {
        let (inline, task) = reader.ensure_or_spawn(&fx.db, None, id).await;
        assert!(!inline && task.is_none(), "{id}");
    }
    assert_eq!(asked_count(&asked), 0);
    assert!(!fx.log("r-nolog").exists());
    for id in ["r-unknown", "r-blank", "r-codex"] {
        assert_eq!(fx.read(id), opus_log(), "{id}");
    }
    fx.clean(&["r-unknown", "r-nolog", "r-blank", "r-codex"]);
}

/// A running, parked or registered run writes its own measurements: no line, inline,
/// in the background re-check or in the backfill. `sleep` stands in for the sidecar.
#[cfg(unix)]
#[tokio::test]
async fn a_running_held_or_registered_run_is_left_alone() {
    use crate::runs::stdin_writer::SidecarInput;
    use crate::runs::{LogBuf, RunHandles, TurnGate};
    use tokio::sync::Mutex;

    let fx = Fixture::new().await;
    for id in ["r-cw-running", "r-cw-held", "r-cw-reg", "r-cw-later"] {
        fx.run(id, &fx.acct, 1, &opus_log()).await;
    }
    sqlx::query("UPDATE runs SET status = 'running' WHERE id = 'r-cw-running'").execute(&fx.db).await.unwrap();
    crate::commands::transcript_baseline::hold("r-cw-held", 7);
    let registry = crate::runs::new_registry();
    let register = |id: &'static str| {
        let registry = registry.clone();
        async move {
            let mut child = tokio::process::Command::new("sleep")
                .arg("30")
                .stdin(std::process::Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .unwrap();
            let input = child.stdin.take().map(|w| SidecarInput::spawn(w, Box::new(|_| {})));
            let handles = RunHandles {
                proc: None,
                pgid: None,
                child,
                stdin: input,
                session_id: Arc::new(Mutex::new(None)),
                log_buf: Arc::new(Mutex::new(LogBuf::new())),
                broker_run: None,
                ssh_access: None,
                claude_account_id: None,
                codex_account_id: None,
                turn_gate: TurnGate::default(),
                generation: 0,
            };
            registry.lock().await.insert(id.to_string(), handles);
        }
    };
    register("r-cw-reg").await;
    let gate = Arc::new(Notify::new());
    let (probe, asked) = probe_answering(Ok(1_000_000), Some(gate.clone()));
    let (reader, mut rx) = reader_with(probe);
    for id in ["r-cw-running", "r-cw-held", "r-cw-reg"] {
        let (inline, task) = reader.ensure_or_spawn(&fx.db, Some(registry.clone()), id).await;
        assert!(!inline && task.is_none(), "{id}");
    }
    // Registered while its window was being probed: the re-check leaves it.
    let (_, task) = reader.ensure_or_spawn(&fx.db, Some(registry.clone()), "r-cw-later").await;
    register("r-cw-later").await;
    gate.notify_one();
    task.unwrap().await.unwrap();
    assert!(reader.backfill(&fx.db, &registry).await.is_empty());
    for id in ["r-cw-running", "r-cw-held", "r-cw-reg", "r-cw-later"] {
        assert_eq!(fx.read(id), opus_log(), "{id}");
    }
    assert!(rx.try_recv().is_err());
    assert_eq!(asked_count(&asked), 1);
    for (_, mut handles) in registry.lock().await.drain() {
        let _ = handles.child.kill().await;
    }
    fx.clean(&["r-cw-running", "r-cw-held", "r-cw-reg", "r-cw-later"]);
}

#[tokio::test]
async fn backfill_probes_once_per_config_dir_and_skips_unmirrored_runs() {
    let fx = Fixture::new().await;
    let other = fx.root.join("acct2");
    fx.account("a2", &other).await;
    let sonnet_log = format!("{OLD_LOG}{}\n", reply(Some(SONNET), 5));
    for id in ["b1", "b2", "b3"] {
        fx.run(id, &fx.acct, 1, &opus_log()).await;
    }
    fx.run("b4", &fx.acct, 1, &sonnet_log).await;
    fx.run("b5", &other, 1, &opus_log()).await;
    fx.run("b6", &fx.acct, 0, &opus_log()).await;
    let (probe, asked) = probe_answering(Ok(1_000_000), None);
    let (reader, mut rx) = reader_with(probe);
    let registry = crate::runs::new_registry();
    let mut appended = reader.backfill(&fx.db, &registry).await;
    appended.sort();
    let ids: Vec<&str> = appended.iter().map(|(p, r)| {
        assert_eq!(p, "p1");
        r.as_str()
    }).collect();
    assert_eq!(ids, ["b1", "b2", "b3", "b4", "b5"]);
    let mut calls = asked.lock().unwrap().clone();
    calls.sort_by_key(|(c, _)| c == &ConfigDir::Account(other.clone()));
    calls.iter_mut().for_each(|(_, models)| models.sort());
    assert_eq!(calls, [
        (ConfigDir::Account(fx.acct.clone()), vec![OPUS.to_string(), SONNET.to_string()]),
        (ConfigDir::Account(other.clone()), vec![OPUS.to_string()]),
    ]);
    assert_eq!(fx.read("b4"), format!("{sonnet_log}{}\n", window_line(SONNET, 1_000_000)));
    assert_eq!(fx.read("b6"), opus_log());
    // The caller announces what the backfill returns.
    assert!(rx.try_recv().is_err());
    let after: Vec<String> = ["b1", "b2", "b3", "b4", "b5"].iter().map(|id| fx.read(id)).collect();
    assert!(reader.backfill(&fx.db, &registry).await.is_empty());
    assert_eq!(asked_count(&asked), 2);
    assert_eq!(["b1", "b2", "b3", "b4", "b5"].map(|id| fx.read(id)).to_vec(), after);
    fx.clean(&["b1", "b2", "b3", "b4", "b5", "b6"]);
}
