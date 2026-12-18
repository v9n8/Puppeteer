//! "Clean now" (`Ctx::manual`): no age limit, but what is in use stays.

use super::fs_safe::tests::{backdate, days_ago, remove_db_dir, temp_dir, write};
use super::tests::{picked_name, test_db};
use super::*;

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
