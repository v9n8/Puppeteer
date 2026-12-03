use super::snapshots::tests::{manifest, put};
use super::unlinked::tests::rollout;
use super::*;
use crate::commands::sessions::encode_project_dir;
use crate::storage_cleanup::fs_safe::tests::{backdate, days_ago, remove_db_dir, temp_dir, write};
use crate::storage_cleanup::sidecar_junk::temp_slugs;
use crate::storage_cleanup::tests::test_db;
use chrono::Utc;
use std::path::Path;

pub(super) const T1: &str = "11111111-1111-1111-1111-111111111111";
pub(super) const T2: &str = "22222222-2222-2222-2222-222222222222";
pub(super) const T3: &str = "33333333-3333-3333-3333-333333333333";
pub(super) const T4: &str = "44444444-4444-4444-4444-444444444444";

/// A machine with one item of every kind, all 40 days old, in project `p1`.
pub(super) struct Machine {
    pub(super) base: PathBuf,
    pub(super) ctx: Ctx,
}

pub(super) fn ago(days: i64) -> String {
    (Utc::now() - chrono::Duration::days(days)).to_rfc3339()
}

/// `path` and everything in it, 40 days old.
fn age(path: &Path) {
    for entry in walkdir::WalkDir::new(path).contents_first(true).into_iter().flatten() {
        backdate(entry.path(), days_ago(40));
    }
}

fn write_text(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

pub(super) async fn sql(db: &Db, query: &str, binds: &[String]) {
    let mut q = sqlx::query(query);
    for b in binds {
        q = q.bind(b);
    }
    q.execute(db).await.unwrap();
}

impl Machine {
    pub(super) async fn new() -> Self {
        let base = temp_dir("breakdown");
        let (data, home, temp, proj) = (base.join("data"), base.join("home"), base.join("tmp"), base.join("proj"));
        std::fs::create_dir_all(&temp).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        let db = test_db(&data).await;
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let (account, codex_home) = (data.join("claude-accounts/a1"), data.join("codex-accounts/c1"));
        sql(&db, "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p1', ?, 'c'), ('p2', 'p2', ?, 'c')", &[s(&proj), s(&base.join("proj2"))]).await;
        sql(&db, "INSERT INTO claude_accounts (id, label, config_dir, created_at) VALUES ('a1', 'a', ?, 'c')", &[s(&account)]).await;
        sql(&db, "INSERT INTO codex_accounts (id, label, home_dir, created_at) VALUES ('c1', 'c', ?, 'c')", &[s(&codex_home)]).await;
        // Joined part by part: the stored input path must equal what a walk returns on Windows too.
        let task = proj.join(".puppeteer").join("tasks").join("t").join("issue-1").join("issue.md");
        let old = ago(40);
        sql(&db, "INSERT INTO runs (id, project_id, type, created_at, status, engine, session_id, input_path, last_activity_at) VALUES ('r1', 'p1', 'session', 'c', 'done', 'claude', 's1', ?, ?)", &[s(&task), old.clone()]).await;
        sql(&db, "INSERT INTO runs (id, project_id, type, created_at, status, engine, session_id, last_activity_at) VALUES ('r2', 'p1', 'session', 'c', 'done', 'codex', ?, ?)", &[T1.to_string(), old.clone()]).await;
        sql(&db, "INSERT INTO runs (id, project_id, type, created_at, status, engine, deleted_at) VALUES ('r3', 'p1', 'session', 'c', 'done', 'claude', ?)", &[old.clone()]).await;
        sql(&db, "INSERT INTO run_snapshots (run_id, turn, created_at, workspace, status, manifest_sha) VALUES ('r1', 1, ?, '/p', 'ok', 'aa01')", &[old.clone()]).await;

        let slug = home.join(".claude/projects").join(encode_project_dir(&s(&proj)));
        let cwd_line = serde_json::json!({ "cwd": s(&proj) }).to_string();
        // Claude sessions: r1's log, tool image, paste, transcripts in both stores, task file.
        for path in [proj.join(".puppeteer/runs/r1.log"), proj.join(".puppeteer/runs/r1/images/a.png"), data.join("pastes/r1/p.txt"), slug.join("s1.jsonl"), slug.join("s1/subagents/x.jsonl"), task.clone()] {
            write(&path);
        }
        write(&account.join("projects").join(encode_project_dir(&s(&proj))).join("s1.jsonl"));
        manifest(&data.join("snapshots"), "aa01", &["c001"]);
        // Codex session r2: its thread and a child, in the account's store.
        let codex_store = codex_home.join("sessions");
        rollout(&codex_store, T1, None, &s(&proj));
        rollout(&codex_store, T2, Some(T1), &s(&proj));
        write(&proj.join(".puppeteer/runs/r2.log"));
        // In the Trash.
        write(&proj.join(".puppeteer/runs/r3.log"));
        // Not linked: a transcript, rollouts in both stores, attachments, a blob, …
        write_text(&slug.join("u1.jsonl"), &cwd_line);
        rollout(&home.join(".codex/sessions"), T3, None, &s(&proj));
        rollout(&codex_store, T4, None, &s(&proj));
        write(&data.join("pastes/gone/p.txt"));
        write(&proj.join(".puppeteer/runs/gone-run/x.txt"));
        put(&data.join("snapshots"), "dd01", b"lost");
        write(&proj.join(".puppeteer/tasks/t/issue-2/issue.md"));
        write(&home.join(".claude/projects").join(&temp_slugs(&temp)[0]).join("j.jsonl"));
        write(&data.join("claude-accounts/gone/.claude.json"));
        write(&data.join("logs/puppeteer.log.2020-01-01"));
        write(&data.join(format!("logs/puppeteer.log.{}", Utc::now().format("%Y-%m-%d"))));
        // Shown only.
        write(&account.join(".claude.json"));
        write(&codex_home.join("auth.json"));
        write(&data.join("worktrees/w1/a.txt"));
        for path in [&proj, &home, &data.join("pastes"), &data.join("snapshots/blobs"), &data.join("claude-accounts/gone"), &codex_home] {
            age(path);
        }
        backdate(&data.join("logs/puppeteer.log.2020-01-01"), days_ago(40));

        let ctx = Ctx { home: Some(home), temp, ..Ctx::new(db, data, 30, crate::runs::new_registry(), None) };
        Self { base, ctx }
    }

    pub(super) async fn table(&self, filter: StorageFilter) -> StorageBreakdown {
        breakdown(&self.ctx, &Scope::parse(&filter).unwrap()).await.unwrap()
    }

    pub(super) async fn close(self) {
        self.ctx.db.close().await;
        remove_db_dir(&self.base);
    }
}

pub(super) fn row<'a>(table: &'a StorageBreakdown, id: &str) -> &'a Row {
    table.groups.iter().flat_map(|g| g.rows.iter()).find(|r| r.id == id).unwrap()
}

fn files(table: &StorageBreakdown) -> Vec<(&'static str, u64)> {
    table.groups.iter().flat_map(|g| g.rows.iter()).filter(|r| r.id != ROW_DATABASE).map(|r| (r.id, r.file_count)).collect()
}

fn engine(engine: &str) -> StorageFilter {
    StorageFilter { engine: Some(engine.into()), ..Default::default() }
}

fn project(id: &str) -> StorageFilter {
    StorageFilter { project_id: Some(id.into()), ..Default::default() }
}

#[tokio::test]
async fn each_row_counts_its_own_data_once() {
    let machine = Machine::new().await;
    let table = machine.table(StorageFilter::default()).await;
    let groups: Vec<_> = table.groups.iter().map(|g| (g.id, g.rows.len())).collect();
    assert_eq!(groups, [(GROUP_SESSIONS, 2), (GROUP_NOT_LINKED, 9), (GROUP_SHOWN_ONLY, 4)]);
    assert_eq!(
        files(&table),
        [
            // Log, image, paste, two transcripts and the subagent folder, task file; manifest + content blob.
            (ROW_CLAUDE_SESSIONS, 9),
            (ROW_CODEX_SESSIONS, 3),
            (ROW_CLAUDE_UNLINKED, 1),
            (ROW_CODEX_UNLINKED, 2),
            (ROW_ORPHAN_ATTACHMENTS, 2),
            (ROW_ORPHAN_SNAPSHOTS, 1),
            (CAT_TASK_ORPHANS, 1),
            (CAT_SIDECAR_JUNK, 1),
            (CAT_DELETED_ACCOUNTS, 1),
            (CAT_APP_LOGS, 1),
            (CAT_TRASH, 1),
            (ROW_ACCOUNT_OTHER, 1),
            (ROW_CODEX_ACCOUNTS, 1),
            (CAT_WORKTREES, 1),
        ]
    );
    assert!(row(&table, ROW_DATABASE).file_count >= 1);
    assert!(row(&table, ROW_CLAUDE_SESSIONS).estimated && row(&table, CAT_TRASH).estimated);
    assert!(!row(&table, ROW_CODEX_SESSIONS).estimated, "no snapshot share");
    let rows = || table.groups.iter().flat_map(|g| g.rows.iter());
    assert_eq!(table.total_files, rows().map(|r| r.file_count).sum::<u64>());
    assert_eq!(table.total_bytes, rows().map(|r| r.size_bytes).sum::<u64>());
    assert!(rows().all(|r| r.enabled && r.kept_items == 0));
    machine.close().await;
}

/// Kept the way "Clear all sessions" keeps them: counted with the reason, not sized.
#[tokio::test]
async fn a_kept_session_is_counted_with_its_reason_and_left_out_of_the_size() {
    let machine = Machine::new().await;
    let proj = machine.base.join("proj");
    for (id, engine, set) in [
        ("k-pinned", "claude", "pinned = 1"),
        ("k-archived", "claude", "archived_at = '2026-11-01T00:00:00Z'"),
        ("k-running", "claude", "status = 'running'"),
        ("k-conductor", "claude", "role = 'conductor'"),
        ("k-worker", "claude", "protected = 1, role = 'worker', conductor_run_id = 'k-conductor'"),
        ("k-codex", "codex", "pinned = 1"),
    ] {
        let insert = "INSERT INTO runs (id, project_id, type, created_at, status, engine, last_activity_at) VALUES (?, 'p1', 'session', 'c', 'done', ?, ?)";
        sql(&machine.ctx.db, insert, &[id.to_string(), engine.to_string(), ago(40)]).await;
        sql(&machine.ctx.db, &format!("UPDATE runs SET {set} WHERE id = ?"), &[id.to_string()]).await;
        write(&proj.join(format!(".puppeteer/runs/{id}.log")));
    }
    let table = machine.table(project("p1")).await;
    let claude = row(&table, ROW_CLAUDE_SESSIONS);
    assert_eq!((claude.file_count, claude.kept_items), (9, 5), "only r1's files are sized");
    assert_eq!(claude.kept_reason.as_deref(), Some("archived,pinned,protected,running,tree"));
    let codex = row(&table, ROW_CODEX_SESSIONS);
    assert_eq!((codex.file_count, codex.kept_items, codex.kept_reason.as_deref()), (3, 1, Some("pinned")));
    let outside = machine.table(StorageFilter { from: Some(ago(30)), ..Default::default() }).await;
    assert_eq!(row(&outside, ROW_CLAUDE_SESSIONS).kept_items, 0, "a kept session outside the window is not counted");
    machine.close().await;
}

#[tokio::test]
async fn a_project_filter_disables_the_rows_with_no_project() {
    let machine = Machine::new().await;
    let table = machine.table(project("p1")).await;
    for id in [ROW_ORPHAN_ATTACHMENTS, ROW_ORPHAN_SNAPSHOTS, CAT_SIDECAR_JUNK, CAT_DELETED_ACCOUNTS, CAT_APP_LOGS, ROW_DATABASE, ROW_ACCOUNT_OTHER, ROW_CODEX_ACCOUNTS, CAT_WORKTREES] {
        let r = row(&table, id);
        assert_eq!((r.enabled, r.disabled_reason, r.file_count), (false, Some(NO_PROJECT), 0), "{id}");
    }
    for (id, files) in [(ROW_CLAUDE_SESSIONS, 9), (ROW_CODEX_SESSIONS, 3), (ROW_CLAUDE_UNLINKED, 1), (ROW_CODEX_UNLINKED, 2), (CAT_TASK_ORPHANS, 1), (CAT_TRASH, 1)] {
        assert_eq!((row(&table, id).enabled, row(&table, id).file_count), (true, files), "{id} of p1");
    }
    let other = machine.table(project("p2")).await;
    for id in [ROW_CLAUDE_SESSIONS, ROW_CODEX_SESSIONS, ROW_CLAUDE_UNLINKED, ROW_CODEX_UNLINKED, CAT_TASK_ORPHANS, CAT_TRASH] {
        assert_eq!((row(&other, id).enabled, row(&other, id).file_count), (true, 0), "{id} of p2");
    }
    assert_eq!((other.total_files, other.total_bytes), (0, 0));
    assert!(breakdown(&machine.ctx, &Scope::parse(&project("nope")).unwrap()).await.is_err());
    machine.close().await;
}

#[tokio::test]
async fn an_engine_filter_disables_the_rows_with_no_engine_and_empties_the_other_engine() {
    let machine = Machine::new().await;
    let table = machine.table(engine(ENGINE_CODEX)).await;
    for id in [ROW_ORPHAN_ATTACHMENTS, ROW_ORPHAN_SNAPSHOTS, CAT_TASK_ORPHANS, CAT_APP_LOGS, ROW_DATABASE, CAT_WORKTREES] {
        assert_eq!((row(&table, id).enabled, row(&table, id).disabled_reason), (false, Some(NO_ENGINE)), "{id}");
    }
    for id in [ROW_CLAUDE_SESSIONS, ROW_CLAUDE_UNLINKED, CAT_SIDECAR_JUNK, CAT_DELETED_ACCOUNTS, ROW_ACCOUNT_OTHER, CAT_TRASH] {
        assert_eq!((row(&table, id).enabled, row(&table, id).file_count), (true, 0), "{id}: Claude data");
    }
    for (id, files) in [(ROW_CODEX_SESSIONS, 3), (ROW_CODEX_UNLINKED, 2), (ROW_CODEX_ACCOUNTS, 1)] {
        assert_eq!(row(&table, id).file_count, files, "{id}");
    }
    let claude = machine.table(engine(ENGINE_CLAUDE)).await;
    assert_eq!((row(&claude, CAT_TRASH).file_count, row(&claude, ROW_CODEX_SESSIONS).file_count), (1, 0));
    machine.close().await;
}

/// The data is 40 days old: in "over 30 days", not in "15–30 days".
#[tokio::test]
async fn a_window_takes_only_what_was_last_active_inside_it() {
    let machine = Machine::new().await;
    let bound = |days| Some(ago(days));
    let over_30 = machine.table(StorageFilter { to: bound(30), ..Default::default() }).await;
    let between = machine.table(StorageFilter { from: bound(30), to: bound(15), ..Default::default() }).await;
    for id in [ROW_CLAUDE_SESSIONS, ROW_CODEX_SESSIONS, ROW_CLAUDE_UNLINKED, ROW_CODEX_UNLINKED, ROW_ORPHAN_ATTACHMENTS, ROW_ORPHAN_SNAPSHOTS, CAT_TASK_ORPHANS, CAT_SIDECAR_JUNK, CAT_DELETED_ACCOUNTS, CAT_APP_LOGS, CAT_TRASH] {
        assert!(row(&over_30, id).file_count > 0, "{id} over 30 days");
        assert_eq!(row(&between, id).file_count, 0, "{id} 15–30 days");
    }
    // Shown-only rows are whole locations, whatever the window.
    assert_eq!(row(&between, CAT_WORKTREES).file_count, 1);
    machine.close().await;
}

#[tokio::test]
async fn the_table_writes_nothing() {
    let machine = Machine::new().await;
    let listing = || -> Vec<(PathBuf, u64, Option<SystemTime>)> {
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
    };
    let before = listing();
    machine.table(StorageFilter::default()).await;
    machine.table(project("p1")).await;
    assert_eq!(listing(), before);
    machine.close().await;
}

#[test]
fn a_remote_controller_may_read_the_table() {
    use crate::remote::guard::{is_local_only_command, refuses_invoke};
    assert!(!is_local_only_command("get_storage_breakdown"));
    assert!(!refuses_invoke(crate::remote::ipc::BRIDGE_LABEL, "get_storage_breakdown"));
}

/// Home: a run folder with no run is found in the root's runs folder, never in
/// a project's `.puppeteer/runs` (where the machine also has one).
#[tokio::test]
async fn home_orphan_run_folders_are_found_in_the_roots_runs_folder() {
    let machine = Machine::new().await;
    let root = machine.base.join("home").join(crate::data_root::DEBUG_ROOT);
    let runs = root.join("runs");
    for path in [runs.join("r1.log"), runs.join("r1/images/a.png"), runs.join("gone-home/x.txt")] {
        write(&path);
    }
    let _scope = crate::data_root::test_support::ScopedRoot::new(crate::data_root::DataRoot::home(root, machine.ctx.app_data.clone()));
    let fresh = SystemTime::now() + Duration::from_secs(3600);
    let [_, folders] = orphans::attachments(&machine.ctx, Window::default(), fresh).await.unwrap();
    let found: Vec<_> = folders.items.iter().map(|i| i.target.describe()).collect();
    assert_eq!(found, [runs.join("gone-home").display().to_string()]);
    machine.close().await;
}
