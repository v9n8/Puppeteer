//! The startup reconcile of `codex-accounts/`: a half-done delete is finished
//! or undone, old homes with no row go, and nothing else is touched.
use super::*;
use crate::runs::{LogBuf, RunHandles, TurnGate};
use crate::storage_cleanup::fs_safe::tests::{backdate, days_ago, temp_dir, write};
use std::fs;
use std::sync::Arc;
use tokio::sync::Mutex;

const MAX_AGE: Duration = ORPHAN_MAX_AGE;
const NO_WAIT: Duration = Duration::from_secs(5);

async fn db() -> Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'a', '/a', 'c')")
        .execute(&db)
        .await
        .unwrap();
    // No real CLI ever runs: a signed-in orphan's logout finds no `codex`.
    sqlx::query("UPDATE settings SET value = ? WHERE key = 'codex_path'")
        .bind(std::env::temp_dir().join(format!("missing-codex-{}", Uuid::new_v4())).to_string_lossy().as_ref())
        .execute(&db)
        .await
        .unwrap();
    db
}

async fn row(db: &Db, id: &str, home: &Path) {
    sqlx::query("INSERT INTO codex_accounts (id, label, home_dir, created_at) VALUES (?, ?, ?, 'c')")
        .bind(id)
        .bind(id)
        .bind(home.to_string_lossy().as_ref())
        .execute(db)
        .await
        .unwrap();
}

async fn row_count(db: &Db) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM codex_accounts").fetch_one(db).await.unwrap()
}

fn id() -> String {
    Uuid::new_v4().to_string()
}

/// A folder with a marker file, every part of it last changed `days` ago.
fn folder(dir: &Path, days: u64) -> PathBuf {
    write(&dir.join("config.toml"));
    for entry in walkdir::WalkDir::new(dir).follow_links(false).contents_first(true) {
        let entry = entry.unwrap();
        if !entry.path_is_symlink() {
            backdate(entry.path(), days_ago(days));
        }
    }
    dir.to_path_buf()
}

async fn run(db: &Db, registry: &RunRegistry, root: &Path) -> Tally {
    reconcile(db, registry, root, MAX_AGE, NO_WAIT, SystemTime::now()).await.unwrap()
}

fn facts(name: &str) -> Facts {
    Facts { name: name.into(), is_dir: true, ..Facts::default() }
}

#[test]
fn classify_touches_only_account_folders_of_the_root() {
    let root = Path::new("accounts");
    let a = id();
    let trash = format!(".trash-{a}");
    let home = root.join(&a).to_string_lossy().into_owned();
    let old = Some(MAX_AGE + Duration::from_secs(86_400));
    let keep = |f: &Facts| matches!(classify(root, f, MAX_AGE), Action::Keep(_));

    // Trash.
    assert_eq!(classify(root, &facts(&trash), MAX_AGE), Action::RemoveTrash, "no row");
    let with_row = Facts { row_home: Some(home.clone()), ..facts(&trash) };
    assert_eq!(classify(root, &with_row, MAX_AGE), Action::Restore(a.clone()));
    assert!(keep(&Facts { home_taken: true, ..with_row.clone() }), "home exists again");
    for elsewhere in [root.join("..").join(&a), Path::new("elsewhere").join(&a)] {
        let f = Facts { row_home: Some(elsewhere.to_string_lossy().into_owned()), ..facts(&trash) };
        assert!(keep(&f), "{}", elsewhere.display());
    }
    // Orphan home.
    let orphan = Facts { age: old, ..facts(&a) };
    assert_eq!(classify(root, &orphan, MAX_AGE), Action::RemoveOrphan(a.clone()));
    assert!(keep(&Facts { has_row: true, ..orphan.clone() }), "live");
    assert!(keep(&Facts { holds_transcript: true, ..orphan.clone() }), "in use");
    assert!(keep(&Facts { age: Some(MAX_AGE - Duration::from_secs(86_400)), ..orphan.clone() }), "29 days");
    assert!(keep(&Facts { age: None, ..orphan.clone() }), "age unknown");
    // Not ours.
    for not_dir in [orphan.clone(), Facts { is_dir: false, ..facts(&trash) }] {
        assert!(keep(&Facts { is_dir: false, ..not_dir }), "link, junction or file");
    }
    for name in [".trash-x".to_string(), format!(".trash-{}", a.to_uppercase()), a.to_uppercase(), "notes".into(), a.replace('-', "")] {
        assert!(keep(&Facts { age: old, ..facts(&name) }), "{name}");
    }
}

#[tokio::test]
async fn a_trash_with_its_row_is_moved_back() {
    let (db, registry, root) = (db().await, crate::runs::new_registry(), temp_dir("codex-restore"));
    let a = id();
    let trash = folder(&root.join(format!(".trash-{a}")), 0);
    row(&db, &a, &root.join(&a)).await;

    assert_eq!(run(&db, &registry, &root).await, Tally { restored: 1, ..Tally::default() });
    assert!(root.join(&a).join("config.toml").is_file());
    assert!(!trash.exists());
    assert_eq!(row_count(&db).await, 1);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_trash_is_kept_when_its_home_exists_or_its_row_points_elsewhere() {
    let (db, registry, root) = (db().await, crate::runs::new_registry(), temp_dir("codex-restore-kept"));
    // Home made again since the crash.
    let a = id();
    let trash_a = folder(&root.join(format!(".trash-{a}")), 0);
    fs::create_dir_all(root.join(&a)).unwrap();
    row(&db, &a, &root.join(&a)).await;
    // A row that points out of the root.
    let b = id();
    let trash_b = folder(&root.join(format!(".trash-{b}")), 0);
    let outside = root.parent().unwrap().join(&b);
    write(&outside.join("marker"));
    row(&db, &b, &root.join("..").join(&b)).await;

    assert_eq!(run(&db, &registry, &root).await, Tally { kept: 3, ..Tally::default() });
    assert!(trash_a.join("config.toml").is_file() && root.join(&a).is_dir());
    assert!(trash_b.join("config.toml").is_file());
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 1, "the outside folder is untouched");
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&outside);
}

#[tokio::test]
async fn a_trash_without_a_row_and_an_old_orphan_are_removed() {
    let (db, registry, root) = (db().await, crate::runs::new_registry(), temp_dir("codex-remove"));
    let trash = folder(&root.join(format!(".trash-{}", id())), 0);
    let old = folder(&root.join(id()), 31);
    let recent = folder(&root.join(id()), 1);

    assert_eq!(run(&db, &registry, &root).await, Tally { removed: 2, kept: 1, ..Tally::default() });
    assert!(!trash.exists());
    assert!(!old.exists());
    assert!(recent.join("config.toml").is_file());
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn an_old_folder_in_use_or_not_an_account_is_kept() {
    let (db, registry, root) = (db().await, crate::runs::new_registry(), temp_dir("codex-kept"));
    // A run's transcript inside.
    let with_transcript = folder(&root.join(id()), 31);
    sqlx::query("INSERT INTO runs (id, project_id, type, created_at, transcript_path) VALUES ('r1', 'p1', 'session', 'c', ?)")
        .bind(with_transcript.join("config.toml").to_string_lossy().as_ref())
        .execute(&db)
        .await
        .unwrap();
    // The home of a row with another id.
    let shared = folder(&root.join(id()), 31);
    row(&db, &id(), &shared).await;
    // The home of its own row.
    let a = id();
    let live = folder(&root.join(&a), 31);
    row(&db, &a, &live).await;
    // Other names, and a file named like an account.
    let notes = folder(&root.join("notes"), 31);
    let file = root.join(id());
    write(&file);
    backdate(&file, days_ago(31));

    assert_eq!(run(&db, &registry, &root).await, Tally { kept: 5, ..Tally::default() });
    for kept in [&with_transcript, &shared, &live, &notes] {
        assert!(kept.join("config.toml").is_file(), "{}", kept.display());
    }
    assert!(file.is_file());
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_link_is_never_followed_nor_removed() {
    if !crate::commands::project_links::symlinks_or_skip("a_link_is_never_followed_nor_removed") {
        return;
    }
    let (db, registry, root) = (db().await, crate::runs::new_registry(), temp_dir("codex-links"));
    let outside = folder(&temp_dir("codex-links-target"), 31);
    let links = [root.join(id()), root.join(format!(".trash-{}", id()))];
    for link in &links {
        crate::commands::project_links::create_symlink(&outside, link).unwrap();
    }

    run(&db, &registry, &root).await;
    assert!(outside.join("config.toml").is_file(), "the target is untouched");
    for link in &links {
        assert!(fs::symlink_metadata(link).is_ok(), "{}", link.display());
    }
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&outside);
}

#[tokio::test]
async fn an_orphan_a_live_run_uses_is_kept() {
    let (db, root) = (db().await, temp_dir("codex-live"));
    let a = id();
    let home = folder(&root.join(&a), 31);
    let (child, _echo) = crate::runs::stand_in::spawn_echo().await;
    let registry = crate::runs::new_registry();
    registry.lock().await.insert(
        "r1".to_string(),
        RunHandles {
            proc: None,
            pgid: None,
            child,
            stdin: None,
            session_id: Arc::new(Mutex::new(None)),
            log_buf: Arc::new(Mutex::new(LogBuf::new())),
            broker_run: None,
            ssh_access: None,
            claude_account_id: None,
            codex_account_id: Some(a.clone()),
            turn_gate: TurnGate::default(),
            generation: 0,
        },
    );

    assert_eq!(run(&db, &registry, &root).await, Tally { kept: 1, ..Tally::default() });
    assert!(home.join("config.toml").is_file());
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_db_error_stops_the_pass_before_anything_is_touched() {
    let (db, registry, root) = (db().await, crate::runs::new_registry(), temp_dir("codex-db-error"));
    // A live account idle for 31 days: with no rows read, it would look orphaned.
    let a = id();
    let live = folder(&root.join(&a), 31);
    write(&live.join("auth.json"));
    backdate(&live.join("auth.json"), days_ago(31));
    row(&db, &a, &live).await;
    let orphan = folder(&root.join(id()), 31);
    let trash = folder(&root.join(format!(".trash-{}", id())), 31);
    db.close().await;

    assert!(reconcile(&db, &registry, &root, MAX_AGE, NO_WAIT, SystemTime::now()).await.is_err());
    assert!(live.join("auth.json").is_file() && live.join("config.toml").is_file());
    assert!(orphan.join("config.toml").is_file());
    assert!(trash.join("config.toml").is_file());
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_trash_whose_row_went_after_the_scan_is_not_restored() {
    let (db, registry, root) = (db().await, crate::runs::new_registry(), temp_dir("codex-restore-race"));
    let a = id();
    let trash = folder(&root.join(format!(".trash-{a}")), 0);
    // The scan saw the row; a delete removed it before the restore ran.
    let action = act(&db, &registry, &root, &trash, Action::Restore(a.clone()), NO_WAIT).await.unwrap();
    assert!(matches!(action, Action::Keep(_)), "{action:?}");
    assert!(trash.join("config.toml").is_file());
    assert!(!root.join(&a).exists());
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_restore_waits_for_a_delete_in_progress() {
    let (db, registry, root) = (db().await, crate::runs::new_registry(), temp_dir("codex-restore-lock"));
    let a = id();
    let trash = folder(&root.join(format!(".trash-{a}")), 0);
    row(&db, &a, &root.join(&a)).await;

    // A delete holds the lock between its move to the trash and its row removal.
    let moves = HOME_MOVES.lock().await;
    let restore = {
        let (db, registry, root, trash, a) = (db.clone(), registry.clone(), root.clone(), trash.clone(), a.clone());
        tokio::spawn(async move { act(&db, &registry, &root, &trash, Action::Restore(a), NO_WAIT).await.unwrap() })
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!restore.is_finished(), "the restore waits for the lock");
    sqlx::query("DELETE FROM codex_accounts WHERE id = ?").bind(&a).execute(&db).await.unwrap();
    drop(moves);

    let action = restore.await.unwrap();
    assert!(matches!(action, Action::Keep(_)), "{action:?}");
    assert!(trash.join("config.toml").is_file());
    assert!(!root.join(&a).exists());
    let _ = fs::remove_dir_all(&root);
}

/// A junction is made only where symlinks are refused, and CI runners may
/// create symlinks: force one, for a home and for a trash.
#[cfg(windows)]
#[tokio::test]
async fn a_junction_is_never_followed_nor_removed() {
    use crate::commands::link_fallback::{create_link_with, LinkMade};
    let (db, registry, root) = (db().await, crate::runs::new_registry(), temp_dir("codex-junctions"));
    let outside = folder(&temp_dir("codex-junctions-target"), 31);
    let links = [root.join(id()), root.join(format!(".trash-{}", id()))];
    for link in &links {
        assert_eq!(create_link_with(&outside, link, false, true), Ok(LinkMade::Junction));
    }

    assert_eq!(run(&db, &registry, &root).await, Tally { kept: 2, ..Tally::default() });
    assert!(outside.join("config.toml").is_file(), "the target is untouched");
    for link in &links {
        assert!(fs::symlink_metadata(link).unwrap().file_type().is_symlink(), "{}", link.display());
    }
    for link in &links {
        let _ = crate::commands::project_links::remove_link(link);
    }
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&outside);
}

#[tokio::test]
async fn a_missing_root_is_nothing_to_do() {
    let (db, registry) = (db().await, crate::runs::new_registry());
    let root = std::env::temp_dir().join(format!("puppeteer-missing-{}", Uuid::new_v4()));
    assert_eq!(run(&db, &registry, &root).await, Tally::default());
}

#[cfg(unix)]
#[tokio::test]
async fn an_old_signed_in_orphan_is_signed_out_then_removed() {
    use std::os::unix::fs::PermissionsExt;
    let (db, registry, root) = (db().await, crate::runs::new_registry(), temp_dir("codex-logout"));
    let bin_dir = temp_dir("codex-logout-bin");
    let (bin, log) = (bin_dir.join("codex"), bin_dir.join("calls.log"));
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = --version ]; then echo 'codex-cli 0.177.1'; exit 0; fi\n\
         printf '%s|%s\\n' \"$*\" \"$CODEX_HOME\" >> '{}'\n",
        log.display()
    );
    fs::write(&bin, script).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    sqlx::query("UPDATE settings SET value = ? WHERE key = 'codex_path'")
        .bind(bin.to_string_lossy().as_ref())
        .execute(&db)
        .await
        .unwrap();
    let home = root.join(id());
    write(&home.join("auth.json"));
    folder(&home, 31);

    assert_eq!(run(&db, &registry, &root).await, Tally { removed: 1, ..Tally::default() });
    assert_eq!(fs::read_to_string(&log).unwrap(), format!("logout|{}\n", home.display()));
    assert!(!home.exists());
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&bin_dir);
}
