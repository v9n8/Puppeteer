//! Account choice without a selector: named, URL user, default, the only one,
//! else a coded refusal (git, AWS, Azure).

use super::*;
use crate::runs::broker::token::{pick_aws_account, pick_azure_account, AZURE_ACCOUNT_ENV};

fn acct(id: &str, label: &str, user: &str) -> GitAccount {
    GitAccount {
        provider: "github",
        id: id.into(),
        label: label.into(),
        username: Some(user.into()),
        email: None,
        host: "github.com".into(),
    }
}

fn two() -> Vec<GitAccount> {
    vec![acct("a", "main", "alice"), acct("b", "work", "bob")]
}

fn none() -> AccountSelect<'static> {
    AccountSelect::default()
}

fn picked(r: Result<Option<&GitAccount>, String>) -> Option<String> {
    r.unwrap().map(|a| a.id.clone())
}

#[test]
fn named_account_wins_or_denies() {
    let accounts = two();
    let sel = AccountSelect { account: Some("WORK"), ..none() };
    assert_eq!(picked(pick_account(&accounts, Some("a"), &sel, "GitHub")), Some("b".into()));
    let sel = AccountSelect { account: Some("nobody"), ..none() };
    let e = pick_account(&accounts, Some("a"), &sel, "GitHub").unwrap_err();
    assert!(e.starts_with(UNKNOWN_GIT_ACCOUNT), "{e}");
}

#[test]
fn url_username_wins() {
    let accounts = two();
    let sel = AccountSelect { url_username: Some("bob"), ..none() };
    assert_eq!(picked(pick_account(&accounts, None, &sel, "GitHub")), Some("b".into()));
}

#[test]
fn default_wins_over_count() {
    let accounts = two();
    assert_eq!(picked(pick_account(&accounts, Some("b"), &none(), "GitHub")), Some("b".into()));
}

#[test]
fn single_enabled_used_without_default() {
    let accounts = vec![acct("b", "work", "bob")];
    assert_eq!(picked(pick_account(&accounts, None, &none(), "GitHub")), Some("b".into()));
}

#[test]
fn several_without_default_are_ambiguous() {
    let accounts = two();
    let e = pick_account(&accounts, None, &none(), "GitHub").unwrap_err();
    assert!(e.starts_with("git_account_ambiguous:"), "{e}");
    assert!(e.contains("\"main\" (@alice)") && e.contains("\"work\" (@bob)"), "{e}");
    assert!(e.contains(GIT_ACCOUNT_ENV), "{e}");
}

#[test]
fn dangling_default_counts_enabled() {
    let accounts = two();
    let e = pick_account(&accounts, Some("gone"), &none(), "GitHub").unwrap_err();
    assert!(e.starts_with(GIT_ACCOUNT_AMBIGUOUS), "{e}");
    let one = vec![acct("b", "work", "bob")];
    assert_eq!(picked(pick_account(&one, Some("gone"), &none(), "GitHub")), Some("b".into()));
}

#[test]
fn empty_is_none() {
    assert_eq!(picked(pick_account(&[], None, &none(), "GitHub")), None);
}

#[test]
fn selection_code_maps_every_prefix() {
    for code in [UNKNOWN_GIT_ACCOUNT, GIT_ACCOUNT_AMBIGUOUS, UNKNOWN_CLOUD_ACCOUNT, CLOUD_ACCOUNT_AMBIGUOUS] {
        assert_eq!(selection_code(&format!("{code}: detail")), Some(code));
    }
    assert_eq!(selection_code("git_token_unavailable: keychain"), None);
    assert_eq!(selection_code("token resolve error"), None);
}

async fn cloud_db(table: &str, links: &[&str], default: Option<&str>) -> crate::db::Db {
    let db = crate::slack_threads::tests::memory_db().await;
    let (accounts, link, col) = match table {
        "aws" => ("aws_accounts", "project_aws_accounts", "aws_account_id"),
        _ => ("azure_accounts", "project_azure_accounts", "azure_account_id"),
    };
    let extra = if table == "aws" { ", auth_method, region" } else { "" };
    let extra_vals = if table == "aws" { ", 'profile', 'us-1'" } else { "" };
    for id in ["x", "y"] {
        sqlx::query(&format!(
            "INSERT INTO {accounts} (id, label, created_at{extra}) VALUES (?, ?, 'c'{extra_vals})"
        ))
        .bind(id)
        .bind(format!("acct-{id}"))
        .execute(&db)
        .await
        .unwrap();
    }
    for id in links {
        sqlx::query(&format!("INSERT INTO {link} (project_id, account_id, created_at) VALUES ('p1', ?, 'c')"))
            .bind(id)
            .execute(&db)
            .await
            .unwrap();
    }
    sqlx::query(&format!("UPDATE projects SET {col} = ? WHERE id = 'p1'"))
        .bind(default)
        .execute(&db)
        .await
        .unwrap();
    db
}

#[tokio::test]
async fn aws_one_many_default() {
    let db = cloud_db("aws", &["y"], None).await;
    assert_eq!(pick_aws_account(&db, "p1", None).await.unwrap().unwrap().id, "y");
    let db = cloud_db("aws", &["x", "y"], Some("y")).await;
    assert_eq!(pick_aws_account(&db, "p1", None).await.unwrap().unwrap().id, "y");
    let db = cloud_db("aws", &["x", "y"], None).await;
    let e = pick_aws_account(&db, "p1", None).await.err().unwrap();
    assert!(e.starts_with("cloud_account_ambiguous:"), "{e}");
    assert!(e.contains("\"acct-x\"") && e.contains("\"acct-y\"") && e.contains("PUPPETEER_AWS_ACCOUNT"), "{e}");
    // A selector still picks among several.
    assert_eq!(pick_aws_account(&db, "p1", Some("acct-x")).await.unwrap().unwrap().id, "x");
    let db = cloud_db("aws", &[], None).await;
    assert!(pick_aws_account(&db, "p1", None).await.unwrap().is_none());
}

#[tokio::test]
async fn azure_one_many_default() {
    let db = cloud_db("azure", &["x"], None).await;
    assert_eq!(pick_azure_account(&db, "p1", None).await.unwrap().unwrap().account_id, "x");
    let db = cloud_db("azure", &["x", "y"], Some("x")).await;
    assert_eq!(pick_azure_account(&db, "p1", None).await.unwrap().unwrap().account_id, "x");
    let db = cloud_db("azure", &["x", "y"], None).await;
    let e = pick_azure_account(&db, "p1", None).await.err().unwrap();
    assert!(e.starts_with(CLOUD_ACCOUNT_AMBIGUOUS), "{e}");
    assert!(e.contains(AZURE_ACCOUNT_ENV), "{e}");
    assert_eq!(selection_code(&e), Some(CLOUD_ACCOUNT_AMBIGUOUS));
}
