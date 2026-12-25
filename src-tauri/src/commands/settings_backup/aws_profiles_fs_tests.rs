use super::super::super::auto::auto_fs::{Fs, StdFs};
use super::super::super::auto::auto_plan::FILE_IN_USE;
use super::*;
use crate::commands::aws_profile_import::SsoSessionDef;
use crate::data_root::test_support::TempTree;
use std::collections::BTreeMap;
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

fn now() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-12-22T10:00:00Z").unwrap().with_timezone(&Utc)
}

const BACKUP: &str = "config.puppeteer-backup-20261222-100000Z";
const OLD: &str = "# mine\n[profile keep]\nregion = eu-west-1\n";

fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn def(name: &str) -> AwsProfileDef {
    AwsProfileDef {
        name: name.into(),
        settings: map(&[("sso_session", "corp"), ("sso_account_id", "111122223333"), ("sso_role_name", "Admin")]),
        sso_session: Some(SsoSessionDef {
            name: "corp".into(),
            settings: map(&[("sso_start_url", "https://corp.awsapps.com/start"), ("sso_region", "us-east-1")]),
        }),
    }
}

fn all(defs: &[AwsProfileDef]) -> Vec<String> {
    defs.iter().map(|d| d.name.clone()).collect()
}

/// The real file system, with another writer or a failure planted in it.
#[derive(Default)]
struct Planted {
    /// Each `write_new` of a temp file first appends this to `target`, `appends` times.
    other_writer: Option<(PathBuf, &'static str)>,
    appends: AtomicUsize,
    /// Every rename fails with this raw OS error.
    rename_fails: Option<i32>,
    renames: AtomicUsize,
    /// Writing the copy of the old file fails with EACCES.
    backup_fails: bool,
}

impl Fs for Planted {
    fn write_new(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        let name = path.file_name().unwrap().to_string_lossy();
        if self.backup_fails && name.contains("puppeteer-backup") {
            return Err(io::Error::from_raw_os_error(13));
        }
        if let Some((target, text)) = &self.other_writer {
            if name.ends_with(".tmp") && self.appends.load(Ordering::SeqCst) > 0 {
                self.appends.fetch_sub(1, Ordering::SeqCst);
                let mut now = fs::read(target).unwrap_or_default();
                now.extend_from_slice(text.as_bytes());
                fs::write(target, now).unwrap();
            }
        }
        StdFs.write_new(path, data)
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.renames.fetch_add(1, Ordering::SeqCst);
        match self.rename_fails {
            Some(raw) => Err(io::Error::from_raw_os_error(raw)),
            None => StdFs.rename(from, to),
        }
    }
    fn remove_file(&self, path: &Path) -> io::Result<()> {
        StdFs.remove_file(path)
    }
    fn file_names(&self, dir: &Path) -> io::Result<Vec<String>> {
        StdFs.file_names(dir)
    }
}

fn io_with(fs: Planted, os: Os) -> Io {
    Io { fs: Arc::new(fs), os, gaps_ms: &[0, 0] }
}

fn mac() -> Io {
    io_with(Planted::default(), Os::Mac)
}

/// A fake home (never the real one) and its `.aws/config` path.
fn home() -> (TempTree, PathBuf) {
    let tree = TempTree::new("aws-profiles");
    fs::create_dir_all(tree.path()).unwrap();
    let config = tree.path().join(".aws").join("config");
    (tree, config)
}

fn seed(config: &Path, text: &[u8]) {
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(config, text).unwrap();
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

fn apply(io: &Io, config: &Path, defs: &[AwsProfileDef]) -> Result<Applied, Problem> {
    apply_file(io, config, defs, &all(defs), now(), "abcd1234")
}

#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn first_import_creates_dir_and_file() {
    let (_home, config) = home();
    let done = apply(&mac(), &config, &[def("a"), def("b")]).unwrap();
    assert_eq!(done.added, ["a", "b"]);
    assert_eq!(done.backup, None);
    let text = fs::read_to_string(&config).unwrap();
    assert!(text.starts_with("[sso-session corp]\n"), "{text}");
    assert_eq!(text.matches("[sso-session corp]").count(), 1);
    assert!(text.contains("\n[profile a]\n") && text.contains("\n[profile b]\n"));
    assert!(!text.contains('\r'));
    assert_eq!(names_in(config.parent().unwrap()), ["config"], "no backup, no temp");
    #[cfg(unix)]
    {
        assert_eq!(mode(config.parent().unwrap()), 0o700);
        assert_eq!(mode(&config), 0o600);
    }
}

#[test]
fn append_keeps_old_bytes_and_backs_up() {
    let (_home, config) = home();
    seed(&config, OLD.as_bytes());
    let done = apply(&mac(), &config, &[def("a")]).unwrap();
    assert_eq!(done.added, ["a"]);
    let backup = done.backup.unwrap();
    assert_eq!(backup, config.with_file_name(BACKUP));
    assert!(!BACKUP.contains(':'));
    assert_eq!(fs::read_to_string(&backup).unwrap(), OLD);
    let new = fs::read_to_string(&config).unwrap();
    assert!(new.starts_with(OLD));
    assert!(new[OLD.len()..].starts_with("\n[sso-session corp]\n"));
    assert_eq!(names_in(config.parent().unwrap()), ["config", BACKUP]);
}

/// Two applies within one UTC second: the second copy gets `-1`, the first is kept.
#[test]
fn second_backup_in_the_same_second_keeps_the_first() {
    let (_home, config) = home();
    seed(&config, OLD.as_bytes());
    let first = apply(&mac(), &config, &[def("a")]).unwrap().backup.unwrap();
    let after_a = fs::read_to_string(&config).unwrap();
    let second = apply(&mac(), &config, &[def("a"), def("b")]).unwrap().backup.unwrap();
    assert_eq!(first, config.with_file_name(BACKUP));
    assert_eq!(second, config.with_file_name(format!("{BACKUP}-1")));
    // The name only: a Windows path has `:` after its drive letter.
    assert!(!second.file_name().unwrap().to_string_lossy().contains(':'));
    assert_eq!(fs::read_to_string(&first).unwrap(), OLD);
    assert_eq!(fs::read_to_string(&second).unwrap(), after_a);
}

#[test]
fn refused_plan_writes_nothing() {
    let (_home, config) = home();
    let old = "[DEFAULT]\naws_access_key_id = AKIAX\n";
    seed(&config, old.as_bytes());
    let before = fs::metadata(&config).unwrap().modified().unwrap();
    let done = apply(&mac(), &config, &[def("a")]).unwrap();
    assert!(done.added.is_empty());
    assert_eq!(done.backup, None);
    assert_eq!(fs::read_to_string(&config).unwrap(), old);
    assert_eq!(fs::metadata(&config).unwrap().modified().unwrap(), before);
    assert_eq!(names_in(config.parent().unwrap()), ["config"], "no backup, no temp");
}

#[test]
fn only_ticked_profiles_are_written() {
    let (_home, config) = home();
    let done = apply_file(&mac(), &config, &[def("a"), def("b")], &["b".to_string()], now(), "abcd1234").unwrap();
    assert_eq!(done.added, ["b"]);
    let text = fs::read_to_string(&config).unwrap();
    assert!(text.contains("[profile b]") && !text.contains("[profile a]"));
}

#[test]
fn file_changed_before_rename_is_recomputed() {
    let (_home, config) = home();
    seed(&config, OLD.as_bytes());
    let other = "[profile other]\nregion = x\n";
    let fs_ = Planted { other_writer: Some((config.clone(), other)), appends: AtomicUsize::new(1), ..Planted::default() };
    let done = apply(&io_with(fs_, Os::Mac), &config, &[def("a")]).unwrap();
    assert_eq!(done.added, ["a"]);
    let text = fs::read_to_string(&config).unwrap();
    assert!(text.starts_with(&format!("{OLD}{other}")), "{text}");
    assert_eq!(text.matches("[profile a]").count(), 1);
    assert_eq!(fs::read_to_string(done.backup.unwrap()).unwrap(), format!("{OLD}{other}"), "backup = the bytes replaced");
    assert_eq!(names_in(config.parent().unwrap()), ["config", BACKUP]);
}

#[test]
fn file_that_keeps_changing_fails_unchanged() {
    let (_home, config) = home();
    seed(&config, OLD.as_bytes());
    let other = "; touched\n";
    let fs_ = Planted { other_writer: Some((config.clone(), other)), appends: AtomicUsize::new(9), ..Planted::default() };
    let err = apply(&io_with(fs_, Os::Mac), &config, &[def("a")]).unwrap_err();
    assert_eq!(err.code, CHANGED);
    assert_eq!(fs::read_to_string(&config).unwrap(), format!("{OLD}{}", other.repeat(3)), "only the other writer's lines");
    assert_eq!(names_in(config.parent().unwrap()), ["config"], "no backup, no temp");
}

#[test]
fn held_file_on_windows_keeps_original_and_no_temp() {
    let (_home, config) = home();
    seed(&config, OLD.as_bytes());
    let planted = Arc::new(Planted { rename_fails: Some(32), ..Planted::default() });
    let io = Io { fs: planted.clone(), os: Os::Windows, gaps_ms: &[0, 0] };
    let err = apply(&io, &config, &[def("a")]).unwrap_err();
    assert_eq!(err.code, FILE_IN_USE);
    assert_eq!(planted.renames.load(Ordering::SeqCst), io.gaps_ms.len() + 1, "tried once per gap, then gave up");
    assert_eq!(fs::read_to_string(&config).unwrap(), OLD);
    assert_eq!(names_in(config.parent().unwrap()), ["config"], "no temp, no stray copy of the intact original");
}

#[test]
fn backup_failure_writes_nothing() {
    let (_home, config) = home();
    seed(&config, OLD.as_bytes());
    let err = apply(&io_with(Planted { backup_fails: true, ..Planted::default() }, Os::Mac), &config, &[def("a")])
        .unwrap_err();
    assert_eq!(err.code, "no_permission");
    assert_eq!(fs::read_to_string(&config).unwrap(), OLD);
    assert_eq!(names_in(config.parent().unwrap()), ["config"]);
}

#[test]
fn not_utf8_is_refused() {
    let (_home, config) = home();
    seed(&config, &[0xff, 0xfe, b'[', b'x', b']']);
    let err = apply(&mac(), &config, &[def("a")]).unwrap_err();
    assert_eq!(err.code, NOT_UTF8);
    assert_eq!(fs::read(&config).unwrap(), [0xff, 0xfe, b'[', b'x', b']']);
    assert_eq!(names_in(config.parent().unwrap()), ["config"]);
}

#[test]
fn crlf_file_without_final_newline_stays_crlf() {
    let (_home, config) = home();
    let old = "\u{feff}[profile keep]\r\nregion = x";
    seed(&config, old.as_bytes());
    apply(&mac(), &config, &[def("a")]).unwrap();
    let new = fs::read_to_string(&config).unwrap();
    assert!(new.starts_with(old));
    assert!(new[old.len()..].starts_with("\r\n\r\n[sso-session corp]\r\n"));
    assert!(!new.replace("\r\n", "").contains('\n'));
}

#[cfg(unix)]
#[test]
fn symlinked_config_updates_target_keeps_link() {
    let (home, config) = home();
    let real = home.path().join("dotfiles").join("aws-config");
    seed(&real, OLD.as_bytes());
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&real, &config).unwrap();
    let done = apply(&mac(), &config, &[def("a")]).unwrap();
    assert_eq!(fs::read_link(&config).unwrap(), real);
    assert!(fs::read_to_string(&real).unwrap().contains("[profile a]"));
    assert_eq!(done.backup.unwrap(), config.with_file_name(BACKUP), "backup beside the link");
    assert_eq!(names_in(real.parent().unwrap()), ["aws-config"], "no temp left beside the target");
}

#[cfg(unix)]
#[test]
fn dangling_link_is_refused() {
    let (home, config) = home();
    let real = home.path().join("gone");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&real, &config).unwrap();
    let err = apply(&mac(), &config, &[def("a")]).unwrap_err();
    assert_eq!(err.code, DANGLING_LINK);
    assert!(!real.exists());
    assert_eq!(names_in(config.parent().unwrap()), ["config"]);
}

#[cfg(unix)]
#[test]
fn backup_path_symlink_is_never_followed() {
    let (home, config) = home();
    seed(&config, OLD.as_bytes());
    let elsewhere = home.path().join("elsewhere");
    fs::write(&elsewhere, "keep me").unwrap();
    let link = config.with_file_name(BACKUP);
    std::os::unix::fs::symlink(&elsewhere, &link).unwrap();
    let backup = apply(&mac(), &config, &[def("a")]).unwrap().backup.unwrap();
    assert_eq!(backup, config.with_file_name(format!("{BACKUP}-1")), "the taken name is left alone");
    assert!(!fs::symlink_metadata(&backup).unwrap().file_type().is_symlink());
    assert_eq!(fs::read_to_string(&backup).unwrap(), OLD);
    assert_eq!(fs::read_link(&link).unwrap(), elsewhere);
    assert_eq!(fs::read_to_string(&elsewhere).unwrap(), "keep me");
}

#[cfg(unix)]
#[test]
fn new_files_are_owner_only() {
    let (_home, config) = home();
    seed(&config, OLD.as_bytes());
    let backup = apply(&mac(), &config, &[def("a")]).unwrap().backup.unwrap();
    assert_eq!(mode(&backup), 0o600);
}

#[cfg(unix)]
#[test]
fn existing_file_keeps_its_mode() {
    use std::os::unix::fs::PermissionsExt;
    let (_home, config) = home();
    seed(&config, OLD.as_bytes());
    fs::set_permissions(&config, fs::Permissions::from_mode(0o640)).unwrap();
    apply(&mac(), &config, &[def("a")]).unwrap();
    assert!(fs::read_to_string(&config).unwrap().contains("[profile a]"));
    assert_eq!(mode(&config), 0o640);
}

/// The preview only reads: its failures carry `read_*` codes, worded for a read in the UI, never
/// the write codes the apply answers with.
#[test]
fn preview_read_failures_use_read_codes() {
    let (_home, config) = home();
    assert_eq!(read_text(Os::Mac, &config).unwrap(), "", "missing file reads as empty");
    seed(&config, &[0xff, 0xfe]);
    assert_eq!(read_text(Os::Mac, &config).unwrap_err().code, "read_not_utf8");
    fs::remove_file(&config).unwrap();
    fs::create_dir(&config).unwrap();
    // A folder where the file should be: Windows refuses to open it (access denied), Unix gives
    // EISDIR. Either way a read code, never a write one.
    let folder = read_text(Os::Mac, &config).unwrap_err().code;
    assert!(folder.starts_with("read_") && folder.len() > "read_".len(), "{folder}");
    #[cfg(unix)]
    assert_eq!(folder, "read_other");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::remove_dir(&config).unwrap();
        seed(&config, OLD.as_bytes());
        fs::set_permissions(&config, fs::Permissions::from_mode(0o000)).unwrap();
        // Root reads anything: then there is no read failure to check.
        if fs::read(&config).is_err() {
            assert_eq!(read_text(Os::Mac, &config).unwrap_err().code, "read_no_permission");
        }
        fs::set_permissions(&config, fs::Permissions::from_mode(0o600)).unwrap();
    }
}
