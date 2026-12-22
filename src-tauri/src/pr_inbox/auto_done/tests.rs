//! Auto-Done rounds on a real (in-memory) database, GitHub faked per account.

use super::*;
use crate::commands::session_flags::{self, tag_run, tests::{add_run, run_flag, test_db}};
use crate::commands::settings::set_setting;
use serde_json::{json, Map};
use std::sync::Mutex;

const OPENED: &str = "2026-06-04T00:00:00Z";

fn now() -> DateTime<Utc> {
    decide::parse_time("2026-06-10T00:00:00Z").unwrap()
}

/// GitHub as a table: PR nodes by `(repo, number)`, branch PR nodes by `(repo, branch)`.
#[derive(Default)]
struct FakeGithub {
    prs: HashMap<(String, i64), Value>,
    branches: HashMap<(String, String), Vec<Value>>,
    failing: Vec<String>,
    /// Accounts that cannot read the repos (GitHub answers `null`, as for a private repo).
    blind: Vec<String>,
    calls: Mutex<Vec<(String, Value)>>,
}

impl FakeGithub {
    fn pr(mut self, repo: &str, number: i64, state: &str) -> Self {
        self.prs.insert((repo.into(), number), pr_node(repo, number, state));
        self
    }

    fn branch(mut self, repo: &str, branch: &str, number: i64, state: &str) -> Self {
        let mut node = pr_node(repo, number, state);
        node["headRepository"] = json!({ "nameWithOwner": repo });
        self.branches.entry((repo.into(), branch.into())).or_default().push(node);
        self
    }

    fn answer(&self, account: &str, payload: &Value) -> Result<Value, String> {
        if self.failing.iter().any(|a| a == account) {
            return Err("HTTP 401: Bad credentials".into());
        }
        let vars = &payload["variables"];
        let text = |k: String| vars[k].as_str().unwrap_or_default().to_string();
        let mut data = Map::new();
        for i in 0.. {
            if vars.get(format!("o{i}")).is_none() {
                break;
            }
            let repo = format!("{}/{}", text(format!("o{i}")), text(format!("r{i}")));
            let alias = if let Some(n) = vars.get(format!("n{i}")).and_then(Value::as_i64) {
                let seen = if self.blind.iter().any(|a| a == account) { None } else { self.prs.get(&(repo, n)) };
                json!({ "pullRequest": seen.cloned().unwrap_or(Value::Null) })
            } else {
                let nodes = self.branches.get(&(repo, text(format!("h{i}")))).cloned().unwrap_or_default();
                json!({ "defaultBranchRef": { "name": "main" }, "pullRequests": { "nodes": nodes } })
            };
            data.insert(format!("a{i}"), alias);
        }
        Ok(json!({ "data": data }))
    }

    fn ask(&self) -> impl Fn(String, Value) -> std::future::Ready<Result<Value, String>> + '_ {
        move |account: String, payload: Value| {
            let answer = self.answer(&account, &payload);
            self.calls.lock().unwrap().push((account, payload));
            std::future::ready(answer)
        }
    }

    fn call_count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }

    /// The variable names of every call so far (`n…` = a PR check, `h…` = a branch lookup).
    fn asked_kinds(&self) -> Vec<char> {
        let calls = self.calls.lock().unwrap();
        let keys = calls.iter().flat_map(|(_, p)| p["variables"].as_object().unwrap().keys().cloned().collect::<Vec<_>>());
        keys.filter_map(|k| k.chars().next()).filter(|c| matches!(c, 'n' | 'h')).collect()
    }
}

fn pr_node(repo: &str, number: i64, state: &str) -> Value {
    let ended = (state != "OPEN").then_some("2026-06-06T00:00:00Z");
    json!({ "number": number, "url": format!("https://github.com/{repo}/pull/{number}"), "state": state,
            "createdAt": OPENED, "mergedAt": if state == "MERGED" { ended } else { None }, "closedAt": ended })
}

async fn exec(db: &Db, sql: &str) {
    sqlx::query(sql).execute(db).await.unwrap();
}

/// `p1` / `p2` with GitHub accounts `acc1` / `acc2`, a tracked GitHub repo each
/// (`octo/shop`, `octo/api`) and a GitLab repo in `p1`; auto-Done on.
async fn setup() -> Db {
    let db = test_db().await;
    exec(&db, "INSERT INTO github_accounts (id, label, created_at) VALUES ('acc1', 'One', 'c'), ('acc2', 'Two', 'c')").await;
    exec(&db, "UPDATE projects SET github_account_id = CASE id WHEN 'p1' THEN 'acc1' ELSE 'acc2' END").await;
    exec(
        &db,
        "INSERT INTO repos (id, project_id, name, path, github_owner, github_repo, created_at, provider) VALUES
            ('shop', 'p1', 'shop', '/a', 'octo', 'shop', 'c', 'github'),
            ('api', 'p2', 'api', '/b', 'octo', 'api', 'c', 'github'),
            ('lab', 'p1', 'lab', '/a/lab', NULL, NULL, 'c', 'gitlab')",
    )
    .await;
    set_setting(&db, AUTO_DONE_KEY, "true").await.unwrap();
    db
}

async fn add_review(db: &Db, id: &str, project: &str, repo: &str, number: i64, flag: Option<&str>) {
    add_run(db, id, project, flag).await;
    sqlx::query("UPDATE runs SET type = 'review_pr', repo_id = ?, ref_number = ?, status = 'done' WHERE id = ?")
        .bind(repo)
        .bind(number)
        .bind(id)
        .execute(db)
        .await
        .unwrap();
}

/// A finished session of `p1` on `octo/shop`, active a few days before [`now`].
async fn add_session(db: &Db, id: &str, branch: &str, pr: Option<i64>, flag: Option<&str>) {
    add_run(db, id, "p1", flag).await;
    sqlx::query(
        "UPDATE runs SET status = 'done', created_at = '2026-06-01T00:00:00Z', last_activity_at = '2026-06-05T00:00:00Z',
           pr_repo = 'octo/shop', git_branch = ?, pr_number = ? WHERE id = ?",
    )
    .bind(branch)
    .bind(pr)
    .bind(id)
    .execute(db)
    .await
    .unwrap();
}

async fn round(db: &Db, state: &AutoDoneState, gh: &FakeGithub) -> Vec<Applied> {
    round_if_on(db, state, gh.ask(), now()).await.unwrap().map(|d| d.runs).unwrap_or_default()
}

fn ids(applied: &[Applied]) -> Vec<&str> {
    let mut ids: Vec<&str> = applied.iter().map(|a| a.run_id.as_str()).collect();
    ids.sort();
    ids
}

#[tokio::test]
async fn off_asks_github_nothing_and_changes_nothing() {
    let db = setup().await;
    set_setting(&db, AUTO_DONE_KEY, "false").await.unwrap();
    add_review(&db, "rev", "p1", "shop", 7, Some("in_review")).await;
    let gh = FakeGithub::default().pr("octo/shop", 7, "MERGED");
    let state = AutoDoneState::default();
    assert!(round_if_on(&db, &state, gh.ask(), now()).await.unwrap().is_none());
    assert_eq!(gh.call_count(), 0);
    assert_eq!(run_flag(&db, "rev").await.as_deref(), Some("in_review"));
}

#[tokio::test]
async fn reviews_and_guides_end_with_a_merged_or_closed_pr_not_an_open_one() {
    let db = setup().await;
    add_review(&db, "merged", "p1", "shop", 1, Some("in_review")).await;
    add_review(&db, "closed", "p1", "shop", 2, None).await;
    add_review(&db, "open", "p1", "shop", 3, Some("in_review")).await;
    add_review(&db, "guide", "p1", "shop", 1, None).await;
    exec(&db, "UPDATE runs SET pr_purpose = 'guide' WHERE id = 'guide'").await;
    let gh = FakeGithub::default().pr("octo/shop", 1, "MERGED").pr("octo/shop", 2, "CLOSED").pr("octo/shop", 3, "OPEN");
    let state = AutoDoneState::default();

    let applied = round(&db, &state, &gh).await;
    assert_eq!(ids(&applied), ["closed", "guide", "merged"]);
    let merged = applied.iter().find(|a| a.run_id == "merged").unwrap();
    assert_eq!((merged.project_id.as_str(), merged.previous_flag_id.as_deref()), ("p1", Some("in_review")));
    assert_eq!(applied.iter().find(|a| a.run_id == "closed").unwrap().previous_flag_id, None);
    assert_eq!(run_flag(&db, "open").await.as_deref(), Some("in_review"));
    assert_eq!(gh.call_count(), 1, "one call for the account");

    // Ended PRs are not asked again; the open one is.
    round(&db, &state, &gh).await;
    let kinds = gh.asked_kinds();
    assert_eq!(kinds.len(), 3 + 1, "{kinds:?}");
}

#[tokio::test]
async fn a_closed_pr_is_asked_again_and_a_reopened_then_merged_one_counts() {
    let db = setup().await;
    add_session(&db, "s", "feat/a", Some(9), None).await;
    let state = AutoDoneState::default();
    let closed = FakeGithub::default().pr("octo/shop", 9, "CLOSED");
    assert!(round(&db, &state, &closed).await.is_empty(), "closed without a merge");
    let merged = FakeGithub::default().pr("octo/shop", 9, "MERGED");
    assert_eq!(ids(&round(&db, &state, &merged).await), ["s"], "the closed answer was not kept");
    assert_eq!(merged.asked_kinds(), ['n']);
}

#[tokio::test]
async fn another_enabled_account_asks_when_the_default_cannot_read_the_pr() {
    let db = setup().await;
    exec(&db, "INSERT INTO github_accounts (id, label, created_at) VALUES ('acc3', 'Three', 'c')").await;
    exec(&db, "INSERT INTO project_github_accounts (project_id, account_id, created_at) VALUES ('p1', 'acc3', 'c')").await;
    add_session(&db, "s", "feat/a", Some(4), None).await;
    let mut gh = FakeGithub::default().pr("octo/shop", 4, "MERGED");
    gh.blind.push("acc1".into());
    let state = AutoDoneState::default();
    assert_eq!(ids(&round(&db, &state, &gh).await), ["s"]);
    let asked: Vec<String> = gh.calls.lock().unwrap().iter().map(|(a, _)| a.clone()).collect();
    assert_eq!(asked, ["acc1", "acc3"], "the default first, then the other enabled account");
    assert!(state.warned_unseen.lock().unwrap().is_empty());

    // No account can read it: untouched, warned once across rounds.
    add_session(&db, "t", "feat/b", Some(5), None).await;
    gh.blind.push("acc3".into());
    for _ in 0..2 {
        assert!(round(&db, &state, &gh).await.is_empty());
    }
    assert_eq!(state.warned_unseen.lock().unwrap().iter().collect::<Vec<_>>(), ["octo/shop#5"]);
    assert_eq!(run_flag(&db, "t").await, None);
}

#[tokio::test]
async fn a_linked_session_ends_only_with_a_merge() {
    let db = setup().await;
    add_session(&db, "merged", "feat/a", Some(1), Some("in_progress")).await;
    add_session(&db, "closed", "feat/b", Some(2), Some("in_progress")).await;
    let gh = FakeGithub::default().pr("octo/shop", 1, "MERGED").pr("octo/shop", 2, "CLOSED");
    let applied = round(&db, &AutoDoneState::default(), &gh).await;
    assert_eq!(ids(&applied), ["merged"]);
    assert_eq!(run_flag(&db, "closed").await.as_deref(), Some("in_progress"));
}

#[tokio::test]
async fn a_branch_pr_is_linked_and_done_in_the_same_round_then_the_link_is_reused() {
    let db = setup().await;
    add_session(&db, "s", "feat/login", None, None).await;
    let gh = FakeGithub::default().branch("octo/shop", "feat/login", 12, "MERGED").pr("octo/shop", 12, "MERGED");
    let state = AutoDoneState::default();
    assert_eq!(ids(&round(&db, &state, &gh).await), ["s"]);
    let link: (Option<i64>, Option<String>) =
        sqlx::query_as("SELECT pr_number, pr_url FROM runs WHERE id = 's'").fetch_one(&db).await.unwrap();
    assert_eq!(link, (Some(12), Some("https://github.com/octo/shop/pull/12".to_string())));
    assert_eq!(gh.asked_kinds(), ['h']);

    // Back to a flag set before the PR opened: the next round checks the PR, not the branch.
    // Two writes: the trigger stamps the flag change after the row is written.
    exec(&db, "UPDATE runs SET flag_id = NULL WHERE id = 's'").await;
    exec(&db, "UPDATE runs SET flag_set_at = '2026-06-01T00:00:00Z' WHERE id = 's'").await;
    let fresh = AutoDoneState::default();
    assert_eq!(ids(&round(&db, &fresh, &gh).await), ["s"]);
    assert_eq!(gh.asked_kinds(), ['h', 'n']);
}

#[tokio::test]
async fn every_run_of_one_pr_is_tagged_claude_and_codex_alike() {
    let db = setup().await;
    add_session(&db, "claude", "feat/x", Some(5), None).await;
    add_session(&db, "codex", "feat/x", Some(5), Some("todo")).await;
    exec(&db, "UPDATE runs SET engine = 'codex' WHERE id = 'codex'").await;
    add_review(&db, "review", "p1", "shop", 5, None).await;
    let gh = FakeGithub::default().pr("octo/shop", 5, "MERGED");
    assert_eq!(ids(&round(&db, &AutoDoneState::default(), &gh).await), ["claude", "codex", "review"]);
    assert_eq!(gh.asked_kinds(), ['n'], "one question for the PR");
}

#[tokio::test]
async fn a_running_run_waits_for_a_later_round() {
    let db = setup().await;
    add_review(&db, "rev", "p1", "shop", 7, None).await;
    exec(&db, "UPDATE runs SET status = 'running' WHERE id = 'rev'").await;
    let gh = FakeGithub::default().pr("octo/shop", 7, "MERGED");
    let state = AutoDoneState::default();
    assert!(round(&db, &state, &gh).await.is_empty());
    assert_eq!(run_flag(&db, "rev").await, None);
    exec(&db, "UPDATE runs SET status = 'done' WHERE id = 'rev'").await;
    assert_eq!(ids(&round(&db, &state, &gh).await), ["rev"]);
}

#[tokio::test]
async fn a_run_already_done_is_not_rewritten() {
    let db = setup().await;
    add_review(&db, "rev", "p1", "shop", 7, Some("done")).await;
    let gh = FakeGithub::default().pr("octo/shop", 7, "MERGED");
    assert!(round(&db, &AutoDoneState::default(), &gh).await.is_empty());
    assert_eq!(gh.call_count(), 0, "not even asked");
    let at: Option<String> = sqlx::query_scalar("SELECT flag_set_at FROM runs WHERE id = 'rev'").fetch_one(&db).await.unwrap();
    assert_eq!(at, None);
}

#[tokio::test]
async fn a_renamed_done_is_still_used_and_a_deleted_one_is_logged_once() {
    let db = setup().await;
    session_flags::update(&db, "done", Some("Shipped"), None).await.unwrap();
    add_review(&db, "rev", "p1", "shop", 7, None).await;
    let gh = FakeGithub::default().pr("octo/shop", 7, "MERGED");
    let state = AutoDoneState::default();
    assert_eq!(ids(&round(&db, &state, &gh).await), ["rev"]);
    assert_eq!(run_flag(&db, "rev").await.as_deref(), Some("done"));

    add_review(&db, "rev2", "p1", "shop", 7, None).await;
    session_flags::delete(&db, "done").await.unwrap();
    assert!(!state.warned_no_done.load(Ordering::Relaxed));
    for _ in 0..2 {
        assert_eq!(run_round(&db, &state, gh.ask(), now()).await.unwrap(), None);
    }
    assert!(state.warned_no_done.load(Ordering::Relaxed));
    assert_eq!(run_flag(&db, "rev2").await, None);
}

#[tokio::test]
async fn done_hidden_in_a_project_skips_only_that_projects_runs() {
    let db = setup().await;
    session_flags::set_hidden(&db, "p1", "done", true).await.unwrap();
    add_review(&db, "hidden", "p1", "shop", 1, None).await;
    add_review(&db, "shown", "p2", "api", 2, None).await;
    let gh = FakeGithub::default().pr("octo/shop", 1, "MERGED").pr("octo/api", 2, "MERGED");
    assert_eq!(ids(&round(&db, &AutoDoneState::default(), &gh).await), ["shown"]);
    assert_eq!(run_flag(&db, "hidden").await, None);
}

#[tokio::test]
async fn a_github_error_skips_that_accounts_runs_only() {
    let db = setup().await;
    add_review(&db, "bad", "p1", "shop", 1, None).await;
    add_review(&db, "good", "p2", "api", 2, None).await;
    add_review(&db, "unknown", "p2", "api", 3, None).await;
    let mut gh = FakeGithub::default().pr("octo/shop", 1, "MERGED").pr("octo/api", 2, "MERGED");
    gh.failing.push("acc1".into());
    assert_eq!(ids(&round(&db, &AutoDoneState::default(), &gh).await), ["good"]);
    assert_eq!(run_flag(&db, "bad").await, None);
    assert_eq!(run_flag(&db, "unknown").await, None, "a PR GitHub does not know");
}

#[tokio::test]
async fn a_gitlab_repo_is_never_asked() {
    let db = setup().await;
    add_review(&db, "lab", "p1", "lab", 4, None).await;
    let gh = FakeGithub::default();
    assert!(round(&db, &AutoDoneState::default(), &gh).await.is_empty());
    assert_eq!(gh.call_count(), 0);
}

#[tokio::test]
async fn a_flag_the_user_set_after_the_pr_opened_stays_and_undo_is_not_redone() {
    let db = setup().await;
    add_review(&db, "kept", "p1", "shop", 1, None).await;
    tag_run(&db, "kept", Some("in_review")).await.unwrap(); // stamped now, after the PR opened
    add_review(&db, "older", "p1", "shop", 1, None).await;
    tag_run(&db, "older", Some("todo")).await.unwrap();
    exec(&db, "UPDATE runs SET flag_set_at = '2026-06-01T00:00:00Z' WHERE id = 'older'").await;
    let gh = FakeGithub::default().pr("octo/shop", 1, "MERGED");
    let state = AutoDoneState::default();
    let applied = round(&db, &state, &gh).await;
    assert_eq!(ids(&applied), ["older"]);
    assert_eq!(run_flag(&db, "kept").await.as_deref(), Some("in_review"));

    // Undo puts the previous flag back through `set_run_flag`: the next round leaves it.
    tag_run(&db, "older", applied[0].previous_flag_id.as_deref()).await.unwrap();
    assert!(round(&db, &state, &gh).await.is_empty());
    assert_eq!(run_flag(&db, "older").await.as_deref(), Some("todo"));
}

#[tokio::test]
async fn a_flag_changed_during_the_round_is_not_overwritten() {
    let db = setup().await;
    add_review(&db, "rev", "p1", "shop", 1, None).await;
    let mut runs = candidates::load(&db, "done", now()).await.unwrap();
    assert_eq!(runs.len(), 1);
    exec(&db, "UPDATE runs SET flag_id = 'todo' WHERE id = 'rev'").await;
    assert!(!candidates::tag_done(&db, &runs[0], "done").await.unwrap());
    assert_eq!(run_flag(&db, "rev").await.as_deref(), Some("todo"));
    // Read again (flag and its change time), then the run starts before the write.
    runs = candidates::load(&db, "done", now()).await.unwrap();
    exec(&db, "UPDATE runs SET status = 'running' WHERE id = 'rev'").await;
    assert!(!candidates::tag_done(&db, &runs[0], "done").await.unwrap(), "started meanwhile");
}

#[tokio::test]
async fn a_flag_changed_and_changed_back_during_the_round_is_not_overwritten() {
    let db = setup().await;
    add_review(&db, "rev", "p1", "shop", 1, Some("todo")).await;
    let runs = candidates::load(&db, "done", now()).await.unwrap();
    // A -> B -> A: the same flag again, but the change time moved.
    exec(&db, "UPDATE runs SET flag_id = 'in_review' WHERE id = 'rev'").await;
    exec(&db, "UPDATE runs SET flag_id = 'todo' WHERE id = 'rev'").await;
    assert!(!candidates::tag_done(&db, &runs[0], "done").await.unwrap());
    assert_eq!(run_flag(&db, "rev").await.as_deref(), Some("todo"));
}

#[tokio::test]
async fn trashed_side_chat_and_worker_runs_are_never_touched() {
    let db = setup().await;
    for id in ["trashed", "side", "worker"] {
        add_session(&db, id, "feat/x", Some(5), None).await;
    }
    exec(&db, "UPDATE runs SET deleted_at = 'x' WHERE id = 'trashed'").await;
    exec(&db, "UPDATE runs SET side_of_run_id = 'trashed' WHERE id = 'side'").await;
    exec(&db, "UPDATE runs SET conductor_run_id = 'trashed', role = 'worker' WHERE id = 'worker'").await;
    let gh = FakeGithub::default().pr("octo/shop", 5, "MERGED");
    assert!(round(&db, &AutoDoneState::default(), &gh).await.is_empty());
    assert_eq!(gh.call_count(), 0);
}

#[tokio::test]
async fn an_old_unlinked_session_is_not_looked_up() {
    let db = setup().await;
    add_session(&db, "old", "feat/old", None, None).await;
    exec(&db, "UPDATE runs SET last_activity_at = '2026-04-01T00:00:00Z' WHERE id = 'old'").await;
    let gh = FakeGithub::default().branch("octo/shop", "feat/old", 3, "MERGED");
    assert!(round(&db, &AutoDoneState::default(), &gh).await.is_empty());
    assert_eq!(gh.call_count(), 0);
}

#[tokio::test]
async fn a_pr_created_in_the_app_links_its_session() {
    let db = setup().await;
    add_run(&db, "s", "p1", None).await;
    add_review(&db, "rev", "p1", "shop", 1, None).await;
    for id in ["s", "rev"] {
        link_created_pr(&db, id, "octo/shop", 42, "https://github.com/octo/shop/pull/42", "feat/y").await;
    }
    let row = |id: &'static str| {
        let db = db.clone();
        async move {
            sqlx::query_as::<_, (Option<String>, Option<i64>, Option<String>)>(
                "SELECT pr_repo, pr_number, git_branch FROM runs WHERE id = ?",
            )
            .bind(id)
            .fetch_one(&db)
            .await
            .unwrap()
        }
    };
    assert_eq!(row("s").await, (Some("octo/shop".into()), Some(42), Some("feat/y".into())));
    assert_eq!(row("rev").await, (None, None, None), "sessions only");
}
