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
    /// Bookmarks moved to the kept run, still at their offsets in card B's log.
    pub bookmarks: Vec<String>,
    /// Bookmarks that clashed with one of the kept run's and went with card B.
    pub bookmarks_dropped: u64,
    pub quotes_moved: u64,
    /// Moved quotes of a prompt (`prompt_offset` set), at their offsets in card B's log.
    pub prompt_quotes: Vec<String>,
    /// Link rows (notes, Slack threads) and references now naming the kept run.
    pub links_repointed: u64,
}

/// Move card `drop`'s app-only data to run `keep`, repoint what names `drop`, then
/// delete `drop`'s row. Runs in the caller's transaction, so a failure keeps both cards.
pub(crate) async fn merge_into(conn: &mut SqliteConnection, keep: &str, drop: &str) -> Result<MergeReport, String> {
    let mut report = MergeReport::default();
    merge_columns(conn, keep, drop).await?;

    let before = ids(conn, "SELECT id FROM run_bookmarks WHERE run_id = ?", drop).await?;
    exec(conn, "UPDATE OR IGNORE run_bookmarks SET run_id = ?1 WHERE run_id = ?2", keep, drop).await?;
    let left: HashSet<String> = ids(conn, "SELECT id FROM run_bookmarks WHERE run_id = ?", drop).await?.into_iter().collect();
    report.bookmarks_dropped = left.len() as u64;
    report.bookmarks = before.into_iter().filter(|id| !left.contains(id)).collect();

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
    exec(conn, "DELETE FROM runs WHERE id = ?2", keep, drop).await?;
    Ok(report)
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

/// The offset in `new_log` of the record that started at `offset` in `old_log`: the same
/// whole line nearest to where [`offset_shift`] puts it (in a chain of three, B's log is
/// the middle of the merged one, not its end), else that shifted place. The viewer still
/// matches a bookmark by its label near the offset (`src/lib/bookmarks.ts`).
pub(crate) fn reanchored(old_log: &str, new_log: &str, offset: u64) -> u64 {
    let guess = (offset as i64 + offset_shift(old_log.len() as u64, new_log.len() as u64)).max(0) as u64;
    let Some(line) = line_at(old_log, offset) else { return guess };
    let bytes = new_log.as_bytes();
    new_log
        .match_indices(line)
        .map(|(at, _)| at)
        .filter(|&at| at == 0 || bytes[at - 1] == b'\n')
        .filter(|&at| bytes.get(at + line.len()).is_none_or(|b| *b == b'\n'))
        .min_by_key(|&at| (at as i64 - guess as i64).unsigned_abs())
        .map_or(guess, |at| at as u64)
}

/// The whole line starting at byte `offset`, when a non-empty one starts there.
fn line_at(text: &str, offset: u64) -> Option<&str> {
    let at = usize::try_from(offset).ok()?;
    if at >= text.len() || !text.is_char_boundary(at) || (at > 0 && text.as_bytes()[at - 1] != b'\n') {
        return None;
    }
    text[at..].split('\n').next().filter(|l| !l.is_empty())
}

/// Put the moved bookmarks and prompt quotes on their records in the kept run's rebuilt
/// log. A bookmark whose new place is taken keeps its old offset (label match). Returns
/// how many rows moved.
pub(crate) async fn reanchor(db: &sqlx::SqlitePool, report: &MergeReport, old_log: &str, new_log: &str) -> u64 {
    let mut moved = 0;
    for (ids, get, set) in [
        (
            &report.bookmarks,
            "SELECT log_offset FROM run_bookmarks WHERE id = ?",
            "UPDATE OR IGNORE run_bookmarks SET log_offset = ? WHERE id = ?",
        ),
        (
            &report.prompt_quotes,
            "SELECT prompt_offset FROM run_quotes WHERE id = ?",
            "UPDATE run_quotes SET prompt_offset = ? WHERE id = ?",
        ),
    ] {
        for id in ids {
            let offset = match sqlx::query_scalar::<_, i64>(get).bind(id).fetch_optional(db).await {
                Ok(Some(offset)) => offset,
                Ok(None) => continue,
                Err(error) => {
                    tracing::warn!(event = "session_merge_reanchor_failed", id = %id, %error);
                    continue;
                }
            };
            let to = reanchored(old_log, new_log, offset.max(0) as u64) as i64;
            if to == offset {
                continue;
            }
            match sqlx::query(set).bind(to).bind(id).execute(db).await {
                Ok(r) => moved += r.rows_affected(),
                Err(error) => tracing::warn!(event = "session_merge_reanchor_failed", id = %id, %error),
            }
        }
    }
    moved
}

/// Remove card B's own files once its log was carried: its log, run folder, saved pastes
/// and the skipped-MCP memory (as deleting a run does, `trash_ops`). Its transcripts stay:
/// they are the kept run's chain.
pub(crate) fn forget_files(project_path: &str, drop: &str) {
    let root = crate::data_root::get();
    let _ = std::fs::remove_file(root.run_log(project_path, drop));
    let _ = std::fs::remove_dir_all(root.run_dir(project_path, drop));
    crate::commands::paste_as_file::remove_for_run(drop);
    crate::runs::mcp_blocked::forget_skipped(drop);
}

#[cfg(test)]
#[path = "session_merge_tests.rs"]
mod tests;
