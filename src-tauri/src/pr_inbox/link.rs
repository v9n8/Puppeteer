//! Map inbox PRs to puppeteer projects and their latest review run with two
//! queries per round (every tracked repo, then the review runs of the matched
//! repos), joined in memory — not two queries per PR. Also hands back the task
//! files of the linked runs, for the re-review flag (`rereview`). A reading
//! guide (`guide`) comes back in the same query but only fills `guide_run_id`.

use super::guide;
use super::types::PrInboxItem;
use crate::db::Db;
use std::collections::{BTreeSet, HashMap};
use std::future::Future;
use std::path::PathBuf;

/// A tracked repo with a GitHub remote, in a live project.
#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct RepoRow {
    pub id: String,
    pub project_id: String,
    pub project_name: String,
    pub github_owner: String,
    pub github_repo: String,
}

/// A live `review_pr` run of a tracked repo: a review or a reading guide.
#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct RunRow {
    pub id: String,
    pub status: String,
    pub project_id: String,
    pub repo_id: String,
    pub ref_number: Option<i64>,
    /// The run's task file (`head_sha` in its frontmatter).
    pub input_path: Option<String>,
    /// NULL = a review; `guide::GUIDE_PURPOSE` = a reading guide.
    pub pr_purpose: Option<String>,
}

pub(crate) async fn load_repos(db: &Db) -> Result<Vec<RepoRow>, String> {
    sqlx::query_as(
        "SELECT r.id AS id, r.project_id AS project_id, p.name AS project_name,
                r.github_owner AS github_owner, r.github_repo AS github_repo
         FROM repos r JOIN projects p ON p.id = r.project_id
         WHERE p.deleted_at IS NULL AND r.github_owner IS NOT NULL AND r.github_repo IS NOT NULL
         ORDER BY r.created_at, r.id",
    )
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())
}

/// Review and guide runs, newest first. `repo_id IN (…)` never matches a run
/// whose repo was removed (NULL). A side chat copies its main session's PR
/// fields but is hidden, so it never links.
pub(crate) async fn load_review_runs(db: &Db, repo_ids: Vec<String>) -> Result<Vec<RunRow>, String> {
    let placeholders = vec!["?"; repo_ids.len()].join(", ");
    let sql = format!(
        "SELECT id, status, project_id, repo_id, ref_number, input_path, pr_purpose FROM runs
         WHERE type = 'review_pr' AND deleted_at IS NULL AND side_of_run_id IS NULL
           AND repo_id IN ({placeholders})
         ORDER BY created_at DESC"
    );
    let mut query = sqlx::query_as(&sql);
    for id in &repo_ids {
        query = query.bind(id);
    }
    query.fetch_all(db).await.map_err(|e| e.to_string())
}

/// Task file of a linked run, by item index.
pub(super) type TaskFiles = Vec<(usize, PathBuf)>;

/// Fill the mapping and run fields of `items` from the database; returns the
/// task files of the linked runs.
pub(super) async fn link(db: &Db, items: &mut [PrInboxItem]) -> Result<TaskFiles, String> {
    link_with(items, || load_repos(db), |ids| load_review_runs(db, ids)).await
}

/// [`link`] over any two lookups. Each is `FnOnce`: at most one query of each
/// kind per round, whatever the number of PRs.
pub(super) async fn link_with<R, RFut, U, UFut>(items: &mut [PrInboxItem], repos: R, runs: U) -> Result<TaskFiles, String>
where
    R: FnOnce() -> RFut,
    RFut: Future<Output = Result<Vec<RepoRow>, String>>,
    U: FnOnce(Vec<String>) -> UFut,
    UFut: Future<Output = Result<Vec<RunRow>, String>>,
{
    if items.is_empty() {
        return Ok(Vec::new());
    }
    // lower(owner)/lower(repo) -> the first row: one project per repo.
    let mut by_name: HashMap<(String, String), RepoRow> = HashMap::new();
    for row in repos().await? {
        by_name
            .entry((row.github_owner.to_lowercase(), row.github_repo.to_lowercase()))
            .or_insert(row);
    }
    let mut matched: BTreeSet<String> = BTreeSet::new();
    for item in items.iter_mut() {
        if let Some(row) = by_name.get(&(item.owner.to_lowercase(), item.repo.to_lowercase())) {
            item.mapped = true;
            item.project_id = Some(row.project_id.clone());
            item.repo_id = Some(row.id.clone());
            item.project_name = Some(row.project_name.clone());
            matched.insert(row.id.clone());
        }
    }
    if matched.is_empty() {
        return Ok(Vec::new());
    }
    // (project, repo, PR number) -> the newest run: PR numbers are only unique
    // within a repo, so a project tracking several repos matches on the repo too.
    // Guides are filed apart: a newer guide never reads as the PR's review.
    let mut latest: HashMap<(String, String, i64), RunRow> = HashMap::new();
    let mut latest_guide: HashMap<(String, String, i64), String> = HashMap::new();
    for run in runs(matched.into_iter().collect()).await? {
        let Some(number) = run.ref_number else { continue };
        let key = (run.project_id.clone(), run.repo_id.clone(), number);
        if guide::is_review(run.pr_purpose.as_deref()) {
            latest.entry(key).or_insert(run);
        } else if guide::is_guide(run.pr_purpose.as_deref()) {
            latest_guide.entry(key).or_insert(run.id);
        }
    }
    let mut task_files = Vec::new();
    for (index, item) in items.iter_mut().enumerate() {
        let (Some(project_id), Some(repo_id)) = (&item.project_id, &item.repo_id) else { continue };
        let key = (project_id.clone(), repo_id.clone(), item.number as i64);
        item.guide_run_id = latest_guide.get(&key).cloned();
        if let Some(run) = latest.get(&key) {
            item.existing_run_id = Some(run.id.clone());
            item.existing_run_status = Some(run.status.clone());
            if let Some(path) = run.input_path.as_deref().filter(|p| !p.is_empty()) {
                task_files.push((index, PathBuf::from(path)));
            }
        }
    }
    Ok(task_files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pr_inbox::types::PrInboxReviewerAccount;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn item(owner: &str, repo: &str, number: u64) -> PrInboxItem {
        PrInboxItem {
            account_id: "a".into(),
            account_label: "a".into(),
            owner: owner.into(),
            repo: repo.into(),
            number,
            title: format!("PR {number}"),
            html_url: String::new(),
            author_login: "octo".into(),
            author_avatar_url: None,
            author_is_bot: false,
            draft: false,
            labels: Vec::new(),
            updated_at: "2026-01-01T00:00:00+00:00".into(),
            mapped: false,
            project_id: None,
            repo_id: None,
            project_name: None,
            existing_run_id: None,
            existing_run_status: None,
            guide_run_id: None,
            reviewer_accounts: vec![PrInboxReviewerAccount { account_id: "a".into(), account_label: "a".into() }],
            requested_reviewers: Vec::new(),
            head_sha: None,
            reviewed_head_sha: None,
            needs_rereview: false,
            stats: Default::default(),
        }
    }

    async fn db_with(sql: &[&str]) -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        for s in sql {
            sqlx::query(s).execute(&db).await.unwrap();
        }
        db
    }

    /// Project `p` tracks repos `fe` and `be` (owner `o`); `runs` rows are
    /// `(id, repo_id, engine, created_at, deleted_at)` review runs for PR #44.
    async fn review_db(runs: &[(&str, Option<&str>, &str, &str, Option<&str>)]) -> Db {
        let db = db_with(&[
            "INSERT INTO projects (id, name, path, created_at) VALUES ('p', 'p', '/p', 'c')",
            "INSERT INTO repos (id, project_id, name, path, github_owner, github_repo, created_at) VALUES \
             ('fe', 'p', 'fe', '/p/fe', 'o', 'fe', 'c'), ('be', 'p', 'be', '/p/be', 'o', 'be', 'c')",
        ])
        .await;
        for (id, repo_id, engine, created_at, deleted_at) in runs {
            sqlx::query(
                "INSERT INTO runs (id, project_id, repo_id, type, ref_number, status, engine, created_at, deleted_at) \
                 VALUES (?, 'p', ?, 'review_pr', 44, 'done', ?, ?, ?)",
            )
            .bind(id)
            .bind(repo_id)
            .bind(engine)
            .bind(created_at)
            .bind(deleted_at)
            .execute(&db)
            .await
            .unwrap();
        }
        db
    }

    async fn run_id(db: &Db, repo: &str) -> Option<String> {
        let mut items = vec![item("o", repo, 44)];
        link(db, &mut items).await.unwrap();
        items.remove(0).existing_run_id
    }

    #[tokio::test]
    async fn ignores_the_same_pr_number_in_another_repo() {
        let db = review_db(&[("be-run", Some("be"), "claude", "2026-01-01", None)]).await;
        assert_eq!(run_id(&db, "fe").await, None);
    }

    #[tokio::test]
    async fn links_each_repo_to_its_own_run() {
        let db = review_db(&[
            ("be-run", Some("be"), "claude", "2026-01-01", None),
            ("fe-run", Some("fe"), "codex", "2026-01-02", None),
        ])
        .await;
        assert_eq!(run_id(&db, "be").await.as_deref(), Some("be-run"));
        let mut items = vec![item("o", "fe", 44)];
        link(&db, &mut items).await.unwrap();
        assert_eq!(items[0].existing_run_id.as_deref(), Some("fe-run"));
        assert_eq!(items[0].existing_run_status.as_deref(), Some("done"));
    }

    #[tokio::test]
    async fn returns_the_newest_run() {
        let db = review_db(&[
            ("old", Some("fe"), "claude", "2026-01-01", None),
            ("new", Some("fe"), "codex", "2026-01-02", None),
        ])
        .await;
        assert_eq!(run_id(&db, "fe").await.as_deref(), Some("new"));
    }

    #[tokio::test]
    async fn skips_deleted_runs() {
        let db = review_db(&[
            ("live", Some("fe"), "claude", "2026-01-01", None),
            ("gone", Some("fe"), "codex", "2026-01-02", Some("2026-01-03")),
        ])
        .await;
        assert_eq!(run_id(&db, "fe").await.as_deref(), Some("live"));
    }

    #[tokio::test]
    async fn skips_side_chats() {
        let db = review_db(&[
            ("review", Some("fe"), "claude", "2026-01-01", None),
            ("side", Some("fe"), "claude", "2026-01-02", None),
        ])
        .await;
        sqlx::query("UPDATE runs SET side_of_run_id = 'review' WHERE id = 'side'").execute(&db).await.unwrap();
        assert_eq!(run_id(&db, "fe").await.as_deref(), Some("review"));
    }

    #[tokio::test]
    async fn skips_runs_without_a_repo() {
        let db = review_db(&[
            ("orphan-claude", None, "claude", "2026-01-01", None),
            ("orphan-codex", None, "codex", "2026-01-02", None),
        ])
        .await;
        assert_eq!(run_id(&db, "fe").await, None);
        assert_eq!(run_id(&db, "be").await, None);
    }

    /// DV-10 reads a `fetched` run as "Not reviewed": the status passes through as stored.
    #[tokio::test]
    async fn passes_the_run_status_through() {
        let db = review_db(&[]).await;
        sqlx::query(
            "INSERT INTO runs (id, project_id, repo_id, type, ref_number, status, created_at) \
             VALUES ('f', 'p', 'fe', 'review_pr', 44, 'fetched', '2026-01-01')",
        )
        .execute(&db)
        .await
        .unwrap();
        let mut items = vec![item("o", "fe", 44)];
        link(&db, &mut items).await.unwrap();
        assert_eq!(items[0].existing_run_status.as_deref(), Some("fetched"));
    }

    /// The newest run's task file comes back with its item's index; a run without one adds nothing.
    #[tokio::test]
    async fn hands_back_the_task_file_of_the_newest_run() {
        let db = review_db(&[]).await;
        sqlx::query(
            "INSERT INTO runs (id, project_id, repo_id, type, ref_number, status, input_path, created_at) VALUES \
             ('old', 'p', 'fe', 'review_pr', 44, 'done', 'old.md', '2026-01-01'), \
             ('new', 'p', 'fe', 'review_pr', 44, 'done', 'new.md', '2026-01-02'), \
             ('bare', 'p', 'be', 'review_pr', 44, 'done', NULL, '2026-01-01')",
        )
        .execute(&db)
        .await
        .unwrap();
        let mut items = vec![item("o", "be", 44), item("o", "fe", 44)];
        let files = link(&db, &mut items).await.unwrap();
        assert_eq!(files, vec![(1, PathBuf::from("new.md"))]);
        assert_eq!(items[0].existing_run_id.as_deref(), Some("bare"));
    }

    /// A guide newer than the review never takes its place, nor hands back its task file.
    #[tokio::test]
    async fn a_guide_run_links_apart_from_the_review() {
        let db = review_db(&[]).await;
        sqlx::query(
            "INSERT INTO runs (id, project_id, repo_id, type, ref_number, status, input_path, pr_purpose, created_at) VALUES \
             ('review', 'p', 'fe', 'review_pr', 44, 'done', 'pr.md', NULL, '2026-01-01'), \
             ('old-guide', 'p', 'fe', 'review_pr', 44, 'done', 'guide.md', 'guide', '2026-01-02'), \
             ('guide', 'p', 'fe', 'review_pr', 44, 'running', 'guide.md', 'guide', '2026-01-03'), \
             ('only-guide', 'p', 'be', 'review_pr', 44, 'done', 'guide.md', 'guide', '2026-01-03')",
        )
        .execute(&db)
        .await
        .unwrap();
        let mut items = vec![item("o", "fe", 44), item("o", "be", 44)];
        let files = link(&db, &mut items).await.unwrap();
        assert_eq!(files, vec![(0, PathBuf::from("pr.md"))]);
        assert_eq!(items[0].existing_run_id.as_deref(), Some("review"));
        assert_eq!(items[0].existing_run_status.as_deref(), Some("done"));
        assert_eq!(items[0].guide_run_id.as_deref(), Some("guide"));
        assert_eq!(items[1].existing_run_id, None);
        assert_eq!(items[1].guide_run_id.as_deref(), Some("only-guide"));
    }

    #[tokio::test]
    async fn maps_case_insensitively_skipping_deleted_projects_one_project_per_repo() {
        let db = db_with(&[
            "INSERT INTO projects (id, name, path, created_at, deleted_at) VALUES ('gone', 'Gone', '/g', 'a', 'x')",
            "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'First', '/1', 'b'), ('p2', 'Second', '/2', 'c')",
            "INSERT INTO repos (id, project_id, name, path, github_owner, github_repo, created_at) VALUES \
             ('r0', 'gone', 'w', '/g/w', 'Acme', 'Web', '2026-01-01'), \
             ('r1', 'p1', 'w', '/1/w', 'acme', 'web', '2026-01-02'), \
             ('r2', 'p2', 'w', '/2/w', 'ACME', 'WEB', '2026-01-03')",
        ])
        .await;
        let mut items = vec![item("AcMe", "wEb", 1), item("acme", "api", 2)];
        link(&db, &mut items).await.unwrap();
        assert!(items[0].mapped);
        assert_eq!(items[0].project_id.as_deref(), Some("p1"));
        assert_eq!(items[0].repo_id.as_deref(), Some("r1"));
        assert_eq!(items[0].project_name.as_deref(), Some("First"));
        assert!(!items[1].mapped);
        assert_eq!(items[1].project_id, None);
    }

    /// 20 PRs over 4 repos (3 tracked): one repo query, one run query in total.
    #[tokio::test]
    async fn a_round_runs_two_queries_whatever_the_number_of_prs() {
        let db = db_with(&[
            "INSERT INTO projects (id, name, path, created_at) VALUES ('p', 'p', '/p', 'c')",
            "INSERT INTO repos (id, project_id, name, path, github_owner, github_repo, created_at) VALUES \
             ('a', 'p', 'a', '/p/a', 'o', 'a', '1'), ('b', 'p', 'b', '/p/b', 'o', 'b', '2'), ('c', 'p', 'c', '/p/c', 'o', 'c', '3')",
            "INSERT INTO runs (id, project_id, repo_id, type, ref_number, status, created_at) VALUES \
             ('run-a4', 'p', 'a', 'review_pr', 4, 'done', '2026-01-01'), ('run-c14', 'p', 'c', 'review_pr', 14, 'running', '2026-01-01'), \
             ('run-b4', 'p', 'b', 'review_pr', 4, 'done', '2026-01-01')",
        ])
        .await;
        let mut items: Vec<PrInboxItem> =
            (0..20u64).map(|n| item("o", ["a", "b", "c", "untracked"][(n % 4) as usize], n)).collect();
        let queries = AtomicUsize::new(0);
        link_with(
            &mut items,
            || {
                queries.fetch_add(1, Ordering::SeqCst);
                load_repos(&db)
            },
            |ids| {
                queries.fetch_add(1, Ordering::SeqCst);
                load_review_runs(&db, ids)
            },
        )
        .await
        .unwrap();
        assert_eq!(queries.load(Ordering::SeqCst), 2);
        assert_eq!(items.iter().filter(|i| i.mapped).count(), 15);
        let linked: Vec<(u64, &str)> = items
            .iter()
            .filter_map(|i| i.existing_run_id.as_deref().map(|id| (i.number, id)))
            .collect();
        // Repo `a` lists #0, #4, …; `c` lists #2, …, #14; `b` has no #4, so `run-b4` links nothing.
        assert_eq!(linked, vec![(4, "run-a4"), (14, "run-c14")]);
    }

    #[tokio::test]
    async fn nothing_to_match_runs_no_query() {
        let counter = AtomicUsize::new(0);
        let queries = &counter;
        let mut none: Vec<PrInboxItem> = Vec::new();
        link_with(
            &mut none,
            move || async move {
                queries.fetch_add(1, Ordering::SeqCst);
                Ok(Vec::new())
            },
            move |_| async move {
                queries.fetch_add(1, Ordering::SeqCst);
                Ok(Vec::new())
            },
        )
        .await
        .unwrap();
        assert_eq!(counter.load(Ordering::SeqCst), 0);
    }
}
