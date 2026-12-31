//! The plan of deleting a Claude / Codex account. Every case runs for both engines.
use super::*;
use crate::commands::account_default::next_default;

const ENGINES: [Engine; 2] = [Engine::Claude, Engine::Codex];

async fn db() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    db
}

async fn exec(db: &Db, sql: &str) {
    sqlx::query(sql).execute(db).await.unwrap();
}

/// Account `id` of `engine`, labelled `id` in upper case.
async fn account(db: &Db, engine: Engine, id: &str, status: &str, created_at: &str, is_default: bool) {
    let dir = if engine == Engine::Claude { "config_dir" } else { "home_dir" };
    sqlx::query(&format!(
        "INSERT INTO {} (id, label, {dir}, status, is_default, created_at) VALUES (?, ?, ?, ?, ?, ?)",
        spec(engine).table
    ))
    .bind(id)
    .bind(id.to_uppercase())
    .bind(format!("dir-{id}"))
    .bind(status)
    .bind(is_default)
    .bind(created_at)
    .execute(db)
    .await
    .unwrap();
}

/// Project `id` (named `P-<id>`) pinned to `pin`, in the Trash when `trashed`.
async fn project(db: &Db, engine: Engine, id: &str, pin: Option<&str>, trashed: bool) {
    sqlx::query(&format!(
        "INSERT INTO projects (id, name, path, created_at, {}, deleted_at) VALUES (?, ?, ?, 'c', ?, ?)",
        spec(engine).pin
    ))
    .bind(id)
    .bind(format!("P-{id}"))
    .bind(format!("/{id}"))
    .bind(pin)
    .bind(trashed.then_some("t"))
    .execute(db)
    .await
    .unwrap();
}

async fn runs(db: &Db, engine: Engine, project: &str, account: &str, count: usize) {
    for i in 0..count {
        sqlx::query(&format!(
            "INSERT INTO runs (id, project_id, type, created_at, {}) VALUES (?, ?, 'session', 'c', ?)",
            spec(engine).pin
        ))
        .bind(format!("{project}-{account}-{i}"))
        .bind(project)
        .bind(account)
        .execute(db)
        .await
        .unwrap();
    }
}

async fn schedule(db: &Db, id: &str, project: &str, engine: Option<&str>, enabled: bool, proposed: bool) {
    sqlx::query(
        "INSERT INTO schedules (id, project_id, name, prompt, engine, timing, enabled, proposed, created_at, updated_at) \
         VALUES (?, ?, 'n', 'p', ?, '{}', ?, ?, 'c', 'c')",
    )
    .bind(id)
    .bind(project)
    .bind(engine)
    .bind(enabled)
    .bind(proposed)
    .execute(db)
    .await
    .unwrap();
}

async fn plan(db: &Db, engine: Engine, id: &str, live: bool) -> ImpactPlan {
    let mut conn = db.acquire().await.unwrap();
    plan_delete_account(&mut conn, engine, id, live).await.unwrap()
}

fn item<'a>(plan: &'a ImpactPlan, kind: ImpactKind, id: &str) -> &'a ImpactItem {
    plan.items
        .iter()
        .find(|i| i.kind == kind && i.id == id)
        .unwrap_or_else(|| panic!("no {kind:?} {id} in {:#?}", plan.items))
}

fn param<'a>(item: &'a ImpactItem, key: &str) -> Option<&'a str> {
    item.params.get(key).map(String::as_str)
}

fn other(engine: Engine) -> &'static str {
    if engine == Engine::Claude { "codex" } else { "claude" }
}

#[tokio::test]
async fn plan_lists_pinned_projects_runs_by_project_and_the_default() {
    for engine in ENGINES {
        let db = db().await;
        let e = spec(engine).engine;
        account(&db, engine, "a", "ready", "1", true).await;
        account(&db, engine, "b", "needs_login", "0", false).await;
        account(&db, engine, "c", "ready", "3", false).await;
        project(&db, engine, "p1", Some("a"), false).await;
        project(&db, engine, "p2", Some("a"), false).await;
        project(&db, engine, "p3", Some("a"), true).await;
        project(&db, engine, "p4", None, false).await;
        project(&db, engine, "p6", Some("b"), false).await;
        // A link to an account that is gone follows the default (CG-01).
        exec(&db, "PRAGMA foreign_keys = OFF").await;
        project(&db, engine, "p5", Some("gone"), false).await;
        exec(&db, "PRAGMA foreign_keys = ON").await;
        runs(&db, engine, "p1", "a", 20).await;
        runs(&db, engine, "p2", "a", 10).await;
        runs(&db, engine, "p3", "a", 2).await;
        runs(&db, engine, "p6", "b", 4).await;
        schedule(&db, "s1", "p4", None, true, false).await;
        schedule(&db, "s2", "p1", Some(e), true, false).await;
        schedule(&db, "s3", "p6", Some(e), true, false).await;
        schedule(&db, "s4", "p4", None, false, false).await;
        schedule(&db, "s5", "p4", None, true, true).await;
        schedule(&db, "s6", "p4", Some(other(engine)), true, false).await;

        let plan = plan(&db, engine, "a", false).await;
        assert_eq!(plan.op, spec(engine).op);
        assert_eq!(plan.target_label, "A");
        assert!(!plan.blocked);
        for (p, n) in [("p1", "20"), ("p2", "10")] {
            let pinned = item(&plan, ImpactKind::Project, p);
            assert_eq!((&pinned.action, pinned.project_id.as_deref()), (&ImpactAction::Clear, Some(p)));
            assert_eq!(pinned.detail_key.as_deref(), Some("accountImpact.project"));
            assert_eq!(param(pinned, "to"), Some("C"), "{engine:?}: the oldest ready account takes over");
            let run = item(&plan, ImpactKind::Run, p);
            assert_eq!((param(run, "count"), param(run, "to")), (Some(n), Some("C")));
            assert_eq!(run.detail_key.as_deref(), Some("accountImpact.runs"));
        }
        assert_eq!(param(item(&plan, ImpactKind::Project, "trashed"), "count"), Some("1"));
        assert_eq!(param(item(&plan, ImpactKind::Run, "trashed"), "count"), Some("2"));
        let default = item(&plan, ImpactKind::Setting, &format!("default_{e}_account"));
        assert_eq!(default.action, ImpactAction::Move { from: "A".into(), to: "C".into() });
        let next = next_default(&db, engine, "a").await.unwrap().unwrap();
        assert_eq!(next.label, "C", "the plan names the account the delete promotes");
        assert!(plan.items.iter().all(|i| i.kind != ImpactKind::Account), "C is ready");
        let followers = item(&plan, ImpactKind::Setting, &format!("default_{e}_followers"));
        assert_eq!(followers.action, ImpactAction::Notice { reason_key: "accountImpact.followers".into() });
        // p4 (unset) and p5 (gone); schedules s1 (default engine) and s2 (pinned project).
        assert_eq!((param(followers, "n"), param(followers, "m"), param(followers, "to")), (Some("2"), Some("2"), Some("C")));
        assert_eq!(plan.items.len(), 8, "{engine:?}: {:#?}", plan.items);
    }
}

#[tokio::test]
async fn plan_names_a_replacement_that_needs_login() {
    for engine in ENGINES {
        let db = db().await;
        account(&db, engine, "a", "ready", "1", true).await;
        account(&db, engine, "b", "needs_login", "2", false).await;
        let plan = plan(&db, engine, "a", false).await;
        let default = item(&plan, ImpactKind::Setting, &format!("default_{}_account", spec(engine).engine));
        assert_eq!(default.action, ImpactAction::Move { from: "A".into(), to: "B".into() });
        let notice = item(&plan, ImpactKind::Account, "b");
        assert_eq!(notice.action, ImpactAction::Notice { reason_key: "accountImpact.needsLogin".into() });
        assert_eq!(plan.items.len(), 2, "nothing follows the default: {:#?}", plan.items);
    }
}

#[tokio::test]
async fn plan_without_any_account_left_uses_the_global_login() {
    for engine in ENGINES {
        let db = db().await;
        let e = spec(engine).engine;
        account(&db, engine, "a", "ready", "1", true).await;
        project(&db, engine, "p1", Some("a"), false).await;
        project(&db, engine, "p2", None, false).await;
        runs(&db, engine, "p1", "a", 3).await;
        let plan = plan(&db, engine, "a", false).await;
        let default = item(&plan, ImpactKind::Setting, &format!("default_{e}_account"));
        assert_eq!((&default.action, param(default, "from")), (&ImpactAction::Clear, Some("A")));
        assert_eq!(default.detail_key.as_deref(), Some("accountImpact.defaultNone"));
        let pinned = item(&plan, ImpactKind::Project, "p1");
        assert_eq!((pinned.detail_key.as_deref(), param(pinned, "to")), (Some("accountImpact.projectGlobal"), None));
        assert_eq!(item(&plan, ImpactKind::Run, "p1").detail_key.as_deref(), Some("accountImpact.runsGlobal"));
        let followers = item(&plan, ImpactKind::Setting, &format!("default_{e}_followers"));
        assert_eq!(followers.action, ImpactAction::Notice { reason_key: "accountImpact.followersGlobal".into() });
        assert_eq!((param(followers, "n"), param(followers, "m"), param(followers, "to")), (Some("1"), Some("0"), None));
    }
}

#[tokio::test]
async fn plan_of_a_non_default_account_points_at_the_current_default() {
    for engine in ENGINES {
        let db = db().await;
        account(&db, engine, "a", "ready", "1", true).await;
        account(&db, engine, "b", "ready", "2", false).await;
        project(&db, engine, "p1", Some("b"), false).await;
        project(&db, engine, "p2", None, false).await;
        let plan = plan(&db, engine, "b", false).await;
        assert_eq!(param(item(&plan, ImpactKind::Project, "p1"), "to"), Some("A"));
        assert_eq!(plan.items.len(), 1, "the default does not move: {:#?}", plan.items);
    }
}

#[tokio::test]
async fn plan_of_an_unused_account_is_empty() {
    for engine in ENGINES {
        let db = db().await;
        account(&db, engine, "a", "ready", "1", true).await;
        account(&db, engine, "b", "ready", "2", false).await;
        project(&db, engine, "p1", Some("a"), false).await;
        let plan = plan(&db, engine, "b", false).await;
        assert!(plan.items.is_empty() && !plan.blocked, "{:#?}", plan.items);
        let unknown = plan_delete_account(&mut db.acquire().await.unwrap(), engine, "gone", false).await.unwrap();
        assert_eq!((unknown.target_label.as_str(), unknown.items.len()), ("gone", 0));
    }
}

#[tokio::test]
async fn a_live_run_blocks_the_plan() {
    for engine in ENGINES {
        let db = db().await;
        account(&db, engine, "b", "ready", "2", false).await;
        let plan = plan(&db, engine, "b", true).await;
        assert!(plan.blocked);
        let live = item(&plan, ImpactKind::Run, "live");
        assert_eq!(live.action, ImpactAction::Refuse { reason_key: "accountImpact.liveRun".into() });
        let err = impact::ensure_applicable(&plan, Some(&plan.fingerprint)).unwrap_err();
        assert!(err.starts_with("impact_blocked: "), "{err}");
    }
}

#[tokio::test]
async fn the_early_check_refuses_a_stale_preview() {
    for engine in ENGINES {
        let db = db().await;
        account(&db, engine, "a", "ready", "1", true).await;
        account(&db, engine, "b", "ready", "2", false).await;
        project(&db, engine, "p1", Some("a"), false).await;
        let preview = preview_inner(&db, &crate::runs::new_registry(), engine, "a").await.unwrap();
        assert_eq!(preview, plan(&db, engine, "a", false).await, "same plan, same fingerprint");
        check_unchanged(&db, engine, "a", Some(&preview.fingerprint)).await.unwrap();

        project(&db, engine, "p4", Some("a"), false).await;
        let err = check_unchanged(&db, engine, "a", Some(&preview.fingerprint)).await.unwrap_err();
        assert!(err.starts_with("impact_changed: "), "{err}");
        check_unchanged(&db, engine, "a", None).await.expect("a caller that never previewed is not checked");
    }
}

/// Schedule `id` (named `S-<id>`) of `engine` in `project`, pinned to `account`.
async fn pinned_schedule(db: &Db, id: &str, project: &str, engine: &str, account: &str, trashed: bool) {
    sqlx::query(
        "INSERT INTO schedules (id, project_id, name, prompt, engine, account_id, timing, enabled, deleted_at, created_at, updated_at) \
         VALUES (?, ?, ?, 'p', ?, ?, '{}', 1, ?, 'c', 'c')",
    )
    .bind(id)
    .bind(project)
    .bind(format!("S-{id}"))
    .bind(engine)
    .bind(account)
    .bind(trashed.then_some("d"))
    .execute(db)
    .await
    .unwrap();
}

/// Each schedule pinned to the account is named (any delete, not only the default's);
/// the Trash is one row, and the followers count leaves the pinned ones out.
#[tokio::test]
async fn plan_names_each_schedule_pinned_to_the_account() {
    for engine in ENGINES {
        let db = db().await;
        let e = spec(engine).engine;
        account(&db, engine, "a", "ready", "1", true).await;
        account(&db, engine, "c", "ready", "3", false).await;
        project(&db, engine, "p1", None, false).await;
        project(&db, engine, "p9", None, true).await;
        pinned_schedule(&db, "s1", "p1", e, "a", false).await;
        schedule(&db, "s2", "p1", Some(e), true, false).await;
        pinned_schedule(&db, "s3", "p1", other(engine), "a", false).await;
        pinned_schedule(&db, "s4", "p1", e, "c", false).await;
        pinned_schedule(&db, "s5", "p1", e, "a", true).await;
        pinned_schedule(&db, "s6", "p9", e, "a", false).await;

        let of_a = plan(&db, engine, "a", false).await;
        let s1 = item(&of_a, ImpactKind::Schedule, "s1");
        assert_eq!((s1.label.as_str(), &s1.action, s1.project_id.as_deref()), ("S-s1", &ImpactAction::Clear, Some("p1")));
        assert_eq!(s1.detail_key.as_deref(), Some("accountImpact.schedule"));
        let trashed = item(&of_a, ImpactKind::Schedule, "trashed");
        assert_eq!((trashed.detail_key.as_deref(), param(trashed, "count")), (Some("accountImpact.trashedSchedules"), Some("2")));
        let named: Vec<&str> = of_a.items.iter().filter(|i| i.kind == ImpactKind::Schedule).map(|i| i.id.as_str()).collect();
        assert_eq!(named, ["s1", "trashed"], "{engine:?}");
        // p1 follows; s2 follows, s1 is named above, s4 is pinned to another account.
        let followers = item(&of_a, ImpactKind::Setting, &format!("default_{e}_followers"));
        assert_eq!((param(followers, "n"), param(followers, "m")), (Some("1"), Some("1")), "{engine:?}");

        // Not the default: the pinned schedule is still named.
        let of_c = plan(&db, engine, "c", false).await;
        let named: Vec<&str> = of_c.items.iter().filter(|i| i.kind == ImpactKind::Schedule).map(|i| i.id.as_str()).collect();
        assert_eq!(named, ["s4"], "{engine:?}");
    }
}

#[tokio::test]
async fn a_schedule_pinned_after_the_preview_changes_the_plan() {
    for engine in ENGINES {
        let db = db().await;
        account(&db, engine, "a", "ready", "1", true).await;
        project(&db, engine, "p1", None, false).await;
        pinned_schedule(&db, "s0", "p1", spec(engine).engine, "a", false).await;
        let preview = preview_inner(&db, &crate::runs::new_registry(), engine, "a").await.unwrap();
        // A firing moves the next run on: the plan stays the same.
        exec(&db, "UPDATE schedules SET next_run_at = '2030-01-01T00:00:00Z', last_run_at = 'x'").await;
        check_unchanged(&db, engine, "a", Some(&preview.fingerprint)).await.unwrap();
        pinned_schedule(&db, "s1", "p1", spec(engine).engine, "a", false).await;
        let err = check_unchanged(&db, engine, "a", Some(&preview.fingerprint)).await.unwrap_err();
        assert!(err.starts_with("impact_changed: "), "{err}");
    }
}

#[test]
fn delete_commands_are_not_exposed_to_the_phone() {
    for command in ["preview_delete_claude_account", "preview_delete_codex_account", "delete_claude_account", "delete_codex_account"] {
        assert!(!crate::remote::command::ALLOW_LIST.contains(&command), "{command}");
    }
}
