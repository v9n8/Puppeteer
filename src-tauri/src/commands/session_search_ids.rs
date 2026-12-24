//! Session search by a pasted id: a query shaped like a session id (or a prefix
//! of one) finds the run whose own id, engine session id or earlier session id
//! of a continued run starts with it. A side chat's ids find its main session.
//!
//! Ids come from `runs` / `run_transcript_chain`, not from the index, so a run
//! whose log was never indexed is still found.

use super::Scope;
use crate::db::Db;
use serde::Serialize;

const MAX_ID_MATCHES: usize = 20;
/// Fewer hex digits than this collide with ordinary words, so text search only.
const MIN_ID_HEX: usize = 8;
/// One pair of these around a pasted id (copied out of a log or JSON) is ignored.
const QUOTES: [(char, char); 5] = [('"', '"'), ('\'', '\''), ('`', '`'), ('“', '”'), ('‘', '’')];

/// A run found by id, as the Search screen shows it.
#[derive(Debug, Serialize, PartialEq)]
pub struct SessionIdMatch {
    pub run_id: String,
    pub project_id: String,
    pub project_name: String,
    pub title: Option<String>,
    pub engine: String,
    pub run_type: String,
    /// The run's History sort key: last worked on, else created.
    pub activity_at: String,
    /// The id that matched, as stored.
    pub matched_id: String,
    /// How many leading characters of `matched_id` the query matched.
    pub prefix_len: usize,
    /// Matched only through one of the run's side chats.
    pub via_side_chat: bool,
}

/// The lower-cased id prefix `raw` asks for, or `None` when it is not id-shaped:
/// only hex digits and `-` once trimmed and unquoted, with at least
/// [`MIN_ID_HEX`] hex digits.
pub(super) fn id_query(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    if let Some(inner) =
        QUOTES.iter().find_map(|(open, close)| s.strip_prefix(*open).and_then(|rest| rest.strip_suffix(*close)))
    {
        s = inner.trim();
    }
    if !s.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return None;
    }
    if s.chars().filter(char::is_ascii_hexdigit).count() < MIN_ID_HEX {
        return None;
    }
    Some(s.to_ascii_lowercase())
}

/// Runs not in the Trash whose id, session id or earlier session id starts with
/// `query` (case-insensitive), a side chat shown as its main session; most
/// recently active first, one row per run. Empty when `query` is not id-shaped.
pub(super) async fn find(db: &Db, query: &str, project_id: Option<&str>) -> Result<Vec<SessionIdMatch>, sqlx::Error> {
    use sqlx::Row;

    let Some(q) = id_query(query) else {
        return Ok(Vec::new());
    };
    let len = q.chars().count();
    // `rank` orders the ways one run can match: its session id, its run id, an
    // earlier session id. A side chat's match (`s` ≠ `r`) sorts after them all.
    let live = Scope::Live.condition();
    let sql = format!(
        "WITH m(run_id, matched_id, rank) AS (
             SELECT id, session_id, 0 FROM runs WHERE substr(lower(session_id), 1, ?2) = ?1
             UNION ALL SELECT id, id, 1 FROM runs WHERE substr(lower(id), 1, ?2) = ?1
             UNION ALL SELECT run_id, session_id, 2 FROM run_transcript_chain
                       WHERE substr(lower(session_id), 1, ?2) = ?1)
         SELECT r.id AS run_id, r.project_id, p.name AS project_name, r.title, r.engine, r.type AS run_type,
                COALESCE(r.last_activity_at, r.created_at) AS activity_at,
                m.matched_id, s.side_of_run_id IS NOT NULL AS via_side_chat
         FROM m
         JOIN runs s ON s.id = m.run_id
         JOIN runs r ON r.id = COALESCE(s.side_of_run_id, s.id)
         JOIN projects p ON p.id = r.project_id
         WHERE s.deleted_at IS NULL AND {live} AND (?3 IS NULL OR r.project_id = ?3)
         ORDER BY activity_at DESC, r.id, via_side_chat, m.rank, m.matched_id"
    );
    let rows = sqlx::query(&sql).bind(&q).bind(len as i64).bind(project_id).fetch_all(db).await?;
    let mut out: Vec<SessionIdMatch> = Vec::new();
    for r in rows {
        let run_id: String = r.get("run_id");
        // A run's rows are adjacent, best match first.
        if out.last().is_some_and(|m| m.run_id == run_id) {
            continue;
        }
        if out.len() == MAX_ID_MATCHES {
            break;
        }
        out.push(SessionIdMatch {
            run_id,
            project_id: r.get("project_id"),
            project_name: r.get("project_name"),
            title: r.get("title"),
            engine: r.get("engine"),
            run_type: r.get("run_type"),
            activity_at: r.get("activity_at"),
            matched_id: r.get("matched_id"),
            prefix_len: len,
            via_side_chat: r.get("via_side_chat"),
        });
    }
    Ok(out)
}

#[cfg(test)]
#[path = "session_search_ids_tests.rs"]
mod tests;
