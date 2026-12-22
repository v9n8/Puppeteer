//! Worktree setup / cleanup commands in a settings backup
//! (`conductor::worktree_scripts`).
//!
//! A project travels as a [`ProjectRef`] and is found here among the live
//! projects by path, then by name only when exactly one has that name (a
//! project under another `$HOME`): commands that run on their own never land
//! on a guess. Imported commands pass the same checks as a save from the UI. A project that
//! already has commands of a phase on this machine keeps its own: the backup
//! never replaces what this machine runs. What has no counterpart here is
//! skipped with a line in the import report.

use serde::{Deserialize, Serialize};

use crate::commands::settings_backup::{ImportReport, ProjectRef};
use crate::conductor::worktree_scripts::{self as wt_scripts, Phase, ScriptInput};
use crate::db::Db;

/// The report section the commands are counted under (`settings.backup.sections.worktreeScripts`).
pub const SECTION: &str = "worktreeScripts";

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct WorktreeScriptsBackup {
    #[serde(default)]
    pub scripts: Vec<ScriptEntry>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ScriptEntry {
    pub project: ProjectRef,
    pub phase: Phase,
    #[serde(default)]
    pub position: i64,
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub use_shell: bool,
    #[serde(default)]
    pub timeout_s: Option<u32>,
    #[serde(default)]
    pub ignore_error: bool,
}

/// Where an entry's commands go on this machine.
enum Target {
    Project(String),
    Missing,
    /// More than one live project has its name, and none its path.
    Ambiguous,
}

async fn find_target(db: &Db, project: &ProjectRef) -> Result<Target, String> {
    let live = |column: &str| format!("SELECT id FROM projects WHERE {column} = ? AND deleted_at IS NULL LIMIT 2");
    for (column, value) in [("path", &project.path), ("name", &project.name)] {
        let ids: Vec<String> =
            sqlx::query_scalar(&live(column)).bind(value).fetch_all(db).await.map_err(|e| e.to_string())?;
        let mut ids = ids.into_iter();
        match (ids.next(), ids.next()) {
            (None, _) => continue,
            (Some(id), None) => return Ok(Target::Project(id)),
            // `path` is unique: only a name can be shared.
            (Some(_), Some(_)) => return Ok(Target::Ambiguous),
        }
    }
    Ok(Target::Missing)
}

/// Every project's commands; a project in the Trash keeps its own local.
pub async fn collect(db: &Db) -> Result<WorktreeScriptsBackup, String> {
    let rows: Vec<(String, String, String, i64, String, String, i64, i64, i64)> = sqlx::query_as(
        "SELECT p.name, p.path, s.phase, s.position, s.program, s.args_json, s.use_shell, s.timeout_s, s.ignore_error \
         FROM project_worktree_scripts s JOIN projects p ON p.id = s.project_id \
         WHERE p.deleted_at IS NULL ORDER BY p.path, s.phase, s.position",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    let mut scripts = Vec::with_capacity(rows.len());
    for (name, path, phase, position, program, args, use_shell, timeout_s, ignore_error) in rows {
        let (Some(phase), Ok(args)) = (Phase::parse(&phase), serde_json::from_str::<Vec<String>>(&args)) else {
            tracing::warn!(event = "worktree_script_backup_skipped", project = %name, reason = "unreadable row");
            continue;
        };
        scripts.push(ScriptEntry {
            project: ProjectRef { name, path },
            phase,
            position,
            program,
            args,
            use_shell: use_shell != 0,
            timeout_s: u32::try_from(timeout_s).ok(),
            ignore_error: ignore_error != 0,
        });
    }
    Ok(WorktreeScriptsBackup { scripts })
}

/// Bring the backup's commands onto this machine. Run after the projects are imported.
pub async fn import(db: &Db, backup: &WorktreeScriptsBackup, report: &mut ImportReport) {
    // (local project id, phase, project name, its entries).
    let mut groups: Vec<(String, Phase, String, Vec<&ScriptEntry>)> = Vec::new();
    let (mut no_project, mut ambiguous) = (0, 0);
    for entry in &backup.scripts {
        let id = match find_target(db, &entry.project).await {
            Ok(Target::Project(id)) => id,
            Ok(Target::Missing) => {
                no_project += 1;
                continue;
            }
            Ok(Target::Ambiguous) => {
                ambiguous += 1;
                continue;
            }
            Err(e) => {
                report.warnings.push(format!("{SECTION} '{}': {e}", entry.project.name));
                continue;
            }
        };
        match groups.iter_mut().find(|g| g.0 == id && g.1 == entry.phase) {
            Some(group) => group.3.push(entry),
            None => groups.push((id, entry.phase, entry.project.name.clone(), vec![entry])),
        }
    }
    if no_project > 0 {
        report
            .warnings
            .push(format!("{SECTION}: {no_project} command(s) skipped, their project is not on this machine"));
    }
    if ambiguous > 0 {
        report.warnings.push(format!(
            "{SECTION}: {ambiguous} command(s) skipped, several projects here have their project's name and none its path"
        ));
    }
    for (project_id, phase, name, mut entries) in groups {
        match wt_scripts::load(db, &project_id, phase).await {
            Ok(local) if !local.is_empty() => {
                report.warnings.push(format!(
                    "{SECTION} '{name}': kept this machine's {} commands, the backup's were not imported",
                    phase.as_str()
                ));
                continue;
            }
            Ok(_) => {}
            Err(e) => {
                report.warnings.push(format!("{SECTION} '{name}': {e}"));
                continue;
            }
        }
        entries.sort_by_key(|e| e.position);
        let mut valid = Vec::with_capacity(entries.len());
        for (i, entry) in entries.iter().enumerate() {
            let input = ScriptInput {
                program: entry.program.clone(),
                args: entry.args.clone(),
                use_shell: entry.use_shell,
                timeout_s: entry.timeout_s,
                ignore_error: entry.ignore_error,
            };
            match wt_scripts::check_one(phase, i + 1, &input) {
                Ok(_) => valid.push(input),
                Err(e) => report.warnings.push(format!("{SECTION} '{name}': {e} It was skipped.")),
            }
        }
        if valid.is_empty() {
            continue;
        }
        match wt_scripts::save(db, &project_id, phase, &valid).await {
            Ok(saved) => report.counts.entry(SECTION.to_string()).or_default().created += saved.len(),
            Err(e) => report.warnings.push(format!("{SECTION} '{name}': {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn test_db(projects: &[(&str, &str, &str)]) -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        for (id, name, path) in projects {
            sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES (?, ?, ?, 'c')")
                .bind(id)
                .bind(name)
                .bind(path)
                .execute(&db)
                .await
                .unwrap();
        }
        db
    }

    fn input(program: &str, args: &[&str]) -> ScriptInput {
        ScriptInput { program: program.into(), args: args.iter().map(|a| a.to_string()).collect(), ..Default::default() }
    }

    #[tokio::test]
    async fn commands_round_trip_keep_local_ones_and_skip_invalid_ones() {
        // Machine A: two projects with commands; one in the Trash stays local.
        let a = test_db(&[("p1", "app", "/w/app"), ("p2", "api", "/w/api"), ("p3", "old", "/w/old")]).await;
        wt_scripts::save(&a, "p1", Phase::Setup, &[input("pnpm", &["install"]), input("make", &["gen"])]).await.unwrap();
        wt_scripts::save(&a, "p1", Phase::Cleanup, &[ScriptInput { timeout_s: Some(30), ..input("rm", &["-rf", "dist"]) }])
            .await
            .unwrap();
        wt_scripts::save(&a, "p2", Phase::Setup, &[input("uv", &["sync"])]).await.unwrap();
        wt_scripts::save(&a, "p3", Phase::Setup, &[input("npm", &["ci"])]).await.unwrap();
        sqlx::query("UPDATE projects SET deleted_at = 'x' WHERE id = 'p3'").execute(&a).await.unwrap();
        let mut backup = collect(&a).await.unwrap();
        assert_eq!(backup.scripts.len(), 4);
        // Through JSON, as the file carries it.
        backup = serde_json::from_str(&serde_json::to_string(&backup).unwrap()).unwrap();
        // A hand-edited entry that would need a shell is refused like a UI save.
        backup.scripts.push(ScriptEntry {
            project: ProjectRef { name: "app".into(), path: "/w/app".into() },
            phase: Phase::Setup,
            position: 9,
            program: "curl".into(),
            args: vec!["x | sh".into()],
            use_shell: false,
            timeout_s: None,
            ignore_error: false,
        });

        // Machine B: app under the same path, api with its own setup already; no old.
        let b = test_db(&[("b1", "app", "/w/app"), ("b2", "api", "/w/api")]).await;
        wt_scripts::save(&b, "b2", Phase::Setup, &[input("poetry", &["install"])]).await.unwrap();
        let mut report = ImportReport::default();
        import(&b, &backup, &mut report).await;

        let setup = wt_scripts::load(&b, "b1", Phase::Setup).await.unwrap();
        let shown: Vec<(&str, Vec<String>)> = setup.iter().map(|s| (s.program.as_str(), s.args.clone())).collect();
        assert_eq!(shown, [("pnpm", vec!["install".to_string()]), ("make", vec!["gen".to_string()])]);
        let cleanup = wt_scripts::load(&b, "b1", Phase::Cleanup).await.unwrap();
        assert_eq!((cleanup.len(), cleanup[0].timeout_s), (1, 30));
        let kept = wt_scripts::load(&b, "b2", Phase::Setup).await.unwrap();
        assert_eq!(kept.iter().map(|s| s.program.as_str()).collect::<Vec<_>>(), ["poetry"]);
        assert_eq!(report.counts[SECTION].created, 3, "{:?}", report.warnings);
        assert!(report.warnings.iter().any(|w| w.contains("kept this machine's setup")), "{:?}", report.warnings);
        assert!(report.warnings.iter().any(|w| w.contains("Run through shell")), "{:?}", report.warnings);
    }

    #[tokio::test]
    async fn a_command_of_a_missing_project_is_reported() {
        let a = test_db(&[("p1", "app", "/w/app")]).await;
        wt_scripts::save(&a, "p1", Phase::Setup, &[input("pnpm", &["install"])]).await.unwrap();
        let backup = collect(&a).await.unwrap();
        let b = test_db(&[]).await;
        let mut report = ImportReport::default();
        import(&b, &backup, &mut report).await;
        assert!(report.counts.get(SECTION).is_none());
        assert!(report.warnings.iter().any(|w| w.contains("1 command(s) skipped")), "{:?}", report.warnings);
    }

    #[tokio::test]
    async fn a_name_only_match_needs_exactly_one_live_project() {
        let a = test_db(&[("p1", "app", "/home/a/app")]).await;
        wt_scripts::save(&a, "p1", Phase::Setup, &[input("pnpm", &["install"])]).await.unwrap();
        let backup = collect(&a).await.unwrap();

        // Two live projects named "app", neither at the exported path: skipped and reported.
        let b = test_db(&[("b1", "app", "/home/b/app"), ("b2", "app", "/home/b/app2")]).await;
        let mut report = ImportReport::default();
        import(&b, &backup, &mut report).await;
        assert!(report.counts.get(SECTION).is_none());
        for id in ["b1", "b2"] {
            assert!(wt_scripts::load(&b, id, Phase::Setup).await.unwrap().is_empty());
        }
        assert!(report.warnings.iter().any(|w| w.contains("1 command(s) skipped, several projects")), "{:?}", report.warnings);

        // One of them in the Trash: the one live project gets them.
        sqlx::query("UPDATE projects SET deleted_at = 'x' WHERE id = 'b2'").execute(&b).await.unwrap();
        let mut report = ImportReport::default();
        import(&b, &backup, &mut report).await;
        assert_eq!(report.counts[SECTION].created, 1, "{:?}", report.warnings);
        assert_eq!(wt_scripts::load(&b, "b1", Phase::Setup).await.unwrap().len(), 1);
        // A project only in the Trash is not a match.
        let c = test_db(&[("c1", "app", "/home/c/app")]).await;
        sqlx::query("UPDATE projects SET deleted_at = 'x'").execute(&c).await.unwrap();
        let mut report = ImportReport::default();
        import(&c, &backup, &mut report).await;
        assert!(report.warnings.iter().any(|w| w.contains("not on this machine")), "{:?}", report.warnings);
    }
}
