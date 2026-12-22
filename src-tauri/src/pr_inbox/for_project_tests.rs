use super::*;
use crate::pr_inbox::test_pr as pr;
use std::path::PathBuf;

/// Projects `p1`, `p2`, `p3` all track `Acme/Web` (`w1`, `w2`, `w3`); `p1` also
/// tracks `o/api` and `p2` tracks `o/other`.
async fn db() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    for sql in [
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'One', '/1', 'a'), ('p2', 'Two', '/2', 'b'), ('p3', 'Three', '/3', 'c')",
        "INSERT INTO repos (id, project_id, name, path, github_owner, github_repo, created_at) VALUES \
         ('w1', 'p1', 'w', '/1/w', 'Acme', 'Web', '1'), ('w2', 'p2', 'w', '/2/w', 'acme', 'web', '2'), \
         ('w3', 'p3', 'w', '/3/w', 'ACME', 'WEB', '3'), ('api', 'p1', 'api', '/1/api', 'o', 'api', '4'), \
         ('other', 'p2', 'other', '/2/other', 'o', 'other', '5')",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    db
}

/// A `review_pr` run of PR `number`.
async fn run(db: &Db, id: &str, (project, repo): (&str, &str), number: i64, status: &str, created_at: &str, input: Option<&str>) {
    sqlx::query(
        "INSERT INTO runs (id, project_id, repo_id, type, ref_number, status, engine, created_at, input_path) \
         VALUES (?, ?, ?, 'review_pr', ?, ?, 'codex', ?, ?)",
    )
    .bind(id)
    .bind(project)
    .bind(repo)
    .bind(number)
    .bind(status)
    .bind(created_at)
    .bind(input)
    .execute(db)
    .await
    .unwrap();
}

/// A task file with `text`, removed when the guard drops.
struct TaskFile(PathBuf);

impl TaskFile {
    fn new(text: &str) -> Self {
        let path = std::env::temp_dir().join(format!("pp-for-project-{}.md", uuid::Uuid::new_v4().simple()));
        std::fs::write(&path, text).unwrap();
        TaskFile(path)
    }
    fn path(&self) -> &str {
        self.0.to_str().unwrap()
    }
}

impl Drop for TaskFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn keys(items: &[PrInboxItem]) -> Vec<String> {
    items.iter().map(|i| format!("{}/{}#{}", i.owner, i.repo, i.number)).collect()
}

#[tokio::test]
async fn only_prs_of_the_runs_project_repos_are_listed() {
    let db = db().await;
    let cached = vec![pr("acme", "web", 1, &["A"]), pr("o", "other", 2, &["A"]), pr("o", "api", 3, &["A"]), pr("x", "y", 4, &["A"])];
    let one = inbox_for_project(&db, "p1", cached.clone(), false).await.unwrap();
    assert_eq!(keys(&one.items), ["acme/web#1", "o/api#3"]);
    let two = inbox_for_project(&db, "p2", cached.clone(), false).await.unwrap();
    assert_eq!(keys(&two.items), ["acme/web#1", "o/other#2"]);
    let none = inbox_for_project(&db, "no-such-project", cached, false).await.unwrap();
    assert!(none.items.is_empty());
    assert_eq!(repo_names(&db, "p1").await.unwrap(), HashSet::from([lower("acme", "web"), lower("o", "api")]));
}

#[tokio::test]
async fn a_repo_tracked_by_two_projects_shows_each_projects_own_review() {
    let db = db().await;
    run(&db, "p1-run", ("p1", "w1"), 7, "done", "2026-01-01", None).await;
    run(&db, "p2-run", ("p2", "w2"), 7, "running", "2026-01-02", None).await;
    // The cache linked the PR to its first project's run.
    let mut cached = pr("acme", "web", 7, &["A"]);
    cached.existing_run_id = Some("p1-run".into());
    cached.existing_run_status = Some("done".into());
    cached.needs_rereview = true;
    let for_project = |p: &'static str| {
        let (db, item) = (db.clone(), cached.clone());
        async move { inbox_for_project(&db, p, vec![item], false).await.unwrap().items.remove(0) }
    };
    let one = for_project("p1").await;
    assert_eq!((one.existing_run_id.as_deref(), review_status(&one)), (Some("p1-run"), "reviewed"));
    let two = for_project("p2").await;
    assert_eq!((two.existing_run_id.as_deref(), review_status(&two)), (Some("p2-run"), "running"));
    let three = for_project("p3").await;
    assert_eq!((three.existing_run_id.as_deref(), review_status(&three)), (None, "not_reviewed"));
}

#[tokio::test]
async fn review_status_follows_the_pr_inbox_rules() {
    let status = |run: Option<&str>, run_status: Option<&str>, moved: bool| {
        let mut item = pr("acme", "web", 1, &["A"]);
        item.existing_run_id = run.map(String::from);
        item.existing_run_status = run_status.map(String::from);
        item.needs_rereview = moved;
        review_status(&item)
    };
    assert_eq!(status(None, None, false), "not_reviewed");
    assert_eq!(status(Some("r"), Some("fetched"), true), "not_reviewed");
    assert_eq!(status(Some("r"), Some("running"), true), "running");
    assert_eq!(status(Some("r"), Some("done"), true), "needs_rereview");
    assert_eq!(status(Some("r"), Some("done"), false), "reviewed");
    assert_eq!(status(Some("r"), Some("stopped"), false), "reviewed");
}

#[tokio::test]
async fn reviewed_elsewhere_prs_are_held_back_unless_asked_or_moved() {
    let db = db().await;
    let file = TaskFile::new("---\nhead_sha: old\n---\nbody\n");
    run(&db, "moved-run", ("p1", "w1"), 3, "done", "2026-01-01", Some(file.path())).await;
    let mut elsewhere = pr("acme", "web", 2, &["A"]);
    elsewhere.stats.reviewed_elsewhere_by = Some("B".into());
    // Reviewed elsewhere too, but new commits since this project's review.
    let mut moved = pr("acme", "web", 3, &["A"]);
    moved.stats.reviewed_elsewhere_by = Some("B".into());
    moved.head_sha = Some("new".into());
    let cached = vec![pr("acme", "web", 1, &["A"]), elsewhere, moved];
    let held = inbox_for_project(&db, "p1", cached.clone(), false).await.unwrap();
    assert_eq!(keys(&held.items), ["acme/web#1", "acme/web#3"]);
    assert_eq!(held.held_back, 1);
    assert_eq!(review_status(&held.items[1]), "needs_rereview");
    let all = inbox_for_project(&db, "p1", cached, true).await.unwrap();
    assert_eq!(keys(&all.items), ["acme/web#1", "acme/web#2", "acme/web#3"]);
    assert_eq!(all.held_back, 0);
}

#[tokio::test]
async fn review_history_lists_this_projects_sessions_newest_first() {
    let db = db().await;
    let old = TaskFile::new("---\npr: 7\nhead_sha: aaa111\n---\ndiff\n");
    // No key in the frontmatter: a body line that reads like one does not count.
    let new = TaskFile::new("---\npr: 7\n---\nhead_sha: bbb222\n");
    run(&db, "old", ("p1", "w1"), 7, "done", "2026-01-01T00:00:00Z", Some(old.path())).await;
    run(&db, "new", ("p1", "w1"), 7, "running", "2026-01-03T00:00:00Z", Some(new.path())).await;
    // Left out: another PR, another project's run on this repo, a deleted run, a side chat, a review of p2's clone.
    run(&db, "pr8", ("p1", "w1"), 8, "done", "2026-01-02", None).await;
    run(&db, "foreign", ("p2", "w1"), 7, "done", "2026-01-02", None).await;
    run(&db, "gone", ("p1", "w1"), 7, "done", "2026-01-02", None).await;
    run(&db, "side", ("p1", "w1"), 7, "done", "2026-01-02", None).await;
    run(&db, "clone", ("p2", "w2"), 7, "done", "2026-01-02", None).await;
    sqlx::query("UPDATE runs SET deleted_at = 'x' WHERE id = 'gone'").execute(&db).await.unwrap();
    sqlx::query("UPDATE runs SET side_of_run_id = 'old' WHERE id = 'side'").execute(&db).await.unwrap();

    let sessions = review_history(&db, "p1", "ACME", "web", 7).await.unwrap();
    let ids: Vec<&str> = sessions.iter().map(|s| s.session_id.as_str()).collect();
    assert_eq!(ids, ["new", "old"]);
    assert_eq!(sessions[0].head_sha, None);
    assert_eq!(sessions[0].status, "running");
    assert_eq!(
        sessions[1],
        ReviewSession {
            session_id: "old".into(),
            status: "done".into(),
            engine: "codex".into(),
            created_at: "2026-01-01T00:00:00Z".into(),
            started_at: None,
            finished_at: None,
            head_sha: Some("aaa111".into()),
        }
    );
    // A tracked repo with no review yet: an empty list, not an error.
    assert!(review_history(&db, "p1", "o", "api", 7).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_repo_outside_the_project_is_refused_without_data() {
    let db = db().await;
    run(&db, "p2-run", ("p2", "other"), 5, "done", "2026-01-01", None).await;
    // Tracked by another project, or by none: the same refusal.
    for (owner, name) in [("o", "other"), ("nobody", "nothing")] {
        assert_eq!(review_history(&db, "p1", owner, name, 5).await.unwrap_err(), NOT_A_PROJECT_REPO);
    }
    assert_eq!(review_history(&db, "p2", "o", "other", 5).await.unwrap().len(), 1);
}

#[tokio::test]
async fn the_projects_accounts_are_its_enabled_default_and_reviewer_ones() {
    let db = db().await;
    for sql in [
        "INSERT INTO github_accounts (id, label, created_at) VALUES ('on', 'On', 'c'), ('def', 'Def', 'c'), ('rev', 'Rev', 'c'), ('two', 'Two', 'c')",
        "INSERT INTO project_github_accounts (project_id, account_id, created_at) VALUES ('p1', 'on', 'c'), ('p2', 'two', 'c')",
        "UPDATE projects SET github_account_id = 'def', github_reviewer_account_id = 'rev' WHERE id = 'p1'",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    let ids = |v: &[(&str, &str)]| v.iter().map(|(id, label)| (id.to_string(), label.to_string())).collect::<HashMap<_, _>>();
    assert_eq!(project_accounts(&db, "p1").await.unwrap(), ids(&[("on", "On"), ("def", "Def"), ("rev", "Rev")]));
    assert_eq!(project_accounts(&db, "p2").await.unwrap(), ids(&[("two", "Two")]));
    assert!(project_accounts(&db, "p3").await.unwrap().is_empty());
}

#[tokio::test]
async fn both_tools_see_a_review_run_on_a_second_clone_of_the_same_repo() {
    let db = db().await;
    sqlx::query(
        "INSERT INTO repos (id, project_id, name, path, github_owner, github_repo, created_at) \
         VALUES ('w1b', 'p1', 'w-copy', '/1/w-copy', 'acme', 'web', '6')",
    )
    .execute(&db)
    .await
    .unwrap();
    run(&db, "old", ("p1", "w1"), 7, "done", "2026-01-01", None).await;
    run(&db, "new", ("p1", "w1b"), 7, "done", "2026-01-02", None).await;
    let inbox = inbox_for_project(&db, "p1", vec![pr("acme", "web", 7, &["A"])], false).await.unwrap();
    let history = review_history(&db, "p1", "acme", "web", 7).await.unwrap();
    assert_eq!(inbox.items[0].existing_run_id.as_deref(), Some("new"));
    assert_eq!(history[0].session_id, "new");
}

/// A reading guide is never the PR's review: alone it leaves the PR not
/// reviewed, and the review history leaves it out.
#[tokio::test]
async fn a_guide_run_is_never_the_prs_review() {
    let db = db().await;
    run(&db, "guide", ("p1", "w1"), 9, "done", "2026-01-02", None).await;
    run(&db, "review", ("p1", "w1"), 10, "done", "2026-01-01", None).await;
    run(&db, "newer-guide", ("p1", "w1"), 10, "done", "2026-01-03", None).await;
    sqlx::query("UPDATE runs SET pr_purpose = 'guide' WHERE id IN ('guide', 'newer-guide')").execute(&db).await.unwrap();
    let items = inbox_for_project(&db, "p1", vec![pr("acme", "web", 9, &["A"]), pr("acme", "web", 10, &["A"])], false)
        .await
        .unwrap()
        .items;
    assert_eq!((items[0].existing_run_id.as_deref(), review_status(&items[0])), (None, "not_reviewed"));
    assert_eq!(items[0].guide_run_id.as_deref(), Some("guide"));
    assert_eq!((items[1].existing_run_id.as_deref(), review_status(&items[1])), (Some("review"), "reviewed"));
    assert_eq!(items[1].guide_run_id.as_deref(), Some("newer-guide"));
    assert!(review_history(&db, "p1", "acme", "web", 9).await.unwrap().is_empty());
    let ids: Vec<String> = review_history(&db, "p1", "acme", "web", 10).await.unwrap().into_iter().map(|s| s.session_id).collect();
    assert_eq!(ids, ["review"]);
}
