use super::*;
use crate::data_root::test_support::{ScopedRoot, TempTree};
use crate::github_mentions::fetch::tests::{client, serve, Content};
use crate::github_mentions::logic::tests::row;
use crate::github_mentions::store::tests::exec;
use crate::github_mentions::store::RUNS_KEY;
use crate::github_mentions::tests::{state_with, switched_on, Recorder};
use std::sync::atomic::{AtomicUsize, Ordering};

fn mapped(mut r: MentionRow) -> MentionRow {
    r.mapped = true;
    r.project_id = Some("p".into());
    r.repo_id = Some("r".into());
    r
}

async fn project(db: &Db, path: &str) {
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p', 'p', ?, 'c')").bind(path).execute(db).await.unwrap();
    exec(db, "INSERT INTO repos (id, project_id, name, path, github_owner, github_repo, created_at) VALUES ('r', 'p', 'web', '/p', 'acme', 'web', 'c')").await;
    exec(db, "INSERT INTO github_accounts (id, label, username, scopes, created_at) VALUES ('A', 'Work', 'me', 'repo', 'c')").await;
}

async fn stored(db: &Db, key: &str) -> Option<String> {
    sqlx::query_scalar("SELECT value FROM settings WHERE key = ?").bind(key).fetch_optional(db).await.unwrap()
}

/// A full GitHub issue, as octocrab's model reads it.
fn full_issue(n: u64) -> serde_json::Value {
    let user = serde_json::json!({
        "login": "alice", "id": 1, "node_id": "n", "avatar_url": "https://avatars.githubusercontent.com/u/1",
        "gravatar_id": "", "url": "https://api.github.com/users/x", "html_url": "https://github.com/x",
        "followers_url": "https://api.github.com/x", "following_url": "https://api.github.com/x",
        "gists_url": "https://api.github.com/x", "starred_url": "https://api.github.com/x",
        "subscriptions_url": "https://api.github.com/x", "organizations_url": "https://api.github.com/x",
        "repos_url": "https://api.github.com/x", "events_url": "https://api.github.com/x",
        "received_events_url": "https://api.github.com/x", "type": "User", "site_admin": false
    });
    serde_json::json!({
        "id": n, "node_id": "n", "url": format!("https://api.github.com/repos/acme/web/issues/{n}"),
        "repository_url": "https://api.github.com/repos/acme/web",
        "labels_url": "https://api.github.com/x", "comments_url": "https://api.github.com/x",
        "events_url": "https://api.github.com/x", "html_url": format!("https://github.com/acme/web/issues/{n}"),
        "number": n, "state": "open", "title": "Parser crash", "body": "@me can you check?",
        "user": user, "labels": [], "assignees": [], "author_association": "NONE",
        "locked": false, "comments": 0,
        "created_at": "2026-12-19T00:00:00Z", "updated_at": "2026-12-19T01:00:00Z"
    })
}

/// Check with AI on issue #7 with `engine` as the global default: (answer, run row).
async fn issue_check(engine: &str) -> (MentionCheck, (String, i64, String, Option<String>, String)) {
    let tree = TempTree::new("mentions-launch");
    let _root = ScopedRoot::new(crate::data_root::DataRoot::legacy(tree.path().join("app-data")));
    let project_dir = tree.path().join("project");
    std::fs::create_dir_all(&project_dir).unwrap();
    let db = switched_on().await;
    project(&db, &project_dir.to_string_lossy()).await;
    crate::commands::settings::set_setting(&db, "default_engine", engine).await.unwrap();
    let (origin, fake) = serve().await;
    fake.threads.lock().unwrap().insert(7, Content { description: Some(full_issue(7)), ..Content::default() });

    let state = state_with(vec![mapped(row("A", "acme", "web", 7))]);
    let events = Recorder::default();
    let key = "A|issue:acme/web#7";
    let gh = client(&origin);
    let (dbr, ghr) = (&db, &gh);
    let check = check_with(&state, &events, &db, key, move |plan| async move {
        let RunPlan::Issue { project_id, repo_id, number, account_id } = plan else { panic!("not an issue plan") };
        create_issue_run(dbr, ghr, &project_id, &repo_id, number, &account_id).await
    })
    .await
    .unwrap();
    let run: (String, i64, String, Option<String>, String) =
        sqlx::query_as("SELECT type, ref_number, engine, github_account_id, input_path FROM runs WHERE id = ?")
            .bind(&check.run_id)
            .fetch_one(&db)
            .await
            .unwrap();
    let task = std::fs::read_to_string(&run.4).unwrap();
    assert!(task.contains("# Parser crash") && task.contains("@me can you check?"), "{task}");
    assert!(run.4.starts_with(&*tree.path().to_string_lossy()), "{}", run.4);
    (check, run)
}

#[tokio::test]
async fn an_issue_check_creates_one_pinned_analyze_issue_run_on_the_default_engine() {
    for engine in ["claude", "codex"] {
        let (check, (kind, number, run_engine, account, _)) = issue_check(engine).await;
        assert_eq!((kind.as_str(), number, run_engine.as_str()), ("analyze_issue", 7, engine));
        assert_eq!(account.as_deref(), Some("A"), "pinned to the tagged account");
        assert_eq!(check.project_id, "p");
    }
}

#[tokio::test]
async fn the_goal_is_the_same_for_both_engines() {
    let (claude, _) = issue_check("claude").await;
    let (codex, _) = issue_check("codex").await;
    assert_eq!(claude.goal.as_deref(), Some(CHECK_PROMPT));
    assert_eq!(claude.goal, codex.goal);
}

/// A `create` that counts its calls and gives run `id`.
fn counted<'a>(calls: &'a AtomicUsize, id: &'a str) -> impl FnOnce(RunPlan) -> std::future::Ready<Result<String, String>> + 'a {
    move |_| {
        calls.fetch_add(1, Ordering::SeqCst);
        std::future::ready(Ok(id.to_string()))
    }
}

#[tokio::test]
async fn a_linked_live_run_is_returned_instead_of_a_new_one() {
    let db = switched_on().await;
    project(&db, "/p").await;
    exec(&db, "INSERT INTO runs (id, project_id, type, status, engine, created_at) VALUES ('run1', 'p', 'analyze_issue', 'running', 'codex', 'c')").await;
    let r = mapped(row("A", "acme", "web", 7));
    store::link_run(&db, &r.key, "run1").await.unwrap();
    let (state, events, calls) = (state_with(vec![r.clone()]), Recorder::default(), AtomicUsize::new(0));
    let check = check_with(&state, &events, &db, &r.key, counted(&calls, "new")).await.unwrap();
    assert_eq!(check, MentionCheck { run_id: "run1".into(), project_id: "p".into(), goal: None });
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(state.cached().unwrap().rows[0].opened, "View session opens the mention");
}

#[tokio::test]
async fn the_run_is_linked_before_the_goal_is_returned() {
    let db = switched_on().await;
    project(&db, "/p").await;
    exec(&db, "INSERT INTO runs (id, project_id, type, status, engine, created_at) VALUES ('new', 'p', 'analyze_issue', 'fetched', 'claude', 'c')").await;
    let r = mapped(row("A", "acme", "web", 7));
    let (state, events, calls) = (state_with(vec![r.clone()]), Recorder::default(), AtomicUsize::new(0));
    let check = check_with(&state, &events, &db, &r.key, counted(&calls, "new")).await.unwrap();
    assert_eq!(check.goal.as_deref(), Some(CHECK_PROMPT));
    assert!(stored(&db, RUNS_KEY).await.unwrap().contains("new"));
    let cached = state.cached().unwrap();
    assert_eq!((cached.rows[0].run_id.as_deref(), cached.rows[0].opened), (Some("new"), true));
    assert_eq!(events.updated.lock().unwrap().len(), 1, "every window sees View session");
    // The next click opens it.
    let again = check_with(&state, &events, &db, &r.key, counted(&calls, "other")).await.unwrap();
    assert_eq!((again.run_id.as_str(), again.goal), ("new", None));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn unmapped_or_discussion_rows_cannot_start() {
    let db = switched_on().await;
    let mut discussion = mapped(row("A", "acme", "web", 9));
    discussion.kind = MentionKind::Discussion;
    discussion.key = "A|discussion:acme/web#900".into();
    let unmapped = row("A", "acme", "web", 7);
    let (state, events, calls) = (state_with(vec![unmapped.clone(), discussion.clone()]), Recorder::default(), AtomicUsize::new(0));
    let err = check_with(&state, &events, &db, &unmapped.key, counted(&calls, "x")).await.unwrap_err();
    assert!(err.starts_with("repo_not_mapped:"), "{err}");
    let err = check_with(&state, &events, &db, &discussion.key, counted(&calls, "x")).await.unwrap_err();
    assert!(err.starts_with("discussion_no_ai:"), "{err}");
    let err = check_with(&state, &events, &db, "A|issue:acme/web#404", counted(&calls, "x")).await.unwrap_err();
    assert!(err.starts_with("mention_not_found:"), "{err}");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_second_start_of_the_same_row_is_refused() {
    let db = switched_on().await;
    project(&db, "/p").await;
    let r = mapped(row("A", "acme", "web", 7));
    let (state, events) = (state_with(vec![r.clone()]), Recorder::default());
    let (started, release, calls) = (tokio::sync::Notify::new(), tokio::sync::Notify::new(), AtomicUsize::new(0));
    let (count, go, wait) = (&calls, &started, &release);
    let first = check_with(&state, &events, &db, &r.key, move |_| async move {
        count.fetch_add(1, Ordering::SeqCst);
        go.notify_one();
        wait.notified().await;
        Err::<String, _>("stopped".to_string())
    });
    let second = async {
        started.notified().await;
        let refused = check_with(&state, &events, &db, &r.key, counted(&calls, "dup")).await;
        release.notify_one();
        refused
    };
    let (first, second) = tokio::join!(first, second);
    assert_eq!(first.unwrap_err(), "stopped");
    assert!(second.unwrap_err().starts_with("check_in_progress:"));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn an_issue_check_on_a_repo_in_the_trash_finds_no_repo() {
    let db = switched_on().await;
    project(&db, "/p").await;
    exec(&db, "UPDATE repos SET deleted_at = 'd' WHERE id = 'r'").await;
    // The repo lookup fails before any GitHub call: the client points nowhere.
    let gh = client("http://127.0.0.1:9");
    assert_eq!(create_issue_run(&db, &gh, "p", "r", 7, "A").await.unwrap_err(), "Repo not found");
    let runs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM runs").fetch_one(&db).await.unwrap();
    assert_eq!(runs, 0);
}

#[tokio::test]
async fn a_failed_fetch_creates_and_links_nothing() {
    let db = switched_on().await;
    project(&db, "/p").await;
    let r = mapped(row("A", "acme", "web", 7));
    let (state, events) = (state_with(vec![r.clone()]), Recorder::default());
    let err = check_with(&state, &events, &db, &r.key, |_| async { Err::<String, _>("Not Found".to_string()) }).await;
    assert_eq!(err.unwrap_err(), "Not Found");
    assert!(stored(&db, RUNS_KEY).await.is_none());
    let runs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM runs").fetch_one(&db).await.unwrap();
    assert_eq!(runs, 0);
    // Not stuck "in progress": the next click tries again.
    let calls = AtomicUsize::new(0);
    exec(&db, "INSERT INTO runs (id, project_id, type, status, engine, created_at) VALUES ('ok', 'p', 'analyze_issue', 'fetched', 'claude', 'c')").await;
    check_with(&state, &events, &db, &r.key, counted(&calls, "ok")).await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_run_that_cannot_be_linked_is_deleted() {
    let db = switched_on().await;
    project(&db, "/p").await;
    let r = mapped(row("A", "acme", "web", 7));
    let (state, events) = (state_with(vec![r.clone()]), Recorder::default());
    let dbr = &db;
    let err = check_with(&state, &events, &db, &r.key, move |_| async move {
        exec(dbr, "INSERT INTO runs (id, project_id, type, status, engine, created_at) VALUES ('new', 'p', 'analyze_issue', 'fetched', 'claude', 'c')").await;
        // The link is a settings write: make it fail.
        exec(dbr, "CREATE TRIGGER no_link BEFORE INSERT ON settings BEGIN SELECT RAISE(FAIL, 'disk full'); END").await;
        Ok("new".to_string())
    })
    .await;
    assert!(err.unwrap_err().contains("disk full"));
    let runs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM runs").fetch_one(&db).await.unwrap();
    assert_eq!(runs, 0, "no unlinked run is left for a second click to duplicate");
}

#[test]
fn a_pr_check_passes_the_tagged_account_and_title_to_fetch_pr() {
    let mut r = mapped(row("B", "acme", "web", 12));
    r.kind = MentionKind::Pr;
    r.title = " Fix the parser ".into();
    assert_eq!(
        plan(&r),
        Ok(RunPlan::Pr {
            project_id: "p".into(),
            repo_id: "r".into(),
            number: 12,
            account_id: "B".into(),
            title: "PR #12 · @alice · Fix the parser".into(),
        })
    );
    r.kind = MentionKind::Issue;
    assert_eq!(
        plan(&r),
        Ok(RunPlan::Issue { project_id: "p".into(), repo_id: "r".into(), number: 12, account_id: "B".into() })
    );
}
