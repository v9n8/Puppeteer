//! Appends the backup's missing AWS profile sections to `~/.aws/config`: one write of the old
//! bytes plus the new sections to a temp file beside the real file, then a rename. The old file
//! is copied aside first. Blocking calls: run it in `spawn_blocking`. Uses `std`, `chrono`,
//! `tracing`, the pure rules of [`crate::commands::aws_profile_import`] and the automatic
//! backup's file layer only, so a scratch crate can include it to check the Windows / Linux build.

use super::super::auto::auto_fs::Io;
use super::super::auto::auto_plan::{classify, Os, Problem, NO_PERMISSION, OTHER};
use crate::commands::aws_profile_import::{plan_append, render_append, AwsProfileDef};
use chrono::{DateTime, Utc};
use std::fs::{Metadata, Permissions};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[cfg(test)]
#[path = "aws_profiles_fs_tests.rs"]
mod tests;

/// The file kept changing between the read and the rename.
pub const CHANGED: &str = "changed";
pub const NOT_UTF8: &str = "not_utf8";
/// Read failures of the preview, which writes nothing: their own codes, so the UI never words a
/// failed read as a failed write.
pub const READ_NOT_UTF8: &str = "read_not_utf8";
pub const READ_NO_PERMISSION: &str = "read_no_permission";
pub const READ_OTHER: &str = "read_other";
/// `~/.aws/config` is a symlink to nothing.
pub const DANGLING_LINK: &str = "dangling_link";
/// Reads of a file another writer keeps changing before this gives up.
const TRIES: usize = 3;
/// Names tried for the copy of the old file within one second before giving up.
const BACKUP_NAMES: usize = 100;

/// What a write left to report.
#[derive(Debug, Default)]
pub struct Applied {
    /// The profiles appended, in the order written.
    pub added: Vec<String>,
    /// The copy of the old file, when there was one.
    pub backup: Option<PathBuf>,
}

/// The file as read once; `None` when it does not exist yet.
#[derive(Debug)]
struct Snapshot {
    bytes: Vec<u8>,
    len: u64,
    modified: Option<SystemTime>,
    permissions: Permissions,
}

impl Snapshot {
    fn of(bytes: Vec<u8>, meta: &Metadata) -> Self {
        Self { bytes, len: meta.len(), modified: meta.modified().ok(), permissions: meta.permissions() }
    }

    fn same_as(&self, other: &Snapshot) -> bool {
        self.len == other.len && self.modified == other.modified && self.bytes == other.bytes
    }
}

fn problem(io: &Io, e: &io::Error, path: &Path) -> Problem {
    io.problem(e, &path.display().to_string())
}

/// Append the profiles of `incoming` that are in `names` and would be added to `config`.
/// `now` names the copy of the old file; `rand8` makes the temp file name unique.
pub fn apply_file(
    io: &Io,
    config: &Path,
    incoming: &[AwsProfileDef],
    names: &[String],
    now: DateTime<Utc>,
    rand8: &str,
) -> Result<Applied, Problem> {
    let target = real_file(io, config)?;
    let dir = match target.parent() {
        Some(dir) => dir.to_path_buf(),
        None => return Err(Problem::new(OTHER, target.display().to_string())),
    };
    for attempt in 0..TRIES {
        let snap = read(io, &target)?;
        let old: &[u8] = snap.as_ref().map_or(&[][..], |s| &s.bytes[..]);
        let text = std::str::from_utf8(old).map_err(|_| Problem::new(NOT_UTF8, target.display().to_string()))?;
        let plan = plan_append(text, incoming, Some(names));
        let tail = render_append(text, &plan);
        if tail.is_empty() {
            return Ok(Applied::default());
        }
        if snap.is_none() {
            make_dir(&dir).map_err(|e| problem(io, &e, &dir))?;
        }
        let temp = dir.join(format!(".config.puppeteer-{rand8}-{attempt}.tmp"));
        let data = [old, tail.as_bytes()].concat();
        if let Err(e) = io.fs.write_new(&temp, &data) {
            // Someone else's file of that name: not ours to remove.
            if e.kind() != ErrorKind::AlreadyExists {
                remove_temp(io, &temp);
            }
            return Err(problem(io, &e, &temp));
        }
        // On the temp file now, so nothing but the backup sits between the re-read and the rename.
        if let Some(snap) = &snap {
            if let Err(e) = keep_permissions(io.os, &snap.permissions, &temp) {
                remove_temp(io, &temp);
                return Err(problem(io, &e, &temp));
            }
        }
        // Another writer got in since the read: start again from its bytes.
        let unchanged = match (&snap, read(io, &target)) {
            (None, Ok(None)) => true,
            (Some(a), Ok(Some(b))) => a.same_as(&b),
            _ => false,
        };
        if !unchanged {
            remove_temp(io, &temp);
            continue;
        }
        let saved = match snap.as_ref().map(|snap| backup(io, config, now, &snap.bytes)).transpose() {
            Ok(saved) => saved,
            Err(p) => {
                remove_temp(io, &temp);
                return Err(p);
            }
        };
        if let Err(e) = io.retry(|| io.fs.rename(&temp, &target)) {
            remove_temp(io, &temp);
            // The original is intact, so this run's copy of it would only be a stray file.
            if let Some(copy) = &saved {
                remove_temp(io, copy);
            }
            return Err(problem(io, &e, &target));
        }
        let added = plan.profiles_to_add.iter().map(|p| p.name.clone()).collect();
        return Ok(Applied { added, backup: saved });
    }
    Err(Problem::new(CHANGED, target.display().to_string()))
}

/// `config`'s text for the preview (follows a symlink); a missing file reads as empty.
pub fn read_text(os: Os, config: &Path) -> Result<String, Problem> {
    match std::fs::read(config) {
        Ok(bytes) => String::from_utf8(bytes).map_err(|_| Problem::new(READ_NOT_UTF8, config.display().to_string())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(e) => {
            let code = match classify(e.kind(), e.raw_os_error(), os).code {
                NO_PERMISSION => READ_NO_PERMISSION,
                _ => READ_OTHER,
            };
            Err(Problem::new(code, format!("{}: {e}", config.display())))
        }
    }
}

/// The file to rewrite: `config` itself, or the file it links to, so the link stays a link.
fn real_file(io: &Io, config: &Path) -> Result<PathBuf, Problem> {
    match std::fs::symlink_metadata(config) {
        Ok(meta) if meta.file_type().is_symlink() => std::fs::canonicalize(config).map_err(|e| match e.kind() {
            ErrorKind::NotFound => Problem::new(DANGLING_LINK, config.display().to_string()),
            _ => problem(io, &e, config),
        }),
        _ => Ok(config.to_path_buf()),
    }
}

fn read(io: &Io, path: &Path) -> Result<Option<Snapshot>, Problem> {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(problem(io, &e, path)),
    };
    let bytes = std::fs::read(path).map_err(|e| problem(io, &e, path))?;
    Ok(Some(Snapshot::of(bytes, &meta)))
}

/// `~/.aws`, owner-only on Unix like the AWS CLI makes it.
fn make_dir(dir: &Path) -> io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)
}

/// The rewritten file keeps the mode the user gave the old one (the temp file starts
/// owner-only). Unix only: on Windows the read-only flag would block the rename, and access
/// comes from the folder's ACL.
fn keep_permissions(os: Os, old: &Permissions, temp: &Path) -> io::Result<()> {
    match os {
        Os::Windows => Ok(()),
        _ => std::fs::set_permissions(temp, old.clone()),
    }
}

/// Copy `bytes` (the old file as read) to `<config>.puppeteer-backup-<UTC stamp>` beside
/// `config`, owner-only. The name is taken only when free (`create_new`, which never follows a
/// symlink); a taken one, an earlier backup of the same second included, gets `-1`, `-2`… so no
/// copy is ever replaced and nothing is written through a link.
fn backup(io: &Io, config: &Path, now: DateTime<Utc>, bytes: &[u8]) -> Result<PathBuf, Problem> {
    let name = config.file_name().map_or("config".into(), |n| n.to_string_lossy());
    let base = format!("{name}.puppeteer-backup-{}", now.format("%Y%m%d-%H%M%SZ"));
    for n in 0..BACKUP_NAMES {
        let path = config.with_file_name(if n == 0 { base.clone() } else { format!("{base}-{n}") });
        match io.fs.write_new(&path, bytes) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => {
                // A partial copy is ours: it was created by this call.
                remove_temp(io, &path);
                return Err(problem(io, &e, &path));
            }
        }
    }
    Err(Problem::new(OTHER, config.with_file_name(format!("{base}-{BACKUP_NAMES}")).display().to_string()))
}

/// Remove a file this run created (temp file, copy of the old file). One left behind is
/// owner-only; it is only logged.
fn remove_temp(io: &Io, temp: &Path) {
    if let Err(e) = io.remove(temp) {
        let code = classify(e.kind(), e.raw_os_error(), io.os).code;
        tracing::warn!(event = "aws_profile_temp_left", code);
    }
}
