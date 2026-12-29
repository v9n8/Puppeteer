use super::*;
use crate::github_mentions::store::tests::{db, exec};
use axum::http::{HeaderMap as AxumHeaders, Uri};
use axum::response::Response;
use serde_json::json;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;

// --- Fake GitHub ------------------------------------------------------------

/// What one thread (by number) holds.
#[derive(Default, Clone)]
pub(crate) struct Content {
    pub description: Option<Value>,
    pub comments: Vec<Value>,
    pub review_comments: Vec<Value>,
    pub reviews: Vec<Value>,
    /// A second (last) page of the comment / review list, linked from the first.
    pub comments_last: Vec<Value>,
    pub reviews_last: Vec<Value>,
    /// The comment list answers 500.
    pub fail: bool,
}

/// A GitHub that answers notifications pages and thread reads, and counts them.
#[derive(Default)]
pub(crate) struct Fake {
    pub pages: Mutex<Vec<Vec<Value>>>,
    pub threads: Mutex<HashMap<u64, Content>>,
    pub queries: Mutex<Vec<String>>,
    /// `If-Modified-Since` of every first-page call.
    pub ims: Mutex<Vec<Option<String>>>,
    pub last_modified: Mutex<Option<String>>,
    pub honour_ims: AtomicBool,
    pub poll_interval: Mutex<Option<String>>,
    /// Forced answer to every notifications call: status and extra headers.
    pub refuse: Mutex<Option<(u16, Vec<(&'static str, &'static str)>)>>,
    /// The `message` of that forced answer (default "refused").
    pub refuse_message: Mutex<Option<&'static str>>,
    pub issue_reads: Mutex<Vec<u64>>,
    pub delay_ms: AtomicU64,
    in_flight: AtomicUsize,
    pub max_in_flight: AtomicUsize,
    pub requests: AtomicUsize,
}

impl Fake {
    pub(crate) fn notification_calls(&self) -> usize {
        self.queries.lock().unwrap().len()
    }
}

fn reply(status: u16, headers: &[(&str, String)], body: Option<Value>) -> Response {
    let mut b = axum::http::Response::builder().status(status).header("content-type", "application/json");
    for (k, v) in headers {
        b = b.header(*k, v.as_str());
    }
    let body = body.map_or_else(axum::body::Body::empty, |v| axum::body::Body::from(v.to_string()));
    b.body(body).unwrap()
}

async fn answer(fake: Arc<Fake>, uri: Uri, headers: AxumHeaders) -> Response {
    fake.requests.fetch_add(1, Ordering::SeqCst);
    let (path, query) = (uri.path().to_string(), uri.query().unwrap_or_default().to_string());
    if path == "/notifications" {
        fake.queries.lock().unwrap().push(query.clone());
        if let Some((status, extra)) = fake.refuse.lock().unwrap().clone() {
            let extra: Vec<(&str, String)> = extra.iter().map(|(k, v)| (*k, v.to_string())).collect();
            let message = fake.refuse_message.lock().unwrap().unwrap_or("refused");
            return reply(status, &extra, Some(json!({ "message": message })));
        }
        let page: usize = query.split('&').find_map(|p| p.strip_prefix("page=")?.parse().ok()).unwrap_or(1);
        let mut out: Vec<(&str, String)> = Vec::new();
        if let Some(p) = fake.poll_interval.lock().unwrap().clone() {
            out.push(("x-poll-interval", p));
        }
        if page == 1 {
            let ims = headers.get("if-modified-since").and_then(|v| v.to_str().ok()).map(str::to_string);
            fake.ims.lock().unwrap().push(ims.clone());
            let lm = fake.last_modified.lock().unwrap().clone();
            if fake.honour_ims.load(Ordering::SeqCst) && ims.is_some() && ims == lm {
                return reply(304, &out, None);
            }
            if let Some(lm) = lm {
                out.push(("last-modified", lm));
            }
        }
        let body = fake.pages.lock().unwrap().get(page - 1).cloned().unwrap_or_default();
        return reply(200, &out, Some(Value::Array(body)));
    }
    // /repos/{o}/{r}/{issues|pulls}/{n}[/{comments|reviews}]
    let seg: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    let Some(n) = seg.get(4).and_then(|n| n.parse::<u64>().ok()) else { return reply(404, &[], None) };
    let content = fake.threads.lock().unwrap().get(&n).cloned().unwrap_or_default();
    let host = headers.get("host").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    let second = query.split('&').any(|p| p == "page=2");
    let paged = |first: Vec<Value>, last: Vec<Value>| {
        if second {
            return reply(200, &[], Some(Value::Array(last)));
        }
        let next = format!("<http://{host}{path}?page=2>");
        let link: Vec<(&str, String)> =
            if last.is_empty() { vec![] } else { vec![("link", format!("{next}; rel=\"next\", {next}; rel=\"last\""))] };
        reply(200, &link, Some(Value::Array(first)))
    };
    let body = match (seg.get(3).copied(), seg.get(5).copied()) {
        (Some("issues"), None) => {
            fake.issue_reads.lock().unwrap().push(n);
            let now = fake.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            fake.max_in_flight.fetch_max(now, Ordering::SeqCst);
            tokio::time::sleep(std::time::Duration::from_millis(fake.delay_ms.load(Ordering::SeqCst))).await;
            fake.in_flight.fetch_sub(1, Ordering::SeqCst);
            content.description.unwrap_or_else(|| issue(n, "alice", "plain description", "2026-12-01T00:00:00Z"))
        }
        (Some("issues"), Some("comments")) if content.fail => return reply(500, &[], Some(json!({ "message": "boom" }))),
        (Some("issues"), Some("comments")) => return paged(content.comments, content.comments_last),
        (Some("pulls"), Some("comments")) => Value::Array(content.review_comments),
        (Some("pulls"), Some("reviews")) => return paged(content.reviews, content.reviews_last),
        _ => return reply(404, &[], None),
    };
    reply(200, &[], Some(body))
}

/// Serves a fresh [`Fake`] on a loopback port: (origin, fake).
pub(crate) async fn serve() -> (String, Arc<Fake>) {
    let fake = Arc::new(Fake::default());
    let shared = fake.clone();
    let router = axum::Router::new().fallback(move |uri: Uri, headers: AxumHeaders| answer(shared.clone(), uri, headers));
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (format!("http://127.0.0.1:{port}"), fake)
}

pub(crate) fn client(origin: &str) -> Octocrab {
    Octocrab::builder().base_uri(origin).unwrap().personal_token("ghp_test".to_string()).build().unwrap()
}

fn user(login: &str) -> Value {
    let kind = if login.ends_with("[bot]") { "Bot" } else { "User" };
    json!({ "login": login, "type": kind })
}

pub(crate) fn issue(n: u64, author: &str, body: &str, created_at: &str) -> Value {
    json!({ "number": n, "title": format!("Issue {n}"), "user": user(author), "body": body,
            "created_at": created_at, "html_url": format!("https://github.com/acme/web/issues/{n}") })
}

pub(crate) fn comment(id: u64, author: &str, body: &str, created_at: &str) -> Value {
    json!({ "id": id, "user": user(author), "body": body, "created_at": created_at,
            "html_url": format!("https://github.com/acme/web/issues/1#issuecomment-{id}") })
}

fn review(id: u64, author: &str, body: &str, submitted_at: &str) -> Value {
    json!({ "id": id, "user": user(author), "body": body, "submitted_at": submitted_at, "state": "COMMENTED",
            "html_url": format!("https://github.com/acme/web/pull/3#pullrequestreview-{id}") })
}

pub(crate) fn notification(id: &str, kind: &str, number: u64, reason: &str, updated_at: &str) -> Value {
    let path = match kind {
        "PullRequest" => "pulls",
        "Discussion" => "discussions",
        _ => "issues",
    };
    json!({ "id": id, "reason": reason, "updated_at": updated_at, "unread": true,
            "subject": { "title": format!("Thread {number}"), "type": kind,
                         "url": format!("https://api.github.com/repos/acme/web/{path}/{number}") },
            "repository": { "name": "web", "owner": { "login": "acme" } } })
}

pub(crate) fn now() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-12-20T12:00:00Z").unwrap().with_timezone(&Utc)
}

pub(crate) async fn add_account(db: &Db, id: &str, username: Option<&str>, scopes: &str) {
    sqlx::query("INSERT INTO github_accounts (id, label, username, scopes, created_at) VALUES (?, ?, ?, ?, ?)")
        .bind(id)
        .bind(format!("{id} label"))
        .bind(username)
        .bind(scopes)
        .bind(format!("2026-01-01 {id}"))
        .execute(db)
        .await
        .unwrap();
}

type Clients = HashMap<String, String>;

/// One round with every account's client on `origin` (or its own in `per_account`).
async fn round_at(db: &Db, memory: &FetchMemory, at: DateTime<Utc>, origin: &str, per_account: &Clients) -> MentionsResult {
    let (per_account, origin) = (per_account.clone(), origin.to_string());
    let access = Access {
        has_pat: |id: &str| id != "nopat",
        client_for: move |id: &str| Ok(client(per_account.get(id).map_or(origin.as_str(), String::as_str))),
    };
    fetch_mentions(db, memory, at, access).await.unwrap()
}

async fn round(db: &Db, memory: &FetchMemory, origin: &str) -> MentionsResult {
    round_at(db, memory, now(), origin, &Clients::new()).await
}

fn set_thread(fake: &Fake, n: u64, content: Content) {
    fake.threads.lock().unwrap().insert(n, content);
}

fn one_comment(id: u64, author: &str, body: &str, at: &str) -> Content {
    Content { comments: vec![comment(id, author, body, at)], ..Content::default() }
}

// --- Tests -------------------------------------------------------------------

#[tokio::test]
async fn the_notifications_query_asks_for_participating_all_since_72h() {
    let (origin, fake) = serve().await;
    let db = db().await;
    add_account(&db, "A", Some("me"), "notifications").await;
    let at = DateTime::parse_from_rfc3339("2026-12-20T12:34:56Z").unwrap().with_timezone(&Utc);
    round_at(&db, &FetchMemory::default(), at, &origin, &Clients::new()).await;
    let queries = fake.queries.lock().unwrap().clone();
    assert_eq!(queries.len(), 1);
    for part in ["participating=true", "all=true", "since=2026-12-17T12:00:00Z", "per_page=50", "page=1"] {
        assert!(queries[0].split('&').any(|p| p == part), "{part} missing from {}", queries[0]);
    }
}

#[tokio::test]
async fn an_assigned_thread_with_a_direct_mention_is_listed() {
    let (origin, fake) = serve().await;
    let db = db().await;
    add_account(&db, "A", Some("me"), "repo, read:org").await;
    exec(&db, "INSERT INTO projects (id, name, path, created_at) VALUES ('p', 'p', '/p', 'c')").await;
    exec(&db, "INSERT INTO repos (id, project_id, name, path, github_owner, github_repo, created_at) VALUES ('r', 'p', 'web', '/p', 'Acme', 'Web', 'c')").await;
    *fake.pages.lock().unwrap() = vec![vec![notification("900", "Issue", 1, "assign", "2026-12-19T12:00:00Z")]];
    set_thread(&fake, 1, one_comment(11, "alice", "Can @me <b>look</b>?", "2026-12-19T11:00:00Z"));
    let r = round(&db, &FetchMemory::default(), &origin).await;
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(r.rows.len(), 1);
    let row = &r.rows[0];
    assert_eq!((row.key.as_str(), row.thread_key.as_str()), ("A|issue:acme/web#1", "issue:acme/web#1"));
    assert_eq!((row.owner.as_str(), row.repo.as_str(), row.kind, row.number), ("acme", "web", MentionKind::Issue, Some(1)));
    assert_eq!((row.title.as_str(), row.account_label.as_str()), ("Thread 1", "A label"));
    assert_eq!(row.mentioner.as_deref(), Some("alice"));
    assert_eq!(row.excerpt.as_deref(), Some("Can @me <b>look</b>?"));
    assert_eq!(row.html_url, "https://github.com/acme/web/issues/1#issuecomment-11");
    assert_eq!((row.mentioned_at.as_str(), row.marker.as_str()), ("2026-12-19T11:00:00Z", "c11"));
    assert_eq!((row.mapped, row.project_id.as_deref(), row.repo_id.as_deref()), (true, Some("p"), Some("r")));
}

#[tokio::test]
async fn a_team_mention_alone_gives_no_row() {
    let (origin, fake) = serve().await;
    let db = db().await;
    add_account(&db, "A", Some("me"), "notifications").await;
    *fake.pages.lock().unwrap() = vec![vec![notification("900", "Issue", 1, "team_mention", "2026-12-19T12:00:00Z")]];
    set_thread(&fake, 1, one_comment(11, "alice", "@acme/me and @me/core please", "2026-12-19T11:00:00Z"));
    let r = round(&db, &FetchMemory::default(), &origin).await;
    assert!(r.rows.is_empty() && r.errors.is_empty());
    assert_eq!(*fake.issue_reads.lock().unwrap(), vec![1]);
}

#[tokio::test]
async fn an_account_without_the_scope_sends_no_request_and_is_warned() {
    let (origin, fake) = serve().await;
    let db = db().await;
    add_account(&db, "A", Some("me"), "notifications").await;
    add_account(&db, "B", Some("me2"), "public_repo, read:org").await;
    add_account(&db, "C", Some("me3"), "").await;
    *fake.pages.lock().unwrap() = vec![vec![notification("900", "Issue", 1, "mention", "2026-12-19T12:00:00Z")]];
    set_thread(&fake, 1, one_comment(11, "alice", "@me hi", "2026-12-19T11:00:00Z"));
    let r = round(&db, &FetchMemory::default(), &origin).await;
    assert_eq!(fake.notification_calls(), 1, "only A asks GitHub");
    assert_eq!(r.rows.len(), 1);
    let warned: Vec<(&str, Option<&str>)> = r.errors.iter().map(|e| (e.account_id.as_str(), e.code.as_deref())).collect();
    assert_eq!(warned, vec![("B", Some(SCOPE_CODE)), ("C", Some(SCOPE_CODE))]);
    assert_eq!(r.errors[0].account_label, "B label");
}

#[tokio::test]
async fn an_account_without_username_or_pat_is_skipped_quietly() {
    let (origin, fake) = serve().await;
    let db = db().await;
    add_account(&db, "never", None, "notifications").await;
    add_account(&db, "blank", Some(""), "notifications").await;
    add_account(&db, "nopat", Some("me"), "notifications").await;
    let r = round(&db, &FetchMemory::default(), &origin).await;
    assert!(r.rows.is_empty() && r.errors.is_empty());
    assert_eq!(fake.requests.load(Ordering::SeqCst), 0);
}

/// The PAT check reads the Keychain, which waits behind a macOS prompt: on the only worker it would
/// keep the round's deadline from firing (and the single-flight lock held).
#[tokio::test(flavor = "current_thread")]
async fn a_slow_pat_check_does_not_hold_the_round_past_its_deadline() {
    let db = db().await;
    add_account(&db, "A", Some("me"), "notifications").await;
    let access = Access {
        has_pat: |_: &str| {
            std::thread::sleep(std::time::Duration::from_millis(200));
            true
        },
        client_for: |_: &str| Err("unused".to_string()),
    };
    let memory = FetchMemory::default();
    let started = std::time::Instant::now();
    let round = tokio::time::timeout(std::time::Duration::from_millis(50), fetch_mentions(&db, &memory, now(), access)).await;
    let elapsed = started.elapsed();
    assert!(round.is_err(), "the deadline must fire");
    assert!(elapsed < std::time::Duration::from_millis(150), "the deadline fired late: {elapsed:?}");
}

#[tokio::test(flavor = "current_thread")]
async fn a_panicking_pat_check_fails_only_that_account() {
    let (origin, fake) = serve().await;
    let db = db().await;
    add_account(&db, "A", Some("me"), "notifications").await;
    add_account(&db, "B", Some("me2"), "notifications").await;
    *fake.pages.lock().unwrap() = vec![vec![notification("900", "Issue", 1, "mention", "2026-12-19T12:00:00Z")]];
    set_thread(&fake, 1, one_comment(11, "alice", "@me2 hi", "2026-12-19T11:00:00Z"));
    let access = Access {
        has_pat: |id: &str| if id == "A" { panic!("boom") } else { true },
        client_for: move |_: &str| Ok(client(&origin)),
    };
    let r = fetch_mentions(&db, &FetchMemory::default(), now(), access).await.unwrap();
    assert_eq!(r.errors.len(), 1, "{:?}", r.errors);
    assert_eq!((r.errors[0].account_id.as_str(), r.errors[0].code.as_deref()), ("A", None));
    assert_eq!(r.errors[0].message, "Reading the GitHub token did not finish");
    assert!(!r.errors[0].message.contains("boom"));
    let keys: Vec<&str> = r.rows.iter().map(|row| row.key.as_str()).collect();
    assert_eq!(keys, ["B|issue:acme/web#1"], "B still lists its mention");
}

#[tokio::test]
async fn only_the_150_newest_threads_are_read_and_unchanged_threads_are_not_read_again() {
    let (origin, fake) = serve().await;
    let db = db().await;
    add_account(&db, "A", Some("me"), "notifications").await;
    // 4 full pages, newest first: thread n updated n minutes before 11:00.
    let base = now() - Duration::hours(1);
    let pages = (0..4)
        .map(|p| {
            (1..=50)
                .map(|i| {
                    let n = p * 50 + i;
                    let at = (base - Duration::minutes(n as i64)).format("%Y-%m-%dT%H:%M:%SZ").to_string();
                    notification(&format!("{n}"), "Issue", n, "subscribed", &at)
                })
                .collect()
        })
        .collect();
    *fake.pages.lock().unwrap() = pages;
    let memory = FetchMemory::default();
    let r = round(&db, &memory, &origin).await;
    assert!(r.errors.is_empty());
    assert_eq!(fake.notification_calls(), 3);
    let mut read = fake.issue_reads.lock().unwrap().clone();
    read.sort_unstable();
    assert_eq!(read, (1..=150).collect::<Vec<u64>>());
    // Nothing changed: the notifications again (no validator here), no thread read.
    round(&db, &memory, &origin).await;
    assert_eq!(fake.notification_calls(), 6);
    assert_eq!(fake.issue_reads.lock().unwrap().len(), 150);
}

#[tokio::test]
async fn a_304_reuses_the_last_thread_list() {
    let (origin, fake) = serve().await;
    let db = db().await;
    add_account(&db, "A", Some("me"), "notifications").await;
    let lm = "Sun, 20 Dec 2026 11:00:00 GMT".to_string();
    *fake.last_modified.lock().unwrap() = Some(lm.clone());
    fake.honour_ims.store(true, Ordering::SeqCst);
    *fake.pages.lock().unwrap() = vec![vec![notification("900", "Issue", 1, "mention", "2026-12-19T12:00:00Z")]];
    set_thread(&fake, 1, one_comment(11, "alice", "@me hi", "2026-12-19T11:00:00Z"));
    let memory = FetchMemory::default();
    let first = round(&db, &memory, &origin).await;
    let second = round(&db, &memory, &origin).await;
    assert_eq!(*fake.ims.lock().unwrap(), vec![None, Some(lm)]);
    assert_eq!(first, second);
    assert_eq!(second.rows.len(), 1);
    assert_eq!(fake.issue_reads.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn x_poll_interval_skips_the_notifications_call_until_it_passes() {
    let (origin, fake) = serve().await;
    let db = db().await;
    add_account(&db, "A", Some("me"), "notifications").await;
    *fake.poll_interval.lock().unwrap() = Some("60".into());
    *fake.pages.lock().unwrap() = vec![vec![notification("900", "Issue", 1, "mention", "2026-12-19T12:00:00Z")]];
    set_thread(&fake, 1, one_comment(11, "alice", "@me hi", "2026-12-19T11:00:00Z"));
    let memory = FetchMemory::default();
    let none = Clients::new();
    assert_eq!(round_at(&db, &memory, now(), &origin, &none).await.rows.len(), 1);
    let early = round_at(&db, &memory, now() + Duration::seconds(30), &origin, &none).await;
    assert_eq!(fake.notification_calls(), 1);
    assert_eq!(early.rows.len(), 1);
    round_at(&db, &memory, now() + Duration::seconds(61), &origin, &none).await;
    assert_eq!(fake.notification_calls(), 2);
}

#[tokio::test]
async fn at_most_six_thread_reads_run_at_once() {
    let (origin, fake) = serve().await;
    let db = db().await;
    add_account(&db, "A", Some("me"), "notifications").await;
    fake.delay_ms.store(60, Ordering::SeqCst);
    *fake.pages.lock().unwrap() =
        vec![(1..=20).map(|n| notification(&format!("{n}"), "Issue", n, "comment", "2026-12-19T12:00:00Z")).collect()];
    round(&db, &FetchMemory::default(), &origin).await;
    assert_eq!(fake.issue_reads.lock().unwrap().len(), 20);
    assert_eq!(fake.max_in_flight.load(Ordering::SeqCst), THREADS_IN_FLIGHT);
}

#[tokio::test]
async fn a_discussion_mention_row_has_no_excerpt() {
    let (origin, fake) = serve().await;
    let db = db().await;
    add_account(&db, "A", Some("me"), "notifications").await;
    let mut no_url = notification("902", "Discussion", 0, "mention", "2026-12-19T09:00:00Z");
    no_url["subject"]["url"] = Value::Null;
    *fake.pages.lock().unwrap() = vec![vec![
        notification("900", "Discussion", 5, "mention", "2026-12-19T10:00:00Z"),
        notification("901", "Discussion", 6, "subscribed", "2026-12-19T10:00:00Z"),
        notification("903", "Discussion", 7, "mention", "2026-12-10T10:00:00Z"),
        no_url,
    ]];
    let r = round(&db, &FetchMemory::default(), &origin).await;
    assert_eq!(fake.requests.load(Ordering::SeqCst), 1, "a discussion is never read");
    let rows: Vec<(&str, &str)> = r.rows.iter().map(|r| (r.thread_key.as_str(), r.html_url.as_str())).collect();
    assert_eq!(
        rows,
        vec![
            ("discussion:acme/web#900", "https://github.com/acme/web/discussions/5"),
            ("discussion:acme/web#902", "https://github.com/acme/web/discussions"),
        ]
    );
    let row = &r.rows[0];
    assert_eq!((row.kind, row.mentioner.as_ref(), row.excerpt.as_ref()), (MentionKind::Discussion, None, None));
    assert_eq!(row.mentioned_at, "2026-12-19T10:00:00Z");
    // The notification thread, not its `updated_at`: a later comment keeps an opened row opened.
    assert_eq!(row.marker, "n900");
}

#[tokio::test]
async fn two_accounts_mentioned_on_one_issue_give_two_rows() {
    let (origin, fake) = serve().await;
    let db = db().await;
    add_account(&db, "A", Some("me"), "notifications").await;
    add_account(&db, "B", Some("me2"), "notifications").await;
    *fake.pages.lock().unwrap() = vec![vec![notification("900", "Issue", 1, "mention", "2026-12-19T12:00:00Z")]];
    set_thread(&fake, 1, one_comment(11, "alice", "@me and @me2: thoughts?", "2026-12-19T11:00:00Z"));
    let r = round(&db, &FetchMemory::default(), &origin).await;
    let keys: Vec<&str> = r.rows.iter().map(|r| r.key.as_str()).collect();
    assert_eq!(keys.len(), 2);
    assert!(keys.contains(&"A|issue:acme/web#1") && keys.contains(&"B|issue:acme/web#1"), "{keys:?}");
}

#[tokio::test]
async fn each_source_lists_the_row_and_links_to_the_comment() {
    let (origin, fake) = serve().await;
    let db = db().await;
    add_account(&db, "A", Some("me"), "notifications").await;
    *fake.pages.lock().unwrap() = vec![vec![
        notification("1", "Issue", 1, "mention", "2026-12-19T12:00:00Z"),
        notification("2", "PullRequest", 2, "review_requested", "2026-12-19T12:00:00Z"),
        notification("3", "PullRequest", 3, "author", "2026-12-19T12:00:00Z"),
        notification("4", "Issue", 4, "mention", "2026-12-19T12:00:00Z"),
    ]];
    set_thread(&fake, 1, one_comment(11, "alice", "@me comment", "2026-12-19T11:00:00Z"));
    let mut diff = comment(22, "bob", "@me on this line", "2026-12-19T10:00:00Z");
    diff["html_url"] = json!("https://github.com/acme/web/pull/2#discussion_r22");
    set_thread(&fake, 2, Content { review_comments: vec![diff], ..Content::default() });
    set_thread(&fake, 3, Content { reviews: vec![review(33, "carol", "@me see review", "2026-12-19T09:00:00Z")], ..Content::default() });
    set_thread(&fake, 4, Content { description: Some(issue(4, "dave", "@me in the body", "2026-12-19T08:00:00Z")), ..Content::default() });
    let r = round(&db, &FetchMemory::default(), &origin).await;
    let rows: Vec<(&str, &str, &str)> = r.rows.iter().map(|r| (r.thread_key.as_str(), r.html_url.as_str(), r.marker.as_str())).collect();
    assert_eq!(
        rows,
        vec![
            ("issue:acme/web#1", "https://github.com/acme/web/issues/1#issuecomment-11", "c11"),
            ("pr:acme/web#2", "https://github.com/acme/web/pull/2#discussion_r22", "r22"),
            ("pr:acme/web#3", "https://github.com/acme/web/pull/3#pullrequestreview-33", "v33"),
            ("issue:acme/web#4", "https://github.com/acme/web/issues/4", "d"),
        ]
    );
}

#[tokio::test]
async fn the_last_page_of_a_long_comment_or_review_list_is_read() {
    let (origin, fake) = serve().await;
    let db = db().await;
    add_account(&db, "A", Some("me"), "notifications").await;
    *fake.pages.lock().unwrap() = vec![vec![
        notification("1", "Issue", 1, "mention", "2026-12-19T12:00:00Z"),
        notification("2", "PullRequest", 2, "mention", "2026-12-19T12:00:00Z"),
    ]];
    set_thread(&fake, 1, Content {
        comments: vec![comment(11, "alice", "@me old", "2026-12-19T08:00:00Z")],
        comments_last: vec![comment(12, "bob", "@me newest", "2026-12-19T11:00:00Z")],
        ..Content::default()
    });
    set_thread(&fake, 2, Content {
        reviews: vec![review(21, "carol", "@me first", "2026-12-19T08:00:00Z")],
        reviews_last: vec![review(22, "dave", "@me latest", "2026-12-19T11:30:00Z")],
        ..Content::default()
    });
    let r = round(&db, &FetchMemory::default(), &origin).await;
    let rows: Vec<(&str, &str)> = r.rows.iter().map(|r| (r.thread_key.as_str(), r.marker.as_str())).collect();
    assert_eq!(rows, vec![("pr:acme/web#2", "v22"), ("issue:acme/web#1", "c12")]);
}

#[tokio::test]
async fn a_bare_403_that_names_a_rate_limit_is_not_a_scope_warning() {
    let db = db().await;
    let (origin, fake) = serve().await;
    *fake.refuse.lock().unwrap() = Some((403, vec![]));
    *fake.refuse_message.lock().unwrap() =
        Some("You have exceeded a secondary rate limit. Please wait a few minutes before you try again.");
    add_account(&db, "A", Some("me"), "notifications").await;
    let r = round(&db, &FetchMemory::default(), &origin).await;
    assert_eq!(r.errors.len(), 1);
    assert_eq!(r.errors[0].code, None, "{}", r.errors[0].message);
    assert!(r.errors[0].message.contains("rate-limited"), "{}", r.errors[0].message);
}

#[tokio::test]
async fn scopes_are_read_again_every_round() {
    let (origin, fake) = serve().await;
    let db = db().await;
    add_account(&db, "B", Some("me"), "public_repo").await;
    let memory = FetchMemory::default();
    assert_eq!(round(&db, &memory, &origin).await.errors.len(), 1);
    exec(&db, "UPDATE github_accounts SET scopes = 'notifications' WHERE id = 'B'").await;
    assert!(round(&db, &memory, &origin).await.errors.is_empty());
    assert_eq!(fake.notification_calls(), 1);
}

#[tokio::test]
async fn a_403_or_404_warns_about_the_scope_and_others_fail_generically() {
    let db = db().await;
    let cases: [(&str, u16, Vec<(&'static str, &'static str)>, bool); 6] = [
        ("A", 403, vec![], true),
        ("B", 404, vec![], true),
        ("C", 403, vec![("x-ratelimit-remaining", "0")], false),
        ("D", 401, vec![], false),
        ("E", 500, vec![], false),
        ("F", 429, vec![("retry-after", "30")], false),
    ];
    let mut origins = Clients::new();
    for (id, status, headers, _) in &cases {
        let (origin, fake) = serve().await;
        *fake.refuse.lock().unwrap() = Some((*status, headers.clone()));
        origins.insert(id.to_string(), origin);
        add_account(&db, id, Some(format!("me{id}").as_str()), "notifications").await;
    }
    let (ok_origin, ok) = serve().await;
    add_account(&db, "G", Some("meG"), "notifications").await;
    *ok.pages.lock().unwrap() = vec![vec![notification("900", "Issue", 1, "mention", "2026-12-19T12:00:00Z")]];
    set_thread(&ok, 1, one_comment(11, "alice", "@meG hi", "2026-12-19T11:00:00Z"));
    let r = round_at(&db, &FetchMemory::default(), now(), &ok_origin, &origins).await;
    assert_eq!(r.rows.len(), 1);
    assert_eq!(r.errors.len(), 6);
    for ((id, _, _, scope), e) in cases.iter().zip(&r.errors) {
        assert_eq!(e.account_id, *id);
        assert_eq!(e.code.as_deref(), scope.then_some(SCOPE_CODE), "{id}");
        assert!(!e.message.is_empty() && !e.message.contains("ghp_test"), "{id}: {}", e.message);
    }
}

#[tokio::test]
async fn a_failed_thread_read_keeps_the_account_and_its_last_rows() {
    let (origin, fake) = serve().await;
    let db = db().await;
    add_account(&db, "A", Some("me"), "notifications").await;
    *fake.pages.lock().unwrap() = vec![vec![
        notification("1", "Issue", 1, "mention", "2026-12-19T12:00:00Z"),
        notification("2", "Issue", 2, "mention", "2026-12-19T12:00:00Z"),
    ]];
    set_thread(&fake, 1, one_comment(11, "alice", "@me one", "2026-12-19T11:00:00Z"));
    set_thread(&fake, 2, one_comment(12, "alice", "@me two", "2026-12-19T11:00:00Z"));
    let memory = FetchMemory::default();
    assert_eq!(round(&db, &memory, &origin).await.rows.len(), 2);
    // Thread 2 changed but its read now fails: the account stays, and so does its last row.
    fake.pages.lock().unwrap()[0][1]["updated_at"] = json!("2026-12-19T13:00:00Z");
    fake.threads.lock().unwrap().get_mut(&2).unwrap().fail = true;
    let r = round(&db, &memory, &origin).await;
    assert!(r.errors.is_empty());
    assert_eq!(r.rows.len(), 2);
    assert_eq!(fake.issue_reads.lock().unwrap().iter().filter(|n| **n == 2).count(), 2);
}
