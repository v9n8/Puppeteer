//! aws reads shell aliases from `<HOME>/.aws/cli/alias` (no env override),
//! and an alias can shadow any command (`[command s3]` `ls = !cmd`): anyone
//! who can write the user's home would turn an allowed `aws s3 ls` into a
//! command of their choosing that holds the injected keys. So every aws the
//! app starts gets a fresh owner-only home, removed when the call ends.
//!
//! A profile still uses the user's real AWS setup: the config, credentials
//! and `aws login` cache paths are set explicitly, and `.aws/sso` (the SSO
//! token cache has no env override) is a link to the real one. Never
//! `.aws/cli`: the alias path only crosses folders the app just made.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::Creds;

/// Under the data root.
const DIR: &str = "aws-home";
/// The data root is unset (tests, a failed start), as `cli_config` does.
const TEMP_DIR: &str = "puppeteer-aws-home";
/// Python's `expanduser` reads `USERPROFILE` on Windows, `HOME` elsewhere.
const HOME_KEYS: [&str; 2] = ["HOME", "USERPROFILE"];
/// The other Windows home pair: dropped, so nothing leads back to the real home.
pub const WINDOWS_HOME_PAIR: [&str; 2] = ["HOMEDRIVE", "HOMEPATH"];
const CONFIG_KEYS: [&str; 2] = ["AWS_CONFIG_FILE", "AWS_SHARED_CREDENTIALS_FILE"];
const LOGIN_CACHE_KEY: &str = "AWS_LOGIN_CACHE_DIRECTORY";
const NO_HOME: &str = "aws — no home folder for the AWS profile";
/// The startup sweep keeps homes this close to the app start: a coarse mtime
/// (FAT 2 s, HFS+ 1 s) must never round a live home below the cutoff.
const SWEEP_MARGIN: Duration = Duration::from_secs(10);

/// A fresh owner-only home for one aws call. Removed on drop.
pub struct AwsHome {
    dir: PathBuf,
    env: Vec<(String, String)>,
}

impl AwsHome {
    /// `HOME` / `USERPROFILE`, and for a profile its real config and cache paths.
    pub fn env(&self) -> &[(String, String)] {
        &self.env
    }

    /// For an aws the app spawns itself (its env is not built by `env::build`).
    pub fn apply(&self, cmd: &mut tokio::process::Command) {
        for key in WINDOWS_HOME_PAIR {
            cmd.env_remove(key);
        }
        cmd.envs(self.env.iter().map(|(k, v)| (k, v)));
    }
}

impl Drop for AwsHome {
    fn drop(&mut self) {
        // The sso link is removed as a link; the user's cache is left alone.
        if let Err(e) = fs::remove_dir_all(&self.dir) {
            if e.kind() != io::ErrorKind::NotFound {
                tracing::warn!("could not remove {}: {e}", self.dir.display());
            }
        }
    }
}

enum Mode<'a> {
    Keys,
    Profile { home: &'a Path, app_env: &'a [(String, String)] },
}

fn parent_dir() -> PathBuf {
    match crate::data_root::root_dir() {
        Ok(root) => root.join(DIR),
        Err(_) => std::env::temp_dir().join(TEMP_DIR),
    }
}

fn failed(e: io::Error) -> String {
    format!("aws — could not prepare an app-owned home ({})", e.kind())
}

/// aws: a fresh home for any credential; any other tool: none. `Err` = deny
/// reason: the call never falls back to the user's home.
pub fn for_grant(tool: &str, creds: &Creds) -> Result<Option<AwsHome>, String> {
    if tool != "aws" {
        return Ok(None);
    }
    for_grant_in(tool, creds, &parent_dir(), crate::home::home_dir().as_deref(), &super::app_env())
}

fn for_grant_in(
    tool: &str,
    creds: &Creds,
    parent: &Path,
    home: Option<&Path>,
    app_env: &[(String, String)],
) -> Result<Option<AwsHome>, String> {
    if tool != "aws" {
        return Ok(None);
    }
    // As `plan::inject_aws`: keys win over a profile name.
    let profile = match creds {
        Creds::Cloud { aws: Some(a), .. } => {
            !(a.access_key_id.is_some() && a.secret_access_key.is_some()) && a.profile_name.is_some()
        }
        _ => false,
    };
    let mode = match (profile, home) {
        (false, _) => Mode::Keys,
        (true, Some(home)) => Mode::Profile { home, app_env },
        (true, None) => return Err(NO_HOME.into()),
    };
    prepare_in(parent, &new_name(), &mode).map(Some).map_err(failed)
}

/// The app's own `aws configure export-credentials` (`cloud_token.rs`): a profile
/// home with the user's real `~/.aws/config` and `credentials` (an app-env
/// override of those is ignored there, as before).
pub fn for_export() -> Result<AwsHome, String> {
    let home = crate::home::home_dir().ok_or(NO_HOME)?;
    for_export_in(&parent_dir(), &home, super::app_env())
}

/// A `for_export` home under `parent` for another module's tests.
#[cfg(test)]
pub(crate) fn export_home_in(parent: &Path, home: &Path) -> AwsHome {
    for_export_in(parent, home, vec![]).unwrap()
}

fn for_export_in(parent: &Path, home: &Path, app_env: Vec<(String, String)>) -> Result<AwsHome, String> {
    let app_env: Vec<(String, String)> =
        app_env.into_iter().filter(|(k, _)| !CONFIG_KEYS.iter().any(|c| same_key(k, c))).collect();
    prepare_in(parent, &new_name(), &Mode::Profile { home, app_env: &app_env }).map_err(failed)
}

fn new_name() -> String {
    format!("aws-{}", uuid::Uuid::new_v4().simple())
}

fn same_key(k: &str, key: &str) -> bool {
    if cfg!(windows) {
        k.eq_ignore_ascii_case(key)
    } else {
        k == key
    }
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn private_dir_builder() -> fs::DirBuilder {
    let mut builder = fs::DirBuilder::new();
    // Not recursive: a folder already there is never reused.
    builder.recursive(false);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
}

fn prepare_in(parent: &Path, name: &str, mode: &Mode) -> io::Result<AwsHome> {
    let sso = match mode {
        Mode::Profile { home, .. } => Some(sso_target(home)?),
        Mode::Keys => None,
    };
    super::cli_config::ensure_private_dir(parent)?;
    let dir = parent.join(name);
    private_dir_builder().create(&dir)?;
    let env = HOME_KEYS.iter().map(|k| (k.to_string(), path_str(&dir))).collect();
    // From here a failure drops `out`, which removes the folder.
    let mut out = AwsHome { dir, env };
    if let (Mode::Profile { home, app_env }, Some(target)) = (mode, sso) {
        let aws = out.dir.join(".aws");
        private_dir_builder().create(&aws)?;
        link_dir(&target, &aws.join("sso"))?;
        let real = home.join(".aws");
        let paths = [
            (CONFIG_KEYS[0], real.join("config")),
            (CONFIG_KEYS[1], real.join("credentials")),
            (LOGIN_CACHE_KEY, real.join("login").join("cache")),
        ];
        for (key, default) in paths {
            let set = app_env.iter().find(|(k, v)| same_key(k, key) && !v.is_empty()).map(|(_, v)| v.clone());
            out.env.push((key.to_string(), set.unwrap_or_else(|| path_str(&default))));
        }
    }
    Ok(out)
}

/// The user's real SSO cache folder, to link. Created owner-only when missing
/// (as `aws sso login` would), so the link never dangles. Refused when it is,
/// holds, or sits inside `.aws/cli`.
fn sso_target(home: &Path) -> io::Result<PathBuf> {
    let refused = |why: &str| io::Error::new(io::ErrorKind::PermissionDenied, why.to_string());
    if !home.is_dir() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "home"));
    }
    let aws = home.join(".aws");
    let sso = aws.join("sso");
    if matches!(fs::symlink_metadata(&sso), Err(e) if e.kind() == io::ErrorKind::NotFound) {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&sso)?;
    }
    let target = fs::canonicalize(&sso)?;
    if !target.is_dir() {
        return Err(refused("sso is not a folder"));
    }
    let cli = match fs::canonicalize(aws.join("cli")) {
        Ok(cli) => cli,
        Err(_) => fs::canonicalize(&aws)?.join("cli"),
    };
    if cli.starts_with(&target) || target.starts_with(&cli) {
        return Err(refused("sso overlaps .aws/cli"));
    }
    Ok(target)
}

/// `Drop` is the only other cleanup, so a crash leaves homes behind. Run once
/// at app start: every home of this process is made later, and the app is
/// single-instance, so nothing older is live. Best effort, never fails.
pub fn sweep_stale(started: SystemTime) {
    let Some(cutoff) = cutoff_for(started) else { return };
    let mut parents = vec![std::env::temp_dir().join(TEMP_DIR)];
    if let Ok(root) = crate::data_root::root_dir() {
        parents.push(root.join(DIR));
    }
    let removed: usize = parents.iter().map(|p| sweep_in(p, cutoff)).sum();
    if removed > 0 {
        tracing::info!(event = "stale_aws_homes_swept", count = removed);
    }
}

fn cutoff_for(started: SystemTime) -> Option<SystemTime> {
    started.checked_sub(SWEEP_MARGIN)
}

/// Removes the `aws-*` folders directly under `parent` last changed before
/// `cutoff`; returns how many. Links and files are skipped, never followed.
fn sweep_in(parent: &Path, cutoff: SystemTime) -> usize {
    match fs::symlink_metadata(parent) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            tracing::debug!(event = "aws_home_sweep_skipped", path = %parent.display(), "no aws-home folder yet");
            return 0;
        }
        Err(e) => {
            tracing::warn!(event = "aws_home_sweep_failed", path = %parent.display(), kind = ?e.kind());
            return 0;
        }
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
            tracing::warn!(event = "aws_home_sweep_refused", path = %parent.display(), "not a folder");
            return 0;
        }
        Ok(_) => {}
    }
    let entries = match fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(e) => {
            tracing::warn!(event = "aws_home_sweep_failed", path = %parent.display(), kind = ?e.kind());
            return 0;
        }
    };
    let mut removed = 0;
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                tracing::warn!(event = "aws_home_sweep_failed", path = %parent.display(), kind = ?e.kind());
                continue;
            }
        };
        if !entry.file_name().to_str().is_some_and(|n| n.starts_with("aws-")) {
            continue;
        }
        let path = entry.path();
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) => {
                tracing::warn!(event = "aws_home_sweep_failed", path = %path.display(), kind = ?e.kind());
                continue;
            }
        };
        // `is_dir` is false for a symlink or a Windows junction: never followed.
        if !meta.file_type().is_dir() || !meta.modified().is_ok_and(|m| m < cutoff) {
            continue;
        }
        // The `.aws/sso` link inside is removed as a link, as in `Drop`.
        match fs::remove_dir_all(&path) {
            Ok(()) => removed += 1,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => tracing::warn!(event = "aws_home_sweep_failed", path = %path.display(), kind = ?e.kind()),
        }
    }
    removed
}

#[cfg(unix)]
fn link_dir(target: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

/// A symlink, or a junction when Windows refuses symlinks (Developer Mode
/// off); a folder is never copied. Neither working denies the call.
#[cfg(windows)]
fn link_dir(target: &Path, link: &Path) -> io::Result<()> {
    crate::commands::link_fallback::link(target, link).map_err(io::Error::other)
}

#[cfg(test)]
#[path = "aws_home_tests.rs"]
mod tests;
