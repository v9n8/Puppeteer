//! Transcripts the model check and translate sidecars wrote before they ran
//! without one: they ran with the OS temp dir as cwd, so the CLI filed them
//! under `projects/<temp dir as a slug>/` of every Claude config dir. Only a
//! transcript whose first prompt is one of theirs goes (older than N, no run's),
//! with the session folder beside it. A user's own `claude` session there,
//! `memory/` and anything else stay.

use super::accounts::{canonical, transcript_paths};
use super::breakdown::Window;
use super::{fs_safe, Category, Ctx, Item, CAT_SIDECAR_JUNK};
use crate::commands::sessions::encode_project_dir;
use crate::db::Db;
use serde_json::Value;
use sqlx::Row;
use std::io::Read;
use std::path::{Path, PathBuf};

/// The whole prompt of the old model check (removed in MV-01): its transcripts
/// can still sit in a config dir, so the cleanup keeps matching them.
const MODEL_CHECK_PROMPT: &str = "say ok";
/// How translate's prompt starts (`build_prompt`, `commands/translate.rs`).
const TRANSLATE_PROMPT_START: &str = "You are a professional translator.";
/// How far into a transcript its first prompt is looked for.
const HEAD_BYTES: u64 = 64 * 1024;

pub(super) async fn plan(ctx: &Ctx) -> Result<Category, String> {
    plan_with(ctx, ctx.older_than_days()).await
}

/// Entries last changed within `window`.
pub(super) async fn plan_with(ctx: &Ctx, window: Window) -> Result<Category, String> {
    pick(&ctx.db, ctx.home.as_deref(), &ctx.temp, window).await
}

/// What a cleanup within `window` takes. Also sizes the stats row
/// (`stats::junk_size`), so the row and the cleanup share one set of rules.
pub(super) async fn pick(db: &Db, home: Option<&Path>, temp: &Path, window: Window) -> Result<Category, String> {
    let mut config_dirs: Vec<PathBuf> = home.iter().map(|h| h.join(".claude")).collect();
    for row in sqlx::query("SELECT config_dir FROM claude_accounts").fetch_all(db).await.map_err(|e| e.to_string())? {
        let dir: String = row.try_get("config_dir").map_err(|e| e.to_string())?;
        if !dir.trim().is_empty() {
            config_dirs.push(PathBuf::from(dir));
        }
    }
    let transcripts = transcript_paths(db).await?;
    let slugs = temp_slugs(temp);
    tokio::task::spawn_blocking(move || {
        let mut category = Category::new(CAT_SIDECAR_JUNK);
        let mut seen = std::collections::HashSet::new();
        for config in &config_dirs {
            for slug in &slugs {
                let dir = config.join("projects").join(slug);
                if seen.insert(canonical(&dir)) {
                    plan_in(&mut category, &dir, &transcripts, &window);
                }
            }
        }
        category
    })
    .await
    .map_err(|e| e.to_string())
}

/// The temp dir's slug both as the CLI sees it (links resolved: macOS
/// `/var/…` is `/private/var/…`) and as given.
pub(super) fn temp_slugs(temp: &Path) -> Vec<String> {
    let mut slugs = Vec::new();
    for path in [canonical(temp), temp.to_path_buf()] {
        let text = path.to_string_lossy();
        let slug = encode_project_dir(text.trim_end_matches(['/', '\\']));
        if !slugs.contains(&slug) {
            slugs.push(slug);
        }
    }
    slugs
}

fn plan_in(category: &mut Category, dir: &Path, transcripts: &[PathBuf], window: &Window) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if entry.file_name() == "memory" || !old_and_unowned(&path, transcripts, window) {
            continue;
        }
        let sidecars = if entry.file_type().is_ok_and(|t| t.is_dir()) {
            // A session folder (subagents, tool results) goes only with its own transcript.
            let mut name = entry.file_name();
            name.push(".jsonl");
            let transcript = dir.join(name);
            old_and_unowned(&transcript, transcripts, window) && written_by_sidecar(&transcript)
        } else {
            path.extension().is_some_and(|ext| ext == "jsonl") && written_by_sidecar(&path)
        };
        if !sidecars {
            continue;
        }
        let size = fs_safe::size_of(&path);
        category.items.push(Item::path(dir, path, size));
    }
}

/// Last changed within `window`, and no run's transcript lives there.
fn old_and_unowned(path: &Path, transcripts: &[PathBuf], window: &Window) -> bool {
    if !fs_safe::newest_mtime(path).is_some_and(|t| window.contains_time(t)) {
        return false;
    }
    let real = canonical(path);
    !transcripts.iter().any(|t| t.starts_with(&real))
}

/// Whether the model check or translate wrote the transcript at `path`, by
/// its first user message. Unreadable, a line that does not parse before it,
/// no user message in the first [`HEAD_BYTES`], or any other prompt: no, so a
/// user's own file stays.
fn written_by_sidecar(path: &Path) -> bool {
    let Ok(file) = std::fs::File::open(path) else { return false };
    let mut head = Vec::new();
    if file.take(HEAD_BYTES).read_to_end(&mut head).is_err() {
        return false;
    }
    // A line that does not parse ends the search with "keep": it may be the real
    // first prompt (a lone surrogate or raw bytes serde rejects), so a later user
    // line must not count as the first. A line cut at the edge is the last one.
    for line in head.split(|b| *b == b'\n').filter(|line| !line.is_empty()) {
        let Ok(line) = serde_json::from_slice::<Value>(line) else { return false };
        if line.get("type").and_then(Value::as_str) == Some("user") {
            return prompt_text(&line).is_some_and(|text| text.trim() == MODEL_CHECK_PROMPT || text.starts_with(TRANSLATE_PROMPT_START));
        }
    }
    false
}

/// A user line's text: `message.content` as a string, or its first `text` block.
fn prompt_text(line: &Value) -> Option<&str> {
    let content = line.get("message")?.get("content")?;
    if let Some(text) = content.as_str() {
        return Some(text);
    }
    content.as_array()?.iter().find(|block| block.get("type").and_then(Value::as_str) == Some("text"))?.get("text")?.as_str()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage_cleanup::fs_safe::tests::{backdate, days_ago, remove_db_dir, temp_dir, write};
    use crate::storage_cleanup::tests::{picked_path, test_db};
    use crate::storage_cleanup::{apply, Plan};
    use serde_json::json;

    const TRANSLATE: &str = "You are a professional translator. Translate the text delimited by <<<>>> into Vietnamese.";

    /// The non-user lines the CLI writes before a session's first prompt.
    const PREAMBLE: &str = concat!(
        r#"{"type":"session-owner","sessionId":"s"}"#,
        "\n",
        r#"{"type":"api-request-route","route":"direct"}"#,
        "\n",
        r#"{"type":"queue-operation","operation":"enqueue"}"#,
        "\n",
        r#"{"type":"queue-operation","operation":"dequeue"}"#,
        "\n",
    );

    fn user_line(prompt: Value) -> String {
        json!({ "type": "user", "message": { "role": "user", "content": prompt } }).to_string()
    }

    /// A CLI-like transcript: the preamble, then `lines`, then a reply.
    fn transcript_lines(path: &Path, lines: &[String]) {
        let reply = json!({ "type": "assistant", "message": { "role": "assistant", "content": [{ "type": "text", "text": "ok" }] } });
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, format!("{PREAMBLE}{}\n{reply}\n", lines.join("\n"))).unwrap();
    }

    /// A CLI-like transcript whose first user message is `prompt`.
    fn transcript(path: &Path, prompt: Value) {
        transcript_lines(path, &[user_line(prompt)]);
    }

    /// `path` and everything in it, 90 days old.
    fn age(path: &Path) {
        for entry in walkdir::WalkDir::new(path).contents_first(true).into_iter().flatten() {
            backdate(entry.path(), days_ago(90));
        }
    }

    /// What an automatic and a manual cleanup each pick, sorted.
    async fn picked_auto_and_manual(base: &Path, home: &Path, temp: &Path) -> [Vec<PathBuf>; 2] {
        let db = test_db(base).await;
        let mut out = [Vec::new(), Vec::new()];
        for (slot, manual) in out.iter_mut().zip([false, true]) {
            let ctx = Ctx { home: Some(home.to_path_buf()), temp: temp.to_path_buf(), manual, ..Ctx::new(db.clone(), base.to_path_buf(), 30, crate::runs::new_registry(), None) };
            *slot = plan(&ctx).await.unwrap().items.iter().map(picked_path).collect();
            slot.sort();
        }
        db.close().await;
        out
    }

    #[test]
    fn the_slug_matches_what_the_cli_writes() {
        let slugs = temp_slugs(Path::new("/no-such-tmp/folders/ab/T/"));
        assert_eq!(slugs, ["-no-such-tmp-folders-ab-T"]);
    }

    #[tokio::test]
    async fn old_junk_goes_but_memory_other_projects_and_run_transcripts_stay() {
        let base = temp_dir("junk");
        let temp = base.join("tmp");
        std::fs::create_dir_all(&temp).unwrap();
        let home = base.join("home");
        let account = base.join("claude-accounts/a1");
        let slug = temp_slugs(&temp)[0].clone();
        let junk = home.join(".claude/projects").join(&slug);
        let other = home.join(".claude/projects/-Users-me-proj");
        for file in [junk.join("old.jsonl"), junk.join("kept-by-run.jsonl"), other.join("old.jsonl"), account.join("projects").join(&slug).join("old.jsonl")] {
            transcript(&file, json!("say ok"));
        }
        transcript(&junk.join("old-session.jsonl"), json!(TRANSLATE));
        for file in [junk.join("old-session/tool-results/x.txt"), junk.join("memory/MEMORY.md"), other.join("memory/MEMORY.md")] {
            write(&file);
        }
        age(&home);
        age(&account);
        transcript(&junk.join("new.jsonl"), json!("say ok"));

        let db = test_db(&base).await;
        sqlx::query("INSERT INTO claude_accounts (id, label, config_dir, created_at) VALUES ('a1', 'a', ?, 'c')")
            .bind(account.to_string_lossy().as_ref())
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', '/p', 'c')").execute(&db).await.unwrap();
        sqlx::query("INSERT INTO runs (id, project_id, type, created_at, transcript_path) VALUES ('r1', 'p1', 'session', 'c', ?)")
            .bind(junk.join("kept-by-run.jsonl").to_string_lossy().as_ref())
            .execute(&db)
            .await
            .unwrap();
        let ctx = Ctx { home: Some(home.clone()), temp, ..Ctx::new(db.clone(), base.clone(), 30, crate::runs::new_registry(), None) };
        let category = plan(&ctx).await.unwrap();
        let mut picked: Vec<_> = category.items.iter().map(picked_path).collect();
        picked.sort();
        let mut want = vec![junk.join("old-session"), junk.join("old-session.jsonl"), junk.join("old.jsonl"), account.join("projects").join(&slug).join("old.jsonl")];
        want.sort();
        assert_eq!(picked, want);

        let outcome = apply(&ctx, Plan { categories: vec![category] }).await;
        assert_eq!(outcome.errors, 0);
        for kept in [junk.join("memory/MEMORY.md"), junk.join("kept-by-run.jsonl"), junk.join("new.jsonl"), other.join("memory/MEMORY.md"), other.join("old.jsonl")] {
            assert!(kept.exists(), "{}", kept.display());
        }
        db.close().await;
        remove_db_dir(&base);
    }

    #[tokio::test]
    async fn only_transcripts_the_sidecars_wrote_go() {
        let base = temp_dir("junk-sign");
        let temp = base.join("tmp");
        std::fs::create_dir_all(&temp).unwrap();
        let home = base.join("home");
        let junk = home.join(".claude/projects").join(&temp_slugs(&temp)[0]);
        transcript(&junk.join("ok.jsonl"), json!("say ok"));
        transcript(&junk.join("ok-array.jsonl"), json!([{ "type": "text", "text": "say ok" }]));
        transcript(&junk.join("tr.jsonl"), json!(format!("{TRANSLATE}\nformal\n<<<hello>>>")));
        transcript(&junk.join("user.jsonl"), json!("fix the bug"));
        transcript_lines(&junk.join("later.jsonl"), &[user_line(json!("fix the bug")), user_line(json!("say ok"))]);
        transcript(&junk.join("say-ok-more.jsonl"), json!("say ok to the reviewer"));
        transcript(&junk.join("notes.txt"), json!("say ok"));
        std::fs::write(junk.join("empty.jsonl"), "").unwrap();
        std::fs::write(junk.join("broken.jsonl"), "{not json\n").unwrap();
        age(&home);

        let want = vec![junk.join("ok-array.jsonl"), junk.join("ok.jsonl"), junk.join("tr.jsonl")];
        let [auto, manual] = picked_auto_and_manual(&base, &home, &temp).await;
        assert_eq!(auto, want);
        assert_eq!(manual, want);
        remove_db_dir(&base);
    }

    #[tokio::test]
    async fn a_line_that_does_not_parse_keeps_the_file() {
        let base = temp_dir("junk-unparsed");
        let temp = base.join("tmp");
        std::fs::create_dir_all(&temp).unwrap();
        let home = base.join("home");
        let junk = home.join(".claude/projects").join(&temp_slugs(&temp)[0]);
        let say_ok = user_line(json!("say ok"));
        transcript(&junk.join("ok.jsonl"), json!("say ok"));
        // The real first prompt holds a cut emoji (Node writes a lone surrogate, serde rejects it).
        let surrogate = r#"{"type":"user","message":{"role":"user","content":"\ud83d cut"}}"#.to_string();
        transcript_lines(&junk.join("surrogate.jsonl"), &[surrogate, say_ok.clone()]);
        let mut bytes = PREAMBLE.as_bytes().to_vec();
        bytes.extend_from_slice(b"{\"type\":\"user\",\"message\":{\"content\":\"\xff\"}}\n");
        bytes.extend_from_slice(format!("{say_ok}\n").as_bytes());
        std::fs::write(junk.join("bytes.jsonl"), bytes).unwrap();
        // A first line longer than the head is cut at its edge: no user line is ever reached.
        let long = json!({ "type": "queue-operation", "content": "x".repeat(HEAD_BYTES as usize) }).to_string();
        transcript_lines(&junk.join("long.jsonl"), &[long, say_ok]);
        age(&home);

        let want = vec![junk.join("ok.jsonl")];
        let [auto, manual] = picked_auto_and_manual(&base, &home, &temp).await;
        assert_eq!(auto, want);
        assert_eq!(manual, want);
        remove_db_dir(&base);
    }

    #[tokio::test]
    async fn a_session_folder_goes_only_with_its_sidecar_transcript() {
        let base = temp_dir("junk-folder");
        let temp = base.join("tmp");
        std::fs::create_dir_all(&temp).unwrap();
        let home = base.join("home");
        let junk = home.join(".claude/projects").join(&temp_slugs(&temp)[0]);
        transcript(&junk.join("u1.jsonl"), json!("fix the bug"));
        write(&junk.join("u1/subagents/a.jsonl"));
        transcript(&junk.join("s1.jsonl"), json!("say ok"));
        write(&junk.join("s1/tool-results/x.txt"));
        write(&junk.join("orphan/tool-results/x.txt"));
        age(&home);

        let want = vec![junk.join("s1"), junk.join("s1.jsonl")];
        let [auto, manual] = picked_auto_and_manual(&base, &home, &temp).await;
        assert_eq!(auto, want);
        assert_eq!(manual, want);
        remove_db_dir(&base);
    }

    /// The stats row counts exactly what "Clean now" takes, and nothing once it ran.
    #[tokio::test]
    async fn the_stats_row_counts_only_what_cleanup_takes() {
        use crate::storage_cleanup::stats::junk_size;
        let base = temp_dir("junk-stats");
        let temp = base.join("tmp");
        std::fs::create_dir_all(&temp).unwrap();
        let home = base.join("home");
        let junk = home.join(".claude/projects").join(&temp_slugs(&temp)[0]);
        transcript(&junk.join("ok.jsonl"), json!("say ok"));
        transcript(&junk.join("tr.jsonl"), json!(TRANSLATE));
        transcript(&junk.join("s1.jsonl"), json!("say ok"));
        write(&junk.join("s1/tool-results/x.txt"));
        transcript(&junk.join("user.jsonl"), json!("fix the bug"));
        write(&junk.join("memory/MEMORY.md"));
        age(&home);
        transcript(&junk.join("new.jsonl"), json!("say ok"));

        let want = ["ok.jsonl", "tr.jsonl", "s1.jsonl", "s1"].iter().fold((0, 0), |(b, f), name| {
            let (bytes, files) = fs_safe::size_of(&junk.join(name));
            (b + bytes, f + files)
        });
        assert_eq!(want.1, 4);
        let db = test_db(&base).await;
        assert_eq!(junk_size(&db, Some(&home), &temp, chrono::Utc::now()).await, want);

        let ctx = Ctx { home: Some(home.clone()), temp: temp.clone(), manual: true, ..Ctx::new(db.clone(), base.clone(), 30, crate::runs::new_registry(), None) };
        let outcome = apply(&ctx, Plan { categories: vec![plan(&ctx).await.unwrap()] }).await;
        assert_eq!(outcome.errors, 0);
        assert_eq!(junk_size(&db, Some(&home), &temp, chrono::Utc::now()).await, (0, 0));
        for kept in [junk.join("user.jsonl"), junk.join("memory/MEMORY.md"), junk.join("new.jsonl")] {
            assert!(kept.exists(), "{}", kept.display());
        }
        db.close().await;
        remove_db_dir(&base);
    }
}
