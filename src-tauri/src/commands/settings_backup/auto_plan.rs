//! The rules of the automatic backup that need no I/O: when a run is due, the file names, which
//! files rotation may delete and how an OS error reads. Kept free of `#[cfg]` so the tests run
//! every OS branch on any machine, and on `std` + chrono only so a scratch crate can include it.

use chrono::{DateTime, NaiveDateTime, TimeDelta, Utc};
use std::io::ErrorKind;

const PREFIX: &str = "puppeteer-auto-";
const EXT: &str = ".puppeteer-backup";
const TEMP_EXT: &str = ".tmp";
/// UTC, so names sort in time order across a DST change; no `:` (Windows refuses it).
const STAMP: &str = "%Y%m%d-%H%M%SZ";
/// `YYYYMMDD-HHMMSSZ`.
const STAMP_LEN: usize = 16;
const RAND_LEN: usize = 8;
/// A temp file younger than this may belong to another computer writing the same folder.
const STALE_TEMP_AFTER: TimeDelta = TimeDelta::hours(1);
/// Gaps between the tries of a rename / delete a sync client or antivirus holds (5 tries, 1.5 s).
pub const RETRY_GAPS_MS: [u64; 4] = [100, 200, 400, 800];

pub const FOLDER_MISSING: &str = "folder_missing";
pub const NO_PERMISSION: &str = "no_permission";
pub const FILE_IN_USE: &str = "file_in_use";
pub const DISK_FULL: &str = "disk_full";
pub const OTHER: &str = "other";
pub const NO_FOLDER: &str = "no_folder";
pub const SECRET_STORE: &str = "secret_store";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interval {
    Daily,
    Weekly,
}

impl Interval {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "daily" => Some(Self::Daily),
            "weekly" => Some(Self::Weekly),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Daily => "daily",
            Self::Weekly => "weekly",
        }
    }

    fn every(self) -> TimeDelta {
        match self {
            Self::Daily => TimeDelta::hours(24),
            Self::Weekly => TimeDelta::days(7),
        }
    }
}

/// Whether a backup is due. A last run dated after `now` (the clock was set back) does not hold
/// it off; a long gap gives one run, not one per missed interval.
pub fn is_due(last: Option<DateTime<Utc>>, every: Interval, now: DateTime<Utc>) -> bool {
    last.is_none_or(|at| at > now || now - at >= every.every())
}

pub fn backup_name(now: DateTime<Utc>) -> String {
    format!("{PREFIX}{}{EXT}", now.format(STAMP))
}

/// Starts with `.` (hidden, and never matches the backup pattern); `rand8` keeps two writers apart.
pub fn temp_name(now: DateTime<Utc>, rand8: &str) -> String {
    format!(".{PREFIX}{}.{rand8}{TEMP_EXT}", now.format(STAMP))
}

fn parse_stamp(stamp: &str) -> Option<NaiveDateTime> {
    let b = stamp.as_bytes();
    let shape = b.len() == STAMP_LEN
        && b[8] == b'-'
        && b[15] == b'z'
        && b[..8].iter().chain(&b[9..15]).all(u8::is_ascii_digit);
    if !shape {
        return None;
    }
    NaiveDateTime::parse_from_str(&stamp[..15], "%Y%m%d-%H%M%S").ok()
}

/// The instant in an automatic backup's name, or `None` for any other name. Case-insensitive:
/// the macOS and Windows file systems are, and a sync client may change the case.
pub fn stamp_of(name: &str) -> Option<NaiveDateTime> {
    let lower = name.to_ascii_lowercase();
    parse_stamp(lower.strip_prefix(PREFIX)?.strip_suffix(EXT)?)
}

fn temp_stamp_of(name: &str) -> Option<NaiveDateTime> {
    let lower = name.to_ascii_lowercase();
    let rest = lower.strip_prefix('.')?.strip_prefix(PREFIX)?.strip_suffix(TEMP_EXT)?;
    let (stamp, rand) = rest.split_once('.')?;
    let hex = rand.len() == RAND_LEN && rand.bytes().all(|c| c.is_ascii_hexdigit());
    if !hex {
        return None;
    }
    parse_stamp(stamp)
}

/// A temp file a killed run left behind: our temp pattern and older than an hour.
pub fn is_stale_temp(name: &str, now: DateTime<Utc>) -> bool {
    temp_stamp_of(name).is_some_and(|at| now.naive_utc() - at >= STALE_TEMP_AFTER)
}

/// The automatic backups among `names` to delete so the newest `keep` remain, oldest first.
/// Ordered by the instant in the name, not the file time, which sync clients change.
pub fn to_prune(names: &[String], keep: usize) -> Vec<String> {
    let mut found: Vec<(NaiveDateTime, &String)> =
        names.iter().filter_map(|n| stamp_of(n).map(|at| (at, n))).collect();
    found.sort();
    let extra = found.len().saturating_sub(keep);
    found.into_iter().take(extra).map(|(_, n)| n.clone()).collect()
}

/// The OS whose error codes apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Mac,
    Windows,
    Linux,
}

/// `std::env::consts::OS` → [`Os`]; every Unix but macOS reads as Linux.
pub fn os_of(name: &str) -> Os {
    match name {
        "macos" => Os::Mac,
        "windows" => Os::Windows,
        _ => Os::Linux,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Failure {
    pub code: &'static str,
    /// Worth trying again in a moment: another program holds the file (Windows).
    pub retryable: bool,
}

/// What an I/O error means for the user. Raw OS codes, not the newer `ErrorKind` variants.
pub fn classify(kind: ErrorKind, raw: Option<i32>, os: Os) -> Failure {
    let fail = |code| Failure { code, retryable: false };
    let by_kind = || match kind {
        ErrorKind::NotFound => fail(FOLDER_MISSING),
        ErrorKind::PermissionDenied => fail(NO_PERMISSION),
        _ => fail(OTHER),
    };
    match (os, raw) {
        // ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION: a sync client, antivirus or an open
        // window holds the file.
        (Os::Windows, Some(32 | 33)) => Failure { code: FILE_IN_USE, retryable: true },
        // ERROR_ACCESS_DENIED: also what a held file gives a rename / delete, so it is retried,
        // but one that lasts is a real permission problem.
        (Os::Windows, Some(5)) => Failure { code: NO_PERMISSION, retryable: true },
        // ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND.
        (Os::Windows, Some(2 | 3)) => fail(FOLDER_MISSING),
        // ERROR_HANDLE_DISK_FULL, ERROR_DISK_FULL.
        (Os::Windows, Some(39 | 112)) => fail(DISK_FULL),
        (Os::Windows, _) => by_kind(),
        // ENOSPC; EDQUOT is 69 on macOS, 122 on Linux.
        (_, Some(28)) | (Os::Mac, Some(69)) | (Os::Linux, Some(122)) => fail(DISK_FULL),
        // EACCES, EPERM.
        (_, Some(13 | 1)) => fail(NO_PERMISSION),
        // ENOENT.
        (_, Some(2)) => fail(FOLDER_MISSING),
        _ => by_kind(),
    }
}

/// A failed run as the status shows it: a code the UI translates and the OS detail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub code: &'static str,
    pub detail: String,
}

impl Problem {
    pub fn new(code: &'static str, detail: impl Into<String>) -> Self {
        Self { code, detail: detail.into() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{FixedOffset, TimeZone};

    fn utc(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    fn well_formed(name: &str) -> bool {
        let b = name.as_bytes();
        name.len() == PREFIX.len() + STAMP_LEN + EXT.len()
            && name.starts_with(PREFIX)
            && name.ends_with(EXT)
            && b[PREFIX.len()..PREFIX.len() + 8].iter().all(u8::is_ascii_digit)
            && b[PREFIX.len() + 8] == b'-'
            && b[PREFIX.len() + 9..PREFIX.len() + 15].iter().all(u8::is_ascii_digit)
            && b[PREFIX.len() + 15] == b'Z'
    }

    #[test]
    fn names_are_utc_windows_safe_and_sort_in_time_order() {
        // Europe/Berlin leaves summer time on 2026-10-25: 02:30 local happens twice.
        let summer = FixedOffset::east_opt(2 * 3600).unwrap();
        let winter = FixedOffset::east_opt(3600).unwrap();
        let instants = [
            summer.with_ymd_and_hms(2026, 10, 25, 2, 30, 0).unwrap().with_timezone(&Utc),
            winter.with_ymd_and_hms(2026, 10, 25, 2, 10, 0).unwrap().with_timezone(&Utc),
            winter.with_ymd_and_hms(2026, 10, 25, 2, 40, 0).unwrap().with_timezone(&Utc),
        ];
        let names: Vec<String> = instants.iter().map(|&at| backup_name(at)).collect();
        assert_eq!(names[0], "puppeteer-auto-20261025-003000Z.puppeteer-backup");
        assert_eq!(names[1], "puppeteer-auto-20261025-011000Z.puppeteer-backup");
        for (name, at) in names.iter().zip(instants) {
            assert!(well_formed(name), "{name}");
            assert!(!name.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*']), "{name}");
            assert_eq!(stamp_of(name).map(|s| s.and_utc()), Some(at));
        }
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(sorted, names, "name order = time order");
    }

    #[test]
    fn a_temp_name_never_matches_the_backup_pattern() {
        let now = utc("2026-12-22T10:00:00Z");
        let temp = temp_name(now, "0a1b2c3d");
        assert_eq!(temp, ".puppeteer-auto-20261222-100000Z.0a1b2c3d.tmp");
        assert_eq!(stamp_of(&temp), None);
        assert!(to_prune(std::slice::from_ref(&temp), 0).is_empty());
        assert!(!temp.contains(':'));
    }

    #[test]
    fn to_prune_takes_only_well_formed_names_any_case() {
        let names: Vec<String> = [
            "PUPPETEER-AUTO-20261201-101010Z.PUPPETEER-BACKUP",
            "puppeteer-auto-foo.puppeteer-backup",
            "puppeteer-auto-20261201-101010Z.puppeteer-backup.tmp",
            "xpuppeteer-auto-20261201-101010Z.puppeteer-backup",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(to_prune(&names, 0), vec![names[0].clone()]);
        assert!(to_prune(&names, 1).is_empty(), "keep >= count returns nothing");
    }

    #[test]
    fn to_prune_drops_the_oldest_beyond_keep() {
        let names: Vec<String> = [
            "puppeteer-auto-20261203-000000Z.puppeteer-backup",
            "puppeteer-settings-2026-12-01.puppeteer-backup",
            "puppeteer-auto-20261201-000000Z.puppeteer-backup",
            "puppeteer-auto-20200101-000000Z (1).puppeteer-backup",
            "Puppeteer-Auto-20261202-000000z.puppeteer-backup",
            "puppeteer-auto-20261299-000000Z.puppeteer-backup",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(
            to_prune(&names, 1),
            vec![names[2].clone(), names[4].clone()],
            "oldest first; an impossible date, a conflict copy and a manual backup are never candidates"
        );
        assert!(to_prune(&names, 3).is_empty());
        assert!(to_prune(&names, 10).is_empty());
    }

    #[test]
    fn is_due_cases() {
        let now = utc("2026-12-22T12:00:00Z");
        let ago = |h: i64| Some(now - TimeDelta::hours(h));
        assert!(is_due(None, Interval::Daily, now), "never ran");
        assert!(!is_due(ago(23), Interval::Daily, now));
        assert!(is_due(ago(24), Interval::Daily, now), "exactly the interval");
        assert!(!is_due(ago(24 * 6), Interval::Weekly, now));
        assert!(is_due(ago(24 * 7), Interval::Weekly, now));
        assert!(is_due(Some(now + TimeDelta::hours(5)), Interval::Daily, now), "clock moved back");
        assert!(is_due(ago(24 * 30), Interval::Daily, now), "30 days overdue: one due check");
        assert!(!is_due(Some(now), Interval::Daily, now + TimeDelta::hours(1)), "no catch-up after the run");
    }

    #[test]
    fn intervals_parse_and_print() {
        for i in [Interval::Daily, Interval::Weekly] {
            assert_eq!(Interval::parse(i.as_str()), Some(i));
        }
        assert_eq!(Interval::parse("hourly"), None);
        assert_eq!(Interval::parse("Daily"), None);
    }

    #[test]
    fn only_our_old_temps_are_stale() {
        let now = utc("2026-12-22T12:00:00Z");
        let old = temp_name(now - TimeDelta::hours(2), "deadbeef");
        let fresh = temp_name(now - TimeDelta::minutes(10), "deadbeef");
        assert!(is_stale_temp(&old, now));
        assert!(is_stale_temp(&old.to_uppercase(), now));
        assert!(!is_stale_temp(&fresh, now), "may be another computer's write in progress");
        for other in [".DS_Store", ".dropbox", ".puppeteer-auto-20200101-000000Z.tmp", ".puppeteer-auto-20200101-000000Z.xyz12345.tmp", "puppeteer-auto-20200101-000000Z.deadbeef.tmp"] {
            assert!(!is_stale_temp(other, now), "{other}");
        }
    }

    #[test]
    fn os_names_map() {
        assert_eq!(os_of("macos"), Os::Mac);
        assert_eq!(os_of("windows"), Os::Windows);
        assert_eq!(os_of("linux"), Os::Linux);
        assert_eq!(os_of("freebsd"), Os::Linux);
    }

    #[test]
    fn windows_lock_errors_are_retryable_others_are_not() {
        use ErrorKind::*;
        let w = |raw| classify(PermissionDenied, Some(raw), Os::Windows);
        for raw in [32, 33] {
            assert_eq!(w(raw), Failure { code: FILE_IN_USE, retryable: true }, "{raw}");
        }
        assert_eq!(w(5), Failure { code: NO_PERMISSION, retryable: true }, "retried, then read as a permission problem");
        assert_eq!(classify(NotFound, Some(2), Os::Windows), Failure { code: FOLDER_MISSING, retryable: false });
        assert_eq!(classify(NotFound, Some(3), Os::Windows).code, FOLDER_MISSING);
        assert_eq!(classify(Other, Some(112), Os::Windows), Failure { code: DISK_FULL, retryable: false });
        assert_eq!(classify(Other, Some(39), Os::Windows).code, DISK_FULL);
        for os in [Os::Mac, Os::Linux] {
            assert_eq!(classify(PermissionDenied, Some(13), os), Failure { code: NO_PERMISSION, retryable: false });
            assert_eq!(classify(PermissionDenied, Some(1), os).code, NO_PERMISSION);
            assert_eq!(classify(Other, Some(28), os), Failure { code: DISK_FULL, retryable: false });
            assert_eq!(classify(NotFound, Some(2), os).code, FOLDER_MISSING);
            // Unix 5 is EIO, not a lock.
            assert_eq!(classify(Other, Some(5), os), Failure { code: OTHER, retryable: false });
        }
        assert_eq!(classify(Other, Some(69), Os::Mac).code, DISK_FULL);
        assert_eq!(classify(Other, Some(122), Os::Linux).code, DISK_FULL);
        assert_eq!(classify(Other, Some(122), Os::Mac).code, OTHER);
        assert_eq!(classify(NotFound, None, Os::Windows).code, FOLDER_MISSING);
        assert_eq!(classify(PermissionDenied, None, Os::Linux).code, NO_PERMISSION);
        assert!(!classify(Other, None, Os::Windows).retryable);
    }
}
