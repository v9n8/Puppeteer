use super::*;

/// The schedules test database (project `p1`), with `p1` pointed at `path`.
async fn db_with_project_at(path: &Path) -> Db {
    let db = crate::schedules::tests::db().await;
    sqlx::query("UPDATE projects SET path = ? WHERE id = 'p1'")
        .bind(path.to_string_lossy().to_string())
        .execute(&db)
        .await
        .unwrap();
    db
}

fn temp_folder() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("puppeteer-preflight-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[tokio::test]
async fn a_project_with_its_folder_is_ready() {
    let dir = temp_folder();
    let db = db_with_project_at(&dir).await;
    let ready = check_project_ready(&db, "p1").await.unwrap();
    assert_eq!(ready.path, dir.to_string_lossy());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn a_project_in_the_trash_is_refused() {
    let dir = temp_folder();
    let db = db_with_project_at(&dir).await;
    sqlx::query("UPDATE projects SET deleted_at = 'd' WHERE id = 'p1'").execute(&db).await.unwrap();
    let err = check_project_ready(&db, "p1").await.err().unwrap();
    assert!(err.starts_with("project_trashed: project 'proj' is in the Trash"), "{err}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn a_missing_project_folder_is_refused_with_its_path() {
    let dir = temp_folder();
    let db = db_with_project_at(&dir).await;
    std::fs::remove_dir_all(&dir).unwrap();
    let err = check_project_ready(&db, "p1").await.err().unwrap();
    assert!(err.starts_with("project_folder_missing: "), "{err}");
    assert!(err.contains(&format!("'{}'", dir.to_string_lossy())), "the path is quoted for the UI: {err}");
}

#[tokio::test]
async fn a_file_where_the_folder_was_is_refused() {
    let dir = temp_folder();
    let file = dir.join("not-a-folder");
    std::fs::write(&file, "x").unwrap();
    let db = db_with_project_at(&file).await;
    let err = check_project_ready(&db, "p1").await.err().unwrap();
    assert!(err.starts_with("project_folder_missing: "), "{err}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn an_unknown_project_is_not_found() {
    let db = crate::schedules::tests::db().await;
    let err = check_project_ready(&db, "nope").await.err().unwrap();
    assert_eq!(err, "Project not found: nope");
}

/// The paths that spawn need an AppHandle, so their order is checked in the
/// source: the check comes before the first write, git call or spawn.
#[test]
fn every_run_path_checks_the_project_before_it_spawns() {
    fn body(src: &str, head: &str) -> String {
        let src = src.replace("\r\n", "\n");
        let from = src.find(head).unwrap_or_else(|| panic!("missing {head}"));
        src[from..from + src[from..].find("\n}\n").unwrap()].to_string()
    }
    fn before(body: &str, check: &str, later: &[&str]) {
        let at = body.find(check).unwrap_or_else(|| panic!("missing {check}"));
        for w in later {
            let first = body.find(w).unwrap_or_else(|| panic!("missing {w}"));
            assert!(at < first, "{check} must come before {w}");
        }
    }
    const CHECK: &str = "preflight::check_project_ready(";
    let start = body(include_str!("start.rs"), "pub(crate) async fn start_run_inner(");
    before(&start, CHECK, &["worktree::run_dir(", "current_dir("]);
    let resume = body(include_str!("resume.rs"), "pub(crate) async fn resume_run_with(");
    before(&resume, CHECK, &["session_selection::checked_model(", "run_cwd("]);
    let fire = body(include_str!("../../schedules/runner.rs"), "async fn fire(");
    before(&fire, CHECK, &["INSERT INTO runs"]);
    let spawn = body(include_str!("../../conductor/tools.rs"), "async fn session_spawn(");
    before(&spawn, CHECK, &["reserve_worker(", "worktree::assign("]);
}
