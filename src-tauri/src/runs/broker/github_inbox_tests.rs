use super::*;
use crate::pr_inbox::{test_pr as pr, test_round as round};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// Project `p1` tracks `Acme/Web`, project `p2` tracks `o/other`.
async fn db() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    for sql in [
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'One', '/1', 'a'), ('p2', 'Two', '/2', 'b')",
        "INSERT INTO repos (id, project_id, name, path, github_owner, github_repo, created_at) VALUES \
         ('w1', 'p1', 'w', '/1/w', 'Acme', 'Web', '1'), ('o2', 'p2', 'o', '/2/o', 'o', 'other', '2')",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    db
}

async fn set(db: &Db, key: &str, value: &str) {
    crate::commands::settings::set_setting(db, key, value).await.unwrap();
}

/// Lists from memory (None: the first round failed, with `note`); counts how
/// often they were read.
#[derive(Default)]
struct Fake {
    inbox: Option<CachedPrInbox>,
    mentions: Option<CachedMentions>,
    note: Option<String>,
    reads: AtomicUsize,
}

#[async_trait]
impl Lists for Fake {
    async fn pr_inbox(&self) -> Result<Listed<CachedPrInbox>, String> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        Ok((self.inbox.clone(), self.note.clone()))
    }
    async fn mentions(&self) -> Result<Listed<CachedMentions>, String> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        Ok((self.mentions.clone(), self.note.clone()))
    }
}

fn request(tool: &str, argv: &[&str]) -> BrokerRequest {
    BrokerRequest {
        project_id: "p1".into(),
        tool: tool.into(),
        argv: argv.iter().map(|a| a.to_string()).collect(),
        run_id: Some("run-1".into()),
        ..Default::default()
    }
}

/// A round that counts its calls and answers `value` after `after`.
fn round_of(calls: &Arc<AtomicUsize>, after: Duration, value: Result<u8, &'static str>) -> impl Future<Output = Result<u8, String>> + Send + 'static {
    let calls = calls.clone();
    async move {
        calls.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(after).await;
        value.map_err(String::from)
    }
}

const MIN: Duration = Duration::from_secs(60);

/// A last round that ended `ago` and succeeded.
fn ok_at(ago: Duration) -> LastRound {
    Some((ago, Ok(())))
}

/// A last round that ended `ago` and failed.
fn failed_at(ago: Duration) -> LastRound {
    Some((ago, Err("Bad credentials".to_string())))
}

#[tokio::test(start_paused = true)]
async fn a_round_that_failed_within_five_minutes_is_not_run_again() {
    let calls = Arc::new(AtomicUsize::new(0));
    // With a list: the list and the failure as a note, no new round.
    let (list, note) = latest(Some(1), failed_at(MIN), round_of(&calls, MIN / 60, Ok(2)), AGENT_WAIT).await.unwrap();
    assert_eq!((list, note.as_deref()), (Some(1), Some("The refresh failed, so this is the last list: Bad credentials")));
    // Without one (no round succeeded yet): no list, the note, and still no new round.
    let none = latest(None, failed_at(MIN * 4), round_of(&calls, MIN / 60, Ok(2)), AGENT_WAIT).await;
    assert_eq!(none, Ok((None, Some("The list could not be fetched: Bad credentials".to_string()))));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    // Five minutes after the failure, a round runs again.
    let again = latest(None, failed_at(MIN * 5), round_of(&calls, MIN / 60, Ok(3)), AGENT_WAIT).await;
    assert_eq!((again, calls.load(Ordering::SeqCst)), (Ok((Some(3), None)), 1));
}

#[tokio::test(start_paused = true)]
async fn a_list_older_than_five_minutes_is_fetched_again() {
    let calls = Arc::new(AtomicUsize::new(0));
    let fresh = latest(Some(1), ok_at(MIN * 5 - Duration::from_secs(1)), round_of(&calls, MIN / 60, Ok(2)), AGENT_WAIT).await;
    assert_eq!((fresh, calls.load(Ordering::SeqCst)), (Ok((Some(1), None)), 0));
    let stale = latest(Some(1), ok_at(MIN * 5), round_of(&calls, MIN / 60, Ok(2)), AGENT_WAIT).await;
    assert_eq!((stale, calls.load(Ordering::SeqCst)), (Ok((Some(2), None)), 1));
    // No list yet (or no round yet): a round, whatever the age.
    assert_eq!(latest(None, ok_at(MIN), round_of(&calls, MIN / 60, Ok(3)), AGENT_WAIT).await, Ok((Some(3), None)));
    assert_eq!(latest(Some(1), None, round_of(&calls, MIN / 60, Ok(4)), AGENT_WAIT).await, Ok((Some(4), None)));
}

#[tokio::test(start_paused = true)]
async fn a_slow_round_serves_the_last_list_with_a_note() {
    let calls = Arc::new(AtomicUsize::new(0));
    let started = tokio::time::Instant::now();
    let slow = latest(Some(1), ok_at(MIN * 10), round_of(&calls, MIN * 2, Ok(2)), AGENT_WAIT).await;
    assert_eq!(slow, Ok((Some(1), Some(SLOW_NOTE.to_string()))));
    assert!(started.elapsed() >= AGENT_WAIT && started.elapsed() < MIN * 2, "{:?}", started.elapsed());
    // Without a list to fall back on: "still loading", within the same wait.
    let none = latest(None, None, round_of(&calls, MIN * 2, Ok(2)), AGENT_WAIT).await;
    assert_eq!(none, Err(STILL_LOADING.to_string()));
}

#[tokio::test(start_paused = true)]
async fn a_failed_round_falls_back_to_the_last_list_with_its_error() {
    let calls = Arc::new(AtomicUsize::new(0));
    let (list, note) = latest(Some(1), ok_at(MIN * 10), round_of(&calls, MIN / 60, Err("rate limited")), AGENT_WAIT).await.unwrap();
    assert_eq!(list, Some(1));
    assert!(note.unwrap().ends_with("rate limited"));
    // No list: the error still comes back as a note (fenced data), never as the deny reason.
    let none = latest(None, None, round_of(&calls, MIN / 60, Err("rate limited")), AGENT_WAIT).await;
    assert_eq!(none, Ok((None, Some("The list could not be fetched: rate limited".to_string()))));
}

#[tokio::test]
async fn pr_inbox_list_gives_this_projects_prs_and_stops_at_fifty_with_the_rest_counted() {
    let db = db().await;
    let mut items: Vec<_> = (1..=60u64).map(|n| pr("acme", "web", n, &["A"])).collect();
    items.insert(0, pr("o", "other", 99, &["A"]));
    // B is linked to p1, C to p2 only: C's failure is counted, not named.
    for sql in [
        "INSERT INTO github_accounts (id, label, created_at) VALUES ('B', 'B', 'c'), ('C', 'C', 'c')",
        "INSERT INTO project_github_accounts (project_id, account_id, created_at) VALUES ('p1', 'B', 'c'), ('p2', 'C', 'c')",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    let fake = Fake {
        inbox: Some(CachedPrInbox { result: round(items, &["A"], &["B", "C"]), fetched_at: "t".into() }),
        ..Default::default()
    };
    let data = answer(&request(PR_INBOX_LIST, &[]), &db, &fake).await.unwrap();
    let prs = data["prs"].as_array().unwrap();
    assert_eq!(prs.len(), 50);
    assert_eq!(data["more"], 10);
    assert_eq!((prs[0]["repo"].as_str(), prs[0]["number"].as_u64()), (Some("acme/web"), Some(1)));
    assert_eq!(prs[0]["review_status"], "not_reviewed");
    assert_eq!(prs[0]["title"], "Title 1");
    assert!(prs.iter().all(|p| p["repo"] == "acme/web"), "o/other is project p2's");
    assert_eq!(data["errors"], json!([{ "account": "B", "message": "offline" }]));
    assert_eq!(data["other_accounts_failed"], 1);
    assert_eq!((data["fetched_at"].as_str(), data["note"].is_null(), data["listed"].as_bool()), (Some("t"), true, Some(true)));
    assert!(!data.to_string().contains("token"));
}

#[tokio::test]
async fn a_failed_first_round_is_answered_as_not_listed_with_its_error_as_data() {
    let db = db().await;
    set(&db, "feature.code_hosting.mentions", "true").await;
    let note = "The list could not be fetched: Bad credentials".to_string();
    let fake = Fake { note: Some(note.clone()), ..Default::default() };
    // Nothing is known: `listed: false`, no time, so it never reads as "0 PRs".
    for tool in [PR_INBOX_LIST, MENTIONS_LIST] {
        let data = answer(&request(tool, &[]), &db, &fake).await.unwrap();
        assert_eq!((data["listed"].as_bool(), data["fetched_at"].is_null()), (Some(false), true), "{tool}");
        assert_eq!(data["note"].as_str(), Some(note.as_str()), "{tool}");
    }
}

#[test]
fn only_the_projects_linked_accounts_are_named_in_errors() {
    let linked = HashMap::from([("a".to_string(), "Work".to_string())]);
    let errors = [("a", "Work", "Bad credentials"), ("b", "Other client", "rate limited"), ("c", "Third", "x")];
    let (listed, others) = account_errors(errors.into_iter(), &linked);
    assert_eq!(listed, vec![json!({ "account": "Work", "message": "Bad credentials" })]);
    assert_eq!(others, 2);
}

/// Rows: #1 own run, #2 muted, #3 another project's repo, #4 linked to another project's run.
fn mention_rows() -> CachedMentions {
    let mut rows = vec![
        github_mentions::test_row("A", "acme", "web", 1),
        github_mentions::test_row("A", "acme", "web", 2),
        github_mentions::test_row("A", "o", "other", 3),
        github_mentions::test_row("A", "ACME", "WEB", 4),
    ];
    (rows[0].run_id, rows[0].run_project_id) = (Some("r-own".into()), Some("p1".into()));
    rows[1].muted = true;
    (rows[3].run_id, rows[3].run_project_id) = (Some("r-foreign".into()), Some("p2".into()));
    CachedMentions { rows, errors: Vec::new(), muted: Vec::new(), fetched_at: "t".into() }
}

#[tokio::test]
async fn mentions_are_this_projects_unmuted_rows() {
    let db = db().await;
    set(&db, "feature.code_hosting.mentions", "true").await;
    let fake = Fake { mentions: Some(mention_rows()), ..Default::default() };
    let data = answer(&request(MENTIONS_LIST, &[]), &db, &fake).await.unwrap();
    let rows = data["mentions"].as_array().unwrap();
    let got: Vec<(u64, Value)> = rows.iter().map(|r| (r["number"].as_u64().unwrap(), r["session_id"].clone())).collect();
    assert_eq!(got, vec![(1, json!("r-own")), (4, Value::Null)]);
    assert_eq!(rows[0]["kind"], "issue");
    assert_eq!(rows[0]["mentioner"], "alice");
    assert_eq!(data["more"], 0);
}

#[tokio::test]
async fn mentions_list_says_mentions_are_off_without_reading() {
    let db = db().await;
    // Opt-in: off with no row, and off when written so.
    let fake = Fake { mentions: Some(mention_rows()), ..Default::default() };
    assert_eq!(answer(&request(MENTIONS_LIST, &[]), &db, &fake).await.unwrap_err(), MENTIONS_OFF);
    set(&db, "feature.code_hosting.mentions", "false").await;
    assert_eq!(answer(&request(MENTIONS_LIST, &[]), &db, &fake).await.unwrap_err(), MENTIONS_OFF);
    assert_eq!(fake.reads.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn every_tool_is_refused_while_the_pr_inbox_is_off() {
    let db = db().await;
    set(&db, "feature.code_hosting.mentions", "true").await;
    set(&db, "feature.code_hosting.pr_inbox", "false").await;
    let fake = Fake { mentions: Some(mention_rows()), ..Default::default() };
    for req in [request(PR_INBOX_LIST, &[]), request(PR_REVIEW_HISTORY, &["acme/web", "1"]), request(MENTIONS_LIST, &[])] {
        assert_eq!(answer(&req, &db, &fake).await.unwrap_err(), PR_INBOX_OFF, "{}", req.tool);
    }
    assert_eq!(fake.reads.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn account_labels_of_accounts_outside_the_project_are_not_shown() {
    let db = db().await;
    set(&db, "feature.code_hosting.mentions", "true").await;
    for sql in [
        "INSERT INTO github_accounts (id, label, created_at) VALUES ('A', 'A', 'c'), ('Z', 'Client B', 'c')",
        "INSERT INTO project_github_accounts (project_id, account_id, created_at) VALUES ('p1', 'A', 'c'), ('p2', 'Z', 'c')",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    // Mentions: one row per account, the unlinked one under a neutral name.
    let mut rows = vec![github_mentions::test_row("A", "acme", "web", 1), github_mentions::test_row("Z", "acme", "web", 2)];
    rows[1].account_label = "Client B".into();
    let mentions = CachedMentions { rows, errors: Vec::new(), muted: Vec::new(), fetched_at: "t".into() };
    let fake = Fake { mentions: Some(mentions), ..Default::default() };
    let data = answer(&request(MENTIONS_LIST, &[]), &db, &fake).await.unwrap();
    let accounts: Vec<&str> = data["mentions"].as_array().unwrap().iter().map(|m| m["account"].as_str().unwrap()).collect();
    assert_eq!(accounts, ["A", ANOTHER_ACCOUNT]);
    // PRs another own account reviewed: the same rule for `reviewed_elsewhere_by`.
    let (mut own, mut other) = (pr("acme", "web", 1, &["A"]), pr("acme", "web", 2, &["A"]));
    own.stats.reviewed_elsewhere_by = Some("A".into());
    other.stats.reviewed_elsewhere_by = Some("Client B".into());
    let result = round(vec![own, other], &["A"], &[]);
    let fake = Fake { inbox: Some(CachedPrInbox { result, fetched_at: "t".into() }), ..Default::default() };
    let data = answer(&request(PR_INBOX_LIST, &[INCLUDE_REVIEWED_ELSEWHERE]), &db, &fake).await.unwrap();
    let by: Vec<&str> = data["prs"].as_array().unwrap().iter().map(|p| p["reviewed_elsewhere_by"].as_str().unwrap()).collect();
    assert_eq!(by, ["A", ANOTHER_ACCOUNT]);
    assert!(!data.to_string().contains("Client B"));
}

#[tokio::test]
async fn internal_errors_are_answered_with_one_fixed_text() {
    let db = db().await;
    sqlx::query("ALTER TABLE repos RENAME TO repos_gone").execute(&db).await.unwrap();
    let result = round(vec![pr("acme", "web", 1, &["A"])], &["A"], &[]);
    let fake = Fake { inbox: Some(CachedPrInbox { result, fetched_at: "t".into() }), ..Default::default() };
    for req in [request(PR_INBOX_LIST, &[]), request(PR_REVIEW_HISTORY, &["acme/web", "1"])] {
        assert_eq!(answer(&req, &db, &fake).await.unwrap_err(), APP_DATA_UNREADABLE, "{}", req.tool);
    }
    assert_eq!(answer(&request("gh", &["pr", "list"]), &db, &fake).await.unwrap_err(), NOT_A_LIST_TOOL);
}

#[tokio::test]
async fn review_history_arguments_are_validated() {
    let db = db().await;
    let fake = Fake::default();
    let bad: [&[&str]; 10] = [
        &[],
        &["acme/web"],
        &["acme/web", "0"],
        &["acme/web", "-1"],
        &["acme/web", "1.5"],
        &["a/b/c", "1"],
        &["acme", "1"],
        &["/web", "1"],
        &["acme/web", "1", "2"],
        &["ac me/web", "1"],
    ];
    for argv in bad {
        assert_eq!(answer(&request(PR_REVIEW_HISTORY, argv), &db, &fake).await.unwrap_err(), BAD_ARGS, "{argv:?}");
    }
    let ok = answer(&request(PR_REVIEW_HISTORY, &["ACME/web", "7"]), &db, &fake).await.unwrap();
    assert_eq!(ok, json!({ "repo": "ACME/web", "number": 7, "sessions": [] }));
    // Another project's repo: refused, nothing about it.
    let other = answer(&request(PR_REVIEW_HISTORY, &["o/other", "3"]), &db, &fake).await.unwrap_err();
    assert_eq!(other, for_project::NOT_A_PROJECT_REPO);
}

#[tokio::test]
async fn app_none_is_denied() {
    let db = db().await;
    let resp = process(request(PR_INBOX_LIST, &[]), &db, None).await;
    assert_eq!((resp.decision.as_str(), resp.reason.as_deref()), ("deny", Some(APP_NOT_AVAILABLE)));
    assert!(!serde_json::to_string(&resp).unwrap().contains("\"data\""));
    assert!(handles(PR_INBOX_LIST) && handles(PR_REVIEW_HISTORY) && handles(MENTIONS_LIST) && !handles("gh"));
}
