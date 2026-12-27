use super::super::tests::{ago, row, sql, Machine, AZ_ORPHAN, T1, T2, T4};
use super::*;
use crate::storage_cleanup::breakdown::{ROW_ACCOUNT_OTHER, ROW_DATABASE};
use crate::storage_cleanup::CAT_WORKTREES;
use std::time::SystemTime;

/// Every row a cleanup can take.
const CLEANABLE: &[&str] = &[
    ROW_CLAUDE_SESSIONS,
    ROW_CODEX_SESSIONS,
    ROW_CLAUDE_UNLINKED,
    ROW_CODEX_UNLINKED,
    ROW_ORPHAN_ATTACHMENTS,
    CAT_TASK_ORPHANS,
    CAT_SIDECAR_JUNK,
    CAT_DELETED_ACCOUNTS,
    CAT_AZURE_ORPHANS,
    CAT_APP_LOGS,
    CAT_TRASH,
];

fn over_30_days() -> StorageFilter {
    StorageFilter { to: Some(ago(30)), ..Default::default() }
}

fn ids(rows: &[&str]) -> Vec<String> {
    rows.iter().map(|r| r.to_string()).collect()
}

async fn clean(machine: &Machine, filter: StorageFilter, rows: &[&str]) -> Result<SelectionOutcome, String> {
    run(&Mutex::new(()), &machine.ctx, &filter, &ids(rows)).await.map(|(outcome, _)| outcome)
}

async fn trashed(machine: &Machine) -> Vec<String> {
    sqlx::query_scalar("SELECT id FROM runs WHERE deleted_at IS NOT NULL ORDER BY id").fetch_all(&machine.ctx.db).await.unwrap()
}

async fn run_ids(machine: &Machine) -> Vec<String> {
    sqlx::query_scalar("SELECT id FROM runs ORDER BY id").fetch_all(&machine.ctx.db).await.unwrap()
}

fn kept(outcome: &SelectionOutcome) -> Vec<(&str, &str, u64)> {
    outcome.kept.iter().map(|k| (k.row_id, k.reason.as_str(), k.items)).collect()
}

/// Every file under the machine but the database, with its size and time.
fn listing(machine: &Machine) -> Vec<(PathBuf, u64, Option<SystemTime>)> {
    walkdir::WalkDir::new(&machine.base)
        .into_iter()
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with("data.db"))
        .map(|e| {
            // The entry's own record: on Windows a listing carries a lagging copy of a folder's times.
            let meta = std::fs::symlink_metadata(e.path()).unwrap();
            (e.into_path(), meta.len(), meta.modified().ok())
        })
        .collect()
}

#[tokio::test]
async fn every_cleanable_row_goes_the_way_its_owner_removes_it() {
    let machine = Machine::new().await;
    let (base, data, home) = (&machine.base, &machine.ctx.app_data, machine.ctx.home.clone().unwrap());
    let (proj, slug) = (base.join("proj"), home.join(".claude/projects").join(crate::commands::sessions::encode_project_dir(&base.join("proj").to_string_lossy())));
    let (account, codex_home) = (data.join("claude-accounts/a1"), data.join("codex-accounts/c1"));
    let table = machine.table(over_30_days()).await;
    let expected_files: u64 = CLEANABLE.iter().filter(|id| !id.ends_with("_sessions")).map(|id| row(&table, id).file_count).sum();

    let (outcome, last) = run(&Mutex::new(()), &machine.ctx, &over_30_days(), &ids(CLEANABLE)).await.unwrap();
    assert_eq!((outcome.trashed_sessions, outcome.purged_sessions), (2, 1));
    assert_eq!(trashed(&machine).await, ["r1", "r2"], "sessions go to the Trash");
    assert_eq!(run_ids(&machine).await, ["r1", "r2"], "r3 is purged");
    assert!(outcome.errors.is_empty() && outcome.kept.is_empty(), "{outcome:?}");
    assert_eq!(outcome.deleted_files, expected_files, "what the table showed");

    // Trashed sessions keep their files until a purge.
    for kept in [proj.join(".puppeteer/runs/r1.log"), data.join("pastes/r1/p.txt"), slug.join("s1.jsonl"), proj.join(".puppeteer/tasks/t/issue-1/issue.md")] {
        assert!(kept.exists(), "{}", kept.display());
    }
    let rollouts: Vec<String> = walkdir::WalkDir::new(codex_home.join("sessions"))
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(rollouts.len(), 2, "r2's thread and its child stay: {rollouts:?}");
    for gone in [
        proj.join(".puppeteer/runs/r3.log"),
        slug.join("u1.jsonl"),
        data.join("pastes/gone"),
        proj.join(".puppeteer/runs/gone-run"),
        proj.join(".puppeteer/tasks/t/issue-2/issue.md"),
        data.join("claude-accounts/gone"),
        data.join("azure-accounts").join(AZ_ORPHAN),
        data.join("logs/puppeteer.log.2020-01-01"),
    ] {
        assert!(!gone.exists(), "{}", gone.display());
    }
    assert!(walkdir::WalkDir::new(home.join(".codex/sessions")).into_iter().flatten().all(|e| !e.file_type().is_file()), "T3 is gone");
    let junk = home.join(".claude/projects").join(&crate::storage_cleanup::sidecar_junk::temp_slugs(&machine.ctx.temp)[0]);
    assert!(!junk.join("j.jsonl").exists());
    // Shown-only data and today's log stay.
    for kept in [account.join(".claude.json"), codex_home.join("auth.json"), data.join("worktrees/w1/a.txt"), data.join("azure-accounts/az1/azureProfile.json")] {
        assert!(kept.exists(), "{}", kept.display());
    }
    assert!(data.join(format!("logs/puppeteer.log.{}", chrono::Utc::now().format("%Y-%m-%d"))).exists());

    assert_eq!((last.trigger.as_str(), last.files, last.bytes, last.errors), ("manual", outcome.deleted_files, outcome.freed_bytes, 0));
    assert_eq!(crate::storage_cleanup::commands::read_last(&machine.ctx.db).await, Some(last));
    machine.close().await;
}

/// A tree goes whole or not at all: one member outside the filter keeps it.
#[tokio::test]
async fn nothing_outside_the_filter_or_the_selection_moves() {
    let machine = Machine::new().await;
    let db = &machine.ctx.db;
    let insert = "INSERT INTO runs (id, project_id, type, created_at, status, engine, last_activity_at, conductor_run_id) VALUES (?, ?, 'session', 'c', 'done', ?, ?, NULLIF(?, ''))";
    for (id, project, engine, days, conductor) in [
        ("recent", "p1", "claude", 5, ""),
        ("elsewhere", "p2", "claude", 40, ""),
        ("c-window", "p1", "claude", 40, ""),
        ("w-window", "p1", "claude", 5, "c-window"),
        ("c-engine", "p1", "claude", 40, ""),
        ("w-engine", "p1", "codex", 40, "c-engine"),
        ("c-whole", "p1", "claude", 40, ""),
        ("w-whole", "p1", "claude", 40, "c-whole"),
    ] {
        sql(db, insert, &[id.into(), project.into(), engine.into(), ago(days), conductor.into()]).await;
    }
    let before = listing(&machine);
    let filter = StorageFilter { project_id: Some("p1".into()), ..over_30_days() };
    let outcome = clean(&machine, filter, &[ROW_CLAUDE_SESSIONS]).await.unwrap();
    assert_eq!(trashed(&machine).await, ["c-whole", "r1", "r3", "w-whole"], "r3 was in the Trash already");
    assert_eq!(outcome.trashed_sessions, 3);
    assert_eq!(kept(&outcome), [(ROW_CLAUDE_SESSIONS, "tree", 2)], "c-window and c-engine");
    assert_eq!((outcome.deleted_files, outcome.freed_bytes), (0, 0));
    assert_eq!(listing(&machine), before, "trashing touches no file");
    machine.close().await;
}

/// Checked again at delete time: what the preview showed is not trusted.
#[tokio::test]
async fn a_session_pinned_after_the_preview_is_kept() {
    let machine = Machine::new().await;
    let db = &machine.ctx.db;
    let preview = machine.table(over_30_days()).await;
    assert_eq!(row(&preview, ROW_CLAUDE_SESSIONS).kept_items, 0);
    sql(db, "UPDATE runs SET pinned = 1 WHERE id = 'r1'", &[]).await;
    let outcome = clean(&machine, over_30_days(), &[ROW_CLAUDE_SESSIONS]).await.unwrap();
    assert_eq!((outcome.trashed_sessions, kept(&outcome)), (0, vec![(ROW_CLAUDE_SESSIONS, "pinned", 1)]));

    // Pinned between the plan and the move.
    sql(db, "UPDATE runs SET pinned = 0 WHERE id = 'r1'", &[]).await;
    let scope = Scope::parse(&over_30_days()).unwrap();
    let planned = plan(&machine.ctx, &scope, ROW_CLAUDE_SESSIONS).await.unwrap();
    sql(db, "UPDATE runs SET pinned = 1 WHERE id = 'r1'", &[]).await;
    let mut tally = Tally::default();
    act(&machine.ctx, &scope, planned, &mut tally).await;
    let outcome = tally.outcome();
    assert_eq!((outcome.trashed_sessions, kept(&outcome)), (0, vec![(ROW_CLAUDE_SESSIONS, "pinned", 1)]));
    assert_eq!(trashed(&machine).await, ["r3"]);
    machine.close().await;
}

/// A side chat that starts between the plan and the move keeps its session as
/// running: `trash_run_tree` would refuse it.
#[tokio::test]
async fn a_side_chat_running_at_move_time_keeps_its_session() {
    let machine = Machine::new().await;
    let db = &machine.ctx.db;
    let side = "INSERT INTO runs (id, project_id, type, created_at, status, engine, last_activity_at, side_of_run_id) \
                VALUES ('side', 'p1', 'session', 'c', 'done', 'claude', ?, 'r1')";
    sql(db, side, &[ago(40)]).await;
    let scope = Scope::parse(&over_30_days()).unwrap();
    let planned = plan(&machine.ctx, &scope, ROW_CLAUDE_SESSIONS).await.unwrap();
    sql(db, "UPDATE runs SET status = 'running' WHERE id = 'side'", &[]).await;
    let mut tally = Tally::default();
    act(&machine.ctx, &scope, planned, &mut tally).await;
    let outcome = tally.outcome();
    assert_eq!((outcome.trashed_sessions, kept(&outcome)), (0, vec![(ROW_CLAUDE_SESSIONS, "running", 1)]));
    assert!(outcome.errors.is_empty());
    assert_eq!(trashed(&machine).await, ["r3"]);
    machine.close().await;
}

/// A run or a link that appears after the plan keeps the file.
#[tokio::test]
async fn a_file_a_run_uses_by_delete_time_is_kept() {
    let machine = Machine::new().await;
    let scope = Scope::parse(&over_30_days()).unwrap();
    let mut planned = Vec::new();
    for id in [ROW_ORPHAN_ATTACHMENTS, ROW_CLAUDE_UNLINKED] {
        planned.push(plan(&machine.ctx, &scope, id).await.unwrap());
    }
    let insert = "INSERT INTO runs (id, project_id, type, created_at, status, engine, session_id) VALUES (?, 'p1', 'session', 'c', 'done', 'claude', ?)";
    sql(&machine.ctx.db, insert, &["gone-run".into(), "u1".into()]).await;
    let mut tally = Tally::default();
    for p in planned {
        act(&machine.ctx, &scope, p, &mut tally).await;
    }
    let outcome = tally.outcome();
    assert_eq!(kept(&outcome), [(ROW_CLAUDE_UNLINKED, "in_use", 1), (ROW_ORPHAN_ATTACHMENTS, "in_use", 1)]);
    assert_eq!(outcome.deleted_files, 1, "pastes/gone still goes");
    assert!(machine.base.join("proj/.puppeteer/runs/gone-run/x.txt").exists());
    assert!(!machine.ctx.app_data.join("pastes/gone").exists());
    machine.close().await;
}

/// A folder handed over to a live run after the plan (a merge removed its card) is kept.
#[tokio::test]
async fn a_folder_handed_over_by_delete_time_is_kept() {
    use crate::storage_cleanup::fs_safe::tests::{backdate, days_ago};
    let machine = Machine::new().await;
    let scope = Scope::parse(&over_30_days()).unwrap();
    let planned = plan(&machine.ctx, &scope, ROW_ORPHAN_ATTACHMENTS).await.unwrap();
    let (pasted, run_dir) = (machine.ctx.app_data.join("pastes/gone"), machine.base.join("proj/.puppeteer/runs/gone-run"));
    for dir in [&pasted, &run_dir] {
        crate::commands::session_merge::hand_over(dir.parent().unwrap(), dir.file_name().unwrap().to_str().unwrap(), "r1");
        backdate(&dir.join(".merged-into"), days_ago(90));
        backdate(dir, days_ago(90));
    }
    let mut tally = Tally::default();
    act(&machine.ctx, &scope, planned, &mut tally).await;
    let outcome = tally.outcome();
    assert_eq!(kept(&outcome), [(ROW_ORPHAN_ATTACHMENTS, "in_use", 2)]);
    assert!(pasted.join("p.txt").exists() && run_dir.join("x.txt").exists());
    machine.close().await;
}

#[tokio::test]
async fn a_second_cleanup_is_busy_and_changes_nothing() {
    let machine = Machine::new().await;
    let lock = Mutex::new(());
    let _held = lock.lock().await;
    let before = listing(&machine);
    let refused = run(&lock, &machine.ctx, &over_30_days(), &ids(CLEANABLE)).await;
    assert_eq!(refused.err().as_deref(), Some(BUSY));
    assert_eq!(listing(&machine), before);
    assert_eq!(trashed(&machine).await, ["r3"]);
    assert_eq!(crate::storage_cleanup::commands::read_last(&machine.ctx.db).await, None);
    machine.close().await;
}

#[tokio::test]
async fn unknown_shown_only_and_disabled_rows_are_refused() {
    let machine = Machine::new().await;
    let before = listing(&machine);
    let project = StorageFilter { project_id: Some("p1".into()), ..Default::default() };
    let codex = StorageFilter { engine: Some(ENGINE_CODEX.into()), ..Default::default() };
    for (filter, rows, error) in [
        (StorageFilter::default(), vec![], NO_ROWS.to_string()),
        (StorageFilter::default(), vec![CAT_APP_LOGS, "nope"], format!("{UNKNOWN_ROW}:nope")),
        (StorageFilter::default(), vec![ROW_DATABASE], format!("{NOT_CLEANABLE}:{ROW_DATABASE}")),
        (StorageFilter::default(), vec![CAT_WORKTREES], format!("{NOT_CLEANABLE}:{CAT_WORKTREES}")),
        (StorageFilter::default(), vec![ROW_ACCOUNT_OTHER], format!("{NOT_CLEANABLE}:{ROW_ACCOUNT_OTHER}")),
        (project.clone(), vec![CAT_TRASH, ROW_ORPHAN_ATTACHMENTS], format!("{ROW_DISABLED}:{ROW_ORPHAN_ATTACHMENTS}:no_project")),
        (codex, vec![CAT_APP_LOGS], format!("{ROW_DISABLED}:{CAT_APP_LOGS}:no_engine")),
        (StorageFilter { engine: Some("gemini".into()), ..Default::default() }, vec![CAT_APP_LOGS], "unknown engine: gemini".into()),
    ] {
        assert_eq!(clean(&machine, filter, &rows).await.err(), Some(error));
    }
    assert_eq!(listing(&machine), before, "a refused call removes nothing");
    assert_eq!(crate::storage_cleanup::commands::read_last(&machine.ctx.db).await, None);
    machine.close().await;
}

/// The other engine's row is empty under an engine filter: nothing to do.
#[tokio::test]
async fn the_other_engines_row_cleans_nothing() {
    let machine = Machine::new().await;
    let codex = StorageFilter { engine: Some(ENGINE_CODEX.into()), ..over_30_days() };
    let outcome = clean(&machine, codex, &[ROW_CLAUDE_SESSIONS, ROW_CLAUDE_UNLINKED, ROW_CODEX_SESSIONS]).await.unwrap();
    assert_eq!(trashed(&machine).await, ["r2", "r3"]);
    assert_eq!((outcome.trashed_sessions, outcome.deleted_files), (1, 0));
    machine.close().await;
}

/// Insert old Claude sessions of `p1` as `(id, pinned, archived, conductor)`.
async fn insert_tree(machine: &Machine, rows: &[(&str, i64, bool, &str)]) {
    let insert = "INSERT INTO runs (id, project_id, type, created_at, status, engine, last_activity_at, pinned, archived_at, conductor_run_id) \
                  VALUES (?, 'p1', 'session', 'c', 'done', 'claude', ?, ?, NULLIF(?, ''), NULLIF(?, ''))";
    for (id, pinned, archived, conductor) in rows {
        let archived_at = if *archived { "2026-11-01T00:00:00Z" } else { "" };
        sql(&machine.ctx.db, insert, &[id.to_string(), ago(40), pinned.to_string(), archived_at.into(), conductor.to_string()]).await;
    }
}

const HELD_TREES: &[(&str, i64, bool, &str)] = &[
    // Pinned worker under a plain conductor, beside a plain sibling.
    ("c", 0, false, ""),
    ("cw1", 1, false, "c"),
    ("cw2", 0, false, "c"),
    // Lone archived session.
    ("arch", 0, true, ""),
    // Plain worker of an archived conductor.
    ("ac", 0, true, ""),
    ("acw", 0, false, "ac"),
    // Plain tree.
    ("p", 0, false, ""),
    ("pw", 0, false, "p"),
];

#[tokio::test]
async fn held_sessions_and_their_trees_are_kept_with_their_reason() {
    let machine = Machine::new().await;
    insert_tree(&machine, HELD_TREES).await;
    let outcome = clean(&machine, over_30_days(), &[ROW_CLAUDE_SESSIONS]).await.unwrap();
    assert_eq!(trashed(&machine).await, ["p", "pw", "r1", "r3"]);
    assert_eq!(outcome.trashed_sessions, 3, "r1, p and pw");
    assert_eq!(kept(&outcome), [(ROW_CLAUDE_SESSIONS, "archived", 2), (ROW_CLAUDE_SESSIONS, "pinned", 1), (ROW_CLAUDE_SESSIONS, "tree", 3)]);
    let archived: Vec<String> =
        sqlx::query_scalar("SELECT id FROM runs WHERE archived_at = '2026-11-01T00:00:00Z' ORDER BY id").fetch_all(&machine.ctx.db).await.unwrap();
    assert_eq!(archived, ["ac", "arch"], "archived sessions stay in the archive");
    machine.close().await;
}

/// "Clear all sessions" and the Storage tab keep the same sessions of the same project.
#[tokio::test]
async fn clear_all_and_the_storage_tab_keep_the_same_sessions() {
    let rows: Vec<(&str, i64, bool, &str)> = HELD_TREES.iter().copied().chain([("rw", 0, false, "r")]).collect();
    let mut live = Vec::new();
    for storage_tab in [false, true] {
        let machine = Machine::new().await;
        insert_tree(&machine, &rows).await;
        // A running conductor: its plain worker stays with it.
        let insert = "INSERT INTO runs (id, project_id, type, created_at, status, engine, last_activity_at) VALUES ('r', 'p1', 'session', 'c', 'running', 'claude', ?)";
        sql(&machine.ctx.db, insert, &[ago(40)]).await;
        if storage_tab {
            let filter = StorageFilter { project_id: Some("p1".into()), ..Default::default() };
            clean(&machine, filter, &[ROW_CLAUDE_SESSIONS, ROW_CODEX_SESSIONS]).await.unwrap();
        } else {
            crate::commands::runs::trash_all_runs_inner(&machine.ctx.db, &machine.ctx.registry, None, "p1").await.unwrap();
        }
        let ids: Vec<String> =
            sqlx::query_scalar("SELECT id FROM runs WHERE deleted_at IS NULL ORDER BY id").fetch_all(&machine.ctx.db).await.unwrap();
        live.push(ids);
        machine.close().await;
    }
    assert_eq!(live[0], ["ac", "acw", "arch", "c", "cw1", "cw2", "r", "rw"]);
    assert_eq!(live[1], live[0]);
}

#[tokio::test]
async fn an_unlinked_rollout_in_a_codex_account_home_is_deleted() {
    let machine = Machine::new().await;
    let store = machine.ctx.app_data.join("codex-accounts/c1/sessions/2026/10/01");
    let rollout = |thread: &str| store.join(format!("rollout-2026-10-01T00-00-00-{thread}.jsonl"));
    assert!(rollout(T4).exists());
    let outcome = clean(&machine, over_30_days(), &[ROW_CODEX_UNLINKED]).await.unwrap();
    assert!(!rollout(T4).exists(), "not linked to any session");
    assert!(rollout(T1).exists() && rollout(T2).exists(), "r2's thread and its child stay");
    assert!(machine.ctx.app_data.join("codex-accounts/c1/auth.json").exists());
    assert_eq!((outcome.deleted_files, outcome.trashed_sessions), (2, 0), "T4 here and T3 in ~/.codex");
    machine.close().await;
}
