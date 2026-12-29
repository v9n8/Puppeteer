use super::super::tests::test_db;
use super::super::{gate, import_settings, open_sealed, read_bundle, write_private_file, ImportReport, FORMAT, VERSION};
use super::auto_plan::{backup_name, FOLDER_MISSING};
use super::*;
use crate::commands::settings::is_portable_setting;
use chrono::TimeDelta;
use std::cell::Cell;
use std::fs;

pub(super) struct Dir(pub(super) PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
        }
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A fresh folder under the system temp dir, removed on drop.
pub(super) fn dir() -> Dir {
    let base = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("puppeteer-auto-backup-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&base).unwrap();
    Dir(base)
}

const PAT: &str = "ghp_fake_pat_for_auto_backup";
const PASSWORD: &str = "correct horse battery";

fn now() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-12-22T10:00:00Z").unwrap().with_timezone(&Utc)
}

fn bundle() -> Bundle {
    serde_json::from_value(serde_json::json!({
        "format": FORMAT,
        "version": VERSION,
        "exported_at": "2026-12-22T10:00:00Z",
        "settings": { "theme": "dark" },
    }))
    .unwrap()
}

/// Always holds a PAT: only a password may let it into the file.
async fn produce(_with_secrets: bool) -> Result<(Bundle, SecretPayload), String> {
    let mut payload = SecretPayload::default();
    payload.github.insert("acc".into(), PAT.into());
    Ok((bundle(), payload))
}

fn no_password() -> Result<Option<String>, String> {
    Ok(None)
}

fn password() -> Result<Option<String>, String> {
    Ok(Some(PASSWORD.to_string()))
}

async fn set(db: &Db, pairs: &[(&str, &str)]) {
    for (k, v) in pairs {
        put(db, k, v).await.unwrap();
    }
}

async fn enabled(db: &Db, dir: &Path) {
    set(db, &[(ENABLED, "1"), (DIR, &dir.to_string_lossy())]).await;
}

fn auto_files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("puppeteer-auto-"))
        .collect();
    names.sort();
    names
}

async fn check_at(db: &Db, at: DateTime<Utc>) {
    let lock = tokio::sync::Mutex::new(());
    check_core(&lock, db, &Io::system(), at, no_password, produce).await;
}

async fn run_now(db: &Db, pw: fn() -> Result<Option<String>, String>) -> Result<(), String> {
    let lock = tokio::sync::Mutex::new(());
    run_now_core(&lock, db, &Io::system(), now(), pw, produce).await
}

#[tokio::test]
async fn a_fresh_profile_has_the_defaults() {
    let db = test_db().await;
    let s = status(&db).await.unwrap();
    assert!(!s.enabled);
    assert_eq!((s.dir, s.interval, s.keep, s.has_password), (None, "daily", 10, false));
    assert_eq!((s.last_at, s.last_size, s.last_with_secrets, s.last_error), (None, None, None, None));
    assert_eq!((s.last_export_at, s.last_import_at), (None, None));
}

#[tokio::test]
async fn an_invalid_config_changes_nothing() {
    let db = test_db().await;
    let d = dir();
    let folder = d.0.to_string_lossy().to_string();
    let file = d.0.join("notes.txt");
    fs::write(&file, "x").unwrap();
    save_config(&db, true, Some(folder.clone()), "weekly".into(), 5).await.unwrap();
    let before = rows(&db).await.unwrap();
    let bad: Vec<(bool, Option<String>, &str, u32)> = vec![
        (true, Some(folder.clone()), "weekly", 0),
        (true, Some(folder.clone()), "weekly", 101),
        (true, Some(folder.clone()), "hourly", 5),
        (true, None, "weekly", 5),
        (false, Some("relative/folder".into()), "weekly", 5),
        (true, Some(d.0.join("missing").to_string_lossy().into()), "weekly", 5),
        (true, Some(file.to_string_lossy().into()), "weekly", 5),
    ];
    for (on, folder, interval, keep) in bad {
        let case = format!("{on} {folder:?} {interval} {keep}");
        assert!(save_config(&db, on, folder, interval.into(), keep).await.is_err(), "{case}");
        assert_eq!(rows(&db).await.unwrap(), before, "{case}");
    }
    // A non-number never reaches the command: the `u32` argument fails to deserialize.
    assert!(serde_json::from_value::<u32>(serde_json::json!("x")).is_err());

    for (interval, keep) in [("daily", 1), ("weekly", 100)] {
        save_config(&db, true, Some(folder.clone()), interval.into(), keep).await.unwrap();
        let s = status(&db).await.unwrap();
        assert_eq!((s.enabled, s.dir.as_deref(), s.interval, s.keep), (true, Some(folder.as_str()), interval, keep));
    }
    save_config(&db, false, None, "daily".into(), 3).await.unwrap();
    assert_eq!(status(&db).await.unwrap().dir, None);
}

#[tokio::test]
async fn switched_off_saves_with_a_folder_that_is_gone() {
    let db = test_db().await;
    let d = dir();
    let gone = d.0.join("Unplugged").to_string_lossy().to_string();
    save_config(&db, false, Some(gone.clone()), "weekly".into(), 4).await.unwrap();
    let s = status(&db).await.unwrap();
    assert_eq!((s.enabled, s.dir.as_deref(), s.interval, s.keep), (false, Some(gone.as_str()), "weekly", 4));
    // Turning it on checks the folder again.
    assert!(save_config(&db, true, Some(gone), "weekly".into(), 4).await.is_err());
    assert!(!status(&db).await.unwrap().enabled);
}

#[test]
fn no_new_key_travels_in_a_backup() {
    for key in MACHINE_KEYS {
        assert!(!is_portable_setting(key), "{key}");
    }
}

#[tokio::test]
async fn an_import_keeps_this_machines_folder() {
    let db = test_db().await;
    set(&db, &[(DIR, "/Users/me/iCloud"), (ENABLED, "0")]).await;
    let mut incoming = bundle();
    incoming.settings.insert(DIR.into(), r"C:\Users\x\OneDrive".into());
    incoming.settings.insert(ENABLED.into(), "1".into());
    import_settings(&db, &incoming, &mut ImportReport::default()).await;
    let s = status(&db).await.unwrap();
    assert_eq!((s.dir.as_deref(), s.enabled), (Some("/Users/me/iCloud"), false));
}

#[tokio::test]
async fn a_lower_keep_deletes_nothing_at_save() {
    let db = test_db().await;
    let d = dir();
    for day in 1..=10 {
        fs::write(d.0.join(format!("puppeteer-auto-202612{day:02}-000000Z.puppeteer-backup")), "{}").unwrap();
    }
    save_config(&db, true, Some(d.0.to_string_lossy().into()), "daily".into(), 3).await.unwrap();
    assert_eq!(auto_files(&d.0).len(), 10);
}

#[tokio::test]
async fn export_and_import_times_are_recorded_in_utc() {
    let db = test_db().await;
    mark_export(&db).await;
    mark_import(&db).await;
    let s = status(&db).await.unwrap();
    for at in [s.last_export_at.unwrap(), s.last_import_at.unwrap()] {
        assert!(at.ends_with('Z'), "{at}");
        assert!(DateTime::parse_from_rfc3339(&at).is_ok(), "{at}");
    }
}

#[test]
fn the_sealed_payload_has_no_room_for_the_password() {
    let keys: Vec<String> = match serde_json::to_value(SecretPayload::default()).unwrap() {
        serde_json::Value::Object(map) => map.keys().cloned().collect(),
        other => panic!("{other}"),
    };
    // `bots` holds chat bot tokens (Telegram, Discord; `channels_backup::Tokens`), never this password.
    let mut want = ["github", "gitlab", "mcp", "servers", "google_client", "google_accounts", "secret_vault", "bots"];
    want.sort();
    assert_eq!(keys, want);
}

#[test]
fn nothing_is_offered_to_the_phone() {
    assert!(!crate::remote::command::ALLOW_LIST.iter().any(|a| a.contains("auto_backup")));
}

#[tokio::test]
async fn a_run_with_a_password_writes_sealed_secrets() {
    let db = test_db().await;
    let d = dir();
    enabled(&db, &d.0).await;
    set(&db, &[(PASSWORD_SET, "1")]).await;
    run_now(&db, password).await.unwrap();

    let name = backup_name(now());
    assert_eq!(auto_files(&d.0), vec![name.clone()]);
    let path = d.0.join(&name);
    let bytes = fs::read(&path).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains(PAT));
    let file = read_bundle(&path.to_string_lossy()).unwrap();
    assert_eq!((file.format.as_str(), file.version), (FORMAT, VERSION));
    let sealed = file.secrets.expect("secrets block");
    assert_eq!(open_sealed(&sealed, PASSWORD).unwrap().github.get("acc").map(String::as_str), Some(PAT));
    assert!(open_sealed(&sealed, "wrong password").is_err());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }

    let s = status(&db).await.unwrap();
    assert_eq!(s.last_at, Some(stamp(now())));
    assert_eq!(s.last_size, Some(bytes.len() as u64));
    assert_eq!(s.last_with_secrets, Some(true));
    assert_eq!(s.last_error, None);
    // The password is in no response, setting or file.
    let rows: Vec<String> = sqlx::query_scalar("SELECT key || '=' || value FROM settings").fetch_all(&db).await.unwrap();
    assert!(!rows.iter().any(|r| r.contains(PASSWORD)));
    assert!(!serde_json::to_string(&s).unwrap().contains(PASSWORD));
    assert!(!String::from_utf8_lossy(&bytes).contains(PASSWORD));
}

#[tokio::test]
async fn without_a_password_no_secret_reaches_the_file() {
    let db = test_db().await;
    let d = dir();
    enabled(&db, &d.0).await;
    let asked = Cell::new(None);
    let lock = tokio::sync::Mutex::new(());
    let spy = |with: bool| {
        asked.set(Some(with));
        produce(with)
    };
    run_now_core(&lock, &db, &Io::system(), now(), no_password, spy).await.unwrap();
    assert_eq!(asked.get(), Some(false));
    let path = d.0.join(backup_name(now()));
    let text = fs::read_to_string(&path).unwrap();
    assert!(!text.contains(PAT));
    assert!(read_bundle(&path.to_string_lossy()).unwrap().secrets.is_none());
    assert_eq!(status(&db).await.unwrap().last_with_secrets, Some(false));

    // Inspecting it gives what a manual export of the same data gives.
    let manual = d.0.join("puppeteer-settings-2026-12-22.puppeteer-backup");
    let (json, _) = finish(bundle(), SecretPayload::default(), None).await.unwrap();
    write_private_file(&manual.to_string_lossy(), &json).unwrap();
    let preview = |p: PathBuf| {
        let db = db.clone();
        async move {
            let bundle = read_bundle(&p.to_string_lossy()).unwrap();
            let offered = gate::offered(&db, &bundle.settings).await;
            serde_json::to_value(gate::preview_of(&bundle, offered)).unwrap()
        }
    };
    assert_eq!(preview(path).await, preview(manual).await);
}

#[tokio::test]
async fn a_due_check_runs_once_without_catching_up() {
    let db = test_db().await;
    let d = dir();
    enabled(&db, &d.0).await;
    set(&db, &[(LAST_AT, &stamp(now() - TimeDelta::days(3)))]).await;
    check_at(&db, now()).await;
    assert_eq!(auto_files(&d.0).len(), 1);
    check_at(&db, now() + TimeDelta::hours(1)).await;
    assert_eq!(auto_files(&d.0).len(), 1, "no burst for the missed days");
    check_at(&db, now() + TimeDelta::hours(24)).await;
    assert_eq!(auto_files(&d.0).len(), 2);
}

#[tokio::test]
async fn switched_off_writes_nothing() {
    let db = test_db().await;
    let d = dir();
    set(&db, &[(DIR, &d.0.to_string_lossy())]).await;
    let before = rows(&db).await.unwrap();
    check_at(&db, now()).await;
    assert!(auto_files(&d.0).is_empty());
    assert_eq!(rows(&db).await.unwrap(), before);
}

#[tokio::test]
async fn a_missing_folder_fails_visibly_is_not_recreated_and_retries() {
    let db = test_db().await;
    let d = dir();
    let folder = d.0.join("Backups");
    enabled(&db, &folder).await;
    let last = stamp(now() - TimeDelta::days(3));
    set(&db, &[(LAST_AT, &last)]).await;
    check_at(&db, now()).await;
    let s = status(&db).await.unwrap();
    assert_eq!(s.last_error.map(|e| e.code), Some(FOLDER_MISSING.to_string()));
    assert_eq!(s.last_at, Some(last), "a failure keeps the run due");
    assert!(!folder.exists(), "never created");

    fs::create_dir(&folder).unwrap();
    check_at(&db, now() + TimeDelta::hours(1)).await;
    assert_eq!(auto_files(&folder).len(), 1, "the next check retries");
    assert_eq!(status(&db).await.unwrap().last_error, None);
}

#[tokio::test]
async fn a_shorter_interval_is_due_at_once() {
    let db = test_db().await;
    let d = dir();
    let folder = d.0.to_string_lossy().to_string();
    save_config(&db, true, Some(folder.clone()), "weekly".into(), 10).await.unwrap();
    let two_days = stamp(now() - TimeDelta::days(2));
    set(&db, &[(LAST_AT, &two_days)]).await;
    check_at(&db, now()).await;
    assert!(auto_files(&d.0).is_empty());
    save_config(&db, true, Some(folder.clone()), "daily".into(), 10).await.unwrap();
    check_at(&db, now()).await;
    assert_eq!(auto_files(&d.0).len(), 1);

    set(&db, &[(LAST_AT, &two_days)]).await;
    save_config(&db, true, Some(folder), "weekly".into(), 10).await.unwrap();
    check_at(&db, now() + TimeDelta::minutes(1)).await;
    assert_eq!(auto_files(&d.0).len(), 1, "weekly: not before day 7");
}

#[tokio::test]
async fn back_up_now_while_a_run_holds_the_lock_is_busy() {
    let db = test_db().await;
    let d = dir();
    enabled(&db, &d.0).await;
    let lock = tokio::sync::Mutex::new(());
    let _running = lock.lock().await;
    let io = Io::system();
    let attempt = run_now_core(&lock, &db, &io, now(), no_password, produce);
    let answer = tokio::time::timeout(Duration::from_secs(5), attempt).await.expect("answers at once");
    assert_eq!(answer, Err(BUSY.to_string()));
    assert!(auto_files(&d.0).is_empty());
}

#[tokio::test]
async fn enabled_without_a_folder_says_so() {
    let db = test_db().await;
    set(&db, &[(ENABLED, "1")]).await;
    run_now(&db, no_password).await.unwrap();
    let s = status(&db).await.unwrap();
    assert_eq!(s.last_error.map(|e| e.code), Some(NO_FOLDER.to_string()));
    assert_eq!(s.last_at, None);
}

#[tokio::test]
async fn removing_the_password_works_even_when_the_store_is_unreadable() {
    let db = test_db().await;
    set(&db, &[(PASSWORD_SET, "1")]).await;
    let unreadable = || Err(format!("{} unavailable: denied", crate::secrets::store_name()));
    clear_password(&db, unreadable).await.unwrap();
    assert!(!status(&db).await.unwrap().has_password, "back to backups without secrets");
    set(&db, &[(PASSWORD_SET, "1")]).await;
    clear_password(&db, || Ok(())).await.unwrap();
    assert!(!status(&db).await.unwrap().has_password);
}

#[tokio::test]
async fn an_unreadable_store_writes_nothing_and_names_the_store() {
    fn unreadable() -> Result<Option<String>, String> {
        Err(format!("{} unavailable: denied", crate::secrets::store_name()))
    }
    type PasswordFn = fn() -> Result<Option<String>, String>;
    for pw in [unreadable as PasswordFn, no_password] {
        let db = test_db().await;
        let d = dir();
        enabled(&db, &d.0).await;
        set(&db, &[(PASSWORD_SET, "1")]).await;
        run_now(&db, pw).await.unwrap();
        assert!(auto_files(&d.0).is_empty());
        let s = status(&db).await.unwrap();
        let err = s.last_error.expect("recorded");
        assert_eq!(err.code, SECRET_STORE);
        assert!(err.detail.contains(crate::secrets::store_name()), "{}", err.detail);
        assert_eq!(s.last_at, None, "retried at the next check");
    }
}

async fn theme(db: &Db) -> Option<String> {
    sqlx::query_scalar("SELECT value FROM settings WHERE key = 'theme'").fetch_optional(db).await.unwrap()
}

fn theme_new() -> Bundle {
    let mut incoming = bundle();
    incoming.settings.insert("theme".into(), "new".into());
    incoming
}

#[tokio::test]
async fn an_import_saves_the_settings_it_replaces_first() {
    let db = test_db().await;
    let (d, root) = (dir(), dir());
    enabled(&db, &d.0).await;
    set(&db, &[("theme", "old")]).await;
    let current = |_with: bool| async {
        let mut b = bundle();
        b.settings = super::super::collect_settings(&db).await?;
        Ok::<_, String>((b, SecretPayload::default()))
    };
    let saved = pre_import_core(&db, &Io::system(), now(), &root.0, current).await.unwrap();
    import_settings(&db, &theme_new(), &mut ImportReport::default()).await;

    assert_eq!(theme(&db).await.as_deref(), Some("new"));
    assert_eq!(saved, root.0.join("settings-backups").join(backup_name(now())));
    let file = read_bundle(&saved.to_string_lossy()).unwrap();
    assert_eq!(file.settings.get("theme").map(String::as_str), Some("old"));
    assert!(fs::read_dir(&d.0).unwrap().next().is_none(), "the live automatic folder is left alone");
}

#[tokio::test]
async fn the_pre_import_backup_never_rotates_the_automatic_folder() {
    for keep in [3u32, 1] {
        let db = test_db().await;
        let (d, root) = (dir(), dir());
        enabled(&db, &d.0).await;
        set(&db, &[(KEEP, &keep.to_string())]).await;
        let seeded: Vec<String> = (1..=keep).map(|i| format!("puppeteer-auto-2026121{i}-000000Z.puppeteer-backup")).collect();
        for name in &seeded {
            fs::write(d.0.join(name), "{}").unwrap();
        }
        let last_at = status(&db).await.unwrap().last_at;
        let asked = Cell::new(None);
        let spy = |with: bool| {
            asked.set(Some(with));
            produce(with)
        };
        let saved = pre_import_core(&db, &Io::system(), now(), &root.0, spy).await.unwrap();

        let name = backup_name(now());
        let folder = root.0.join("settings-backups");
        assert_eq!(saved, folder.join(&name), "keep {keep}");
        assert_eq!(auto_files(&d.0), seeded, "keep {keep}: the automatic backups all stay");
        assert_eq!(auto_files(&folder), vec![name], "keep {keep}");
        assert_eq!(asked.get(), Some(false), "no secret is collected");
        assert!(!fs::read_to_string(&saved).unwrap().contains(PAT));
        assert!(read_bundle(&saved.to_string_lossy()).unwrap().secrets.is_none());
        assert_eq!(status(&db).await.unwrap().last_at, last_at, "not the scheduled run");
    }
}

#[tokio::test]
async fn the_safety_folder_rotates_on_its_own() {
    let db = test_db().await;
    let (d, root) = (dir(), dir());
    enabled(&db, &d.0).await;
    set(&db, &[(KEEP, "1")]).await;
    let folder = root.0.join("settings-backups");
    fs::create_dir_all(&folder).unwrap();
    let old = "puppeteer-auto-20261211-000000Z.puppeteer-backup";
    fs::write(folder.join(old), "{}").unwrap();
    fs::write(d.0.join(old), "{}").unwrap();

    let saved = pre_import_core(&db, &Io::system(), now(), &root.0, produce).await.unwrap();
    assert_eq!(saved, folder.join(backup_name(now())));
    assert_eq!(auto_files(&folder), vec![backup_name(now())], "the older safety backup goes");
    assert_eq!(auto_files(&d.0), vec![old.to_string()], "the automatic one stays");
}

#[tokio::test]
async fn the_safety_backup_always_goes_under_the_data_root() {
    let d = dir();
    let missing = d.0.join("Unplugged");
    let (missing_s, existing_s) = (missing.to_string_lossy().into_owned(), d.0.to_string_lossy().into_owned());
    // Nothing set; on without a folder; off or on with a folder that is gone; off or on with one
    // that exists. The safety backup never depends on the automatic folder.
    let cases: Vec<Vec<(&str, &str)>> = vec![
        vec![],
        vec![(ENABLED, "1")],
        vec![(ENABLED, "0"), (DIR, &missing_s)],
        vec![(ENABLED, "0"), (DIR, &existing_s)],
        vec![(ENABLED, "1"), (DIR, &missing_s)],
        vec![(ENABLED, "1"), (DIR, &existing_s)],
    ];
    for pairs in cases {
        let db = test_db().await;
        let root = dir();
        set(&db, &pairs).await;
        let folder = root.0.join("settings-backups");
        let saved = pre_import_core(&db, &Io::system(), now(), &root.0, produce).await.unwrap();
        assert_eq!(saved, folder.join(backup_name(now())), "{pairs:?}");
        assert!(read_bundle(&saved.to_string_lossy()).is_ok(), "{pairs:?}");
        // A second import: the folder is there already and the same second's file stays.
        let again = pre_import_core(&db, &Io::system(), now(), &root.0, produce).await.unwrap();
        assert_eq!(again, folder.join(backup_name(now() + TimeDelta::seconds(1))), "{pairs:?}");
        assert_eq!(auto_files(&folder).len(), 2, "{pairs:?}");
    }
    assert!(!missing.exists(), "the automatic folder is never created");
    assert!(fs::read_dir(&d.0).unwrap().next().is_none(), "nor written to");
}

/// The real file system, except that a write starts the temp file and then fails (a full disk,
/// a read-only share).
struct FailingWrite;

impl auto_fs::Fs for FailingWrite {
    fn write_new(&self, path: &Path, data: &[u8]) -> std::io::Result<()> {
        auto_fs::StdFs.write_new(path, &data[..1])?;
        Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
    }
    fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        auto_fs::StdFs.rename(from, to)
    }
    fn remove_file(&self, path: &Path) -> std::io::Result<()> {
        auto_fs::StdFs.remove_file(path)
    }
    fn file_names(&self, dir: &Path) -> std::io::Result<Vec<String>> {
        auto_fs::StdFs.file_names(dir)
    }
}

#[tokio::test]
async fn a_backup_that_cannot_be_written_stops_the_import() {
    let (d, root) = (dir(), dir());
    let db = test_db().await;
    let failing = Io { fs: std::sync::Arc::new(FailingWrite), ..Io::system() };
    enabled(&db, &d.0).await;
    set(&db, &[("theme", "old")]).await;
    // As `gate::apply`: the import only once the backup is written.
    let outcome = async {
        let saved = pre_import_core(&db, &failing, now(), &root.0, produce).await.map_err(refused)?;
        import_settings(&db, &theme_new(), &mut ImportReport::default()).await;
        Ok::<_, String>(saved)
    }
    .await;

    let err = outcome.unwrap_err();
    let folder = root.0.join("settings-backups");
    // Coded, so the toast shows the reason in the UI language (`backendError.ts`).
    assert!(err.starts_with(&format!("safety_backup_failed: '{}", folder.display())), "{err}");
    assert!(err.ends_with("' Nothing was imported: the current settings could not be backed up first."), "{err}");
    assert_eq!(theme(&db).await.as_deref(), Some("old"), "{err}");
    assert!(fs::read_dir(&folder).unwrap().next().is_none(), "no file, no temp file left");
    assert!(fs::read_dir(&d.0).unwrap().next().is_none(), "the automatic folder is left alone");
}

#[tokio::test]
async fn a_backup_of_the_same_second_is_never_replaced() {
    let db = test_db().await;
    let root = dir();
    let folder = root.0.join("settings-backups");
    fs::create_dir_all(&folder).unwrap();
    for s in 0..2 {
        fs::write(folder.join(backup_name(now() + TimeDelta::seconds(s))), format!("old {s}")).unwrap();
    }
    let saved = pre_import_core(&db, &Io::system(), now(), &root.0, produce).await.unwrap();
    assert_eq!(saved, folder.join(backup_name(now() + TimeDelta::seconds(2))));
    assert!(read_bundle(&saved.to_string_lossy()).is_ok());
    for s in 0..2 {
        assert_eq!(fs::read_to_string(folder.join(backup_name(now() + TimeDelta::seconds(s)))).unwrap(), format!("old {s}"));
    }
}
