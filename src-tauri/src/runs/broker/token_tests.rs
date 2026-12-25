use super::*;
use sqlx::sqlite::SqlitePoolOptions;

async fn mem_db() -> Db {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("mem db");
    sqlx::query("CREATE TABLE projects (id TEXT PRIMARY KEY, github_account_id TEXT, github_reviewer_account_id TEXT, gitlab_account_id TEXT)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("CREATE TABLE runs (id TEXT PRIMARY KEY, project_id TEXT, type TEXT, github_account_id TEXT, conductor_run_id TEXT)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("CREATE TABLE github_accounts (id TEXT PRIMARY KEY, label TEXT, username TEXT, email TEXT)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("CREATE TABLE gitlab_accounts (id TEXT PRIMARY KEY, label TEXT, host TEXT, username TEXT, email TEXT)")
        .execute(&pool)
        .await
        .unwrap();
    for t in ["project_github_accounts", "project_gitlab_accounts"] {
        sqlx::query(&format!("CREATE TABLE {t} (project_id TEXT, account_id TEXT, created_at TEXT)"))
            .execute(&pool)
            .await
            .unwrap();
    }
    pool
}

#[tokio::test]
async fn resolver_fail_closed_when_no_account_linked() {
    let db = mem_db().await;
    sqlx::query("INSERT INTO projects (id) VALUES ('p1')")
        .execute(&db)
        .await
        .unwrap();
    let r = resolve_token_for_project(&db, "p1", "gh", None, AccountSelect::default())
        .await
        .unwrap();
    assert!(r.is_none(), "expected None when no github account linked");

    let r = resolve_token_for_project(&db, "p1", "glab", None, AccountSelect::default())
        .await
        .unwrap();
    assert!(r.is_none(), "expected None when no gitlab account linked");
}

#[tokio::test]
async fn resolver_fail_closed_for_unknown_project() {
    let db = mem_db().await;
    let r = resolve_token_for_project(&db, "missing", "gh", None, AccountSelect::default())
        .await
        .unwrap();
    assert!(r.is_none());
}

#[tokio::test]
async fn resolver_git_no_host_is_none() {
    let db = mem_db().await;
    sqlx::query("INSERT INTO projects (id) VALUES ('p1')")
        .execute(&db)
        .await
        .unwrap();
    let r = resolve_token_for_project(&db, "p1", "git", None, AccountSelect::default())
        .await
        .unwrap();
    assert!(r.is_none());
}

#[tokio::test]
async fn resolver_unknown_tool_is_none() {
    let db = mem_db().await;
    let r = resolve_token_for_project(&db, "p1", "svn", None, AccountSelect::default())
        .await
        .unwrap();
    assert!(r.is_none());
}

// ---- strict host matching (no `contains()`) ----

#[test]
fn host_matches_exact_and_dotted_subdomain() {
    assert!(host_matches("github.com", "github.com"));
    assert!(host_matches("GitHub.com", "github.com")); // case-insensitive
    assert!(host_matches("api.github.com", "api.github.com"));
    // valid dotted-boundary subdomain of the account host
    assert!(host_matches(
        "code.gitlab.example.com",
        "gitlab.example.com"
    ));
    assert!(host_matches(
        "gitlab.example.com:8443",
        "gitlab.example.com"
    )); // port stripped
    assert!(host_matches(
        "https://gitlab.example.com/path",
        "gitlab.example.com"
    ));
}

#[test]
fn host_matches_rejects_spoofed_hosts() {
    // The exact spoof vectors called out in the defect.
    assert!(!host_matches("github.attacker.io", "github.com"));
    assert!(!host_matches("gitlab.com.evil.io", "gitlab.com"));
    assert!(!host_matches("notgithub.com", "github.com"));
    // substring / prefix tricks that the old `contains()` accepted
    assert!(!host_matches("evilgithub.com", "github.com"));
    assert!(!host_matches("github.com.evil.io", "github.com"));
    assert!(!host_matches("xgitlab.example.com", "gitlab.example.com"));
}

async fn insert_gitlab_project(db: &Db, project_id: &str, host: &str) {
    sqlx::query("INSERT INTO gitlab_accounts (id, label, host) VALUES ('gl1', 'work', ?)")
        .bind(host)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO projects (id, gitlab_account_id) VALUES (?, 'gl1')")
        .bind(project_id)
        .execute(db)
        .await
        .unwrap();
}

#[tokio::test]
async fn git_github_spoofed_hosts_are_none() {
    let db = mem_db().await;
    // Link a github account so resolve_github would succeed IF the host matched.
    sqlx::query("INSERT INTO github_accounts (id, label) VALUES ('gh1', 'work')")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO projects (id, github_account_id) VALUES ('p1', 'gh1')")
        .execute(&db)
        .await
        .unwrap();

    for spoof in [
        "github.attacker.io",
        "notgithub.com",
        "evilgithub.com",
        "github.com.evil.io",
    ] {
        let r = resolve_token_for_project(&db, "p1", "git", Some(spoof), AccountSelect::default())
            .await
            .unwrap();
        assert!(
            r.is_none(),
            "spoofed github host {spoof} must NOT get a token"
        );
    }
}

#[tokio::test]
async fn git_gitlab_spoofed_hosts_are_none() {
    let db = mem_db().await;
    insert_gitlab_project(&db, "p1", "gitlab.com").await;

    for spoof in [
        "gitlab.com.evil.io",
        "xgitlab.com",
        "gitlab.com.attacker.net",
    ] {
        let r = resolve_token_for_project(&db, "p1", "git", Some(spoof), AccountSelect::default())
            .await
            .unwrap();
        assert!(
            r.is_none(),
            "spoofed gitlab host {spoof} must NOT get a token"
        );
    }
}

#[tokio::test]
async fn git_valid_gitlab_host_matches() {
    let db = mem_db().await;
    insert_gitlab_project(&db, "p1", "gitlab.example.com").await;

    // The exact host and a valid dotted subdomain both reach the account's
    // PAT lookup. The test env holds no PAT, so the answer is "token
    // unavailable" — not the `Ok(None)` an unknown host gets.
    for good in ["gitlab.example.com", "runner.gitlab.example.com"] {
        let e = resolve_token_for_project(&db, "p1", "git", Some(good), AccountSelect::default())
            .await
            .err()
            .unwrap_or_else(|| panic!("valid host {good} must reach the PAT lookup"));
        assert!(e.starts_with(GIT_TOKEN_UNAVAILABLE), "{good}: {e}");
    }
}

// ---- commit identity resolution ----

#[tokio::test]
async fn commit_identity_none_when_no_account() {
    let db = mem_db().await;
    sqlx::query("INSERT INTO projects (id) VALUES ('p1')")
        .execute(&db)
        .await
        .unwrap();
    let id = resolve_commit_identity(&db, "p1").await;
    assert!(id.name.is_none() && id.email.is_none());
    // unknown project too
    let id = resolve_commit_identity(&db, "missing").await;
    assert!(id.name.is_none() && id.email.is_none());
}

#[tokio::test]
async fn commit_identity_prefers_github_when_both_linked() {
    let db = mem_db().await;
    sqlx::query("INSERT INTO github_accounts (id, label, username, email) VALUES ('gh1','work','ghuser','gh@ex.com')")
        .execute(&db).await.unwrap();
    sqlx::query("INSERT INTO gitlab_accounts (id, label, host, username, email) VALUES ('gl1','work','gitlab.com','gluser','gl@ex.com')")
        .execute(&db).await.unwrap();
    sqlx::query("INSERT INTO projects (id, github_account_id, gitlab_account_id) VALUES ('p1','gh1','gl1')")
        .execute(&db).await.unwrap();
    let id = resolve_commit_identity(&db, "p1").await;
    assert_eq!(id.name.as_deref(), Some("ghuser"));
    assert_eq!(id.email.as_deref(), Some("gh@ex.com"));
}

#[tokio::test]
async fn commit_identity_uses_gitlab_when_only_gitlab() {
    let db = mem_db().await;
    sqlx::query("INSERT INTO gitlab_accounts (id, label, host, username, email) VALUES ('gl1','work','gitlab.com','gluser','gl@ex.com')")
        .execute(&db).await.unwrap();
    sqlx::query("INSERT INTO projects (id, gitlab_account_id) VALUES ('p1','gl1')")
        .execute(&db)
        .await
        .unwrap();
    let id = resolve_commit_identity(&db, "p1").await;
    assert_eq!(id.name.as_deref(), Some("gluser"));
    assert_eq!(id.email.as_deref(), Some("gl@ex.com"));
}

#[tokio::test]
async fn commit_identity_null_email_is_none() {
    let db = mem_db().await;
    // github account with username but NULL email → email None, name Some.
    sqlx::query(
        "INSERT INTO github_accounts (id, label, username) VALUES ('gh1','work','ghuser')",
    )
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO projects (id, github_account_id) VALUES ('p1','gh1')")
        .execute(&db)
        .await
        .unwrap();
    let id = resolve_commit_identity(&db, "p1").await;
    assert_eq!(id.name.as_deref(), Some("ghuser"));
    assert!(id.email.is_none(), "NULL email must not be fabricated");
}

#[tokio::test]
async fn commit_identity_null_username_is_none() {
    let db = mem_db().await;
    // github account with email but NULL username → name None.
    sqlx::query(
        "INSERT INTO github_accounts (id, label, email) VALUES ('gh1','work','gh@ex.com')",
    )
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO projects (id, github_account_id) VALUES ('p1','gh1')")
        .execute(&db)
        .await
        .unwrap();
    let id = resolve_commit_identity(&db, "p1").await;
    assert!(id.name.is_none(), "NULL username must not be fabricated");
    assert_eq!(id.email.as_deref(), Some("gh@ex.com"));
}

#[tokio::test]
async fn resolved_token_carries_username() {
    // resolve_github fills username from the account row (PAT missing in this
    // env → we can't assert token, so assert via a direct row read helper).
    let db = mem_db().await;
    sqlx::query(
        "INSERT INTO github_accounts (id, label, username) VALUES ('gh1','work','ghuser')",
    )
    .execute(&db)
    .await
    .unwrap();
    let (label, username) = fetch_github_meta(&db, "gh1").await;
    assert_eq!(label.as_deref(), Some("work"));
    assert_eq!(username.as_deref(), Some("ghuser"));
}

// ---- provider seam + TTL cache + scaffolds ----

use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};

/// Deterministic clock for cache tests.
struct MockClock {
    t: AtomicI64,
}
impl MockClock {
    fn new(t: i64) -> Self {
        Self {
            t: AtomicI64::new(t),
        }
    }
    fn advance(&self, secs: i64) {
        self.t.fetch_add(secs, Ordering::SeqCst);
    }
}
impl Clock for MockClock {
    fn now_unix(&self) -> i64 {
        self.t.load(Ordering::SeqCst)
    }
}

/// Provider that counts fetch calls and returns a scripted result.
struct MockProvider {
    calls: AtomicUsize,
    // "some_expiring" | "some_pat" | "none" | "err"
    mode: &'static str,
    expires_at: Option<i64>,
}
impl MockProvider {
    fn new(mode: &'static str, expires_at: Option<i64>) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            mode,
            expires_at,
        }
    }
    fn call_count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}
impl TokenProvider for MockProvider {
    fn fetch(&self, _scope: &TokenScope) -> Result<Option<ProviderToken>, TokenError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        match self.mode {
            "some_expiring" | "some_pat" => Ok(Some(ProviderToken {
                token: "tok".to_string(),
                expires_at: self.expires_at,
                username: None,
            })),
            "none" => Ok(None),
            "err" => Err(TokenError::Fetch("boom".to_string())),
            _ => unreachable!("unknown mock mode"),
        }
    }
}

fn scope() -> TokenScope {
    TokenScope {
        provider_kind: "github".to_string(),
        account_id: "acc1".to_string(),
        host: "github.com".to_string(),
    }
}

#[test]
fn cache_hit_when_fresh() {
    let inner = MockProvider::new("some_expiring", Some(1_000 + 3600));
    let clock = MockClock::new(1_000);
    let cache = CachingTokenProvider::new(inner, clock, 60);
    let s = scope();
    let r1 = cache.fetch(&s).unwrap().unwrap();
    assert_eq!(r1.token, "tok");
    let _r2 = cache.fetch(&s).unwrap().unwrap();
    assert_eq!(cache.inner.call_count(), 1, "second call must hit cache");
}

#[test]
fn refetch_when_expired() {
    let inner = MockProvider::new("some_expiring", Some(1_000 + 100));
    let clock = MockClock::new(1_000);
    let cache = CachingTokenProvider::new(inner, clock, 60);
    let s = scope();
    let _ = cache.fetch(&s).unwrap();
    cache.clock.advance(200); // now 1_200 > exp 1_100
    let _ = cache.fetch(&s).unwrap();
    assert_eq!(cache.inner.call_count(), 2, "expired token must refetch");
}

#[test]
fn refetch_within_skew() {
    // exp = now+30, skew = 60 → considered stale immediately.
    let inner = MockProvider::new("some_expiring", Some(1_000 + 30));
    let clock = MockClock::new(1_000);
    let cache = CachingTokenProvider::new(inner, clock, 60);
    let s = scope();
    let _ = cache.fetch(&s).unwrap();
    let _ = cache.fetch(&s).unwrap(); // same now, but within skew → refetch
    assert_eq!(
        cache.inner.call_count(),
        2,
        "within-skew token refreshes early"
    );
}

#[test]
fn pat_none_not_cached() {
    let inner = MockProvider::new("some_pat", None); // PAT: no expiry
    let clock = MockClock::new(1_000);
    let cache = CachingTokenProvider::new(inner, clock, 60);
    let s = scope();
    for _ in 0..3 {
        let r = cache.fetch(&s).unwrap().unwrap();
        assert!(r.expires_at.is_none());
    }
    assert_eq!(cache.inner.call_count(), 3, "PAT must bypass cache");
}

#[test]
fn error_not_cached() {
    let inner = MockProvider::new("err", None);
    let clock = MockClock::new(1_000);
    let cache = CachingTokenProvider::new(inner, clock, 60);
    let s = scope();
    assert!(cache.fetch(&s).is_err());
    assert!(cache.fetch(&s).is_err());
    assert_eq!(cache.inner.call_count(), 2, "errors must not be cached");
}

#[test]
fn none_not_cached() {
    let inner = MockProvider::new("none", None);
    let clock = MockClock::new(1_000);
    let cache = CachingTokenProvider::new(inner, clock, 60);
    let s = scope();
    assert!(cache.fetch(&s).unwrap().is_none());
    assert!(cache.fetch(&s).unwrap().is_none());
    assert_eq!(cache.inner.call_count(), 2, "None must not be cached");
}

// ---- PatTokenProvider behavior + expires_at ----

#[test]
fn pat_provider_unknown_kind_is_none() {
    let s = TokenScope {
        provider_kind: "svn".to_string(),
        account_id: "x".to_string(),
        host: "h".to_string(),
    };
    // Unknown kind short-circuits to Ok(None) before any Keychain access.
    assert!(PatTokenProvider.fetch(&s).unwrap().is_none());
}

#[test]
fn pat_provider_missing_secret_is_a_fetch_error() {
    // No PAT for these ids in the test env → a fixed-kind Fetch error, which
    // the resolver turns into a deny.
    for kind in ["github", "gitlab"] {
        let s = TokenScope {
            provider_kind: kind.to_string(),
            account_id: "gd5-nonexistent-account".to_string(),
            host: "github.com".to_string(),
        };
        let r = PatTokenProvider.fetch(&s);
        assert!(matches!(r, Err(TokenError::Fetch(_))), "{kind}: missing PAT must be a fetch error");
    }
}

/// Mock injection: the internal `_with` variant routes through the
/// injected provider while preserving DB dispatch + fail-closed.
#[tokio::test]
async fn resolve_with_injected_provider_used_for_github() {
    let db = mem_db().await;
    sqlx::query(
        "INSERT INTO github_accounts (id, label, username) VALUES ('gh1','work','ghuser')",
    )
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO projects (id, github_account_id) VALUES ('p1','gh1')")
        .execute(&db)
        .await
        .unwrap();
    // Injected provider yields an expiring token → proves the seam is used
    // and expires_at flows into ResolvedToken (PAT path would be None).
    let mock = MockProvider::new("some_expiring", Some(9_999));
    let r = resolve_token_for_project_with(&mock, &db, "p1", "gh", None, AccountSelect::default())
        .await
        .unwrap()
        .expect("token resolved via injected provider");
    assert_eq!(r.token, "tok");
    assert_eq!(r.expires_at, Some(9_999));
    // Username still comes from the DB row, not the provider.
    assert_eq!(r.username.as_deref(), Some("ghuser"));
}

#[tokio::test]
async fn resolve_with_injected_provider_error_is_reported() {
    let db = mem_db().await;
    sqlx::query("INSERT INTO github_accounts (id, label) VALUES ('gh1','work')")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO projects (id, github_account_id) VALUES ('p1','gh1')")
        .execute(&db)
        .await
        .unwrap();
    let mock = MockProvider::new("err", None);
    // No linked account: the provider is never asked → Ok(None).
    let r = resolve_token_for_project_with(&mock, &db, "gh", "gh", None, AccountSelect::default()).await;
    assert!(matches!(r, Ok(None)), "unlinked project must fail closed");
    // Linked, but the provider fails → a marked Err (still a deny).
    let e = resolve_token_for_project_with(&mock, &db, "p1", "gh", None, AccountSelect::default())
        .await
        .err()
        .expect("provider error must be reported");
    assert!(e.starts_with(GIT_TOKEN_UNAVAILABLE), "{e}");
}

// ---- App-token provider scaffolds ----

#[test]
fn app_scaffolds_return_unsupported() {
    let s = scope();
    assert!(matches!(
        GithubAppTokenProvider {}.fetch(&s),
        Err(TokenError::Unsupported)
    ));
    assert!(matches!(
        GitlabProjectTokenProvider {}.fetch(&s),
        Err(TokenError::Unsupported)
    ));
}

// ---- AWS profile/SSO credential minting (pure helpers) ----

#[test]
fn parse_export_credentials_reads_v1_process_json() {
    let json = br#"{"Version":1,"AccessKeyId":"ASIAEXAMPLE","SecretAccessKey":"secret","SessionToken":"tok","Expiration":"2099-01-01T00:00:00Z"}"#;
    let sec = parse_export_credentials(json).unwrap();
    assert_eq!(sec.access_key_id, "ASIAEXAMPLE");
    assert_eq!(sec.secret_access_key, "secret");
    assert_eq!(sec.session_token.as_deref(), Some("tok"));
    // 2099-01-01T00:00:00Z
    assert_eq!(sec.expires_at, 4070908800);
}

#[test]
fn parse_export_credentials_without_expiration_is_short_lived() {
    let json = br#"{"Version":1,"AccessKeyId":"AKIAEXAMPLE","SecretAccessKey":"secret"}"#;
    let before = chrono::Utc::now().timestamp();
    let sec = parse_export_credentials(json).unwrap();
    assert!(sec.session_token.is_none());
    // No Expiration → a near-future expiry so it ages out quickly.
    assert!(sec.expires_at >= before);
    assert!(sec.expires_at <= chrono::Utc::now().timestamp() + AWS_CREDS_SKEW_SECS * 2 + 5);
}

#[test]
fn parse_export_credentials_rejects_garbage() {
    assert!(parse_export_credentials(b"not json").is_err());
}

#[test]
fn stderr_detects_sso_login_required() {
    assert!(stderr_is_sso_login_required(
        "aws: [ERROR]: Error loading SSO Token: Token for SSO_ICT does not exist"
    ));
    assert!(stderr_is_sso_login_required(
        "The SSO session associated with this profile has expired"
    ));
    assert!(stderr_is_sso_login_required(
        "Token has expired and refresh failed"
    ));
    // A generic non-SSO failure must NOT be classified as login-required.
    assert!(!stderr_is_sso_login_required(
        "The config profile (foo) could not be found"
    ));
}

#[test]
fn aws_creds_cache_serves_fresh_and_ages_out() {
    let profile = "unit-test-cache-profile-abc";
    let now = chrono::Utc::now().timestamp();
    put_cached_aws_secret(
        profile,
        &CachedAwsSecret {
            access_key_id: "ak".into(),
            secret_access_key: "sk".into(),
            session_token: None,
            expires_at: now + 3600,
        },
    );
    // Fresh (well beyond skew) → served.
    assert!(get_cached_aws_secret(profile, now).is_some());
    // Within the skew window of expiry → treated as stale (re-mint).
    assert!(get_cached_aws_secret(profile, now + 3600 - AWS_CREDS_SKEW_SECS + 1).is_none());
}

// ---- several enabled accounts / per-run GitHub account ----

async fn seed_multi_project(db: &Db) {
    for (id, label, user) in [
        ("gh1", "main", "author"),
        ("gh2", "work", "worker"),
        ("gh3", "inbox", "asked"),
    ] {
        sqlx::query("INSERT INTO github_accounts (id, label, username, email) VALUES (?, ?, ?, ?)")
            .bind(id)
            .bind(label)
            .bind(user)
            .bind(format!("{user}@x.io"))
            .execute(db)
            .await
            .unwrap();
    }
    sqlx::query("INSERT INTO projects (id, github_account_id) VALUES ('p1', 'gh1'), ('p2', 'gh1')")
        .execute(db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO project_github_accounts (project_id, account_id) VALUES ('p1', 'gh1'), ('p1', 'gh2')")
        .execute(db)
        .await
        .unwrap();
    for (id, project, pinned) in [
        ("run-task", "p1", None),
        ("run-inbox", "p1", Some("gh3")),
        ("run-other", "p2", Some("gh3")),
    ] {
        sqlx::query("INSERT INTO runs (id, project_id, type, github_account_id) VALUES (?, ?, 'task', ?)")
            .bind(id)
            .bind(project)
            .bind(pinned)
            .execute(db)
            .await
            .unwrap();
    }
}

fn ids(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn find_account_matches_id_label_then_username() {
    let acct = |id: &str, label: &str, user: &str| GitAccount {
        provider: "github",
        id: id.into(),
        label: label.into(),
        username: Some(user.into()),
        email: None,
        host: "github.com".into(),
    };
    let accounts = vec![acct("a", "Work", "alice"), acct("b", "alice", "bob")];
    assert_eq!(find_account(&accounts, "b").unwrap().id, "b");
    // A label wins over another account's username.
    assert_eq!(find_account(&accounts, "ALICE").unwrap().id, "b");
    assert_eq!(find_account(&accounts, "@bob").unwrap().id, "b");
    assert_eq!(find_account(&accounts, " work ").unwrap().id, "a");
    assert!(find_account(&accounts, "nobody").is_none());
    assert!(find_account(&accounts, "@").is_none());
}

#[tokio::test]
async fn github_run_accounts_lists_enabled_and_default() {
    let db = mem_db().await;
    seed_multi_project(&db).await;
    let a = resolve_github_run_accounts(&db, "p1", Some("run-task")).await.unwrap();
    // Ordered by label: main, work.
    assert_eq!(a, GithubRunAccounts { default: Some("gh1".into()), pinned: false, enabled: ids(&["gh1", "gh2"]) });
    let a = resolve_github_run_accounts(&db, "p1", None).await.unwrap();
    assert_eq!(a.default.as_deref(), Some("gh1"));
}

#[tokio::test]
async fn github_run_accounts_pinned_run_adds_its_account() {
    let db = mem_db().await;
    seed_multi_project(&db).await;
    let a = resolve_github_run_accounts(&db, "p1", Some("run-inbox")).await.unwrap();
    assert_eq!(a, GithubRunAccounts { default: Some("gh3".into()), pinned: true, enabled: ids(&["gh3", "gh1", "gh2"]) });
    // run-other is pinned to gh3 but belongs to p2: p1 must not borrow it.
    let a = resolve_github_run_accounts(&db, "p1", Some("run-other")).await.unwrap();
    assert_eq!(a, GithubRunAccounts { default: Some("gh1".into()), pinned: false, enabled: ids(&["gh1", "gh2"]) });
}

#[tokio::test]
async fn github_run_accounts_worker_inherits_conductor_pin() {
    let db = mem_db().await;
    seed_multi_project(&db).await;
    for (id, parent) in [("w-inbox", "run-inbox"), ("w-task", "run-task"), ("w-other", "run-other")] {
        sqlx::query("INSERT INTO runs (id, project_id, type, conductor_run_id) VALUES (?, 'p1', 'task', ?)")
            .bind(id)
            .bind(parent)
            .execute(&db)
            .await
            .unwrap();
    }
    let default = |id: &'static str| {
        let db = db.clone();
        async move { resolve_github_run_accounts(&db, "p1", Some(id)).await.unwrap().default }
    };
    assert_eq!(default("w-inbox").await.as_deref(), Some("gh3"));
    assert_eq!(default("w-task").await.as_deref(), Some("gh1"));
    // A conductor from another project never lends its pin.
    assert_eq!(default("w-other").await.as_deref(), Some("gh1"));
}

#[tokio::test]
async fn selector_picks_enabled_account_or_denies() {
    let db = mem_db().await;
    seed_multi_project(&db).await;
    let mock = MockProvider::new("some_pat", None);
    let sel = |account: Option<&'static str>| AccountSelect { run_id: Some("run-task"), account, url_username: None };
    let user = |r: Option<ResolvedToken>| r.and_then(|t| t.username);
    let r = resolve_token_for_project_with(&mock, &db, "p1", "gh", None, sel(None)).await.unwrap();
    assert_eq!(user(r).as_deref(), Some("author"));
    let r = resolve_token_for_project_with(&mock, &db, "p1", "gh", None, sel(Some("work"))).await.unwrap();
    assert_eq!(user(r).as_deref(), Some("worker"));
    let r = resolve_token_for_project_with(&mock, &db, "p1", "git", Some("github.com"), sel(Some("@worker")))
        .await
        .unwrap();
    assert_eq!(user(r).as_deref(), Some("worker"));
    // gh3 exists but is not enabled for p1 → deny, naming the enabled ones.
    let e = resolve_token_for_project_with(&mock, &db, "p1", "gh", None, sel(Some("inbox")))
        .await
        .err()
        .expect("unknown account must be denied");
    assert!(e.starts_with(UNKNOWN_GIT_ACCOUNT), "{e}");
    assert!(e.contains("\"main\" (@author), \"work\" (@worker)"), "{e}");
    // A pinned run may also use its pinned account.
    let pinned = AccountSelect { run_id: Some("run-inbox"), account: Some("inbox"), url_username: None };
    let r = resolve_token_for_project_with(&mock, &db, "p1", "gh", None, pinned).await.unwrap();
    assert_eq!(user(r).as_deref(), Some("asked"));
}

#[tokio::test]
async fn pinned_run_pins_gh_but_git_keeps_project_default() {
    let db = mem_db().await;
    seed_multi_project(&db).await;
    let mock = MockProvider::new("some_pat", None);
    let sel = AccountSelect { run_id: Some("run-inbox"), account: None, url_username: None };
    let user = |r: Option<ResolvedToken>| r.and_then(|t| t.username);
    let r = resolve_token_for_project_with(&mock, &db, "p1", "gh", None, sel).await.unwrap();
    assert_eq!(user(r).as_deref(), Some("asked"));
    let r = resolve_token_for_project_with(&mock, &db, "p1", "git", Some("github.com"), sel).await.unwrap();
    assert_eq!(user(r).as_deref(), Some("author"));
    // git cannot pick the pinned account when it is not enabled for the project.
    let sel = AccountSelect { account: Some("inbox"), ..sel };
    assert!(resolve_token_for_project_with(&mock, &db, "p1", "git", Some("github.com"), sel).await.is_err());
}

#[tokio::test]
async fn git_url_username_selects_account_when_enabled() {
    let db = mem_db().await;
    seed_multi_project(&db).await;
    let mock = MockProvider::new("some_pat", None);
    let sel = |u: &'static str| AccountSelect { run_id: None, account: None, url_username: Some(u) };
    let user = |r: Option<ResolvedToken>| r.and_then(|t| t.username);
    let r = resolve_token_for_project_with(&mock, &db, "p1", "git", Some("github.com"), sel("worker")).await.unwrap();
    assert_eq!(user(r).as_deref(), Some("worker"));
    // An unknown URL username is ignored → default account.
    let r = resolve_token_for_project_with(&mock, &db, "p1", "git", Some("github.com"), sel("x-access-token"))
        .await
        .unwrap();
    assert_eq!(user(r).as_deref(), Some("author"));
}

#[tokio::test]
async fn gitlab_accounts_route_by_host() {
    let db = mem_db().await;
    sqlx::query("INSERT INTO gitlab_accounts (id, label, host, username) VALUES ('gl1', 'cloud', 'gitlab.com', 'u1'), ('gl2', 'corp', 'git.corp.io', 'u2')")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO projects (id, gitlab_account_id) VALUES ('p1', 'gl1')")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO project_gitlab_accounts (project_id, account_id) VALUES ('p1', 'gl1'), ('p1', 'gl2')")
        .execute(&db)
        .await
        .unwrap();
    let mock = MockProvider::new("some_pat", None);
    let none = AccountSelect::default();
    let user = |r: Option<ResolvedToken>| r.and_then(|t| t.username);
    // The default does not serve git.corp.io; the account on that host does.
    let r = resolve_token_for_project_with(&mock, &db, "p1", "git", Some("git.corp.io"), none).await.unwrap();
    assert_eq!(user(r).as_deref(), Some("u2"));
    let r = resolve_token_for_project_with(&mock, &db, "p1", "git", Some("gitlab.com"), none).await.unwrap();
    assert_eq!(user(r).as_deref(), Some("u1"));
    // An account of another host is never sent to this one.
    let sel = AccountSelect { account: Some("corp"), ..none };
    let e = resolve_token_for_project_with(&mock, &db, "p1", "git", Some("gitlab.com"), sel)
        .await
        .err()
        .expect("account of another host must be denied");
    assert!(e.starts_with(UNKNOWN_GIT_ACCOUNT), "{e}");
    let r = resolve_token_for_project_with(&mock, &db, "p1", "git", Some("evil.io"), none).await.unwrap();
    assert!(r.is_none());
    // glab (no host) picks by selector among all enabled accounts.
    let r = resolve_token_for_project_with(&mock, &db, "p1", "glab", None, sel).await.unwrap();
    assert_eq!(user(r).as_deref(), Some("u2"));
}

#[tokio::test]
async fn account_context_single_account_is_unchanged() {
    let db = mem_db().await;
    seed_multi_project(&db).await;
    let ctx = build_account_context(&db, "p2", None).await.unwrap();
    assert!(ctx.contains("- GitHub: account \"main\" (@author) on github.com\n"), "{ctx}");
    assert!(!ctx.contains(GIT_ACCOUNT_ENV), "{ctx}");
}

#[tokio::test]
async fn account_context_lists_every_enabled_account() {
    let db = mem_db().await;
    seed_multi_project(&db).await;
    let ctx = build_account_context(&db, "p1", Some("run-task")).await.unwrap();
    assert!(
        ctx.contains("- GitHub: account \"main\" (@author) on github.com — default, email author@x.io"),
        "{ctx}"
    );
    assert!(ctx.contains("- GitHub: account \"work\" (@worker) on github.com — email worker@x.io"), "{ctx}");
    assert!(ctx.contains("PUPPETEER_GIT_ACCOUNT=work gh pr list"), "{ctx}");
    // A pinned run defaults to its pin.
    let ctx = build_account_context(&db, "p1", Some("run-inbox")).await.unwrap();
    assert!(
        ctx.contains("account \"inbox\" (@asked) on github.com — default, email asked@x.io (this session"),
        "{ctx}"
    );
    assert!(!ctx.contains("\"main\" (@author) on github.com — default"), "{ctx}");
    assert!(ctx.contains("git fetch/push and commits on github.com use the project's default account \"main\" (@author)"), "{ctx}");
}

#[tokio::test]
async fn account_context_lists_every_enabled_cloud_account() {
    let db = mem_db().await;
    for sql in [
        "ALTER TABLE projects ADD COLUMN aws_account_id TEXT",
        "ALTER TABLE projects ADD COLUMN azure_account_id TEXT",
        "CREATE TABLE aws_accounts (id TEXT PRIMARY KEY, label TEXT, auth_method TEXT, account_id TEXT, arn TEXT, region TEXT, profile_name TEXT)",
        "CREATE TABLE azure_accounts (id TEXT PRIMARY KEY, label TEXT, tenant_id TEXT, subscription_id TEXT, subscription_name TEXT)",
        "CREATE TABLE project_aws_accounts (project_id TEXT, account_id TEXT, created_at TEXT)",
        "CREATE TABLE project_azure_accounts (project_id TEXT, account_id TEXT, created_at TEXT)",
        "INSERT INTO aws_accounts VALUES ('a1', 'main', 'profile', '111111111111', NULL, 'ap-1', 'main-sso'), ('a2', 'prod', 'profile', '222222222222', NULL, 'us-1', 'prod-sso')",
        "INSERT INTO azure_accounts VALUES ('z1', 'Az', 'ten-1', 'sub-1', 'Dev')",
        "INSERT INTO projects (id, aws_account_id, azure_account_id) VALUES ('p1', 'a2', 'z1')",
        "INSERT INTO project_aws_accounts (project_id, account_id) VALUES ('p1', 'a1'), ('p1', 'a2')",
        "INSERT INTO project_azure_accounts (project_id, account_id) VALUES ('p1', 'z1')",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    let ctx = build_account_context(&db, "p1", None).await.unwrap();
    assert!(ctx.contains("- AWS: account \"main\" (111111111111) in ap-1 via profile main-sso\n"), "{ctx}");
    assert!(ctx.contains("- AWS: account \"prod\" (222222222222) in us-1 via profile prod-sso — default\n"), "{ctx}");
    assert!(ctx.contains("PUPPETEER_AWS_ACCOUNT=prod aws s3 ls"), "{ctx}");
    // A single Azure account is listed without a default marker or selector hint.
    assert!(ctx.contains("- Azure: account \"Az\" with default subscription \"Dev\" (sub-1) in tenant ten-1\n"), "{ctx}");
    assert!(!ctx.contains(AZURE_ACCOUNT_ENV), "{ctx}");
    assert!(ctx.contains("cloud_accounts_list"), "{ctx}");
    // The selector picks among enabled accounts; anything else is refused.
    let a = pick_aws_account(&db, "p1", Some("MAIN-SSO")).await.unwrap().unwrap();
    assert_eq!(a.id, "a1");
    let e = pick_aws_account(&db, "p1", Some("other")).await.err().unwrap();
    assert!(e.starts_with(UNKNOWN_CLOUD_ACCOUNT), "{e}");
}
