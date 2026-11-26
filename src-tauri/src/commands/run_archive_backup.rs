//! Archived sessions in a settings backup (CA-08). Sessions themselves stay on
//! their machine; only the archive stamp travels, and lands on the session the
//! other machine has under the same run id, else the same engine session id
//! (like a bookmark or a flag). A session not there is skipped with a line in
//! the import report; one that runs there right now is left as it is.

use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::commands::settings_backup::{Counts, ImportReport};
use crate::db::Db;

/// The report section the archived sessions are counted under (`settings.backup.sections.archivedSessions`).
pub const SECTION: &str = "archivedSessions";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ArchivedRunEntry {
    pub run_id: String,
    #[serde(default)]
    pub session_id: Option<String>,
    pub archived_at: String,
}

fn err(e: sqlx::Error) -> String {
    e.to_string()
}

/// Every archived session; one in the Trash (or in a project there) stays local.
pub async fn collect(db: &Db) -> Result<Vec<ArchivedRunEntry>, String> {
    Ok(sqlx::query(
        "SELECT r.id, r.session_id, r.archived_at FROM runs r JOIN projects p ON p.id = r.project_id \
         WHERE r.archived_at IS NOT NULL AND r.deleted_at IS NULL AND p.deleted_at IS NULL ORDER BY r.id",
    )
    .fetch_all(db)
    .await
    .map_err(err)?
    .iter()
    .map(|row| ArchivedRunEntry {
        run_id: row.get("id"),
        session_id: row.get("session_id"),
        archived_at: row.get("archived_at"),
    })
    .collect())
}

/// The local run an entry names: same run id, else same engine session.
async fn find_run(db: &Db, entry: &ArchivedRunEntry) -> Result<Option<(String, String, Option<String>)>, String> {
    let by = |column: &str| format!("SELECT id, status, archived_at FROM runs WHERE {column} = ? LIMIT 1");
    let found = sqlx::query_as(&by("id")).bind(&entry.run_id).fetch_optional(db).await.map_err(err)?;
    if found.is_some() {
        return Ok(found);
    }
    let Some(sid) = &entry.session_id else { return Ok(None) };
    sqlx::query_as(&by("session_id")).bind(sid).fetch_optional(db).await.map_err(err)
}

/// Stamp the local sessions `entries` name. Already archived here: unchanged.
pub async fn import(db: &Db, entries: &[ArchivedRunEntry], report: &mut ImportReport) {
    let mut skipped = 0;
    for entry in entries {
        let (id, status, archived_at) = match find_run(db, entry).await {
            Ok(Some(run)) => run,
            Ok(None) => {
                skipped += 1;
                continue;
            }
            Err(e) => {
                report.warnings.push(format!("{SECTION}: session {}: {e}", entry.run_id));
                continue;
            }
        };
        // Archiving refuses a running session; an import does not go around that.
        if status == "running" {
            skipped += 1;
            continue;
        }
        let counts: &mut Counts = report.counts.entry(SECTION.to_string()).or_default();
        if archived_at.is_some() {
            counts.unchanged += 1;
            continue;
        }
        match sqlx::query("UPDATE runs SET archived_at = ? WHERE id = ?").bind(&entry.archived_at).bind(&id).execute(db).await {
            Ok(_) => counts.updated += 1,
            Err(e) => report.warnings.push(format!("{SECTION}: session {}: {e}", entry.run_id)),
        }
    }
    if skipped > 0 {
        report.warnings.push(format!(
            "{SECTION}: {skipped} archived session(s) skipped, the session is not on this machine or is running"
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::session_flags::tests::{add_run, test_db};

    async fn archived_at(db: &Db, id: &str) -> Option<String> {
        sqlx::query_scalar("SELECT archived_at FROM runs WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
    }

    async fn exec(db: &Db, sql: &str) {
        sqlx::query(sql).execute(db).await.unwrap();
    }

    #[tokio::test]
    async fn archived_sessions_round_trip_by_run_id_then_engine_session() {
        // Machine A: r1, r2, r3 archived (r3 in the Trash), r4 not, "gone" only here.
        let a = test_db().await;
        for id in ["r1", "r2", "r3", "r4", "busy", "gone"] {
            add_run(&a, id, "p1", None).await;
        }
        exec(&a, "UPDATE runs SET archived_at = 't1' WHERE id IN ('r1', 'r2', 'r3', 'busy', 'gone')").await;
        exec(&a, "UPDATE runs SET deleted_at = 'd' WHERE id = 'r3'").await;
        let entries = collect(&a).await.unwrap();
        assert_eq!(entries.iter().map(|e| e.run_id.as_str()).collect::<Vec<_>>(), ["busy", "gone", "r1", "r2"]);
        // Through JSON, as the file carries it.
        let entries: Vec<ArchivedRunEntry> = serde_json::from_str(&serde_json::to_string(&entries).unwrap()).unwrap();

        // Machine B: r1 under another id but the same engine session, r2 with the
        // same id, "busy" running, no "gone".
        let b = test_db().await;
        add_run(&b, "x1", "p1", None).await;
        exec(&b, "UPDATE runs SET session_id = 's-r1' WHERE id = 'x1'").await;
        add_run(&b, "r2", "p1", None).await;
        add_run(&b, "busy", "p1", None).await;
        exec(&b, "UPDATE runs SET status = 'running' WHERE id = 'busy'").await;

        let mut report = ImportReport::default();
        import(&b, &entries, &mut report).await;
        assert_eq!(archived_at(&b, "x1").await.as_deref(), Some("t1"));
        assert_eq!(archived_at(&b, "r2").await.as_deref(), Some("t1"));
        assert_eq!(archived_at(&b, "busy").await, None);
        let c = &report.counts[SECTION];
        assert_eq!((c.created, c.updated, c.unchanged), (0, 2, 0), "{:?}", report.warnings);
        assert!(report.warnings.iter().any(|w| w.contains("2 archived session(s) skipped")), "{:?}", report.warnings);

        // A second import changes nothing.
        let mut again = ImportReport::default();
        import(&b, &entries, &mut again).await;
        let c = &again.counts[SECTION];
        assert_eq!((c.updated, c.unchanged), (0, 2));
    }
}
