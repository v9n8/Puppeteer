use super::super::tests::{ago, row, sql, Machine};
use super::super::{ROW_CLAUDE_SESSIONS, ROW_CODEX_SESSIONS};
use super::*;

const BY_SIZE: SessionSort = SessionSort { key: SortKey::Size, desc: true };
const BY_TIME: SessionSort = SessionSort { key: SortKey::Activity, desc: true };

/// A session of `project`: `(id, engine, type, title, last activity)`, done.
pub(super) async fn insert(machine: &Machine, project: &str, rows: &[(&str, &str, &str, &str, &str)]) {
    let insert = "INSERT INTO runs (id, project_id, type, created_at, status, engine, title, last_activity_at) \
                  VALUES (?, ?, ?, 'c', 'done', ?, NULLIF(?, ''), ?)";
    for (id, engine, kind, title, at) in rows {
        let binds = [*id, project, *kind, *engine, *title, *at].map(str::to_string);
        sql(&machine.ctx.db, insert, &binds).await;
    }
}

/// A run log of `bytes` bytes for `id` in project `p1`.
fn log(machine: &Machine, id: &str, bytes: usize) {
    let path = machine.base.join("proj").join(".puppeteer/runs").join(format!("{id}.log"));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, vec![b'x'; bytes]).unwrap();
}

fn filter(f: impl FnOnce(&mut SessionListFilter)) -> SessionListFilter {
    let mut filter = SessionListFilter::default();
    f(&mut filter);
    filter
}

async fn page(machine: &Machine, filter: SessionListFilter, sort: SessionSort, page: u32, size: u32) -> SessionPage {
    list(&machine.ctx, &filter, sort, page, size).await.unwrap()
}

fn ids(page: &SessionPage) -> Vec<&str> {
    page.rows.iter().map(|r| r.id.as_str()).collect()
}

fn sorted(page: &SessionPage) -> Vec<&str> {
    let mut ids = ids(page);
    ids.sort_unstable();
    ids
}

#[tokio::test]
async fn one_row_per_session_in_history_and_none_from_the_trash() {
    let machine = Machine::new().await;
    // A session of a project in the Trash is not in History either.
    insert(&machine, "p2", &[("in-trashed-project", "claude", "session", "", &ago(1))]).await;
    sql(&machine.ctx.db, "UPDATE projects SET deleted_at = ? WHERE id = 'p2'", &[ago(1)]).await;
    let all = page(&machine, SessionListFilter::default(), BY_TIME, 1, 50).await;
    assert_eq!(sorted(&all), ["r1", "r2"], "r3 is in the Trash");
    assert_eq!((all.total, all.selectable_total, all.page, all.page_size), (2, 2, 1, 50));
    let r1 = all.rows.iter().find(|r| r.id == "r1").unwrap();
    assert_eq!(
        (r1.title.as_deref(), r1.project_id.as_str(), r1.project_name.as_str(), r1.engine.as_str(), r1.run_type.as_str()),
        (None, "p1", "p1", "claude", "session")
    );
    assert!(r1.active_at.is_some() && r1.kept_reason.is_none() && !r1.mirrored);
    machine.close().await;
}

/// The Storage tab's Sessions rows and this list size a session the same way.
#[tokio::test]
async fn a_sessions_size_is_what_the_storage_rows_count_for_it() {
    let machine = Machine::new().await;
    let p1 = filter(|f| f.storage.project_id = Some("p1".into()));
    let listed = page(&machine, p1.clone(), BY_SIZE, 1, 50).await;
    let table = machine.table(p1.storage).await;
    let size = |id: &str| listed.rows.iter().find(|r| r.id == id).unwrap().size_bytes;
    assert!(size("r1") > 0 && size("r2") > 0);
    assert_eq!(size("r1"), row(&table, ROW_CLAUDE_SESSIONS).size_bytes, "r1 is p1's only Claude session");
    assert_eq!(size("r2"), row(&table, ROW_CODEX_SESSIONS).size_bytes, "r2 is p1's only Codex session");
    machine.close().await;
}

/// A side chat is no session of its own: its files count with its session's,
/// in the Storage row and in the list.
#[tokio::test]
async fn a_side_chats_files_count_with_its_session() {
    let machine = Machine::new().await;
    // A fork of r1, so it uses r1's task file too.
    let task: String = sqlx::query_scalar("SELECT input_path FROM runs WHERE id = 'r1'").fetch_one(&machine.ctx.db).await.unwrap();
    let side = "INSERT INTO runs (id, project_id, type, created_at, status, engine, input_path, last_activity_at, side_of_run_id) \
                VALUES ('side', 'p1', 'session', 'c', 'done', 'claude', ?, ?, 'r1')";
    sql(&machine.ctx.db, side, &[task, ago(1)]).await;
    log(&machine, "side", 1000);
    let p1 = filter(|f| f.storage.project_id = Some("p1".into()));
    let listed = page(&machine, p1.clone(), BY_SIZE, 1, 50).await;
    let table = machine.table(p1.storage).await;
    let claude = row(&table, ROW_CLAUDE_SESSIONS);
    assert_eq!((claude.file_count, claude.kept_items), (8, 0), "r1's 7 files, its task file among them, and the side chat's log");
    let r1 = listed.rows.iter().find(|r| r.id == "r1").unwrap();
    assert!(r1.size_bytes > 1000);
    assert_eq!(r1.size_bytes, claude.size_bytes);
    machine.close().await;
}

/// An unused side chat is a fork of its session with no session id yet. A
/// purge deletes it first, so the session's transcripts still go and count.
#[tokio::test]
async fn an_unused_side_chat_leaves_its_sessions_transcripts_counted() {
    let machine = Machine::new().await;
    let side = "INSERT INTO runs (id, project_id, type, created_at, status, engine, last_activity_at, forked_from_run_id, side_of_run_id) \
                VALUES ('side', 'p1', 'session', 'c', 'done', 'claude', ?, 'r1', 'r1')";
    sql(&machine.ctx.db, side, &[ago(1)]).await;
    log(&machine, "side", 1000);
    let table = machine.table(filter(|f| f.storage.project_id = Some("p1".into())).storage).await;
    assert_eq!(row(&table, ROW_CLAUDE_SESSIONS).file_count, 8, "r1's 7 files, its transcripts among them, and the side chat's log");
    machine.close().await;
}

/// Two sessions that go share a task file, and each has a side chat using it:
/// the file goes once every one of them goes, so the row counts it.
#[tokio::test]
async fn a_task_file_shared_by_going_sessions_and_their_side_chats_counts_once() {
    let machine = Machine::new().await;
    let task: String = sqlx::query_scalar("SELECT input_path FROM runs WHERE id = 'r1'").fetch_one(&machine.ctx.db).await.unwrap();
    let run = "INSERT INTO runs (id, project_id, type, created_at, status, engine, input_path, last_activity_at, side_of_run_id) \
               VALUES (?, 'p1', 'session', 'c', 'done', 'claude', ?, ?, NULLIF(?, ''))";
    for (id, side_of) in [("r4", ""), ("side1", "r1"), ("side4", "r4")] {
        sql(&machine.ctx.db, run, &[id.to_string(), task.clone(), ago(1), side_of.to_string()]).await;
        log(&machine, id, 1000);
    }
    let table = machine.table(filter(|f| f.storage.project_id = Some("p1".into())).storage).await;
    let claude = row(&table, ROW_CLAUDE_SESSIONS);
    assert_eq!((claude.file_count, claude.kept_items), (10, 0), "r1's 7 files, its task file among them, and three logs");
    machine.close().await;
}

#[tokio::test]
async fn a_session_with_no_files_is_listed_at_zero_bytes() {
    let machine = Machine::new().await;
    insert(&machine, "p1", &[("bare", "claude", "session", "", &ago(1))]).await;
    let listed = page(&machine, SessionListFilter::default(), BY_SIZE, 1, 50).await;
    assert_eq!(listed.rows.last().map(|r| (r.id.as_str(), r.size_bytes)), Some(("bare", 0)));
    machine.close().await;
}

#[tokio::test]
async fn each_filter_narrows_the_list_and_its_total() {
    let machine = Machine::new().await;
    insert(
        &machine,
        "p1",
        &[("fix", "claude", "session", "Fix the Login bug", &ago(2)), ("rv", "codex", "review_pr", "Review PR 12", &ago(10))],
    )
    .await;
    insert(&machine, "p2", &[("other", "claude", "session", "login page", &ago(2))]).await;
    let m = &machine;
    let listed = |f: SessionListFilter| async move { page(m, f, BY_TIME, 1, 50).await };

    let p2 = listed(filter(|f| f.storage.project_id = Some("p2".into()))).await;
    assert_eq!((sorted(&p2), p2.total), (vec!["other"], 1));
    let codex = listed(filter(|f| f.storage.engine = Some("codex".into()))).await;
    assert_eq!(sorted(&codex), ["r2", "rv"]);
    let review = listed(filter(|f| f.run_type = Some("review_pr".into()))).await;
    assert_eq!(sorted(&review), ["rv"]);
    let blank = listed(filter(|f| f.run_type = Some(" ".into()))).await;
    assert_eq!(blank.total, 5, "a blank type is any");
    let week = listed(filter(|f| f.storage.from = Some(ago(7)))).await;
    assert_eq!(sorted(&week), ["fix", "other"]);
    let older = listed(filter(|f| f.storage.to = Some(ago(7)))).await;
    assert_eq!(sorted(&older), ["r1", "r2", "rv"]);
    // Any case; r1 and r2 have no title, so they never match a search.
    let login = listed(filter(|f| f.search = Some("  LOGIN ".into()))).await;
    assert_eq!((sorted(&login), login.total), (vec!["fix", "other"], 2));
    let none = listed(filter(|f| f.search = Some("nothing like it".into()))).await;
    assert_eq!((none.total, none.rows.len(), none.page), (0, 0, 1));
    assert!(list(&machine.ctx, &filter(|f| f.storage.engine = Some("gemini".into())), BY_TIME, 1, 50).await.is_err());
    machine.close().await;
}

#[tokio::test]
async fn sorting_by_size_looks_at_every_page() {
    let machine = Machine::new().await;
    insert(&machine, "p1", &[("small", "claude", "session", "", &ago(1)), ("big", "claude", "session", "", &ago(50)), ("mid", "claude", "session", "", &ago(3))])
        .await;
    for (id, bytes) in [("small", 3), ("big", 5000), ("mid", 300)] {
        log(&machine, id, bytes);
    }
    let claude = || filter(|f| f.storage.engine = Some("claude".into()));
    let largest = page(&machine, claude(), BY_SIZE, 1, 1).await;
    assert_eq!((ids(&largest), largest.total), (vec!["big"], 4), "the oldest session is the largest");
    assert_eq!(largest.rows[0].size_bytes, 5000);
    let second = page(&machine, claude(), BY_SIZE, 2, 1).await;
    assert_eq!(ids(&second), ["mid"]);
    let asc = SessionSort { key: SortKey::Size, desc: false };
    assert_eq!(ids(&page(&machine, claude(), asc, 1, 1).await), ["small"], "r1 holds 7 one-byte files");
    machine.close().await;
}

#[tokio::test]
async fn sorting_by_activity_goes_both_ways_and_puts_a_bad_stamp_last() {
    let machine = Machine::new().await;
    insert(&machine, "p1", &[("new", "claude", "session", "", &ago(1)), ("old", "claude", "session", "", &ago(90)), ("bad", "claude", "session", "", "c")]).await;
    let claude = || filter(|f| f.storage.engine = Some("claude".into()));
    assert_eq!(ids(&page(&machine, claude(), BY_TIME, 1, 50).await), ["new", "r1", "old", "bad"]);
    let asc = SessionSort { key: SortKey::Activity, desc: false };
    assert_eq!(ids(&page(&machine, claude(), asc, 1, 50).await), ["old", "r1", "new", "bad"]);
    // Pages cut the same order.
    assert_eq!(ids(&page(&machine, claude(), asc, 2, 2).await), ["new", "bad"]);
    machine.close().await;
}

#[tokio::test]
async fn a_page_past_the_end_is_the_last_one_and_a_bad_page_size_is_refused() {
    let machine = Machine::new().await;
    insert(&machine, "p1", &[("a", "claude", "session", "", &ago(1)), ("b", "claude", "session", "", &ago(2))]).await;
    let last = page(&machine, SessionListFilter::default(), BY_TIME, 99, 3).await;
    assert_eq!((last.page, last.total, ids(&last).len()), (2, 4, 1));
    let first = page(&machine, SessionListFilter::default(), BY_TIME, 0, 3).await;
    assert_eq!((first.page, ids(&first)), (1, vec!["a", "b", "r1"]), "page 0 is the first");
    for size in [0, MAX_PAGE_SIZE + 1] {
        assert_eq!(list(&machine.ctx, &SessionListFilter::default(), BY_TIME, 1, size).await.err().as_deref(), Some(BAD_PAGE_SIZE));
    }
    machine.close().await;
}

#[tokio::test]
async fn kept_and_mirrored_sessions_are_counted_and_types_listed() {
    let machine = Machine::new().await;
    insert(
        &machine,
        "p1",
        &[("pin", "claude", "session", "", &ago(1)), ("mir", "claude", "session", "", &ago(1)), ("mir-pin", "claude", "review_pr", "", &ago(1))],
    )
    .await;
    sql(&machine.ctx.db, "UPDATE runs SET pinned = 1 WHERE id IN ('pin', 'mir-pin')", &[]).await;
    sql(&machine.ctx.db, "UPDATE runs SET mirrored = 1 WHERE id IN ('mir', 'mir-pin')", &[]).await;
    let all = page(&machine, SessionListFilter::default(), BY_TIME, 1, 50).await;
    assert_eq!((all.total, all.selectable_total, all.mirrored_selectable), (5, 3, 1));
    let kept: Vec<(&str, Option<&str>)> = all.rows.iter().map(|r| (r.id.as_str(), r.kept_reason.as_deref())).filter(|(_, k)| k.is_some()).collect();
    assert_eq!(kept.len(), 2);
    assert!(kept.iter().all(|(_, k)| *k == Some("pinned")));
    assert!(all.rows.iter().find(|r| r.id == "mir").unwrap().mirrored);
    assert_eq!(all.types, ["review_pr", "session"]);
    machine.close().await;
}

#[test]
fn a_page_is_cut_from_the_sorted_rows() {
    assert_eq!(cut_page(0, 1, 50), (1, 0..0));
    assert_eq!(cut_page(120, 1, 50), (1, 0..50));
    assert_eq!(cut_page(120, 3, 50), (3, 100..120));
    assert_eq!(cut_page(120, 9, 50), (3, 100..120));
    assert_eq!(cut_page(100, 0, 50), (1, 0..50));
}
