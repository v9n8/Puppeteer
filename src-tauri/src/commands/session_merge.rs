//! Merging a duplicate card into the card it continues (`session_continuation`).
//!
//! When the Claude CLI continues session A in a new file B and B was already
//! imported as a card of its own, the run of A (the older card) takes B over and
//! B's run row goes. What only the app knew about card B moves to the kept run
//! first: deleting a run fires the `AFTER DELETE ON runs` triggers that drop its
//! bookmarks, quotes, MCP overrides and chain, and unlink its forks.
//!
//! - Run columns: the kept run's value stands; card B's fills what it lacks (a
//!   user-set title over an app-set one, a flag, a PR) and pins / keep marks are
//!   OR-ed. Its visibility (archived, snoozed) stays the kept run's own.
//! - Rows keyed by run id move (`UPDATE OR IGNORE`: on a clash the kept run's row
//!   wins and B's goes with B). B's usage rows are deleted: the kept run's re-tally
//!   counts the whole chain once.
//! - Anything naming B (forks, side chats, links, audit, routing…) names the kept run.
//! - No `deleted_sessions` row is written for B: its session lives on in the kept run.

use std::collections::HashSet;

use sqlx::SqliteConnection;

/// What a merge moved, for its log line and the re-anchoring after the rebuild.
#[derive(Debug, Default)]
pub(crate) struct MergeReport {
    /// Bookmarks moved to the kept run (id, offset in card B's log). They wait past the
    /// kept run's own offsets until [`reanchor`] puts them on their records.
    pub bookmarks: Vec<(String, i64)>,
    pub quotes_moved: u64,
    /// Moved quotes of a prompt (`prompt_offset` set), at their offsets in card B's log.
    pub prompt_quotes: Vec<String>,
    /// Link rows (notes, Slack threads) and references now naming the kept run.
    pub links_repointed: u64,
}

/// Move card `drop`'s app-only data to run `keep`, repoint what names `drop`, then
/// delete `drop`'s row. Runs in the caller's transaction: on an error, or `Ok(None)` when
/// card `drop` started running or went to the Trash meanwhile, the caller rolls back and
/// both cards stay as they were.
pub(crate) async fn merge_into(conn: &mut SqliteConnection, keep: &str, drop: &str) -> Result<Option<MergeReport>, String> {
    let mut report = MergeReport::default();
    merge_columns(conn, keep, drop).await?;

    // Offsets of B's bookmarks are in B's log, A's in A's: equal numbers are not the same
    // turn (both first prompts sit at 0). Each moves above every offset the kept run has,
    // so none is lost to `UNIQUE(run_id, log_offset, side)`; `reanchor` places it after.
    report.bookmarks = sqlx::query_as("SELECT id, log_offset FROM run_bookmarks WHERE run_id = ? ORDER BY id")
        .bind(drop)
        .fetch_all(&mut *conn)
        .await
        .map_err(|e| e.to_string())?;
    let above: i64 = sqlx::query_scalar("SELECT COALESCE(MAX(log_offset), -1) + 1 FROM run_bookmarks WHERE run_id = ?")
        .bind(keep)
        .fetch_one(&mut *conn)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::query("UPDATE run_bookmarks SET run_id = ?, log_offset = log_offset + ? WHERE run_id = ?")
        .bind(keep)
        .bind(above)
        .bind(drop)
        .execute(&mut *conn)
        .await
        .map_err(|e| e.to_string())?;

    let quotes = ids(
        conn,
        "SELECT id FROM run_quotes WHERE run_id = ? AND kind = 'prompt' AND prompt_offset IS NOT NULL",
        drop,
    )
    .await?;
    report.quotes_moved = exec(conn, "UPDATE OR IGNORE run_quotes SET run_id = ?1 WHERE run_id = ?2", keep, drop).await?;
    let left: HashSet<String> = ids(conn, "SELECT id FROM run_quotes WHERE run_id = ?", drop).await?.into_iter().collect();
    report.prompt_quotes = quotes.into_iter().filter(|id| !left.contains(id)).collect();
    exec(conn, "UPDATE OR IGNORE run_mcp_overrides SET run_id = ?1 WHERE run_id = ?2", keep, drop).await?;

    for table in ["note_runs", "slack_thread_runs"] {
        report.links_repointed +=
            exec(conn, &format!("UPDATE OR IGNORE {table} SET run_id = ?1 WHERE run_id = ?2"), keep, drop).await?;
        // Already linked to the kept run: B's duplicate link just goes.
        exec(conn, &format!("DELETE FROM {table} WHERE run_id = ?2"), keep, drop).await?;
    }
    report.links_repointed += repoint(conn, keep, drop).await?;

    // The kept run's re-tally covers the whole chain; B's rows would count its turns twice.
    exec(conn, "DELETE FROM run_usage WHERE run_id = ?2", keep, drop).await?;
    exec(conn, "DELETE FROM run_usage_baseline WHERE run_id = ?2", keep, drop).await?;
    exec(conn, "DELETE FROM conductor_sessions WHERE id = ?2", keep, drop).await?;
    // Checked again here, in the transaction: the user may have resumed or trashed card B
    // since the walk looked at it.
    let gone = exec(conn, "DELETE FROM runs WHERE id = ?2 AND status <> 'running' AND deleted_at IS NULL", keep, drop).await?;
    Ok((gone == 1).then_some(report))
}

/// The kept run's columns, filled from card B as the module doc says.
async fn merge_columns(conn: &mut SqliteConnection, keep: &str, drop: &str) -> Result<(), String> {
    // Every right-hand side reads the row as it was before this UPDATE. A PR is taken
    // as a whole (repo, number, URL, purpose, branch), never mixed from two cards.
    exec(
        conn,
        "UPDATE runs SET \
           title = CASE WHEN b.takes_title THEN b.title ELSE runs.title END, \
           title_auto = CASE WHEN b.takes_title THEN 0 ELSE runs.title_auto END, \
           pinned = MAX(runs.pinned, b.pinned), \
           protected = MAX(runs.protected, b.protected), \
           unread_at = COALESCE(runs.unread_at, b.unread_at), \
           last_activity_at = CASE WHEN b.last_activity_at > COALESCE(runs.last_activity_at, '') \
                                   THEN b.last_activity_at ELSE runs.last_activity_at END, \
           pr_repo = CASE WHEN b.takes_pr THEN b.pr_repo ELSE runs.pr_repo END, \
           pr_number = CASE WHEN b.takes_pr THEN b.pr_number ELSE runs.pr_number END, \
           pr_url = CASE WHEN b.takes_pr THEN b.pr_url ELSE runs.pr_url END, \
           pr_purpose = CASE WHEN b.takes_pr THEN b.pr_purpose ELSE runs.pr_purpose END, \
           git_branch = CASE WHEN b.takes_pr THEN b.git_branch ELSE COALESCE(runs.git_branch, b.git_branch) END \
         FROM (SELECT d.*, \
                 (k.title_auto = 1 AND d.title_auto = 0 AND d.title IS NOT NULL) AS takes_title, \
                 (k.pr_url IS NULL AND k.pr_repo IS NULL AND (d.pr_url IS NOT NULL OR d.pr_repo IS NOT NULL)) AS takes_pr \
               FROM runs d, runs k WHERE d.id = ?2 AND k.id = ?1) AS b \
         WHERE runs.id = ?1",
        keep,
        drop,
    )
    .await?;
    // A flag write stamps `flag_set_at = now` (trigger, 0071); B's own time is put back
    // after, so Auto-Done still sees when the user really flagged it.
    let flagged = exec(
        conn,
        "UPDATE runs SET flag_id = (SELECT flag_id FROM runs WHERE id = ?2) \
         WHERE id = ?1 AND flag_id IS NULL AND (SELECT flag_id FROM runs WHERE id = ?2) IS NOT NULL",
        keep,
        drop,
    )
    .await?;
    if flagged > 0 {
        exec(conn, "UPDATE runs SET flag_set_at = (SELECT flag_set_at FROM runs WHERE id = ?2) WHERE id = ?1", keep, drop)
            .await?;
    }
    Ok(())
}

/// Point everything that names `drop` at `keep`; returns how many rows changed.
async fn repoint(conn: &mut SqliteConnection, keep: &str, drop: &str) -> Result<u64, String> {
    // One open side chat per main run (0064): B's goes to the archive when the kept run has one.
    let archived = exec(
        conn,
        "UPDATE runs SET archived_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') \
         WHERE side_of_run_id = ?2 AND archived_at IS NULL AND deleted_at IS NULL \
           AND EXISTS (SELECT 1 FROM runs WHERE side_of_run_id = ?1 AND archived_at IS NULL AND deleted_at IS NULL)",
        keep,
        drop,
    )
    .await?;
    if archived > 0 {
        tracing::info!(event = "session_merge_side_chat_archived", kept_run = keep, dropped_run = drop);
    }
    let mut n = 0;
    for sql in [
        // Before B's row goes: its unlink trigger (0014) would clear the fork's source.
        "UPDATE runs SET forked_from_run_id = ?1 WHERE forked_from_run_id = ?2 AND id <> ?1",
        "UPDATE runs SET side_of_run_id = ?1 WHERE side_of_run_id = ?2 AND id <> ?1",
        "UPDATE runs SET conductor_run_id = ?1 WHERE conductor_run_id = ?2 AND id <> ?1",
        "UPDATE notes SET run_id = ?1 WHERE run_id = ?2",
        "UPDATE run_quotes SET source_run_id = ?1 WHERE source_run_id = ?2",
        "UPDATE schedules SET last_run_id = ?1 WHERE last_run_id = ?2",
        "UPDATE routing_decisions SET run_id = ?1 WHERE run_id = ?2",
        "UPDATE routing_decisions SET worker_run_id = ?1 WHERE worker_run_id = ?2",
        "UPDATE plan_usage_samples SET run_id = ?1 WHERE run_id = ?2",
        "UPDATE skill_proposals SET run_id = ?1 WHERE run_id = ?2",
        "UPDATE mcp_servers SET proposed_run_id = ?1 WHERE proposed_run_id = ?2",
        "UPDATE remote_audit SET run_id = ?1 WHERE run_id = ?2",
    ] {
        n += exec(conn, sql, keep, drop).await?;
    }
    Ok(n)
}

/// Run `sql` with `?1` = the kept run, `?2` = the dropped one.
async fn exec(conn: &mut SqliteConnection, sql: &str, keep: &str, drop: &str) -> Result<u64, String> {
    sqlx::query(sql)
        .bind(keep)
        .bind(drop)
        .execute(&mut *conn)
        .await
        .map(|r| r.rows_affected())
        .map_err(|e| format!("{e} ({})", sql.split_whitespace().take(3).collect::<Vec<_>>().join(" ")))
}

async fn ids(conn: &mut SqliteConnection, sql: &str, run_id: &str) -> Result<Vec<String>, String> {
    sqlx::query_scalar(sql).bind(run_id).fetch_all(&mut *conn).await.map_err(|e| e.to_string())
}

/// How far card B's log moved inside the kept run's when B's log is, up to what was
/// carried, the end of the kept run's merged log.
pub(crate) fn offset_shift(old_len: u64, new_len: u64) -> i64 {
    new_len as i64 - old_len as i64
}

/// The offset in `new_log` of the record that started at `offset` in `old_log`, and
/// whether the same whole line was found there: the one nearest to where
/// [`offset_shift`] puts it (in a chain of three, B's log is the middle of the merged
/// one, not its end), else that shifted place. The viewer still matches a bookmark by
/// its label near the offset (`src/lib/bookmarks.ts`).
pub(crate) fn reanchored(old_log: &str, new_log: &str, offset: u64) -> (u64, bool) {
    let guess = (offset as i64 + offset_shift(old_log.len() as u64, new_log.len() as u64)).max(0) as u64;
    let Some(line) = line_at(old_log, offset) else { return (guess, false) };
    let bytes = new_log.as_bytes();
    new_log
        .match_indices(line)
        .map(|(at, _)| at)
        .filter(|&at| at == 0 || bytes[at - 1] == b'\n')
        .filter(|&at| bytes.get(at + line.len()).is_none_or(|b| *b == b'\n'))
        .min_by_key(|&at| (at as i64 - guess as i64).unsigned_abs())
        .map_or((guess, false), |at| (at as u64, true))
}

/// The whole line starting at byte `offset`, when a non-empty one starts there.
fn line_at(text: &str, offset: u64) -> Option<&str> {
    let at = usize::try_from(offset).ok()?;
    if at >= text.len() || !text.is_char_boundary(at) || (at > 0 && text.as_bytes()[at - 1] != b'\n') {
        return None;
    }
    text[at..].split('\n').next().filter(|l| !l.is_empty())
}

/// Put the moved bookmarks and prompt quotes on their records in the kept run's log
/// (`new_log`), from where they were in card B's (`old_log`; None when B had no readable
/// log: a bookmark then gets its old offset back). A bookmark whose record, found again,
/// already holds one of the kept run's (the same turn bookmarked on both cards) goes; one
/// that clashes on a place not found by its record keeps its place past the kept run's
/// offsets (the viewer finds it by its label). Returns (rows re-anchored, bookmarks dropped).
pub(crate) async fn reanchor(db: &sqlx::SqlitePool, report: &MergeReport, old_log: Option<&str>, new_log: &str) -> (u64, u64) {
    let (mut moved, mut dropped) = (0, 0);
    let place = |offset: i64| old_log.map_or((offset, false), |old| {
        let (at, found) = reanchored(old, new_log, offset.max(0) as u64);
        (at as i64, found)
    });
    for (id, offset) in &report.bookmarks {
        let (to, found) = place(*offset);
        let set = sqlx::query("UPDATE OR IGNORE run_bookmarks SET log_offset = ? WHERE id = ?").bind(to).bind(id);
        match set.execute(db).await {
            Ok(r) if r.rows_affected() > 0 => moved += 1,
            Ok(_) if !found => tracing::info!(event = "session_merge_bookmark_kept_apart", id = %id),
            Ok(_) => match sqlx::query("DELETE FROM run_bookmarks WHERE id = ?").bind(id).execute(db).await {
                Ok(r) => {
                    dropped += r.rows_affected();
                    tracing::info!(event = "session_merge_bookmark_duplicate", id = %id);
                }
                Err(error) => tracing::warn!(event = "session_merge_reanchor_failed", id = %id, %error),
            },
            Err(error) => tracing::warn!(event = "session_merge_reanchor_failed", id = %id, %error),
        }
    }
    if old_log.is_none() {
        return (moved, dropped);
    }
    for id in &report.prompt_quotes {
        let offset = match sqlx::query_scalar::<_, i64>("SELECT prompt_offset FROM run_quotes WHERE id = ?").bind(id).fetch_optional(db).await {
            Ok(Some(offset)) => offset,
            Ok(None) => continue,
            Err(error) => {
                tracing::warn!(event = "session_merge_reanchor_failed", id = %id, %error);
                continue;
            }
        };
        let (to, _) = place(offset);
        if to == offset {
            continue;
        }
        match sqlx::query("UPDATE run_quotes SET prompt_offset = ? WHERE id = ?").bind(to).bind(id).execute(db).await {
            Ok(r) => moved += r.rows_affected(),
            Err(error) => tracing::warn!(event = "session_merge_reanchor_failed", id = %id, %error),
        }
    }
    (moved, dropped)
}

/// File left in a merged card's pastes folder and run folder, naming the run its
/// conversation now lives in. Their files stay where they are: B's transcript, now part of
/// the kept run's chain, names them by path (a paste the CLI read, a large MCP result it
/// was pointed at). Storage cleanup counts such a folder as that run's ([`merged_owner`]);
/// once that run is gone too, the folder is an orphan the cleanup takes.
const MERGED_INTO: &str = ".merged-into";

/// Hand card B's pastes folder and run folder over to the kept run `keep`
/// ([`MERGED_INTO`]). Done before the merge's transaction, so a cleanup never sees them
/// unowned once B's row goes; a marker left by a merge that does not happen is harmless
/// (B's own name still has its run).
pub(crate) fn hand_over_folders(project_path: &str, drop: &str, keep: &str) {
    hand_over(&crate::data_root::get().runs_dir(project_path), drop, keep);
    if let Some(pastes) = crate::commands::paste_as_file::root() {
        hand_over(&pastes, drop, keep);
    }
}

/// Once card B's row is gone: its skipped-MCP memory and, once its log was carried
/// (`log_carried`), that log. Its transcripts stay: they are the kept run's chain.
pub(crate) fn forget_files(project_path: &str, drop: &str, log_carried: bool) {
    if log_carried {
        let _ = std::fs::remove_file(crate::data_root::get().run_log(project_path, drop));
    }
    crate::runs::mcp_blocked::forget_skipped(drop);
}

/// Mark folder `drop` in `parent`, and every folder there already handed over to `drop`
/// (a card merged into B before B was), as run `keep`'s.
pub(crate) fn hand_over(parent: &std::path::Path, drop: &str, keep: &str) {
    let Ok(entries) = std::fs::read_dir(parent) else { return };
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let dir = entry.path();
        if entry.file_name().to_str() != Some(drop) && merged_owner(&dir).as_deref() != Some(drop) {
            continue;
        }
        if let Err(error) = std::fs::write(dir.join(MERGED_INTO), keep) {
            tracing::warn!(event = "session_merge_hand_over_failed", path = %dir.display(), %error);
        }
    }
}

/// The run a merged card's folder was handed over to, if it was.
pub(crate) fn merged_owner(dir: &std::path::Path) -> Option<String> {
    let id = std::fs::read_to_string(dir.join(MERGED_INTO)).ok()?;
    let id = id.trim();
    let ok = !id.is_empty() && id.len() <= 100 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    ok.then(|| id.to_owned())
}

/// The kept run's log with card B's appended, before the sync rebuilds it, without B's
/// leading copies of A's last records ([`copies_end`]), so each prompt appears once and
/// RT-53's carry (`app_carry`), matching prompts by their text, brings both cards' quote
/// cards and durations into the rebuilt log. Until a rebuild succeeds, it is also the log
/// the card shows.
pub(crate) fn folded(kept: &str, dropped: &str) -> String {
    let own = &dropped[copies_end(kept, dropped)..];
    let mut out = String::with_capacity(kept.len() + own.len() + 1);
    out.push_str(kept);
    if !out.is_empty() && !out.ends_with('\n') && !own.is_empty() {
        out.push('\n');
    }
    out.push_str(own);
    out
}

/// Where card B's own part of `dropped` starts. B's first prompts are copies when they
/// are, in order, the kept log's last ones, by their text as `app_carry` keys them: the
/// kept log's line of a prompt sent from the app also holds its quote set and the app's
/// time, so the lines differ. The copies end at B's next prompt. With no such prompts,
/// B's leading lines that the kept log has byte for byte are the copies.
fn copies_end(kept: &str, dropped: &str) -> usize {
    let theirs: Vec<Option<String>> = kept.lines().filter_map(prompt_of).collect();
    let mut at = 0;
    let mut ours: Vec<(usize, Option<String>)> = Vec::new();
    for line in dropped.split_inclusive('\n') {
        if let Some(key) = prompt_of(line) {
            ours.push((at, key));
        }
        at += line.len();
    }
    // The copies can only start where B's first prompt sits in A's log: those few places
    // are tried, longest run of copies first, not every length.
    let first = ours.first().and_then(|(_, key)| key.as_ref());
    let starts = (0..theirs.len()).filter(|&i| first.is_some() && theirs[i].as_ref() == first);
    let copied = starts.map(|i| theirs.len() - i).find(|&k| {
        let (head, tail) = (&ours[..k.min(ours.len())], &theirs[theirs.len() - k..]);
        head.len() == k && head.iter().all(|(_, key)| key.is_some()) && head.iter().map(|(_, key)| key).eq(tail.iter())
    });
    if let Some(k) = copied {
        return ours.get(k).map_or(dropped.len(), |&(at, _)| at);
    }
    let have: HashSet<&str> = kept.lines().collect();
    let mut at = 0;
    for line in dropped.split_inclusive('\n') {
        if !have.contains(line.trim_end_matches('\n').trim_end_matches('\r')) {
            break;
        }
        at += line.len();
    }
    at
}

/// `Some(its key)` when `line` is a prompt the user sent ([`super::app_carry::is_prompt`]).
fn prompt_of(line: &str) -> Option<Option<String>> {
    let line = line.trim();
    if !line.starts_with('{') || !line.contains("\"user\"") {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    super::app_carry::is_prompt(&v).then(|| super::app_carry::prompt_key(&v))
}

#[cfg(test)]
#[path = "session_merge_tests.rs"]
mod tests;
