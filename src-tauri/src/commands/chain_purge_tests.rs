use super::*;
use crate::commands::runs::{delete_run_tree, purge_project_runs, purge_run_tree, restore_run_inner, trash_run_tree};
use crate::commands::sessions::{encode_project_dir, upsert_claude_session_in, SyncOutcome};
use crate::runs::RunRegistry;
use serde_json::{json, Value};
use std::fs;

// --- Synthetic transcripts with the real shapes: the CLI ends the old file with
// `continued-in` followed by uuid-less metadata; the new file starts with copies of the
// old file's last records (`requestSessionId` = the old session).

fn at(minute: u32) -> String {
    format!("2026-12-23T10:{minute:02}:00.000Z")
}

/// Turn `n` of session `sid`: a prompt and its answer.
fn turn(cwd: &str, sid: &str, n: u32) -> Vec<Value> {
    vec![
        json!({"type": "user", "uuid": format!("u{n}"), "sessionId": sid, "cwd": cwd, "isSidechain": false,
               "timestamp": at(n * 2), "message": {"role": "user", "content": format!("prompt {n}")}}),
        json!({"type": "assistant", "uuid": format!("a{n}"), "sessionId": sid, "cwd": cwd, "isSidechain": false,
               "timestamp": at(n * 2 + 1),
               "message": {"role": "assistant", "model": "claude-opus-4", "content": [{"type": "text", "text": format!("answer {n}")}],
                           "usage": {"input_tokens": 10, "output_tokens": 1}}}),
    ]
}

/// The CLI's bookkeeping of a move: the record, then the metadata it writes after it.
fn moved(sid: &str, next: &str) -> Vec<Value> {
    vec![
        json!({"type": "continued-in", "timestamp": at(50), "sessionId": sid, "continuedInSessionId": next}),
        json!({"type": "last-prompt", "sessionId": sid, "lastPrompt": "x"}),
        json!({"type": "cost-state", "sessionId": sid, "costUsd": 0.1}),
    ]
}

/// The first records of `sid`'s file: copies of `records` of the session it continues.
fn copies(records: &[Value], sid: &str, from: &str) -> Vec<Value> {
    records
        .iter()
        .map(|r| {
            let mut r = r.clone();
            r["sessionId"] = json!(sid);
            r["requestSessionId"] = json!(from);
            r
        })
        .collect()
}

fn text(records: &[Value]) -> String {
    records.iter().map(|r| format!("{r}\n")).collect()
}

fn sid() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Project `p1` (a temp folder) and two account stores holding its sessions: the real
/// `~/.claude` is never used (its folder for this temp project does not exist).
struct Env {
    root: PathBuf,
    cwd: String,
    dirs: Vec<PathBuf>,
    db: SqlitePool,
    registry: RunRegistry,
}

impl Env {
    async fn new() -> Env {
        let root = std::env::temp_dir().canonicalize().unwrap().join(format!("puppeteer-chain-purge-{}", uuid::Uuid::new_v4()));
        let cwd = root.join("proj").to_str().unwrap().to_string();
        fs::create_dir_all(&cwd).unwrap();
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', ?, 'c')")
            .bind(&cwd)
            .execute(&db)
            .await
            .unwrap();
        let mut dirs = Vec::new();
        for n in 0..2 {
            let config = root.join(format!("account{n}"));
            let dir = config.join("projects").join(encode_project_dir(&cwd));
            fs::create_dir_all(&dir).unwrap();
            sqlx::query("INSERT INTO claude_accounts (id, label, config_dir, created_at) VALUES (?, ?, ?, 'c')")
                .bind(format!("acc{n}"))
                .bind(format!("account {n}"))
                .bind(config.to_str().unwrap())
                .execute(&db)
                .await
                .unwrap();
            dirs.push(dir);
        }
        Env { root, cwd, dirs, db, registry: crate::runs::new_registry() }
    }

    fn file(&self, store: usize, sid: &str) -> PathBuf {
        self.dirs[store].join(format!("{sid}.jsonl"))
    }

    fn folder(&self, store: usize, sid: &str) -> PathBuf {
        self.dirs[store].join(sid)
    }

    /// `sid`'s transcript in store 0.
    fn write(&self, sid: &str, records: &[Value]) {
        fs::write(self.file(0, sid), text(records)).unwrap();
    }

    /// `sid`'s transcript and its `<sid>/` folder in both stores.
    fn write_everywhere(&self, sid: &str, records: &[Value]) {
        for store in 0..2 {
            fs::write(self.file(store, sid), text(records)).unwrap();
            fs::create_dir_all(self.folder(store, sid)).unwrap();
            fs::write(self.folder(store, sid).join("agent.jsonl"), "{}\n").unwrap();
        }
    }

    async fn insert_run(&self, run_id: &str, sid: Option<&str>) {
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, engine, session_id, transcript_path, title_auto, created_at, mirrored) \
             VALUES (?, 'p1', 'session', 'done', 'claude', ?, ?, 1, 'c', 1)",
        )
        .bind(run_id)
        .bind(sid)
        .bind(sid.map(|s| self.file(0, s).to_str().unwrap().to_string()))
        .execute(&self.db)
        .await
        .unwrap();
    }

    async fn add_link(&self, run_id: &str, sid: &str) {
        let mut conn = self.db.acquire().await.unwrap();
        transcript_chain::append(&mut conn, run_id, sid, self.file(0, sid).to_str()).await.unwrap();
    }

    async fn exec(&self, sql: &str) {
        sqlx::query(sql).execute(&self.db).await.unwrap();
    }

    async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sql).fetch_one(&self.db).await.unwrap()
    }

    /// Tombstoned session ids (engine), sorted.
    async fn tombstones(&self) -> Vec<(String, String)> {
        sqlx::query_as("SELECT session_id, engine FROM deleted_sessions WHERE project_id = 'p1' ORDER BY session_id")
            .fetch_all(&self.db)
            .await
            .unwrap()
    }

    async fn sync(&self, sid: &str) -> SyncOutcome {
        upsert_claude_session_in(&self.db, "p1", "p", &self.cwd, &self.cwd, sid, &self.dirs, None, true).await.unwrap()
    }

    async fn collect(&self, run_id: &str) -> ChainPurge {
        let (sid, path): (Option<String>, Option<String>) =
            sqlx::query_as("SELECT session_id, transcript_path FROM runs WHERE id = ?").bind(run_id).fetch_one(&self.db).await.unwrap();
        collect(&self.db, run_id, "p1", "claude", sid.as_deref(), path.as_deref(), &self.cwd).await.unwrap()
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn tombstones_of(ids: &[&str]) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = ids.iter().map(|id| (id.to_string(), "claude".to_string())).collect();
    rows.sort();
    rows
}

/// Run `r1` holding B with chain [A]: A was continued in B; both files (and `<sid>/`
/// folders) in both stores.
async fn chain_run(env: &Env) -> (String, String) {
    let (a, b) = (sid(), sid());
    env.write_everywhere(&a, &[turn(&env.cwd, &a, 1), moved(&a, &b)].concat());
    env.write_everywhere(&b, &turn(&env.cwd, &b, 2));
    env.insert_run("r1", Some(&b)).await;
    env.add_link("r1", &a).await;
    (a, b)
}

// --- T1: what a purge covers.

/// A → B → C on disk after the card's last sync (it holds A): B and C are found in order;
/// C held by another card stops the walk before it.
#[tokio::test]
async fn the_walk_finds_every_successor_and_stops_at_one_another_card_holds() {
    let env = Env::new().await;
    let (a, b, c) = (sid(), sid(), sid());
    env.write(&a, &[turn(&env.cwd, &a, 1), moved(&a, &b)].concat());
    env.write(&b, &[turn(&env.cwd, &b, 2), moved(&b, &c)].concat());
    env.write(&c, &turn(&env.cwd, &c, 3));
    env.insert_run("r1", Some(&a)).await;

    let purge = env.collect("r1").await;
    assert_eq!(purge.successors, vec![b.clone(), c.clone()]);
    assert_eq!(purge.links().count(), 0);

    env.insert_run("r2", Some(&c)).await;
    assert_eq!(env.collect("r1").await.successors, vec![b.clone()]);

    // Held as an earlier file of another card's chain: the same.
    env.exec("UPDATE runs SET session_id = 'other' WHERE id = 'r2'").await;
    env.add_link("r2", &b).await;
    assert!(env.collect("r1").await.successors.is_empty());
}

/// B's file not on disk: B is named by A's record, so it is still found; the walk ends there.
/// A record naming a session already met ends it too.
#[tokio::test]
async fn the_walk_ends_at_a_missing_file_or_a_loop() {
    let env = Env::new().await;
    let (a, b) = (sid(), sid());
    env.write(&a, &[turn(&env.cwd, &a, 1), moved(&a, &b)].concat());
    env.insert_run("r1", Some(&a)).await;
    assert_eq!(env.collect("r1").await.successors, vec![b.clone()]);

    env.write(&b, &[turn(&env.cwd, &b, 2), moved(&b, &a)].concat());
    assert_eq!(env.collect("r1").await.successors, vec![b]);
}

/// Another engine, no session, or an earlier id that is not a plain one: nothing to add.
#[tokio::test]
async fn another_engine_or_a_non_plain_link_adds_nothing() {
    let env = Env::new().await;
    let (a, b) = chain_run(&env).await;
    let codex = collect(&env.db, "r1", "p1", "codex", Some(&b), None, &env.cwd).await.unwrap();
    assert_eq!((codex.links().count(), codex.successors.len()), (0, 0));
    let none = collect(&env.db, "r1", "p1", "claude", None, None, &env.cwd).await.unwrap();
    assert_eq!(none.links().count(), 0);

    env.add_link("r1", "../escape").await;
    let purge = env.collect("r1").await;
    assert_eq!(purge.links().map(|(id, _)| id.to_string()).collect::<Vec<_>>(), vec![a]);
}

// --- T2: through the purge entry points and the sync.

/// Purge of a chain run: A and B tombstoned, every file of both sessions gone from both
/// stores, an unremovable one reported, no chain row left.
#[tokio::test]
async fn purging_a_chain_run_deletes_every_session_of_it() {
    let env = Env::new().await;
    let (a, b) = chain_run(&env).await;
    // A `<sid>/` folder whose file cannot be removed.
    let locked = env.folder(1, &b);
    let mut perms = fs::metadata(&locked).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&locked, perms.clone()).unwrap();

    trash_run_tree(&env.db, &env.registry, None, "r1", "2026-12-23T00:00:00+00:00").await.unwrap();
    let outcome = purge_run_tree(&env.db, &env.registry, None, "r1").await.unwrap();

    assert_eq!(env.tombstones().await, tombstones_of(&[&a, &b]));
    assert_eq!(env.count("SELECT COUNT(*) FROM run_transcript_chain").await, 0);
    assert_eq!(env.count("SELECT COUNT(*) FROM runs").await, 0);
    for s in [&a, &b] {
        for store in 0..2 {
            assert!(!env.file(store, s).exists(), "{s} file left in store {store}");
            if env.folder(store, s) != locked {
                assert!(!env.folder(store, s).exists(), "{s} folder left in store {store}");
            }
        }
    }
    // Windows does not stop removing a file in a read-only folder: nothing is left there.
    let blocked = locked.exists();
    assert!(blocked || cfg!(windows));
    if blocked {
        assert_eq!(outcome.leftover_files, vec![locked.to_string_lossy().into_owned()]);
        perms.set_readonly(false);
        fs::set_permissions(&locked, perms).unwrap();
    }
}

/// A fork not started yet copies the session at its first resume: every file of the chain
/// stays, the tombstones are written.
#[tokio::test]
async fn a_waiting_fork_keeps_every_file_of_the_chain() {
    let env = Env::new().await;
    let (a, b) = chain_run(&env).await;
    env.insert_run("fork", None).await;
    env.exec("UPDATE runs SET forked_from_run_id = 'r1', mirrored = 0 WHERE id = 'fork'").await;

    purge_run_tree(&env.db, &env.registry, None, "r1").await.unwrap();

    assert_eq!(env.tombstones().await, tombstones_of(&[&a, &b]));
    for s in [&a, &b] {
        for store in 0..2 {
            assert!(env.file(store, s).exists() && env.folder(store, s).exists(), "{s} removed from store {store}");
        }
    }
}

/// The card holds A; the CLI continued A in B after the last sync. Purge: A and B
/// tombstoned, A's file removed, B's kept. B never becomes a card, not even when it grows.
#[tokio::test]
async fn a_successor_the_card_never_showed_is_tombstoned_and_kept() {
    let env = Env::new().await;
    let (a, b) = (sid(), sid());
    let a_turn = turn(&env.cwd, &a, 1);
    env.write(&a, &a_turn);
    env.insert_run("r1", Some(&a)).await;
    assert!(matches!(env.sync(&a).await, SyncOutcome::Updated(_)));
    env.write(&a, &[a_turn.clone(), moved(&a, &b)].concat());
    let b_records = [copies(&a_turn, &b, &a), turn(&env.cwd, &b, 2)].concat();
    env.write(&b, &b_records);

    purge_run_tree(&env.db, &env.registry, None, "r1").await.unwrap();
    assert_eq!(env.tombstones().await, tombstones_of(&[&a, &b]));
    assert!(!env.file(0, &a).exists());
    assert!(env.file(0, &b).exists());

    assert!(matches!(env.sync(&b).await, SyncOutcome::Skipped));
    env.write(&b, &[b_records, turn(&env.cwd, &b, 3)].concat());
    assert!(matches!(env.sync(&b).await, SyncOutcome::Skipped));
    assert_eq!(env.count("SELECT COUNT(*) FROM runs").await, 0);
}

/// A was purged but its file is still on disk and names B: B, continued from A, is
/// tombstoned and never a card. Without the record naming B it is imported as before.
#[tokio::test]
async fn a_session_continued_from_a_deleted_one_is_tombstoned() {
    for confirmed in [false, true] {
        let env = Env::new().await;
        let (a, b) = (sid(), sid());
        let a_turn = turn(&env.cwd, &a, 1);
        env.write(&b, &[copies(&a_turn, &b, &a), turn(&env.cwd, &b, 2)].concat());
        tombstone(&env.db, "p1", &a).await.unwrap();
        let a_file = if confirmed { [a_turn, moved(&a, &b)].concat() } else { a_turn };
        env.write(&a, &a_file);

        let outcome = env.sync(&b).await;
        if confirmed {
            assert!(matches!(outcome, SyncOutcome::Skipped));
            assert_eq!(env.count("SELECT COUNT(*) FROM runs").await, 0);
            assert_eq!(env.tombstones().await, tombstones_of(&[&a, &b]));
        } else {
            assert!(matches!(outcome, SyncOutcome::Imported(_)));
            assert_eq!(env.tombstones().await, tombstones_of(&[&a]));
        }
    }
}

/// The card holding A is in the Trash when the CLI continues A in B: B joins it (no new
/// visible card); restored, the card holds B with chain [A] and shows B's turns.
#[tokio::test]
async fn a_trashed_card_follows_its_continuation_and_comes_back_whole() {
    let env = Env::new().await;
    let (a, b) = (sid(), sid());
    let a_turn = turn(&env.cwd, &a, 1);
    env.write(&a, &a_turn);
    env.insert_run("r1", Some(&a)).await;
    assert!(matches!(env.sync(&a).await, SyncOutcome::Updated(_)));
    trash_run_tree(&env.db, &env.registry, None, "r1", "2026-12-23T00:00:00+00:00").await.unwrap();

    env.write(&a, &[a_turn.clone(), moved(&a, &b)].concat());
    env.write(&b, &[copies(&a_turn, &b, &a), turn(&env.cwd, &b, 2)].concat());
    assert!(matches!(env.sync(&b).await, SyncOutcome::Updated(id) if id == "r1"));
    assert_eq!(env.count("SELECT COUNT(*) FROM runs WHERE deleted_at IS NULL").await, 0);
    assert_eq!(env.count("SELECT COUNT(*) FROM runs").await, 1);
    assert!(env.tombstones().await.is_empty());

    restore_run_inner(&env.db, "r1").await.unwrap();
    let (head, live): (Option<String>, bool) =
        sqlx::query_as("SELECT session_id, deleted_at IS NULL FROM runs WHERE id = 'r1'").fetch_one(&env.db).await.unwrap();
    assert_eq!((head.as_deref(), live), (Some(b.as_str()), true));
    let chain: Vec<String> = transcript_chain::links(&env.db, "r1").await.unwrap().into_iter().map(|l| l.session_id).collect();
    assert_eq!(chain, vec![a]);
    let log = fs::read_to_string(crate::data_root::get().run_log(&env.cwd, "r1")).unwrap();
    assert!(log.contains("prompt 1") && log.contains("prompt 2"), "{log}");
}

/// Project purge and the stats delete tombstone the whole chain too (Trash auto-cleanup
/// purges through `purge_run_tree`, covered above).
#[tokio::test]
async fn every_purge_entry_point_tombstones_the_chain() {
    for project_purge in [true, false] {
        let env = Env::new().await;
        let (a, b) = chain_run(&env).await;
        if project_purge {
            purge_project_runs(&env.db, &env.registry, None, "p1").await.unwrap();
        } else {
            delete_run_tree(&env.db, &env.registry, None, "r1").await.unwrap();
        }
        assert_eq!(env.tombstones().await, tombstones_of(&[&a, &b]), "project purge: {project_purge}");
        assert!(!env.file(0, &a).exists());
    }
}

/// A Claude sync in progress holds the purge back (and a purge holds back the syncs that
/// start after it) until the tombstones are written: no sync sees the card gone while
/// its sessions are not tombstoned yet.
#[tokio::test]
async fn a_purge_waits_for_a_sync_in_progress() {
    let env = Env::new().await;
    let (a, b) = chain_run(&env).await;
    let syncing = crate::commands::session_continuation::sync_guard().await;
    let mut purge = Box::pin(purge_run_tree(&env.db, &env.registry, None, "r1"));
    let waited = tokio::time::timeout(std::time::Duration::from_millis(200), &mut purge).await;
    assert!(waited.is_err(), "the purge ran during a sync");
    assert_eq!(env.count("SELECT COUNT(*) FROM runs").await, 1);
    assert!(env.tombstones().await.is_empty());

    drop(syncing);
    purge.await.unwrap();
    assert_eq!(env.tombstones().await, tombstones_of(&[&a, &b]));
}

/// A chain tombstone cannot be written: the whole purge rolls back, the head's tombstone
/// too, and the files stay. No card goes without every tombstone of its chain.
#[tokio::test]
async fn a_refused_chain_tombstone_rolls_the_purge_back() {
    let env = Env::new().await;
    let (a, _b) = chain_run(&env).await;
    env.exec(&format!(
        "CREATE TRIGGER refuse_tombstone BEFORE INSERT ON deleted_sessions WHEN NEW.session_id = '{a}' \
         BEGIN SELECT RAISE(ABORT, 'refused'); END"
    ))
    .await;

    let err = delete_run_tree(&env.db, &env.registry, None, "r1").await.unwrap_err();
    assert!(err.contains("refused"), "{err}");
    assert_eq!(env.count("SELECT COUNT(*) FROM runs").await, 1);
    assert_eq!(env.count("SELECT COUNT(*) FROM run_transcript_chain").await, 1);
    assert!(env.tombstones().await.is_empty());
    assert!(env.file(0, &a).exists());
}
