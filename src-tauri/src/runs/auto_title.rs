//! Short session names from the session's own engine.
//!
//! The first prompt supplies a provisional title. Claude's transcript can
//! supply an `ai-title` at turn end, and Codex's app-server can report a thread
//! name. Only a provisional title can be replaced, so a user's rename wins.

use crate::commands::sessions::{claude_sessions_dirs, pick_claude_transcript, truncate, TITLE_MAX_CHARS};
use crate::db::Db;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use tauri::{AppHandle, Emitter};

/// App event for a run's new automatic title: `{ run_id, title }`. Global, not
/// per run: the name can land after the run's own listeners stopped at `run:done`.
pub const EVENT: &str = "run:title";

fn emit(app: &AppHandle, run_id: &str, title: &str) {
    let _ = app.emit(EVENT, serde_json::json!({ "run_id": run_id, "title": title }));
}

/// After a Claude turn, look for the title written to its transcript without
/// blocking the sidecar read loop. A session started by a slash command gets
/// none from the CLI, so the app names it (`runs::slash_title`).
pub fn refresh_claude_later(app: &AppHandle, db: &Db, run_id: &str) {
    let (app, db, run_id) = (app.clone(), db.clone(), run_id.to_string());
    tauri::async_runtime::spawn(async move {
        let title = match retitle(&db, &run_id).await {
            Some(title) => Some(title),
            None => crate::runs::slash_title::name_after_turn(&app, &db, &run_id).await,
        };
        if let Some(title) = title {
            emit(&app, &run_id, &title);
        }
    });
}

async fn retitle(db: &Db, run_id: &str) -> Option<String> {
    let (session_id, tracked, cwd): (String, Option<String>, String) = sqlx::query_as(
        "SELECT r.session_id, r.transcript_path, COALESCE(r.session_cwd, p.path)
         FROM runs r JOIN projects p ON p.id = r.project_id
         WHERE r.id = ? AND r.engine = 'claude' AND r.type = 'session'
           AND r.title_auto = 1 AND r.session_id IS NOT NULL",
    )
    .bind(run_id)
    .fetch_optional(db)
    .await
    .ok()??;
    let dirs = claude_sessions_dirs(db, &cwd).await;
    let title = claude_title(&dirs, &session_id, tracked.as_deref()).await?;
    replace(db, run_id, &title).await.then_some(title)
}

/// Persist title metadata once the Codex sidecar has reported its session ID.
pub async fn on_codex_title(app: &AppHandle, db: &Db, run_id: &str, event: &Value) {
    if let Some(title) = store_codex_title(db, run_id, event).await {
        emit(app, run_id, &title);
    }
}

async fn store_codex_title(db: &Db, run_id: &str, event: &Value) -> Option<String> {
    let thread_id = event.get("threadId")?.as_str()?;
    let title = truncate(event.get("title")?.as_str()?, TITLE_MAX_CHARS);
    if thread_id.is_empty() || title.is_empty() {
        return None;
    }
    replace_title(db, run_id, &title, Some(thread_id)).await.then_some(title)
}

/// The last `ai-title` of the session's transcript (the copy the session sync
/// would follow), read on the blocking pool: a transcript can be tens of MB.
async fn claude_title(dirs: &[PathBuf], session_id: &str, tracked: Option<&str>) -> Option<String> {
    let file = pick_claude_transcript(dirs, session_id, tracked.map(Path::new), None)?;
    tokio::task::spawn_blocking(move || last_ai_title_since_last_read(&file)).await.ok().flatten()
}

/// The title of one transcript line, when it is a non-empty
/// `{"type":"ai-title","aiTitle":…}`. The CLI rewrites it as the talk moves on.
fn title_of_line(line: &str) -> Option<String> {
    // Cheap filter: nearly every line is a turn that holds no title.
    if !line.contains("\"ai-title\"") {
        return None;
    }
    let v = serde_json::from_str::<Value>(line).ok()?;
    if v.get("type").and_then(|t| t.as_str()) != Some("ai-title") {
        return None;
    }
    v.get("aiTitle").and_then(|t| t.as_str()).filter(|t| !t.trim().is_empty()).map(str::to_string)
}

/// Transcript → (bytes read so far, the last `ai-title` in them). A session
/// with no title yet is looked at after every turn; each look reads only what
/// the CLI appended since. Starts over past [`SCANNED_MAX`] files (a read from
/// the top is still right, only slower).
static SCANNED: LazyLock<Mutex<HashMap<PathBuf, (u64, Option<String>)>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
const SCANNED_MAX: usize = 128;

/// One read of a transcript from an offset.
#[derive(Debug, PartialEq)]
struct Scan {
    /// Where the read began: the offset asked for, or 0 when the file is now
    /// shorter than that (rewritten).
    start: u64,
    /// Just after the last complete line: a last line the CLI is still writing
    /// (no newline yet) is read, but read again whole next time.
    end: u64,
    /// The last `ai-title` in what was read, cut like any title.
    title: Option<String>,
}

/// The last `ai-title` of a Claude transcript from byte `from` on. None when
/// it cannot be read.
fn ai_title_from(file: &Path, from: u64) -> Option<Scan> {
    let mut f = std::fs::File::open(file).ok()?;
    let start = if from > f.metadata().ok()?.len() { 0 } else { from };
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut reader = std::io::BufReader::new(f);
    let (mut end, mut title, mut buf) = (start, None, Vec::new());
    loop {
        buf.clear();
        let n = reader.read_until(b'\n', &mut buf).ok()?;
        if n == 0 {
            break;
        }
        if buf.ends_with(b"\n") {
            end += n as u64;
        }
        if let Some(t) = std::str::from_utf8(&buf).ok().and_then(|l| title_of_line(l.trim_end())) {
            title = Some(t);
        }
    }
    Some(Scan { start, end, title: title.map(|t| truncate(&t, TITLE_MAX_CHARS)) })
}

/// The last `ai-title` of `file`, read on from where the previous look stopped.
fn last_ai_title_since_last_read(file: &Path) -> Option<String> {
    let (offset, known) = SCANNED.lock().unwrap_or_else(|e| e.into_inner()).get(file).cloned().unwrap_or_default();
    let scan = ai_title_from(file, offset)?;
    // Read from the top: what was known came from the file before it was rewritten.
    let title = if scan.start == 0 { scan.title } else { scan.title.or(known) };
    let mut scanned = SCANNED.lock().unwrap_or_else(|e| e.into_inner());
    // A look that ran meanwhile and read further keeps its result.
    if scanned.get(file).is_none_or(|(end, _)| scan.start == 0 || *end <= scan.end) {
        if scanned.len() >= SCANNED_MAX && !scanned.contains_key(file) {
            scanned.clear();
        }
        scanned.insert(file.to_path_buf(), (scan.end, title.clone()));
    }
    title
}

/// Replace an app-set title during transcript sync or after a Claude turn.
pub(crate) async fn replace(db: &Db, run_id: &str, title: &str) -> bool {
    replace_title(db, run_id, title, None).await
}

/// Compare-and-set, also checking the identity of the thread when the title
/// came from live Codex metadata.
async fn replace_title(db: &Db, run_id: &str, title: &str, codex_thread_id: Option<&str>) -> bool {
    let res = sqlx::query(
        "UPDATE runs SET title = ?, title_auto = 0
         WHERE id = ? AND title_auto = 1
           AND (? IS NULL OR (engine = 'codex' AND type = 'session' AND session_id = ?))",
    )
    .bind(title)
    .bind(run_id)
    .bind(codex_thread_id)
    .bind(codex_thread_id)
    .execute(db)
    .await;
    match res {
        Ok(r) => r.rows_affected() == 1,
        Err(e) => {
            tracing::warn!(event = "auto_title_write_failed", run_id, error = %e);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    async fn db() -> Db {
        let db = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', '/nowhere/auto-title', 'c')")
            .execute(&db)
            .await
            .unwrap();
        db
    }

    /// A run `id` of `kind` on `engine` with the given title state.
    async fn run(db: &Db, id: &str, kind: &str, engine: &str, title: &str, title_auto: i64, transcript: Option<&Path>) {
        sqlx::query(
            "INSERT INTO runs (id, project_id, type, status, engine, session_id, transcript_path, title, title_auto, created_at)
             VALUES (?, 'p1', ?, 'running', ?, ?, ?, ?, ?, 'c')",
        )
        .bind(id)
        .bind(kind)
        .bind(engine)
        .bind(format!("s-{id}"))
        .bind(transcript.map(|p| p.to_string_lossy().to_string()))
        .bind(title)
        .bind(title_auto)
        .execute(db)
        .await
        .unwrap();
    }

    async fn title_of(db: &Db, id: &str) -> (String, i64) {
        sqlx::query_as("SELECT title, title_auto FROM runs WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
    }

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("puppeteer-auto-title-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn last_ai_title(file: &Path) -> Option<String> {
        ai_title_from(file, 0)?.title
    }

    fn ai_title(t: &str) -> String {
        serde_json::json!({ "type": "ai-title", "aiTitle": t, "sessionId": "s" }).to_string()
    }

    fn user(text: &str) -> String {
        serde_json::json!({ "type": "user", "cwd": "/x", "message": { "role": "user", "content": text } }).to_string()
    }

    #[test]
    fn the_last_ai_title_wins_and_blank_ones_are_skipped() {
        let dir = temp_dir();
        let file = dir.join("s.jsonl");
        let lines = [user("a prompt about \"ai-title\""), ai_title("First"), user("more"), ai_title("Second"), ai_title("  ")];
        std::fs::write(&file, lines.join("\n")).unwrap();
        assert_eq!(last_ai_title(&file).as_deref(), Some("Second"));

        std::fs::write(&file, user("no title yet")).unwrap();
        assert_eq!(last_ai_title(&file), None);
        assert_eq!(last_ai_title(&dir.join("missing.jsonl")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn append(file: &Path, text: &str) {
        use std::io::Write;
        std::fs::OpenOptions::new().append(true).open(file).unwrap().write_all(text.as_bytes()).unwrap();
    }

    fn len(file: &Path) -> u64 {
        std::fs::metadata(file).unwrap().len()
    }

    #[test]
    fn a_read_resumes_after_the_last_complete_line() {
        let dir = temp_dir();
        let file = dir.join("s.jsonl");
        std::fs::write(&file, format!("{}\n{}\n", user("hi"), ai_title("A"))).unwrap();
        let first = ai_title_from(&file, 0).unwrap();
        assert_eq!(first, Scan { start: 0, end: len(&file), title: Some("A".into()) });

        append(&file, &format!("{}\n", ai_title("B")));
        let second = ai_title_from(&file, first.end).unwrap();
        assert_eq!(second, Scan { start: first.end, end: len(&file), title: Some("B".into()) });

        // Only the bytes after the offset are read: the part already read now
        // holds another title (same length), which is not seen.
        let read = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, read.replace("\"aiTitle\":\"A\"", "\"aiTitle\":\"Z\"")).unwrap();
        append(&file, &format!("{}\n", user("more")));
        let third = ai_title_from(&file, second.end).unwrap();
        assert_eq!((third.start, third.title), (second.end, None));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_shorter_file_is_read_again_from_the_top() {
        let dir = temp_dir();
        let file = dir.join("s.jsonl");
        std::fs::write(&file, format!("{}\n{}\n{}\n", user("a long first turn"), ai_title("Old"), user("more"))).unwrap();
        let old = ai_title_from(&file, 0).unwrap();
        std::fs::write(&file, format!("{}\n", ai_title("C"))).unwrap();
        assert!(len(&file) < old.end);
        assert_eq!(ai_title_from(&file, old.end).unwrap(), Scan { start: 0, end: len(&file), title: Some("C".into()) });
        assert_eq!(ai_title_from(&dir.join("missing.jsonl"), 0), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // The CLI may be mid-write: a last line without its newline counts, but is
    // read again whole next time.
    #[test]
    fn a_partial_last_line_is_read_but_not_consumed() {
        let dir = temp_dir();
        let file = dir.join("s.jsonl");
        std::fs::write(&file, format!("{}\n{}", user("hi"), ai_title("D"))).unwrap();
        let before = (user("hi").len() + 1) as u64;
        assert_eq!(ai_title_from(&file, 0).unwrap(), Scan { start: 0, end: before, title: Some("D".into()) });
        append(&file, "\n");
        assert_eq!(ai_title_from(&file, before).unwrap(), Scan { start: before, end: len(&file), title: Some("D".into()) });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn each_turn_reads_on_from_the_last_one() {
        let dir = temp_dir();
        let file = dir.join("s.jsonl");
        std::fs::write(&file, format!("{}\n", user("no title yet"))).unwrap();
        assert_eq!(last_ai_title_since_last_read(&file), None);
        append(&file, &format!("{}\n", ai_title("E")));
        assert_eq!(last_ai_title_since_last_read(&file).as_deref(), Some("E"));
        // Nothing new: the title found before still stands.
        assert_eq!(last_ai_title_since_last_read(&file).as_deref(), Some("E"));
        assert_eq!(SCANNED.lock().unwrap().get(&file).map(|(end, _)| *end), Some(len(&file)));
        append(&file, &format!("{}\n{}\n", ai_title("F"), user("next")));
        assert_eq!(last_ai_title_since_last_read(&file).as_deref(), Some("F"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_claude_session_takes_its_transcript_title_once() {
        let db = db().await;
        let dir = temp_dir();
        let file = dir.join("s-r1.jsonl");
        std::fs::write(&file, user("Explain the usage guard hook")).unwrap();
        run(&db, "r1", "session", "claude", "Explain the usage guard hook", 1, Some(&file)).await;

        // No ai-title yet: nothing changes, the next turn end looks again.
        assert_eq!(retitle(&db, "r1").await, None);
        assert_eq!(title_of(&db, "r1").await, ("Explain the usage guard hook".into(), 1));

        std::fs::write(&file, [user("Explain"), ai_title("First"), ai_title("Usage guard hook")].join("\n")).unwrap();
        assert_eq!(retitle(&db, "r1").await.as_deref(), Some("Usage guard hook"));
        assert_eq!(title_of(&db, "r1").await, ("Usage guard hook".into(), 0));

        // Replaced once: a newer ai-title later does not move it again.
        std::fs::write(&file, ai_title("Something else")).unwrap();
        assert_eq!(retitle(&db, "r1").await, None);
        assert_eq!(title_of(&db, "r1").await.0, "Usage guard hook");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn only_app_titled_sessions_are_renamed() {
        let db = db().await;
        let dir = temp_dir();
        let file = dir.join("t.jsonl");
        std::fs::write(&file, ai_title("Short name")).unwrap();
        // A user / pre-migration title, and a review run.
        run(&db, "mine", "session", "claude", "Mine", 0, Some(&file)).await;
        run(&db, "review", "review_pr", "claude", "PR #1", 1, Some(&file)).await;
        assert_eq!(retitle(&db, "mine").await, None);
        assert_eq!(retitle(&db, "review").await, None);
        assert_eq!(title_of(&db, "mine").await, ("Mine".into(), 0));
        assert_eq!(title_of(&db, "review").await, ("PR #1".into(), 1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn the_transcript_is_found_by_session_id_when_no_path_is_stored() {
        let dir = temp_dir();
        std::fs::write(dir.join("s-r1.jsonl"), ai_title("Found by id")).unwrap();
        assert_eq!(claude_title(std::slice::from_ref(&dir), "s-r1", None).await.as_deref(), Some("Found by id"));
        assert_eq!(claude_title(std::slice::from_ref(&dir), "s-other", None).await, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn the_automatic_write_never_overwrites_a_name_the_user_chose() {
        let db = db().await;
        run(&db, "r1", "session", "claude", "Mine", 0, None).await;
        assert!(!replace(&db, "r1", "Automatic").await);
        assert_eq!(title_of(&db, "r1").await, ("Mine".into(), 0));

        run(&db, "r2", "session", "claude", "Provisional", 1, None).await;
        assert!(replace(&db, "r2", "Automatic").await);
        assert!(!replace(&db, "r2", "Again").await);
        assert_eq!(title_of(&db, "r2").await, ("Automatic".into(), 0));
    }

    #[tokio::test]
    async fn codex_title_requires_the_same_thread_and_a_provisional_session_title() {
        let db = db().await;
        run(&db, "codex", "session", "codex", "First prompt", 1, None).await;
        run(&db, "mine", "session", "codex", "My own title", 0, None).await;
        run(&db, "review", "review_pr", "codex", "Review PR", 1, None).await;
        run(&db, "claude", "session", "claude", "Claude prompt", 1, None).await;
        let title_event = |thread, title| serde_json::json!({"threadId": thread, "title": title});
        for (id, thread, title) in [
            ("codex", "s-other", "Other thread"),
            ("codex", "s-codex", " "),
            ("mine", "s-mine", "Generated"),
            ("review", "s-review", "Generated"),
            ("claude", "s-claude", "Generated"),
        ] {
            assert_eq!(store_codex_title(&db, id, &title_event(thread, title)).await, None);
        }
        assert_eq!(store_codex_title(&db, "codex", &serde_json::json!({"threadId": "s-codex"})).await, None);
        assert_eq!(title_of(&db, "codex").await, ("First prompt".into(), 1));
        assert_eq!(title_of(&db, "mine").await, ("My own title".into(), 0));
        assert_eq!(title_of(&db, "review").await, ("Review PR".into(), 1));
        assert_eq!(title_of(&db, "claude").await, ("Claude prompt".into(), 1));

        let long = "Review the native engine title. ".repeat(10);
        let expected = truncate(&long, TITLE_MAX_CHARS);
        assert_eq!(store_codex_title(&db, "codex", &title_event("s-codex", &long)).await, Some(expected.clone()));
        assert_eq!(store_codex_title(&db, "codex", &title_event("s-codex", "Another title")).await, None);
        assert_eq!(title_of(&db, "codex").await, (expected, 0));
    }
}
