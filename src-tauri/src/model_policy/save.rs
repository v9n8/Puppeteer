//! Saving the list of models that are on (V3-62-AC-12/13). A default that names
//! a model the new list turns off moves to the first model still on for its
//! engine, in the same transaction as the list, so a default is never left off.
//! The routing table moves off it in that transaction too (a `model_off` version).

use serde::Serialize;
use sqlx::{Row, SqliteConnection};
use tauri::State;

use super::{first_enabled, intersect, is_disabled, load_aliases, load_catalog, resolve_allowed, save_impact, EnabledModels, SETTING};
use crate::commands::settings::DEFAULT_CLAUDE_FALLBACK_MODEL;
use crate::db::Db;
use crate::impact::{self, ImpactPlan, Origin};
use crate::runs::routing::update::{self, model_off, Change};
use crate::runs::subagent_env::INHERIT;

/// A project's default model of each engine (`None` = follows the global one).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectModels {
    pub id: String,
    pub name: String,
    pub claude: Option<String>,
    pub codex: Option<String>,
    /// The project's own list (Project › Model, V3-64); `None` = follows Settings.
    pub enabled: Option<EnabledModels>,
}

/// Every place that names a default model.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DefaultSlots {
    pub claude_model: String,
    pub codex_model: String,
    /// `None` while unset ([`DEFAULT_CLAUDE_FALLBACK_MODEL`] applies); `""` = off.
    pub claude_fallback_model: Option<String>,
    /// Translation model of each engine (`translate_model` is Claude's).
    pub translate_model: String,
    pub translate_codex_model: String,
    /// `codex_fallback_model`; "" = off.
    pub codex_fallback_model: String,
    /// `claude_subagent_model`; "" = the session's model.
    pub claude_subagent_model: String,
    /// Projects not in the Trash.
    pub projects: Vec<ProjectModels>,
}

/// One default moved off a model that is now off. `place` is the setting key, or
/// `project.<column>` with the project named.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DefaultChange {
    pub place: String,
    pub from: String,
    pub to: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
}

/// What a save of the list moves. Named fields, so a new kind of move is a new
/// field and a new default slot one more `DefaultChange`, without breaking the UI.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ModelMoves {
    pub defaults: Vec<DefaultChange>,
    /// The routing table rows that move, as the version's log stores them.
    pub routing: Vec<Change>,
    /// The `model_off` version a real save wrote; windows hear of it by event.
    #[serde(skip)]
    pub routing_version: Option<i64>,
}

impl DefaultChange {
    fn setting(place: &str, from: &str, to: String) -> Self {
        Self { place: place.to_string(), from: from.trim().to_string(), to, project_id: None, project_name: None }
    }
}

/// What `value` becomes on `engine`: `None` when it stays (empty, an alias the
/// last scan did not list, an id or alias that is on), else the first id still
/// on, or `""` (the engine picks).
fn moved(engine: &str, value: &str, enabled: &EnabledModels) -> Option<String> {
    is_disabled(engine, value, enabled).then(|| first_enabled(engine, enabled))
}

/// The fallback setting may list several models (tried in order): the ones now
/// off are dropped, and with none left it goes back to the `sonnet` alias. When
/// that alias is off too it becomes `""`, which [`save_planned`] fills from the catalog.
fn moved_fallback(value: &str, enabled: &EnabledModels) -> Option<String> {
    let items: Vec<&str> = value.split(',').map(str::trim).filter(|m| !m.is_empty()).collect();
    if !items.iter().any(|m| is_disabled("claude", m, enabled)) {
        return None;
    }
    let kept: Vec<&str> = items.into_iter().filter(|m| !is_disabled("claude", m, enabled)).collect();
    Some(if !kept.is_empty() {
        kept.join(",")
    } else if is_disabled("claude", DEFAULT_CLAUDE_FALLBACK_MODEL, enabled) {
        String::new()
    } else {
        DEFAULT_CLAUDE_FALLBACK_MODEL.to_string()
    })
}

/// The defaults `enabled` moves, in a stable order (global ones, then projects).
pub fn reassign_defaults(current: &DefaultSlots, enabled: &EnabledModels) -> Vec<DefaultChange> {
    let mut out = Vec::new();
    for (place, engine, value) in [
        ("claude_model", "claude", &current.claude_model),
        ("codex_model", "codex", &current.codex_model),
        ("translate_model", "claude", &current.translate_model),
        ("translate_codex_model", "codex", &current.translate_codex_model),
    ] {
        if let Some(to) = moved(engine, value, enabled) {
            out.push(DefaultChange::setting(place, value, to));
        }
    }
    if let Some(value) = &current.claude_fallback_model {
        if let Some(to) = moved_fallback(value, enabled) {
            out.push(DefaultChange::setting("claude_fallback_model", value, to));
        }
    }
    // Off, these go back to "" (no fallback / the session's model), as at run time.
    // `default` / `inherit` name no model, though a scan maps `default` to an id.
    for (place, engine, value) in [
        ("codex_fallback_model", "codex", &current.codex_fallback_model),
        ("claude_subagent_model", "claude", &current.claude_subagent_model),
    ] {
        if !matches!(value.trim(), "default" | INHERIT) && is_disabled(engine, value, enabled) {
            out.push(DefaultChange::setting(place, value, String::new()));
        }
    }
    for p in &current.projects {
        // A project with its own list (V3-64) keeps its defaults within both lists.
        let enabled = &intersect(enabled, p.enabled.as_ref());
        for (column, engine, value) in [
            ("default_model_claude", "claude", &p.claude),
            ("default_model_codex", "codex", &p.codex),
        ] {
            let Some(value) = value else { continue };
            if let Some(to) = moved(engine, value, enabled) {
                out.push(DefaultChange {
                    place: format!("project.{column}"),
                    from: value.trim().to_string(),
                    to,
                    project_id: Some(p.id.clone()),
                    project_name: Some(p.name.clone()),
                });
            }
        }
    }
    out
}

pub(super) async fn read_slots(conn: &mut SqliteConnection) -> Result<DefaultSlots, String> {
    let rows = sqlx::query(
        "SELECT key, value FROM settings WHERE key IN \
         ('claude_model', 'codex_model', 'claude_fallback_model', 'translate_model', 'translate_codex_model', \
          'codex_fallback_model', 'claude_subagent_model')",
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| e.to_string())?;
    let mut slots = DefaultSlots::default();
    for row in rows {
        let value: String = row.get("value");
        match row.get::<String, _>("key").as_str() {
            "claude_model" => slots.claude_model = value,
            "codex_model" => slots.codex_model = value,
            "claude_fallback_model" => slots.claude_fallback_model = Some(value),
            "translate_model" => slots.translate_model = value,
            "translate_codex_model" => slots.translate_codex_model = value,
            "codex_fallback_model" => slots.codex_fallback_model = value,
            "claude_subagent_model" => slots.claude_subagent_model = value,
            _ => {}
        }
    }
    let projects = sqlx::query(
        "SELECT id, name, default_model_claude, default_model_codex, enabled_models FROM projects \
         WHERE deleted_at IS NULL ORDER BY name COLLATE NOCASE, id",
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| e.to_string())?;
    slots.projects = projects
        .iter()
        .map(|r| ProjectModels {
            id: r.get("id"),
            name: r.get("name"),
            claude: r.get("default_model_claude"),
            codex: r.get("default_model_codex"),
            enabled: r.get::<Option<String>, _>("enabled_models").map(|raw| EnabledModels::parse(Some(&raw))),
        })
        .collect();
    Ok(slots)
}

/// The global default model of each engine (Claude, Codex) once `changes` are
/// written: its own move, else today's value.
pub(super) fn global_models_after(slots: &DefaultSlots, changes: &[DefaultChange]) -> [String; 2] {
    let after = |place: &str, now: &str| {
        changes.iter().find(|c| c.place == place).map_or_else(|| now.trim().to_string(), |c| c.to.clone())
    };
    [after("claude_model", &slots.claude_model), after("codex_model", &slots.codex_model)]
}

pub(super) async fn write_change(
    conn: &mut SqliteConnection,
    change: &DefaultChange,
    globals: &[String; 2],
) -> Result<(), sqlx::Error> {
    match (&change.project_id, change.place.strip_prefix("project.")) {
        (Some(id), Some(column)) => {
            // `column` is one of the two names `reassign_defaults` writes.
            let (sql, global) = match column {
                "default_model_claude" => ("UPDATE projects SET default_model_claude = ? WHERE id = ?", &globals[0]),
                _ => ("UPDATE projects SET default_model_codex = ? WHERE id = ?", &globals[1]),
            };
            // A project with no model left, or moved onto the global default,
            // follows the global default (NULL), so a later change there carries it.
            let to = Some(change.to.as_str()).filter(|v| !v.is_empty() && *v != global.as_str());
            sqlx::query(sql).bind(to).bind(id).execute(&mut *conn).await?;
        }
        _ => {
            sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)")
                .bind(&change.place)
                .bind(&change.to)
                .execute(&mut *conn)
                .await?;
        }
    }
    Ok(())
}

/// [`save_planned`] without the plan or the fingerprint check (the tests' short form).
#[cfg(test)]
pub(crate) async fn save(db: &Db, value: &str, dry_run: bool) -> Result<ModelMoves, String> {
    save_planned(db, value, dry_run, None).await.map(|(moves, _)| moves)
}

/// Save `value` as the list of models that are on and move the defaults and
/// the routing table rows it turns off. `dry_run` only reports the moves.
/// Nothing is written when any write fails. Also returns the impact plan of the
/// same moves, built from the same reads, so the preview lists exactly what the
/// save writes. A real save whose plan no longer matches `expected` fails with
/// `impact_changed:` before any write.
pub async fn save_planned(
    db: &Db,
    value: &str,
    dry_run: bool,
    expected: Option<&str>,
) -> Result<(ModelMoves, ImpactPlan), String> {
    if !serde_json::from_str::<serde_json::Value>(value).is_ok_and(|v| v.is_object()) {
        return Err(format!("{SETTING} must be a JSON object"));
    }
    let enabled = EnabledModels::parse(Some(value)).with_claude_aliases(load_aliases(db).await);
    // Read before the transaction: the catalog reads through the pool.
    let claude = crate::commands::models::replacement(db, "claude", &enabled).await?;
    let codex = crate::commands::models::replacement(db, "codex", &enabled).await?;
    // Where a fallback with nothing left goes once the `sonnet` alias is off too.
    let catalogs = [load_catalog(db, "claude").await, load_catalog(db, "codex").await];
    let fallback = resolve_allowed("claude", DEFAULT_CLAUDE_FALLBACK_MODEL, &enabled, &catalogs[0]);
    // A save holds the routing lock from the table read to the commit, so no other version lands in
    // between; lock first, then the write lock, as every routing writer does.
    let _one_at_a_time = if dry_run { None } else { Some(update::LOCK.lock().await) };
    // Through the pool too, before the transaction.
    let routing = model_off::plan(db, &enabled).await?;
    // IMMEDIATE when saving: it reads before it writes, and a deferred BEGIN fails at once when another
    // writer holds the lock. The preview only reads, so it never waits on a writer.
    let begin = if dry_run { "BEGIN" } else { "BEGIN IMMEDIATE" };
    let mut tx = db.begin_with(begin).await.map_err(|e| e.to_string())?;
    let slots = read_slots(&mut tx).await?;
    let mut changes = reassign_defaults(&slots, &enabled);
    // An app default moves to the engine's reported default before an arbitrary first ID.
    for change in changes.iter_mut().filter(|c| c.project_id.is_none()) {
        let better = match change.place.as_str() {
            "claude_model" => &claude,
            "codex_model" => &codex,
            "claude_fallback_model" if change.to.is_empty() => {
                tracing::info!(event = "claude_fallback_resolved", from = %change.from, to = ?fallback.model, reason = fallback.reason.as_str(), dry_run);
                &fallback.model
            }
            _ => continue,
        };
        if let Some(id) = better {
            change.to = id.clone();
        }
    }
    let plan = save_impact::plan(&mut tx, &enabled, &slots, &changes, &routing.changes, &catalogs).await?;
    if dry_run {
        return Ok((ModelMoves { defaults: changes, routing: routing.changes, routing_version: None }, plan));
    }
    // Dropping `tx` rolls back: nothing is written.
    impact::ensure_applicable(&plan, expected)?;
    let globals = global_models_after(&slots, &changes);
    sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)")
        .bind(SETTING)
        .bind(enabled.to_json())
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    for change in &changes {
        write_change(&mut tx, change, &globals).await.map_err(|e| e.to_string())?;
    }
    let routing_version = model_off::write(&mut tx, &routing).await?;
    save_impact::clear_schedule_models(&mut tx, &plan).await?;
    tx.commit().await.map_err(|e| e.to_string())?;
    tracing::info!(event = "enabled_models_saved", moved = changes.len(), routing_moved = routing.changes.len());
    Ok((ModelMoves { defaults: changes, routing: routing.changes, routing_version }, plan))
}

/// Settings › Model "Save" (V3-63), after the dialog showed
/// `save_impact::preview_save_enabled_models`; `expected_fingerprint` is its plan's.
#[tauri::command]
pub async fn save_enabled_models(
    app: tauri::AppHandle,
    db: State<'_, Db>,
    value: String,
    expected_fingerprint: Option<String>,
) -> Result<ModelMoves, String> {
    let (moves, plan) = save_planned(db.inner(), &value, false, expected_fingerprint.as_deref()).await?;
    super::notify_changed(&app);
    // No notice: the user saw the moves in the dialog.
    if let Some(version) = moves.routing_version {
        crate::runs::routing::commands::announce(&app, version);
    }
    impact::notify_applied(&app, Origin::Desktop, &plan);
    Ok(moves)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enabled(raw: &str) -> EnabledModels {
        EnabledModels::parse(Some(raw))
    }

    fn change(place: &str, from: &str, to: &str) -> DefaultChange {
        DefaultChange::setting(place, from, to.to_string())
    }

    const SONNET_HAIKU: &str = r#"{"claude":["claude-sonnet-4-6","claude-haiku-4-5"],"codex":null}"#;

    #[test]
    fn each_global_default_moves_to_the_first_model_on() {
        let slots = DefaultSlots {
            claude_model: "claude-opus-4-8".into(),
            codex_model: "gpt-5.4".into(),
            translate_model: "claude-opus-4-8".into(),
            translate_codex_model: "gpt-5.4".into(),
            ..Default::default()
        };
        assert_eq!(
            reassign_defaults(&slots, &enabled(r#"{"claude":["claude-sonnet-4-6","claude-haiku-4-5"],"codex":["gpt-5.5"]}"#)),
            vec![
                change("claude_model", "claude-opus-4-8", "claude-sonnet-4-6"),
                change("codex_model", "gpt-5.4", "gpt-5.5"),
                change("translate_model", "claude-opus-4-8", "claude-sonnet-4-6"),
                change("translate_codex_model", "gpt-5.4", "gpt-5.5"),
            ]
        );
    }

    #[test]
    fn each_translate_model_follows_its_own_engine() {
        // A Codex model off moves the Codex translate model only.
        let slots = DefaultSlots {
            translate_model: "claude-haiku-4-5".into(),
            translate_codex_model: "gpt-5.4".into(),
            ..Default::default()
        };
        let e = enabled(r#"{"claude":null,"codex":["gpt-5.5"]}"#);
        assert_eq!(reassign_defaults(&slots, &e), vec![change("translate_codex_model", "gpt-5.4", "gpt-5.5")]);
        // A Claude model off moves the Claude one, whatever the translate engine.
        let e = enabled(r#"{"claude":[],"codex":null}"#);
        assert_eq!(reassign_defaults(&slots, &e), vec![change("translate_model", "claude-haiku-4-5", "")]);
    }

    #[test]
    fn with_no_model_left_the_engine_picks() {
        let slots = DefaultSlots { claude_model: "claude-opus-4-8".into(), ..Default::default() };
        assert_eq!(
            reassign_defaults(&slots, &enabled(r#"{"claude":[]}"#)),
            vec![change("claude_model", "claude-opus-4-8", "")]
        );
    }

    #[test]
    fn empty_alias_and_models_on_stay() {
        let slots = DefaultSlots {
            claude_model: "sonnet".into(),
            codex_model: String::new(),
            translate_model: "claude-sonnet-4-6".into(),
            claude_fallback_model: Some("sonnet".into()),
            ..Default::default()
        };
        assert!(reassign_defaults(&slots, &enabled(SONNET_HAIKU)).is_empty());
        // `null` = every model of that engine is on.
        let slots = DefaultSlots { codex_model: "gpt-5.1-codex-mini".into(), ..Default::default() };
        assert!(reassign_defaults(&slots, &enabled(SONNET_HAIKU)).is_empty());
        assert!(reassign_defaults(&slots, &EnabledModels::default()).is_empty());
    }

    #[test]
    fn the_fallback_goes_back_to_the_sonnet_alias() {
        let e = enabled(SONNET_HAIKU);
        let one = DefaultSlots { claude_fallback_model: Some("claude-opus-4-8".into()), ..Default::default() };
        assert_eq!(reassign_defaults(&one, &e), vec![change("claude_fallback_model", "claude-opus-4-8", "sonnet")]);
        let list = DefaultSlots {
            claude_fallback_model: Some("claude-opus-4-8, claude-haiku-4-5".into()),
            ..Default::default()
        };
        assert_eq!(
            reassign_defaults(&list, &e),
            vec![change("claude_fallback_model", "claude-opus-4-8, claude-haiku-4-5", "claude-haiku-4-5")]
        );
        // Unset or off ("") stays.
        for v in [None, Some(String::new())] {
            assert!(reassign_defaults(&DefaultSlots { claude_fallback_model: v, ..Default::default() }, &e).is_empty());
        }
    }

    fn with_aliases(raw: &str) -> EnabledModels {
        enabled(raw).with_claude_aliases(
            [("haiku", "claude-haiku-5-5"), ("sonnet", "claude-sonnet-5-5")]
                .into_iter()
                .map(|(a, id)| (a.to_string(), id.to_string()))
                .collect(),
        )
    }

    #[test]
    fn a_default_alias_whose_model_is_off_moves() {
        let e = with_aliases(r#"{"claude":["claude-sonnet-5-5","claude-haiku-4-5-20251001"]}"#);
        let own = enabled(r#"{"claude":["claude-haiku-4-5-20251001","claude-sonnet-5-5"]}"#);
        let slots = DefaultSlots {
            claude_model: "haiku".into(),
            translate_model: "sonnet".into(),
            projects: vec![ProjectModels { id: "p1".into(), name: "A".into(), claude: Some("haiku".into()), codex: None, enabled: Some(own) }],
            ..Default::default()
        };
        let got = reassign_defaults(&slots, &e);
        // `sonnet` runs an id that is on, so it stays.
        assert_eq!(got.len(), 2, "{got:?}");
        assert_eq!(got[0], change("claude_model", "haiku", "claude-sonnet-5-5"));
        assert_eq!(got[1].place, "project.default_model_claude");
        // The project's first model on in both lists.
        assert_eq!((got[1].from.as_str(), got[1].to.as_str()), ("haiku", "claude-haiku-4-5-20251001"));
    }

    #[test]
    fn the_fallback_never_goes_back_to_a_sonnet_alias_that_is_off() {
        let e = with_aliases(r#"{"claude":["claude-haiku-4-5-20251001"]}"#);
        let one = DefaultSlots { claude_fallback_model: Some("claude-opus-4-8".into()), ..Default::default() };
        assert_eq!(reassign_defaults(&one, &e), vec![change("claude_fallback_model", "claude-opus-4-8", "")]);
        // An alias in the list is dropped like an id.
        let list = DefaultSlots { claude_fallback_model: Some("sonnet, claude-haiku-4-5-20251001".into()), ..Default::default() };
        assert_eq!(
            reassign_defaults(&list, &e),
            vec![change("claude_fallback_model", "sonnet, claude-haiku-4-5-20251001", "claude-haiku-4-5-20251001")]
        );
    }

    #[test]
    fn project_defaults_move_too() {
        let slots = DefaultSlots {
            projects: vec![
                ProjectModels { id: "p1".into(), name: "A".into(), claude: Some("claude-opus-4-8".into()), codex: Some("gpt-5.4".into()), enabled: None },
                ProjectModels { id: "p2".into(), name: "B".into(), claude: None, codex: None, enabled: None },
            ],
            ..Default::default()
        };
        let got = reassign_defaults(&slots, &enabled(r#"{"claude":["claude-haiku-4-5"],"codex":[]}"#));
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].place, "project.default_model_claude");
        assert_eq!((got[0].from.as_str(), got[0].to.as_str()), ("claude-opus-4-8", "claude-haiku-4-5"));
        assert_eq!(got[0].project_id.as_deref(), Some("p1"));
        assert_eq!(got[1].place, "project.default_model_codex");
        assert_eq!(got[1].to, "");
    }

    /// V3-64-AC-14: a project with its own list moves to the first model on in both lists.
    #[test]
    fn a_project_with_its_own_list_moves_within_both_lists() {
        let own = enabled(r#"{"claude":["claude-opus-5-5","claude-haiku-4-5","claude-sonnet-4-6"],"codex":["gpt-5.4"]}"#);
        let slots = DefaultSlots {
            projects: vec![ProjectModels {
                id: "p1".into(),
                name: "A".into(),
                claude: Some("claude-opus-5-5".into()),
                codex: Some("gpt-5.4".into()),
                enabled: Some(own),
            }],
            ..Default::default()
        };
        let got = reassign_defaults(&slots, &enabled(r#"{"claude":["claude-sonnet-4-6","claude-haiku-4-5"],"codex":["gpt-5.5"]}"#));
        // Not the global first (sonnet): the project's first that is still on in both.
        assert_eq!((got[0].from.as_str(), got[0].to.as_str()), ("claude-opus-5-5", "claude-haiku-4-5"));
        // Nothing left in both: the project follows Settings again ('' is written as NULL).
        assert_eq!((got[1].from.as_str(), got[1].to.as_str()), ("gpt-5.4", ""));
        assert_eq!(got.len(), 2);
    }

    async fn test_db() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        for sql in [
            "INSERT INTO settings (key, value) VALUES ('translate_engine', 'claude'), ('translate_model', 'claude-opus-4-8')",
            "INSERT INTO projects (id, name, path, created_at, default_model_claude) VALUES \
             ('p1', 'a', '/a', 'c', 'claude-opus-4-8'), ('p2', 'b', '/b', 'c', 'claude-opus-4-8')",
            "UPDATE projects SET deleted_at = 'c' WHERE id = 'p2'",
        ] {
            sqlx::query(sql).execute(&db).await.unwrap();
        }
        db
    }

    async fn setting(db: &Db, key: &str) -> Option<String> {
        sqlx::query_scalar("SELECT value FROM settings WHERE key = ?").bind(key).fetch_optional(db).await.unwrap()
    }

    async fn project_model(db: &Db, id: &str) -> Option<String> {
        sqlx::query_scalar("SELECT default_model_claude FROM projects WHERE id = ?").bind(id).fetch_one(db).await.unwrap()
    }

    #[tokio::test]
    async fn dry_run_reports_and_writes_nothing() {
        let db = test_db().await;
        let got = save(&db, SONNET_HAIKU, true).await.unwrap().defaults;
        assert_eq!(
            serde_json::to_value(&got[0]).unwrap(),
            serde_json::json!({ "place": "translate_model", "from": "claude-opus-4-8", "to": "claude-sonnet-4-6" })
        );
        assert_eq!(got.len(), 2, "{got:?}");
        assert_eq!(setting(&db, SETTING).await, None);
        assert_eq!(setting(&db, "translate_model").await.as_deref(), Some("claude-opus-4-8"));
        assert_eq!(project_model(&db, "p1").await.as_deref(), Some("claude-opus-4-8"));
    }

    #[tokio::test]
    async fn save_writes_the_list_and_the_moves_together() {
        let db = test_db().await;
        let dry = save(&db, SONNET_HAIKU, true).await.unwrap();
        let saved = save(&db, SONNET_HAIKU, false).await.unwrap();
        assert_eq!((saved.defaults, saved.routing), (dry.defaults, dry.routing));
        assert_eq!(setting(&db, SETTING).await.as_deref(), Some(EnabledModels::parse(Some(SONNET_HAIKU)).to_json().as_str()));
        assert_eq!(setting(&db, "translate_model").await.as_deref(), Some("claude-sonnet-4-6"));
        assert_eq!(project_model(&db, "p1").await.as_deref(), Some("claude-sonnet-4-6"));
        // A project in the Trash is left as it is.
        assert_eq!(project_model(&db, "p2").await.as_deref(), Some("claude-opus-4-8"));
        // Nothing left to move the second time.
        assert_eq!(save(&db, SONNET_HAIKU, false).await.unwrap(), ModelMoves::default());
    }

    async fn project_on(db: &Db, id: &str, model: &str) {
        sqlx::query("INSERT INTO projects (id, name, path, created_at, default_model_claude) VALUES (?, ?, ?, 'c', ?)")
            .bind(id)
            .bind(id)
            .bind(format!("/{id}"))
            .bind(model)
            .execute(db)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_project_moved_onto_the_new_global_model_follows_it() {
        let db = test_db().await;
        sqlx::query("INSERT INTO settings (key, value) VALUES ('claude_model', 'claude-opus-4-8')").execute(&db).await.unwrap();
        project_on(&db, "e", "claude-opus-4-8").await;
        let dry = save(&db, SONNET_HAIKU, true).await.unwrap().defaults;
        // The confirm dialog still lists the project's move.
        assert!(dry.iter().any(|c| c.project_id.as_deref() == Some("e") && c.to == "claude-sonnet-4-6"), "{dry:?}");
        assert_eq!(save(&db, SONNET_HAIKU, false).await.unwrap().defaults, dry);
        assert_eq!(setting(&db, "claude_model").await.as_deref(), Some("claude-sonnet-4-6"));
        assert_eq!(project_model(&db, "e").await, None);
    }

    #[tokio::test]
    async fn a_project_moved_onto_the_unchanged_global_model_follows_it() {
        let db = test_db().await;
        sqlx::query("INSERT INTO settings (key, value) VALUES ('claude_model', 'claude-sonnet-4-6')").execute(&db).await.unwrap();
        project_on(&db, "e", "claude-opus-4-8").await;
        save(&db, SONNET_HAIKU, false).await.unwrap();
        assert_eq!(setting(&db, "claude_model").await.as_deref(), Some("claude-sonnet-4-6"));
        assert_eq!(project_model(&db, "e").await, None);
    }

    #[tokio::test]
    async fn a_project_moved_onto_another_model_than_the_global_one_stays_pinned() {
        let db = test_db().await;
        sqlx::query("INSERT INTO settings (key, value) VALUES ('claude_model', 'claude-haiku-4-5')").execute(&db).await.unwrap();
        project_on(&db, "e", "claude-opus-4-8").await;
        save(&db, SONNET_HAIKU, false).await.unwrap();
        assert_eq!(setting(&db, "claude_model").await.as_deref(), Some("claude-haiku-4-5"));
        assert_eq!(project_model(&db, "e").await.as_deref(), Some("claude-sonnet-4-6"));
    }

    #[tokio::test]
    async fn a_failed_write_leaves_everything_as_it_was() {
        let db = test_db().await;
        // Make the project write fail after the settings writes went in.
        sqlx::query(
            "CREATE TRIGGER no_model_change BEFORE UPDATE OF default_model_claude ON projects \
             BEGIN SELECT RAISE(ABORT, 'blocked'); END",
        )
        .execute(&db)
        .await
        .unwrap();
        assert!(save(&db, SONNET_HAIKU, false).await.is_err());
        assert_eq!(setting(&db, SETTING).await, None);
        assert_eq!(setting(&db, "translate_model").await.as_deref(), Some("claude-opus-4-8"));
        // The list turns Opus off, so a routing version was due: it is not written either.
        let versions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM routing_policies").fetch_one(&db).await.unwrap();
        assert_eq!(versions, 1);
    }

    #[tokio::test]
    async fn a_value_that_is_not_an_object_is_refused() {
        let db = test_db().await;
        for bad in ["", "null", "[]", "nope"] {
            assert!(save(&db, bad, false).await.is_err(), "{bad}");
        }
        assert_eq!(setting(&db, SETTING).await, None);
    }

    use crate::commands::models::fixtures::{memory_db, scanned_aliases, set};

    #[tokio::test]
    async fn the_preview_moves_an_alias_default_to_the_reported_default() {
        let db = memory_db().await;
        scanned_aliases(&db).await;
        set(&db, "claude_model", "haiku").await;
        let list = r#"{"claude":["claude-haiku-4-5-20251001","claude-opus-5-5"],"codex":null}"#;
        let dry = save(&db, list, true).await.unwrap().defaults;
        assert_eq!(dry, vec![change("claude_model", "haiku", "claude-opus-5-5")]);
        assert_eq!(setting(&db, "claude_model").await.as_deref(), Some("haiku"));
    }

    #[tokio::test]
    async fn a_fallback_with_every_sonnet_off_takes_the_replacement() {
        let db = memory_db().await;
        scanned_aliases(&db).await;
        set(&db, "claude_fallback_model", "claude-opus-4-8").await;
        let list = r#"{"claude":["claude-haiku-5-5","claude-opus-5-5"],"codex":null}"#;
        let dry = save(&db, list, true).await.unwrap().defaults;
        // No Sonnet on: the reported default, not the `sonnet` alias.
        assert_eq!(dry, vec![change("claude_fallback_model", "claude-opus-4-8", "claude-opus-5-5")]);
        assert_eq!(save(&db, list, false).await.unwrap().defaults, dry);
        assert_eq!(setting(&db, "claude_fallback_model").await.as_deref(), Some("claude-opus-5-5"));
        // Nothing on at all: the fallback is turned off.
        set(&db, "claude_fallback_model", "claude-opus-4-8").await;
        let none = save(&db, r#"{"claude":[],"codex":null}"#, true).await.unwrap().defaults;
        assert!(none.contains(&change("claude_fallback_model", "claude-opus-4-8", "")), "{none:?}");
    }

    /// Another writer holds the write lock when the user saves: the save waits for it
    /// instead of failing with "database is locked".
    #[tokio::test]
    async fn a_save_waits_for_a_concurrent_writer() {
        let app = crate::db::test_support::AppDb::open().await;
        app.under_concurrent_writer(save(&app.db, SONNET_HAIKU, false)).await.unwrap();
        assert_eq!(setting(&app.db, SETTING).await.as_deref(), Some(EnabledModels::parse(Some(SONNET_HAIKU)).to_json().as_str()));
        app.close().await;
    }
}

#[cfg(test)]
#[path = "save_routing_tests.rs"]
mod routing_tests;

#[cfg(test)]
#[path = "save_side_slot_tests.rs"]
mod side_slot_tests;
