//! "Clean now" (`Ctx::manual`): no age limit, but what is in use stays.

use super::fs_safe::tests::{backdate, days_ago, remove_db_dir, temp_dir, write};
use super::tests::{picked_name, test_db};
use super::*;
use chrono::SecondsFormat;

fn ctx(db: &Db, app_data: &Path, manual: bool) -> Ctx {
    Ctx { home: None, temp: app_data.join("no-tmp"), manual, ..Ctx::new(db.clone(), app_data.to_path_buf(), 30, crate::runs::new_registry(), None) }
}

fn picked(planned: &Plan, id: &str) -> Vec<String> {
    let mut names: Vec<String> = planned.categories.iter().find(|c| c.id == id).unwrap().items.iter().map(picked_name).collect();
    names.sort();
    names
}

async fn sql(db: &Db, query: &str) {
    sqlx::query(query).execute(db).await.unwrap();
}

#[tokio::test]
async fn a_manual_cleanup_takes_young_orphans_but_keeps_today_and_the_last_hour() {
    let app_data = temp_dir("manual-age");
    let db = test_db(&app_data).await;
    let yesterday = (Utc::now() - chrono::Duration::days(1)).format("%Y-%m-%d");
    let today = Utc::now().format("%Y-%m-%d");
    for rel in [format!("logs/puppeteer.log.{yesterday}"), format!("logs/puppeteer.log.{today}"), "pastes/young/p.txt".into(), "pastes/recent/p.txt".into()] {
        write(&app_data.join(rel));
    }
    // Two days old: far younger than N, older than the last hour.
    backdate(&app_data.join("pastes/young/p.txt"), days_ago(2));
    backdate(&app_data.join("pastes/young"), days_ago(2));
    sql(&db, "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', '/p', 'c')").await;
    let trashed_now = Utc::now().to_rfc3339();
    sqlx::query("INSERT INTO runs (id, project_id, type, created_at, deleted_at) VALUES ('t1', 'p1', 'session', 'c', ?)")
        .bind(&trashed_now)
        .execute(&db)
        .await
        .unwrap();

    let manual = plan(&ctx(&db, &app_data, true)).await;
    assert_eq!(picked(&manual, CAT_APP_LOGS), [format!("puppeteer.log.{yesterday}")], "today's log stays");
    assert_eq!(picked(&manual, CAT_PASTES), ["young"], "the one changed within the hour stays");
    assert_eq!(picked(&manual, CAT_TRASH), ["run t1"], "the whole Trash, however recent");

    let auto = plan(&ctx(&db, &app_data, false)).await;
    for id in [CAT_APP_LOGS, CAT_PASTES, CAT_TRASH] {
        assert!(picked(&auto, id).is_empty(), "the automatic cleanup keeps its age limit: {id}");
    }
    db.close().await;
    remove_db_dir(&app_data);
}

/// A manifest blob naming one content blob, as `runs::snapshots` stores them.
fn put(store: &Path, sha: &str, body: &[u8], age_days: u64) {
    let path = store.join("blobs").join(&sha[..2]).join(sha);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, body).unwrap();
    backdate(&path, days_ago(age_days));
}

#[tokio::test]
async fn a_manual_cleanup_keeps_the_rewind_of_every_session_and_takes_only_unused_blobs() {
    let base = temp_dir("manual-snapshots");
    let store = base.join("snapshots");
    let db = test_db(&base).await;
    sql(&db, "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', '/p', 'c')").await;
    sql(&db, "INSERT INTO runs (id, project_id, type, created_at) VALUES ('r1', 'p1', 'session', 'c')").await;
    // A live session's snapshot, older than N.
    put(&store, "c065", b"file", 65);
    put(&store, "aa01", br#"{"files":[{"path":"a.txt","sha":"c065","size":4}],"unmanaged":[]}"#, 65);
    let at = (Utc::now() - chrono::Duration::days(65)).to_rfc3339_opts(SecondsFormat::Millis, true);
    sqlx::query("INSERT INTO run_snapshots (run_id, turn, created_at, workspace, status, manifest_sha) VALUES ('r1', 1, ?, '/p', 'ok', 'aa01')")
        .bind(at)
        .execute(&db)
        .await
        .unwrap();
    // No snapshot needs these: one old, one just written by a capture in progress.
    put(&store, "dd01", b"lost", 2);
    put(&store, "ee01", b"new!", 0);

    let ctx = ctx(&db, &base, true);
    let category = plan(&ctx).await.categories.into_iter().find(|c| c.id == CAT_SNAPSHOTS).unwrap();
    assert_eq!((category.summary().files, category.summary().bytes), (1, 4));
    let outcome = apply(&ctx, Plan { categories: vec![category] }).await;
    assert_eq!((outcome.files, outcome.errors), (1, 0));
    assert!(!store.join("blobs/dd/dd01").exists());
    for kept in ["blobs/aa/aa01", "blobs/c0/c065", "blobs/ee/ee01"] {
        assert!(store.join(kept).exists(), "{kept}");
    }
    let status: String = sqlx::query_scalar("SELECT status FROM run_snapshots").fetch_one(&db).await.unwrap();
    assert_eq!(status, "ok", "Rewind still works for r1");

    // The automatic cleanup still sweeps by age.
    let auto = plan(&self::ctx(&db, &base, false)).await.categories.into_iter().find(|c| c.id == CAT_SNAPSHOTS).unwrap();
    assert!(matches!(auto.items[0].target, Target::Snapshots { max_age_days: 30, .. }));
    db.close().await;
    remove_db_dir(&base);
}
