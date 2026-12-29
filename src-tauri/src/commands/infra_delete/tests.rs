use super::*;
use crate::impact::{ImpactAction, ImpactKind};

async fn db() -> Db {
    let db = crate::slack_threads::tests::memory_db().await;
    sql(&db, "INSERT INTO projects (id, name, path, created_at) VALUES ('p3', 'proj3', '/tmp/p3', 'c')").await;
    db
}

async fn sql(db: &Db, q: &str) {
    sqlx::query(q).execute(db).await.unwrap();
}

async fn one(db: &Db, q: &str) -> Option<String> {
    sqlx::query_scalar(q).fetch_one(db).await.unwrap()
}

async fn count(db: &Db, q: &str) -> i64 {
    sqlx::query_scalar(q).fetch_one(db).await.unwrap()
}

async fn preview_of(db: &Db, t: Target, id: &str, live: &[String]) -> Planned {
    let mut conn = db.acquire().await.unwrap();
    plan_delete(&mut conn, t, id, live).await.unwrap()
}

/// Accounts A, B, C. p1: default A, enabled A+B. p2: default A, enabled A+B+C.
/// p3: enabled A, default B. Reviewer of p2 = A.
async fn seed_github(db: &Db) {
    for q in [
        "INSERT INTO github_accounts (id, label, created_at) VALUES ('A', 'alpha', 'c'), ('B', 'beta', 'c'), ('C', 'gamma', 'c')",
        "INSERT INTO project_github_accounts (project_id, account_id, created_at) VALUES \
         ('p1', 'A', 'c'), ('p1', 'B', 'c'), ('p2', 'A', 'c'), ('p2', 'B', 'c'), ('p2', 'C', 'c'), ('p3', 'A', 'c'), ('p3', 'B', 'c')",
        "UPDATE projects SET github_account_id = 'A' WHERE id IN ('p1', 'p2')",
        "UPDATE projects SET github_account_id = 'B' WHERE id = 'p3'",
        "UPDATE projects SET github_reviewer_account_id = 'A' WHERE id = 'p2'",
    ] {
        sql(db, q).await;
    }
}

fn item<'a>(p: &'a Planned, project: &str, detail: &str) -> &'a ImpactAction {
    let key = format!("infraImpact.detail.{detail}");
    &p.plan
        .items
        .iter()
        .find(|i| i.id == project && i.detail_key.as_deref() == Some(key.as_str()))
        .unwrap_or_else(|| panic!("no {detail} item for {project}: {:?}", p.plan.items))
        .action
}

#[tokio::test]
async fn github_plan_moves_only_when_one_left() {
    let db = db().await;
    seed_github(&db).await;
    let preview = preview_of(&db, Target::Github, "A", &[]).await;
    assert_eq!(preview.plan.target_label, "alpha");
    assert!(!preview.plan.blocked);
    assert_eq!(*item(&preview, "p1", "gitDefaultMove"), ImpactAction::Move { from: "alpha".into(), to: "beta".into() });
    assert_eq!(*item(&preview, "p2", "gitDefaultClear"), ImpactAction::Clear);
    assert_eq!(*item(&preview, "p3", "gitUnbind"), ImpactAction::Unbind);
    assert_eq!(*item(&preview, "p2", "gitReviewerClear"), ImpactAction::Clear);
    assert_eq!(preview.plan.items.len(), 4);

    let applied = apply_delete(&db, Target::Github, "A", &[], Some(&preview.plan.fingerprint)).await.unwrap();
    assert_eq!(applied.plan, preview.plan, "applied what was previewed");
    assert_eq!(one(&db, "SELECT github_account_id FROM projects WHERE id = 'p1'").await.as_deref(), Some("B"));
    assert_eq!(one(&db, "SELECT github_account_id FROM projects WHERE id = 'p2'").await, None);
    assert_eq!(one(&db, "SELECT github_account_id FROM projects WHERE id = 'p3'").await.as_deref(), Some("B"));
    assert_eq!(one(&db, "SELECT github_reviewer_account_id FROM projects WHERE id = 'p2'").await, None);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM project_github_accounts WHERE account_id = 'A'").await, 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM github_accounts WHERE id = 'A'").await, 0);
}

#[tokio::test]
async fn git_delete_rolls_back_when_a_later_step_fails() {
    let db = db().await;
    seed_github(&db).await;
    // The last write (p1's new default) fails: nothing before it may stay.
    sql(
        &db,
        "CREATE TRIGGER boom BEFORE UPDATE OF github_account_id ON projects \
         WHEN NEW.github_account_id IS NOT NULL BEGIN SELECT RAISE(ABORT, 'boom'); END",
    )
    .await;
    let err = apply_delete(&db, Target::Github, "A", &[], None).await.unwrap_err();
    assert!(err.contains("boom"), "{err}");
    assert_eq!(count(&db, "SELECT COUNT(*) FROM github_accounts WHERE id = 'A'").await, 1);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM project_github_accounts WHERE account_id = 'A'").await, 3);
    assert_eq!(one(&db, "SELECT github_account_id FROM projects WHERE id = 'p1'").await.as_deref(), Some("A"));
    assert_eq!(one(&db, "SELECT github_reviewer_account_id FROM projects WHERE id = 'p2'").await.as_deref(), Some("A"));
}

#[tokio::test]
async fn gitlab_delete_clears_when_two_left() {
    let db = db().await;
    for q in [
        "INSERT INTO gitlab_accounts (id, label, created_at) VALUES ('A', 'alpha', 'c'), ('B', 'beta', 'c'), ('C', 'gamma', 'c')",
        "INSERT INTO project_gitlab_accounts (project_id, account_id, created_at) VALUES ('p1', 'A', 'c'), ('p1', 'B', 'c'), ('p1', 'C', 'c')",
        "UPDATE projects SET gitlab_account_id = 'A' WHERE id = 'p1'",
    ] {
        sql(&db, q).await;
    }
    let applied = apply_delete(&db, Target::Gitlab, "A", &[], None).await.unwrap();
    assert_eq!(*item(&applied, "p1", "gitDefaultClear"), ImpactAction::Clear);
    assert!(applied.new_defaults.is_empty());
    assert_eq!(one(&db, "SELECT gitlab_account_id FROM projects WHERE id = 'p1'").await, None);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM project_gitlab_accounts WHERE project_id = 'p1'").await, 2);
}

/// The `to` param of the project's item with `detail`.
fn to_of(p: &Planned, project: &str, detail: &str) -> Option<String> {
    let key = format!("infraImpact.detail.{detail}");
    p.plan.items.iter().find(|i| i.id == project && i.detail_key.as_deref() == Some(key.as_str()))?.params.get("to").cloned()
}

/// p1: default X, enabled X+Y. After the delete p1 has no default (not Y),
/// and its row says runs use Y, the only one left. p2: no default, X+Y →
/// unlinking X says the same. p3: default X alone → plain unbind.
async fn cloud_never_moves(t: Target, accounts: &str, link: &str, col: &str, extra: (&str, &str)) {
    let db = db().await;
    sql(
        &db,
        &format!(
            "INSERT INTO {accounts} (id, label, created_at{}) VALUES ('X', 'prod-readonly', 'c'{}), ('Y', 'prod-admin', 'c'{})",
            extra.0, extra.1, extra.1
        ),
    )
    .await;
    sql(
        &db,
        &format!(
            "INSERT INTO {link} (project_id, account_id, created_at) VALUES \
             ('p1', 'X', 'c'), ('p1', 'Y', 'c'), ('p2', 'X', 'c'), ('p2', 'Y', 'c'), ('p3', 'X', 'c')"
        ),
    )
    .await;
    sql(&db, &format!("UPDATE projects SET {col} = 'X' WHERE id IN ('p1', 'p3')")).await;
    let applied = apply_delete(&db, t, "X", &[], None).await.unwrap();
    assert_eq!(*item(&applied, "p1", "cloudDefaultUnbindOneLeft"), ImpactAction::Unbind);
    assert_eq!(to_of(&applied, "p1", "cloudDefaultUnbindOneLeft").as_deref(), Some("prod-admin"));
    assert_eq!(*item(&applied, "p2", "unbindOneLeft"), ImpactAction::Unbind);
    assert_eq!(to_of(&applied, "p2", "unbindOneLeft").as_deref(), Some("prod-admin"));
    assert_eq!(*item(&applied, "p3", "cloudDefaultUnbind"), ImpactAction::Unbind);
    assert_eq!(applied.default_projects, ["p1", "p3"]);
    assert_eq!(one(&db, &format!("SELECT {col} FROM projects WHERE id = 'p1'")).await, None);
    assert_eq!(count(&db, &format!("SELECT COUNT(*) FROM {link} WHERE account_id = 'X'")).await, 0);
    assert_eq!(count(&db, &format!("SELECT COUNT(*) FROM {link} WHERE account_id = 'Y'")).await, 2);
}

#[tokio::test]
async fn aws_delete_never_points_to_another_account() {
    cloud_never_moves(
        Target::Aws,
        "aws_accounts",
        "project_aws_accounts",
        "aws_account_id",
        (", auth_method, region", ", 'profile', 'us-1'"),
    )
    .await;
}

#[tokio::test]
async fn azure_delete_never_points_to_another_account() {
    cloud_never_moves(Target::Azure, "azure_accounts", "project_azure_accounts", "azure_account_id", ("", "")).await;
}

async fn seed_server(db: &Db) {
    for q in [
        "INSERT INTO servers (id, label, host, port, username, auth_method, created_at) \
         VALUES ('v1', 'prod', 'example.com', 22, 'root', 'agent', 'c')",
        "INSERT INTO project_servers (project_id, server_id, role, created_at) VALUES \
         ('p1', 'v1', 'staging', 'c'), ('p1', 'v1', 'production', 'c'), ('p2', 'v1', 'production', 'c')",
    ] {
        sql(db, q).await;
    }
}

#[tokio::test]
async fn live_run_blocks_git_and_vps_delete() {
    let db = db().await;
    seed_github(&db).await;
    seed_server(&db).await;
    sql(
        &db,
        "INSERT INTO runs (id, project_id, type, created_at, title) VALUES ('r1', 'p1', 'session', 'c', 'Fix login'), \
         ('r2', 'p2', 'session', 'c', NULL)",
    )
    .await;
    let live = vec!["r1".to_string()];

    let preview = preview_of(&db, Target::Github, "A", &live).await;
    assert!(preview.plan.blocked);
    let refuse = preview.plan.items.iter().find(|i| i.kind == ImpactKind::Run).unwrap();
    assert_eq!((refuse.id.as_str(), refuse.label.as_str(), refuse.project_id.as_deref()), ("r1", "Fix login", Some("p1")));
    let err = apply_delete(&db, Target::Github, "A", &live, None).await.unwrap_err();
    assert!(err.starts_with("git_account_in_use:"), "{err}");
    assert_eq!(count(&db, "SELECT COUNT(*) FROM github_accounts WHERE id = 'A'").await, 1);
    assert_eq!(one(&db, "SELECT github_account_id FROM projects WHERE id = 'p1'").await.as_deref(), Some("A"));

    let err = apply_delete(&db, Target::Vps, "v1", &live, None).await.unwrap_err();
    assert!(err.starts_with("server_in_use:"), "{err}");
    assert_eq!(one(&db, "SELECT deleted_at FROM servers WHERE id = 'v1'").await, None);

    // Not live → not blocked.
    assert!(!preview_of(&db, Target::Github, "A", &[]).await.plan.blocked);
    // A live run in a project without the account, pinned to it, blocks too.
    sql(&db, "INSERT INTO projects (id, name, path, created_at) VALUES ('p4', 'proj4', '/tmp/p4', 'c')").await;
    sql(&db, "UPDATE runs SET project_id = 'p4', github_account_id = 'A' WHERE id = 'r1'").await;
    assert!(preview_of(&db, Target::Github, "A", &live).await.plan.blocked);
    // And one whose conductor is pinned to it.
    sql(&db, "UPDATE runs SET github_account_id = NULL, conductor_run_id = 'r2' WHERE id = 'r1'").await;
    sql(&db, "UPDATE runs SET github_account_id = 'A' WHERE id = 'r2'").await;
    assert!(preview_of(&db, Target::Github, "A", &live).await.plan.blocked);
}

#[tokio::test]
async fn stale_fingerprint_is_refused() {
    let db = db().await;
    seed_github(&db).await;
    let err = apply_delete(&db, Target::Github, "A", &[], Some("stale")).await.unwrap_err();
    assert!(err.starts_with("impact_changed:"), "{err}");
    assert_eq!(count(&db, "SELECT COUNT(*) FROM github_accounts WHERE id = 'A'").await, 1);
}

#[tokio::test]
async fn vps_plan_lists_projects_with_roles() {
    let db = db().await;
    seed_server(&db).await;
    let preview = preview_of(&db, Target::Vps, "v1", &[]).await;
    assert_eq!(preview.plan.items.len(), 2);
    for (project, roles) in [("p1", "production, staging"), ("p2", "production")] {
        let it = preview.plan.items.iter().find(|i| i.id == project).unwrap();
        assert_eq!(it.action, ImpactAction::Unbind);
        assert_eq!(it.params.get("roles").map(String::as_str), Some(roles));
    }
    assert!(!preview.plan.restore_note, "a restore brings the links back");

    // Applying moves it to the Trash; the links stay for a restore.
    let applied = apply_delete(&db, Target::Vps, "v1", &[], Some(&preview.plan.fingerprint)).await.unwrap();
    assert!(applied.found);
    assert!(one(&db, "SELECT deleted_at FROM servers WHERE id = 'v1'").await.is_some());
    assert_eq!(count(&db, "SELECT COUNT(*) FROM project_servers WHERE server_id = 'v1'").await, 3);
    // Already in the Trash: nothing to plan or move.
    let again = apply_delete(&db, Target::Vps, "v1", &[], None).await.unwrap();
    assert!(!again.found && again.plan.items.is_empty());
}

// The end state is the same when the stamp runs after the commit, so the order is guarded on the
// source: the plan check and the stamp share one transaction.
#[test]
fn vps_trash_runs_before_the_commit() {
    let src = include_str!("mod.rs").replace("\r\n", "\n");
    let body = crate::commands::accounts_sync::tests::fn_body(&src, "apply_delete");
    let at = |needle: &str| body.find(needle).unwrap_or_else(|| panic!("{needle} not in:\n{body}"));
    assert!(at("vps_server::trash(") < at("tx.commit()"), "{body}");
}

#[tokio::test]
async fn vps_delete_rolls_back_when_the_stamp_fails() {
    let db = db().await;
    seed_server(&db).await;
    sql(&db, "CREATE TRIGGER no_stamp BEFORE UPDATE ON servers BEGIN SELECT RAISE(ABORT, 'locked'); END").await;
    let err = apply_delete(&db, Target::Vps, "v1", &[], None).await.unwrap_err();
    assert!(err.contains("locked"), "{err}");
    assert_eq!(one(&db, "SELECT deleted_at FROM servers WHERE id = 'v1'").await, None);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM project_servers WHERE server_id = 'v1'").await, 3);
}

#[tokio::test]
async fn unused_account_has_an_empty_plan() {
    let db = db().await;
    sql(&db, "INSERT INTO aws_accounts (id, label, auth_method, region, created_at) VALUES ('Z', 'spare', 'keys', 'us-1', 'c')").await;
    let preview = preview_of(&db, Target::Aws, "Z", &[]).await;
    assert!(preview.found && preview.plan.items.is_empty());
    assert!(preview_of(&db, Target::Aws, "missing", &[]).await.plan.items.is_empty());
}

#[test]
fn preview_commands_are_not_remote() {
    for name in [
        "preview_delete_github_account",
        "preview_delete_gitlab_account",
        "preview_delete_aws_account",
        "preview_delete_azure_account",
        "preview_delete_vps_server",
    ] {
        assert!(!crate::remote::command::ALLOW_LIST.contains(&name), "{name}");
    }
}

#[tokio::test]
async fn a_launching_run_is_live_until_its_claim_drops() {
    let registry = crate::runs::new_registry();
    let claim = crate::runs::claim::take(&registry, "launch-1").await.unwrap();
    assert_eq!(live_run_ids(&registry).await, vec!["launch-1".to_string()]);
    drop(claim);
    assert!(live_run_ids(&registry).await.is_empty());
}

#[tokio::test]
async fn a_claim_of_another_registry_is_not_live() {
    let registry = crate::runs::new_registry();
    let other = crate::runs::new_registry();
    let _claim = crate::runs::claim::take(&other, "launch-2").await.unwrap();
    assert!(live_run_ids(&registry).await.is_empty());
}

#[tokio::test]
async fn a_launching_run_blocks_git_and_vps_delete() {
    let db = db().await;
    seed_github(&db).await;
    seed_server(&db).await;
    sql(&db, "INSERT INTO runs (id, project_id, type, created_at) VALUES ('r1', 'p1', 'session', 'c')").await;
    let registry = crate::runs::new_registry();
    let _claim = crate::runs::claim::take(&registry, "r1").await.unwrap();
    let live = live_run_ids(&registry).await;

    let err = apply_delete(&db, Target::Github, "A", &live, None).await.unwrap_err();
    assert!(err.starts_with("git_account_in_use:"), "{err}");
    assert_eq!(count(&db, "SELECT COUNT(*) FROM github_accounts WHERE id = 'A'").await, 1);
    let err = apply_delete(&db, Target::Vps, "v1", &live, None).await.unwrap_err();
    assert!(err.starts_with("server_in_use:"), "{err}");
    assert_eq!(one(&db, "SELECT deleted_at FROM servers WHERE id = 'v1'").await, None);
}

// The stand-in sidecar behind a registry entry is `cat`, which Windows does not ship.
#[cfg(unix)]
#[tokio::test]
async fn a_run_claimed_and_registered_is_listed_once() {
    use crate::runs::bg_tasks::stop_tests::insert_live;
    let registry = crate::runs::new_registry();
    let _claim = crate::runs::claim::take(&registry, "launch-3").await.unwrap();
    // A start inserting its entry while it still holds the claim.
    let _out = insert_live(&registry, "launch-3", crate::runs::TurnGate::default()).await;
    assert_eq!(live_run_ids(&registry).await, vec!["launch-3".to_string()]);
    registry.lock().await.remove("launch-3");
}
