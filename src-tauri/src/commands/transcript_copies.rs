//! Which copy of a session's transcript is the full one, when a session lives in several
//! stores (`~/.claude/projects/…` and each account profile it resumed under, RT-01).
//!
//! Copies are told apart by content, never by mtime: a process can append a few metadata
//! lines (`last-prompt`, `ai-title`, `cost-state`, … — no `uuid`) to an old copy, which makes
//! it look newest while it lacks the latest turns. Choosing or copying by mtime then dropped
//! those turns from the copy the CLI resumes from (CA-54).
//!
//! - Order of two copies: their sequences of entry `uuid`s ([`compare`]). Metadata lines carry
//!   none and sit anywhere in the file, so two copies of the same history still compare equal.
//! - Which copy to read: the one whose last entry is later ([`is_later`]) — cheap, the tail only.
//! - Overwriting a copy: only when it is the start of the other ([`should_refresh`]); two
//!   diverged copies are both kept, with a `transcript_diverged` warning.
//!
//! Codex rollouts (CA-55) carry no `uuid`; Codex only appends to them, so their order is
//! byte for byte ([`rollout_should_refresh`], [`rollout_is_later`]).

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use chrono::{DateTime, FixedOffset};
use serde::Deserialize;

/// How far from the end [`last_entry_at`] looks before reading the whole file.
const TAIL_BYTES: u64 = 256 * 1024;

/// How copy `a` relates to copy `b`, by entry `uuid`s.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Order {
    Same,
    /// `a` is the start of `b`: `b` has every entry of `a`, in order, plus later ones.
    Behind,
    /// `b` is the start of `a`.
    Ahead,
    /// Each has entries the other lacks (`a_only`, `b_only` counted by `uuid`).
    Diverged { a_only: usize, b_only: usize },
}

/// The fields of a transcript line the transcript modules read (here and
/// `transcript_chain`); the rest is skipped unparsed.
#[derive(Deserialize)]
pub(super) struct Head {
    pub(super) uuid: Option<String>,
    timestamp: Option<String>,
}

pub(super) fn head(line: &[u8]) -> Option<Head> {
    serde_json::from_slice(line).ok()
}

/// The entry `uuid`s of a transcript, in line order. Lines without one (metadata) and
/// lines that are not JSON are skipped.
pub(crate) fn entry_ids(path: &Path) -> io::Result<Vec<String>> {
    let mut ids = Vec::new();
    for line in BufReader::new(File::open(path)?).split(b'\n') {
        if let Some(id) = head(&line?).and_then(|h| h.uuid) {
            ids.push(id);
        }
    }
    Ok(ids)
}

/// How copy `a` relates to copy `b` (see [`Order`]).
pub(crate) fn compare(a: &Path, b: &Path) -> io::Result<Order> {
    let (a, b) = (entry_ids(a)?, entry_ids(b)?);
    Ok(if a == b {
        Order::Same
    } else if b.starts_with(&a) {
        Order::Behind
    } else if a.starts_with(&b) {
        Order::Ahead
    } else {
        let (sa, sb): (HashSet<_>, HashSet<_>) = (a.iter().collect(), b.iter().collect());
        Order::Diverged { a_only: sa.difference(&sb).count(), b_only: sb.difference(&sa).count() }
    })
}

/// The `timestamp` of the last entry (line with a `uuid`) of a transcript. Reads the last
/// [`TAIL_BYTES`] first, the whole file when no entry ends there. `None` when it has none.
pub(crate) fn last_entry_at(path: &Path) -> Option<DateTime<FixedOffset>> {
    last_at(path, true)
}

/// The last `timestamp` of a file, from lines with a `uuid` only when `entries_only`.
fn last_at(path: &Path, entries_only: bool) -> Option<DateTime<FixedOffset>> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    if len > TAIL_BYTES {
        file.seek(SeekFrom::Start(len - TAIL_BYTES)).ok()?;
        let mut tail = Vec::new();
        file.by_ref().read_to_end(&mut tail).ok()?;
        // The window starts mid-line: its first piece is not a whole line.
        let whole = tail.iter().position(|b| *b == b'\n').map_or(&[][..], |at| &tail[at + 1..]);
        if let Some(at) = last_stamp(whole, entries_only) {
            return Some(at);
        }
        file.seek(SeekFrom::Start(0)).ok()?;
    }
    let mut all = Vec::new();
    file.read_to_end(&mut all).ok()?;
    last_stamp(&all, entries_only)
}

fn last_stamp(lines: &[u8], entries_only: bool) -> Option<DateTime<FixedOffset>> {
    lines.split(|b| *b == b'\n').rev().find_map(|line| {
        let h = head(line).filter(|h| !entries_only || h.uuid.is_some())?;
        DateTime::parse_from_rfc3339(h.timestamp.as_deref()?).ok()
    })
}

/// Copy `a` ends with a later entry than copy `b`. Equal or unknown: `false`, so the
/// caller keeps the copy it already follows.
pub(crate) fn is_later(a: &Path, b: &Path) -> bool {
    match (last_entry_at(a), last_entry_at(b)) {
        (Some(a), Some(b)) => a > b,
        (Some(_), None) => true,
        _ => false,
    }
}

/// Whether `dest` may be overwritten with `live`: only when `dest` is the start of `live`
/// (an older state of the same session). A `dest` with entries `live` lacks is kept; when
/// both have entries of their own, a `transcript_diverged` warning names them.
pub(crate) fn should_refresh(live: &Path, dest: &Path) -> bool {
    match compare(dest, live) {
        Ok(Order::Behind) => true,
        Ok(Order::Diverged { a_only, b_only }) => {
            warn_diverged("claude", live, dest, b_only, a_only);
            false
        }
        Ok(_) => false,
        Err(e) => {
            tracing::warn!(event = "transcript_compare_failed", live = %live.display(), dest = %dest.display(), error = %e);
            false
        }
    }
}

/// Both copies have entries (Codex: lines) of their own: neither is overwritten. Every
/// watcher batch and reconcile compares the pair again, so only the first report of an
/// app run is a warning; the repeats are debug lines.
fn warn_diverged(engine: &str, live: &Path, dest: &Path, live_only: usize, dest_only: usize) {
    let first = first_report(live, dest);
    let (live, dest) = (live.display(), dest.display());
    if first {
        tracing::warn!(event = "transcript_diverged", engine, %live, %dest, live_only, dest_only);
    } else {
        tracing::debug!(event = "transcript_diverged", engine, %live, %dest, live_only, dest_only);
    }
}

/// `true` the first time this app run reports the pair `a`, `b` (in either order).
fn first_report(a: &Path, b: &Path) -> bool {
    static SEEN: OnceLock<Mutex<HashSet<(PathBuf, PathBuf)>>> = OnceLock::new();
    let pair = if a <= b { (a.to_path_buf(), b.to_path_buf()) } else { (b.to_path_buf(), a.to_path_buf()) };
    // A poisoned lock only costs the dedupe: report.
    SEEN.get_or_init(Default::default).lock().map_or(true, |mut seen| seen.insert(pair))
}

/// How rollout `a` relates to rollout `b`, byte for byte. Diverged counts the lines
/// after the lines they share.
fn rollout_order(a: &Path, b: &Path) -> io::Result<Order> {
    let (a, b) = (std::fs::read(a)?, std::fs::read(b)?);
    Ok(if a == b {
        Order::Same
    } else if b.starts_with(&a) {
        Order::Behind
    } else if a.starts_with(&b) {
        Order::Ahead
    } else {
        let lines = |v: &[u8]| v.split(|c| *c == b'\n').filter(|l| !l.is_empty()).count();
        let shared = a.split(|c| *c == b'\n').zip(b.split(|c| *c == b'\n')).take_while(|(x, y)| x == y).count();
        Order::Diverged { a_only: lines(&a).saturating_sub(shared), b_only: lines(&b).saturating_sub(shared) }
    })
}

/// Whether Codex rollout `dest` may be overwritten with `live`: only when `dest` is a
/// byte-for-byte start of `live` (CA-55). Diverged rollouts are both kept, with a warning.
pub(crate) fn rollout_should_refresh(live: &Path, dest: &Path) -> bool {
    match rollout_order(dest, live) {
        Ok(Order::Behind) => true,
        Ok(Order::Diverged { a_only, b_only }) => {
            warn_diverged("codex", live, dest, b_only, a_only);
            false
        }
        _ => false,
    }
}

/// Rollout `a` is the one to read rather than `b`: the full one of a start / full pair;
/// of two diverged ones, the one whose last line is later (with a warning). Equal or
/// unreadable: `false`, so the caller keeps the rollout it already has.
pub(crate) fn rollout_is_later(a: &Path, b: &Path) -> bool {
    match rollout_order(a, b) {
        Ok(Order::Ahead) => true,
        Ok(Order::Diverged { a_only, b_only }) => {
            let later = match (last_at(a, false), last_at(b, false)) {
                (Some(x), Some(y)) => x > y,
                (Some(_), None) => true,
                _ => false,
            };
            let (kept, other, kept_only, other_only) = if later { (a, b, a_only, b_only) } else { (b, a, b_only, a_only) };
            warn_diverged("codex", kept, other, kept_only, other_only);
            later
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::sessions::pick_claude_transcript;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("puppeteer-copies-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// One conversation entry of a session run in `cwd`, at minute `min` of 05:00Z.
    fn entry_in(cwd: &str, id: &str, min: u32) -> String {
        let line = serde_json::json!({"type": "assistant", "uuid": id, "cwd": cwd,
            "timestamp": format!("2026-11-26T05:{min:02}:00.000Z"), "message": {"role": "assistant", "content": format!("turn {id}")}});
        format!("{line}\n")
    }

    fn entry(id: &str, min: u32) -> String {
        entry_in("/proj", id, min)
    }

    /// A metadata line: no `uuid`.
    fn meta(kind: &str) -> String {
        format!(r#"{{"type":"{kind}","sessionId":"s1"}}"#) + "\n"
    }

    fn write(path: &Path, body: &str, secs_ago: u64) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
        let at = std::time::SystemTime::now() - std::time::Duration::from_secs(secs_ago);
        File::options().write(true).open(path).unwrap().set_modified(at).unwrap();
    }

    /// The stale copy A (`~/.claude`) and the full copy B (account): A is B's start plus a
    /// metadata tail, and was written last.
    fn stale_and_full(root: &Path) -> (PathBuf, PathBuf) {
        let a = root.join("home").join("s1.jsonl");
        let b = root.join("account").join("s1.jsonl");
        write(&b, &(entry("e1", 0) + &entry("e2", 1) + &meta("session-owner") + &entry("e3", 2)), 600);
        write(&a, &(entry("e1", 0) + &entry("e2", 1) + &meta("cost-state") + &meta("last-prompt")), 0);
        (a, b)
    }

    #[test]
    fn u1_a_start_with_other_metadata_is_behind() {
        let root = temp_dir("u1");
        let (a, b) = stale_and_full(&root);
        assert_eq!(compare(&a, &b).unwrap(), Order::Behind);
        assert_eq!(compare(&b, &a).unwrap(), Order::Ahead);
        assert_eq!(compare(&b, &b).unwrap(), Order::Same);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn u2_copies_with_their_own_entries_diverge() {
        let root = temp_dir("u2");
        let (a, b) = (root.join("a.jsonl"), root.join("b.jsonl"));
        write(&a, &(entry("e1", 0) + &entry("e2", 1) + &entry("x", 2)), 0);
        write(&b, &(entry("e1", 0) + &entry("e2", 1) + &entry("y", 3) + &entry("z", 4)), 0);
        assert_eq!(compare(&a, &b).unwrap(), Order::Diverged { a_only: 1, b_only: 2 });
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn u3_last_entry_at_skips_trailing_metadata() {
        let root = temp_dir("u3");
        let (a, b) = stale_and_full(&root);
        let at = |m: u32| DateTime::parse_from_rfc3339(&format!("2026-11-26T05:{m:02}:00Z")).ok();
        assert_eq!(last_entry_at(&a), at(1));
        assert_eq!(last_entry_at(&b), at(2));
        // An entry further back than the tail window is still found.
        let big = root.join("big.jsonl");
        write(&big, &(entry("e1", 7) + &meta("pad").repeat(TAIL_BYTES as usize / 20)), 0);
        assert_eq!(last_entry_at(&big), at(7));
        assert_eq!(last_entry_at(&root.join("none.jsonl")), None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn u4_a_stale_live_copy_never_refreshes_the_full_one() {
        let root = temp_dir("u4");
        let (a, b) = stale_and_full(&root);
        assert!(!should_refresh(&a, &b));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_diverged_pair_is_reported_once_per_app_run() {
        let root = temp_dir("once");
        let (a, b, c) = (root.join("a.jsonl"), root.join("b.jsonl"), root.join("c.jsonl"));
        assert!(first_report(&a, &b));
        assert!(!first_report(&a, &b));
        assert!(!first_report(&b, &a));
        assert!(first_report(&a, &c));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn u5_a_full_live_copy_refreshes_its_start() {
        let root = temp_dir("u5");
        let (a, b) = stale_and_full(&root);
        assert!(should_refresh(&b, &a));
        // Diverged or equal: never.
        let x = root.join("x.jsonl");
        write(&x, &(entry("e1", 0) + &entry("x", 5)), 0);
        assert!(!should_refresh(&x, &b) && !should_refresh(&b, &x));
        assert!(!should_refresh(&b, &b));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn p1_a_stale_copy_changing_is_ignored() {
        let root = temp_dir("p1");
        let (a, b) = stale_and_full(&root);
        let dirs = [root.join("home"), root.join("account")];
        assert_eq!(pick_claude_transcript(&dirs, "s1", Some(&b), Some(&a)), None);
        assert_eq!(pick_claude_transcript(&dirs, "s1", Some(&b), Some(&b)), Some(b.clone()));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn p2_a_run_on_the_stale_copy_moves_to_the_full_one() {
        let root = temp_dir("p2");
        let (a, b) = stale_and_full(&root);
        let dirs = [root.join("home"), root.join("account")];
        assert_eq!(pick_claude_transcript(&dirs, "s1", Some(&a), None), Some(b.clone()));
        assert_eq!(pick_claude_transcript(&dirs, "s1", None, None), Some(b));
        let _ = std::fs::remove_dir_all(root);
    }

    /// A project at `cwd` with a finished session run `r1` that follows `tracked`, fully mirrored.
    async fn run_db(cwd: &str, tracked: &Path) -> sqlx::SqlitePool {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', ?, 'c')")
            .bind(cwd)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, engine, session_id, transcript_path, transcript_synced_size, title, title_auto, created_at)
             VALUES ('r1', 'p1', 'session', 'done', 'claude', 's1', ?, ?, 't', 0, 'c')",
        )
        .bind(tracked.to_str().unwrap())
        .bind(std::fs::metadata(tracked).unwrap().len() as i64)
        .execute(&db)
        .await
        .unwrap();
        db
    }

    #[tokio::test]
    async fn r4_a_forced_resync_reads_the_later_diverged_copy_and_writes_neither() {
        use crate::commands::run_resync::{resync, Stores};
        use crate::commands::sessions::{parse_transcript, upsert_session_run_core, SyncOutcome};
        let root = temp_dir("r4");
        let cwd = root.join("proj").to_string_lossy().into_owned();
        let log = root.join("proj/.puppeteer/runs/r1.log");
        std::fs::create_dir_all(log.parent().unwrap()).unwrap();
        let e = |id: &str, min: u32| entry_in(&cwd, id, min);
        let (home, account) = (root.join("home"), root.join("account"));
        let (later, tracked) = (home.join("s1.jsonl"), account.join("s1.jsonl"));
        let (later_body, tracked_body) = (e("e1", 0) + &e("h1", 9), e("e1", 0) + &e("a1", 1));
        write(&later, &later_body, 600);
        write(&tracked, &tracked_body, 0);
        let db = run_db(&cwd, &tracked).await;
        std::fs::write(&log, "old log\n").unwrap();

        // The watcher never rebuilds the log from a diverged copy.
        let watched = upsert_session_run_core(&db, "p1", "p", &cwd, &cwd, "s1", "claude", &later, parse_transcript, true, false).await;
        assert!(matches!(watched, Ok(SyncOutcome::Skipped)));
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "old log\n");

        // An explicit Re-sync does, from the copy with the later last entry; no transcript is written.
        let stores = Stores { claude_dirs: vec![home, account], codex_roots: Vec::new() };
        let out = resync(&db, &crate::runs::new_registry(), "r1", &stores).await.unwrap();
        assert_eq!(out.transcript_path, later.to_string_lossy());
        assert!(std::fs::read_to_string(&log).unwrap().contains("turn h1"));
        assert_eq!(std::fs::read_to_string(&later).unwrap(), later_body);
        assert_eq!(std::fs::read_to_string(&tracked).unwrap(), tracked_body);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn a_resume_under_a_new_account_copies_the_full_copy_not_the_tracked_short_one() {
        use crate::commands::runs::mirror_claude_transcript_for_account;
        let root = temp_dir("new-account");
        let project = root.join("proj").to_string_lossy().into_owned();
        let encoded = crate::commands::sessions::encode_project_dir(&project);
        let (short_acct, full_acct, new_acct) = (root.join("a"), root.join("b"), root.join("c"));
        let (short, full) = (short_acct.join("projects").join(&encoded).join("s1.jsonl"), full_acct.join("projects").join(&encoded).join("s1.jsonl"));
        let full_body = entry("e1", 0) + &entry("e2", 1);
        write(&full, &full_body, 600);
        write(&short, &(entry("e1", 0) + &meta("cost-state")), 0);
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::query("CREATE TABLE claude_accounts (config_dir TEXT)").execute(&db).await.unwrap();
        for dir in [&short_acct, &full_acct, &new_acct] {
            sqlx::query("INSERT INTO claude_accounts VALUES (?)").bind(dir.to_str().unwrap()).execute(&db).await.unwrap();
        }

        // The run still tracks the short copy (it was never reconciled): the new profile gets the full one.
        let dest = mirror_claude_transcript_for_account(&db, &project, "s1", short.to_str(), new_acct.to_str())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(dest, new_acct.join("projects").join(&encoded).join("s1.jsonl"));
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), full_body);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn r5_a_run_on_the_stale_copy_is_rebuilt_from_the_full_one_never_from_a_diverged_one() {
        use crate::commands::sessions::{parse_transcript, upsert_session_run_core, SyncOutcome};
        let root = temp_dir("r5");
        let cwd = root.join("proj").to_string_lossy().into_owned();
        let runs = root.join("proj").join(".puppeteer").join("runs");
        std::fs::create_dir_all(&runs).unwrap();
        let e = |id: &str, min: u32| entry_in(&cwd, id, min);
        // Joined part by part: the tracked path is compared as a string.
        let (a, b, x) = (root.join("home").join("s1.jsonl"), root.join("account").join("s1.jsonl"), root.join("other").join("s1.jsonl"));
        write(&b, &(e("e1", 0) + &e("e2", 1) + &e("e3", 2)), 600);
        write(&a, &(e("e1", 0) + &e("e2", 1) + &meta("cost-state")), 0);
        write(&x, &(e("e1", 0) + &e("x1", 9)), 0);

        let db = run_db(&cwd, &a).await;
        let log = runs.join("r1.log");
        std::fs::write(&log, "short\n").unwrap();
        let sync = |file: PathBuf| {
            let (db, cwd) = (db.clone(), cwd.clone());
            async move { upsert_session_run_core(&db, "p1", "p", &cwd, &cwd, "s1", "claude", &file, parse_transcript, true, false).await }
        };
        let tracked = || async { sqlx::query_scalar::<_, String>("SELECT transcript_path FROM runs").fetch_one(&db).await.unwrap() };

        let full = pick_claude_transcript(&[root.join("home"), root.join("account")], "s1", Some(&a), None).unwrap();
        assert!(matches!(sync(full).await, Ok(SyncOutcome::Updated(id)) if id == "r1"));
        assert_eq!(tracked().await, b.to_string_lossy());
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.contains("turn e3"), "{text}");

        // A diverged copy, though its last entry is later, never replaces the log.
        assert!(matches!(sync(x).await, Ok(SyncOutcome::Skipped)));
        assert_eq!(tracked().await, b.to_string_lossy());
        assert_eq!(std::fs::read_to_string(&log).unwrap(), text);
        let _ = std::fs::remove_dir_all(root);
    }

    /// One Codex rollout line, at minute `min` of 05:00Z.
    fn rollout_line(min: u32, text: &str) -> String {
        let line = serde_json::json!({"timestamp": format!("2026-11-26T05:{min:02}:00.000Z"), "type": "event_msg",
            "payload": {"type": "agent_message", "message": text}});
        format!("{line}\n")
    }

    fn rollout(root: &Path, thread: &str, body: &str, secs_ago: u64) -> PathBuf {
        let file = root.join("2026/11/26").join(format!("rollout-2026-11-26T05-00-00-{thread}.jsonl"));
        write(&file, body, secs_ago);
        file
    }

    #[test]
    fn c1_a_live_rollout_that_does_not_start_with_dest_never_overwrites_it() {
        let root = temp_dir("c1");
        let dest = rollout(&root.join("a"), "t1", &(rollout_line(0, "one") + &rollout_line(1, "two")), 600);
        let live = rollout(&root.join("b"), "t1", &rollout_line(0, "one"), 0);
        assert!(!rollout_should_refresh(&live, &dest));
        let other = rollout(&root.join("c"), "t1", &(rollout_line(0, "one") + &rollout_line(2, "else")), 0);
        assert!(!rollout_should_refresh(&other, &dest));
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), rollout_line(0, "one") + &rollout_line(1, "two"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn c2_a_live_rollout_that_extends_dest_refreshes_it() {
        let root = temp_dir("c2");
        let dest = rollout(&root.join("a"), "t1", &rollout_line(0, "one"), 0);
        let live = rollout(&root.join("b"), "t1", &(rollout_line(0, "one") + &rollout_line(1, "two")), 600);
        assert!(rollout_should_refresh(&live, &dest));
        assert!(!rollout_should_refresh(&live, &live));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn c3_the_full_rollout_is_chosen_over_a_newer_short_one() {
        use crate::commands::codex_sessions::codex_session_file_in;
        let root = temp_dir("c3");
        let (a, b, c) = (root.join("a"), root.join("b"), root.join("c"));
        let full = rollout(&a, "t1", &(rollout_line(0, "one") + &rollout_line(1, "two")), 600);
        rollout(&b, "t1", &rollout_line(0, "one"), 0);
        assert_eq!(codex_session_file_in(&[a.clone(), b.clone()], "t1"), Some(full.clone()));
        assert_eq!(codex_session_file_in(&[b.clone(), a.clone()], "t1"), Some(full.clone()));
        // Diverged: the later last line wins, whatever the mtimes.
        let later = rollout(&c, "t1", &(rollout_line(0, "one") + &rollout_line(5, "else")), 900);
        assert_eq!(codex_session_file_in(&[a.clone(), c.clone()], "t1"), Some(later.clone()));
        assert_eq!(codex_session_file_in(&[c, a], "t1"), Some(later));
        let _ = std::fs::remove_dir_all(root);
    }
}
