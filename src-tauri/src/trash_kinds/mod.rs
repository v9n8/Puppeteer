//! The Trash for the kinds that are not sessions or projects (those are
//! `commands/trash.rs`): notes, threads, schedules, MCP servers, VPS servers,
//! response styles, session flags and repositories.
//!
//! Each kind has its own file with `list` / `trash` / `restore` / `purge` /
//! `changed`; the commands here only dispatch to it, through matches with one
//! arm per kind so a new kind cannot be forgotten. A row is in the Trash while
//! its `deleted_at` is set (migration `*_trash_kinds`). None of these commands
//! is exposed to the phone Controller.

use std::path::Path;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

use crate::db::Db;

pub(crate) mod mcp_server;
pub(crate) mod note;
pub(crate) mod repo;
pub(crate) mod response_style;
pub(crate) mod schedule;
pub(crate) mod session_flag;
pub(crate) mod shared;
pub(crate) mod thread;
pub(crate) mod vps_server;

/// What a Trash item is. `src/lib/trashKinds.ts` mirrors the strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrashKind {
    Note,
    Thread,
    Schedule,
    McpServer,
    VpsServer,
    ResponseStyle,
    SessionFlag,
    Repo,
}

impl TrashKind {
    /// Every kind, in the order the Trash lists them.
    pub const ALL: [TrashKind; 8] = [
        TrashKind::Note,
        TrashKind::Thread,
        TrashKind::Schedule,
        TrashKind::McpServer,
        TrashKind::VpsServer,
        TrashKind::ResponseStyle,
        TrashKind::SessionFlag,
        TrashKind::Repo,
    ];
}

/// A row of one kind in the Trash.
#[derive(Debug, Serialize, PartialEq)]
// Built by the kind files once TB-04…TB-10 fill them; every kind is a stub until then.
#[allow(dead_code)]
pub struct TrashItem {
    pub kind: TrashKind,
    pub id: String,
    pub name: String,
    pub project_id: Option<String>,
    pub project_name: Option<String>,
    /// When it went to the Trash (RFC 3339).
    pub deleted_at: String,
    pub created_at: String,
    /// A short extra line for the Trash row (host, path, …), if the kind has one.
    pub detail: Option<String>,
}

/// What a purge could not remove from disk (paths), so the UI can warn about it.
#[derive(Debug, Default, Serialize, PartialEq)]
// Built by the kind files' `purge` once TB-04…TB-10 fill them.
#[allow(dead_code)]
pub struct PurgeOutcome {
    pub leftovers: Vec<String>,
}

/// [`PurgeOutcome`] of every item of a kind, with how many were purged.
#[derive(Debug, Default, Serialize, PartialEq)]
pub struct PurgeKindOutcome {
    pub count: u32,
    pub leftovers: Vec<String>,
    /// One error per item that could not be purged; the other items still were.
    pub errors: Vec<String>,
}

impl PurgeKindOutcome {
    /// Tallies one item's purge. A failed item is kept as an error instead of
    /// ending the batch, so the count and leftovers of the others are not lost.
    fn add(&mut self, item: Result<PurgeOutcome, String>) {
        match item {
            Ok(done) => {
                self.count += 1;
                self.leftovers.extend(done.leftovers);
            }
            Err(e) => self.errors.push(e),
        }
    }
}

async fn list_kind(db: &Db, kind: TrashKind) -> Result<Vec<TrashItem>, String> {
    match kind {
        TrashKind::Note => note::list(db).await,
        TrashKind::Thread => thread::list(db).await,
        TrashKind::Schedule => schedule::list(db).await,
        TrashKind::McpServer => mcp_server::list(db).await,
        TrashKind::VpsServer => vps_server::list(db).await,
        TrashKind::ResponseStyle => response_style::list(db).await,
        TrashKind::SessionFlag => session_flag::list(db).await,
        TrashKind::Repo => repo::list(db).await,
    }
}

async fn restore_kind(db: &Db, kind: TrashKind, id: &str) -> Result<(), String> {
    match kind {
        TrashKind::Note => note::restore(db, id).await,
        TrashKind::Thread => thread::restore(db, id).await,
        TrashKind::Schedule => schedule::restore(db, id).await,
        TrashKind::McpServer => mcp_server::restore(db, id).await,
        TrashKind::VpsServer => vps_server::restore(db, id).await,
        TrashKind::ResponseStyle => response_style::restore(db, id).await,
        TrashKind::SessionFlag => session_flag::restore(db, id).await,
        TrashKind::Repo => repo::restore(db, id).await,
    }
}

async fn purge_kind(db: &Db, app_data: &Path, kind: TrashKind, id: &str) -> Result<PurgeOutcome, String> {
    match kind {
        TrashKind::Note => note::purge(db, app_data, id).await,
        TrashKind::Thread => thread::purge(db, app_data, id).await,
        TrashKind::Schedule => schedule::purge(db, app_data, id).await,
        TrashKind::McpServer => mcp_server::purge(db, app_data, id).await,
        TrashKind::VpsServer => vps_server::purge(db, app_data, id).await,
        TrashKind::ResponseStyle => response_style::purge(db, app_data, id).await,
        TrashKind::SessionFlag => session_flag::purge(db, app_data, id).await,
        TrashKind::Repo => repo::purge(db, app_data, id).await,
    }
}

/// The kind's own list event, so its screen refetches.
fn kind_changed(app: &AppHandle, kind: TrashKind) {
    match kind {
        TrashKind::Note => note::changed(app),
        TrashKind::Thread => thread::changed(app),
        TrashKind::Schedule => schedule::changed(app),
        TrashKind::McpServer => mcp_server::changed(app),
        TrashKind::VpsServer => vps_server::changed(app),
        TrashKind::ResponseStyle => response_style::changed(app),
        TrashKind::SessionFlag => session_flag::changed(app),
        TrashKind::Repo => repo::changed(app),
    }
}

/// Something of `kind` left or came back from the Trash: its screen and the
/// Trash refetch.
fn announce(app: &AppHandle, kind: TrashKind) {
    kind_changed(app, kind);
    crate::commands::trash::emit_changed(app);
}

pub(crate) async fn list_trash_items_inner(db: &Db) -> Result<Vec<TrashItem>, String> {
    let mut items = Vec::new();
    for kind in TrashKind::ALL {
        items.extend(list_kind(db, kind).await?);
    }
    Ok(items)
}

pub(crate) async fn restore_item_inner(db: &Db, kind: TrashKind, id: &str) -> Result<(), String> {
    restore_kind(db, kind, id).await
}

pub(crate) async fn purge_item_inner(db: &Db, app_data: &Path, kind: TrashKind, id: &str) -> Result<PurgeOutcome, String> {
    purge_kind(db, app_data, kind, id).await
}

/// Purges every item of `kind` in the Trash. An item that fails goes to
/// `errors` and the next ones still run; only a failed listing is an `Err`.
/// `purged` counts the items gone, so the caller announces what changed.
pub(crate) async fn purge_trash_kind_inner(
    db: &Db,
    app_data: &Path,
    kind: TrashKind,
    purged: &mut u32,
) -> Result<PurgeKindOutcome, String> {
    let mut outcome = PurgeKindOutcome::default();
    for item in list_kind(db, kind).await? {
        outcome.add(purge_kind(db, app_data, kind, &item.id).await);
        *purged = outcome.count;
    }
    Ok(outcome)
}

/// Every item of the eight kinds in the Trash.
#[tauri::command]
pub async fn list_trash_items(db: State<'_, Db>) -> Result<Vec<TrashItem>, String> {
    list_trash_items_inner(db.inner()).await
}

#[tauri::command]
pub async fn restore_item(app: AppHandle, db: State<'_, Db>, kind: TrashKind, id: String) -> Result<(), String> {
    restore_item_inner(db.inner(), kind, &id).await?;
    announce(&app, kind);
    Ok(())
}

/// Deletes an item in the Trash for good; one outside the Trash is refused.
#[tauri::command]
pub async fn purge_item(app: AppHandle, db: State<'_, Db>, kind: TrashKind, id: String) -> Result<PurgeOutcome, String> {
    let app_data = crate::data_root::root_dir().map_err(|e| e.to_string())?;
    let outcome = purge_item_inner(db.inner(), &app_data, kind, &id).await?;
    announce(&app, kind);
    Ok(outcome)
}

/// Deletes every item of `kind` in the Trash for good ("Delete all" of a tab).
#[tauri::command]
pub async fn purge_trash_kind(app: AppHandle, db: State<'_, Db>, kind: TrashKind) -> Result<PurgeKindOutcome, String> {
    let app_data = crate::data_root::root_dir().map_err(|e| e.to_string())?;
    let mut purged = 0;
    let outcome = purge_trash_kind_inner(db.inner(), &app_data, kind, &mut purged).await;
    if purged > 0 {
        announce(&app, kind);
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    const STRINGS: [(TrashKind, &str); 8] = [
        (TrashKind::Note, "note"),
        (TrashKind::Thread, "thread"),
        (TrashKind::Schedule, "schedule"),
        (TrashKind::McpServer, "mcp_server"),
        (TrashKind::VpsServer, "vps_server"),
        (TrashKind::ResponseStyle, "response_style"),
        (TrashKind::SessionFlag, "session_flag"),
        (TrashKind::Repo, "repo"),
    ];

    #[test]
    fn kind_strings_round_trip() {
        assert_eq!(TrashKind::ALL.len(), 8);
        for (i, (kind, s)) in STRINGS.into_iter().enumerate() {
            assert_eq!(TrashKind::ALL[i], kind, "ALL keeps the order of trashKinds.ts");
            assert_eq!(serde_json::to_value(kind).unwrap(), serde_json::json!(s));
            assert_eq!(serde_json::from_value::<TrashKind>(serde_json::json!(s)).unwrap(), kind);
        }
        assert!(serde_json::from_value::<TrashKind>(serde_json::json!("session")).is_err());
    }

    #[test]
    fn item_and_outcomes_serialize_snake_case() {
        let item = TrashItem {
            kind: TrashKind::McpServer,
            id: "m1".into(),
            name: "github".into(),
            project_id: Some("p1".into()),
            project_name: None,
            deleted_at: "2026-12-25T00:00:00+00:00".into(),
            created_at: "2026-12-01T00:00:00+00:00".into(),
            detail: None,
        };
        assert_eq!(
            serde_json::to_value(&item).unwrap(),
            serde_json::json!({
                "kind": "mcp_server",
                "id": "m1",
                "name": "github",
                "project_id": "p1",
                "project_name": null,
                "deleted_at": "2026-12-25T00:00:00+00:00",
                "created_at": "2026-12-01T00:00:00+00:00",
                "detail": null
            })
        );
        let outcome = PurgeOutcome { leftovers: vec!["/x".into()] };
        assert_eq!(serde_json::to_value(&outcome).unwrap(), serde_json::json!({ "leftovers": ["/x"] }));
        let kind_outcome = PurgeKindOutcome { count: 2, leftovers: vec![], errors: vec!["e".into()] };
        assert_eq!(
            serde_json::to_value(&kind_outcome).unwrap(),
            serde_json::json!({ "count": 2, "leftovers": [], "errors": ["e"] })
        );
    }

    #[test]
    fn a_failed_item_keeps_what_the_others_purged() {
        let mut outcome = PurgeKindOutcome::default();
        outcome.add(Ok(PurgeOutcome { leftovers: vec!["/data/slack_threads/t1".into()] }));
        outcome.add(Err("database is locked".into()));
        outcome.add(Ok(PurgeOutcome::default()));
        assert_eq!(
            outcome,
            PurgeKindOutcome {
                count: 2,
                leftovers: vec!["/data/slack_threads/t1".into()],
                errors: vec!["database is locked".into()],
            }
        );
    }

    async fn migrated_db() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        db
    }

    // Stub behaviour; each kind task replaces its own row of this test with real ones.
    #[tokio::test]
    async fn stubs_list_nothing_and_refuse_the_rest() {
        let db = migrated_db().await;
        let app_data = std::env::temp_dir();
        assert!(list_trash_items_inner(&db).await.unwrap().is_empty());
        // Filled kinds have their own tests (`<kind>_tests.rs`).
        let filled = [
            TrashKind::Note,
            TrashKind::Thread,
            TrashKind::Schedule,
            TrashKind::McpServer,
            TrashKind::VpsServer,
            TrashKind::ResponseStyle,
            TrashKind::SessionFlag,
            TrashKind::Repo,
        ];
        for kind in TrashKind::ALL.into_iter().filter(|k| !filled.contains(k)) {
            assert_eq!(
                restore_item_inner(&db, kind, "x").await,
                Err(shared::NOT_SUPPORTED.to_string()),
                "{kind:?}"
            );
            assert_eq!(
                purge_item_inner(&db, &app_data, kind, "x").await,
                Err(shared::NOT_SUPPORTED.to_string()),
                "{kind:?}"
            );
            let mut purged = 0;
            assert_eq!(
                purge_trash_kind_inner(&db, &app_data, kind, &mut purged).await,
                Ok(PurgeKindOutcome::default()),
                "{kind:?}: nothing to purge"
            );
            assert_eq!(purged, 0, "{kind:?}");
        }
    }
}
