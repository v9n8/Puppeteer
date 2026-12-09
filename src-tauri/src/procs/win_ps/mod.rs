//! The Windows process snapshot and terminate behind `ps::snapshot` and
//! `procs::terminate_blocking` (their Unix arms run `ps` and send signals).
//!
//! Windows has no `ps` and no process groups. The snapshot walks the process
//! list and reads each process's creation time, rendered as the exact `lstart`
//! text `ps` prints, so the tracker's `(pid, start)` identity works unchanged.
//! `pgid` is the pid itself (every process leads its own "group"), and
//! terminating "group g" means the tree rooted at g, found through the parent
//! links of the same snapshot. The command is the image path: the command line
//! is only readable from the target's memory.
//!
//! Windows never re-parents a process and reuses pids freely, so a parent link
//! is kept only when that parent is listed and not younger than the child;
//! otherwise a tracked sidecar could "adopt" an unrelated process whose
//! long-dead parent had the same pid, and Stop would kill it. Before anything is
//! killed every victim is opened and its exact creation time re-checked on the
//! handle; while the handle is open the pid cannot be reused, so only the
//! process that passed the check can be hit.
//!
//! There is no graceful phase: a windowless console child cannot be asked to
//! exit, so Stop terminates, then waits. A requested group whose root has a Job
//! Object (`runs::process_tree`) is ended through the job, which also reaches
//! descendants the snapshot cannot link any more.
//!
//! Dev servers get no job (an app crash must leave them running, as on Unix).
//! Their Stop button ends every process holding the server's log as a tree
//! (`dev_server_rm`), so a grandchild whose parent died before Stop is still
//! reached while it holds the log. Known gap: one that closed the log is not;
//! the Processes screen still stops it by its own stamp.
//!
//! A sign-in CLI is stopped by [`cli_tree`] instead: by image name, so the
//! user's browser it opened is spared.

use super::ps::PsRow;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

pub(super) mod cli_tree;
#[cfg(windows)]
mod win;
#[cfg(windows)]
use win as os;

/// FILETIME ticks (100 ns) from 1601-01-01 to 1970-01-01, both UTC.
const UNIX_EPOCH_TICKS: u64 = 116_444_736_000_000_000;
const TICKS_PER_SEC: u64 = 10_000_000;

/// One process as the OS reports it, before any safety rule.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct RawProc {
    pub pid: u32,
    pub ppid: u32,
    /// Creation time in FILETIME ticks (UTC); `None` when it could not be read.
    pub created: Option<u64>,
    /// File name from the process list (`node.exe`).
    pub exe_name: String,
    /// Full image path, when the process could be queried.
    pub image: Option<String>,
    pub rss_bytes: u64,
    /// Kernel + user time in FILETIME ticks.
    pub cpu_ticks: u64,
    pub exited: bool,
}

/// A process that passed [`sanitize`]: a known creation time and a parent link
/// that can be trusted.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct WinProc {
    pub pid: u32,
    /// 0 when the parent is gone or the link cannot be trusted.
    pub ppid: u32,
    pub created: u64,
    /// [`stamp`] of `created`.
    pub start: String,
    pub command: String,
    pub rss_bytes: u64,
    pub cpu_ticks: u64,
    pub exited: bool,
}

/// A creation time as the `lstart` text `ps` prints in UTC, whitespace-normalized
/// ("Tue Oct 6 10:01:02 2026"). `None` before 1970.
pub(super) fn stamp(created: u64) -> Option<String> {
    let secs = created.checked_sub(UNIX_EPOCH_TICKS)? / TICKS_PER_SEC;
    let at = chrono::DateTime::from_timestamp(i64::try_from(secs).ok()?, 0)?;
    let text = at.format("%a %b %e %H:%M:%S %Y").to_string();
    Some(text.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// Lifetime average CPU use in percent, the Linux `ps %cpu` meaning (it may pass
/// 100 on several cores).
pub(super) fn cpu_percent(cpu_ticks: u64, created: u64, now: u64) -> f32 {
    match now.checked_sub(created) {
        Some(elapsed) if elapsed > 0 => (cpu_ticks as f64 / elapsed as f64 * 100.0) as f32,
        _ => 0.0,
    }
}

/// A nul-terminated UTF-16 buffer as text.
// Only the Windows shim reads UTF-16 names.
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn utf16_until_nul(buf: &[u16]) -> String {
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// The snapshot rules: drop a process whose creation time is unknown or later
/// than `taken_at`, or whose image is not the program the list named (either
/// way its pid was reused during the walk, so its row mixes two processes), and
/// keep a parent link only when that parent is listed and not younger than the
/// child.
pub(super) fn sanitize(raw: Vec<RawProc>, taken_at: u64) -> Vec<WinProc> {
    let kept: Vec<(RawProc, u64, String)> = raw
        .into_iter()
        .filter_map(|r| {
            let created = r.created.filter(|c| *c <= taken_at)?;
            let image_name = r.image.as_deref().and_then(|path| path.rsplit(['\\', '/']).next());
            let renamed = image_name.is_some_and(|name| {
                !name.is_empty() && !r.exe_name.is_empty() && !name.eq_ignore_ascii_case(&r.exe_name)
            });
            if renamed {
                return None;
            }
            let start = stamp(created)?;
            Some((r, created, start))
        })
        .collect();
    let born: HashMap<u32, u64> = kept.iter().map(|(r, created, _)| (r.pid, *created)).collect();
    kept.into_iter()
        .map(|(r, created, start)| {
            let parent_ok = r.ppid != r.pid && born.get(&r.ppid).is_some_and(|p| *p <= created);
            WinProc {
                pid: r.pid,
                ppid: if parent_ok { r.ppid } else { 0 },
                created,
                start,
                command: r.image.filter(|path| !path.is_empty()).unwrap_or(r.exe_name),
                rss_bytes: r.rss_bytes,
                cpu_ticks: r.cpu_ticks,
                exited: r.exited,
            }
        })
        .collect()
}

/// Sanitized processes as `ps` rows: `pgid` is the pid, and an exited process
/// (still held open by someone) reads as a zombie.
pub(super) fn to_rows(procs: &[WinProc], now: u64) -> Vec<PsRow> {
    procs
        .iter()
        .map(|p| PsRow {
            pid: p.pid,
            ppid: p.ppid,
            pgid: p.pid,
            start: p.start.clone(),
            rss_kb: p.rss_bytes / 1024,
            cpu: cpu_percent(p.cpu_ticks, p.created, now),
            stat: if p.exited { "Z".into() } else { String::new() },
            command: p.command.clone(),
        })
        .collect()
}

/// What one stop does, decided from one snapshot.
#[derive(Debug, PartialEq)]
pub(super) struct StopPlan {
    /// `(pid, created)` of every process to terminate.
    pub victims: Vec<(u32, u64)>,
    /// Requested groups whose root matched: ended through their job when they have one.
    pub roots: Vec<u32>,
    /// Requested pids that matched, the number the Unix arm reports.
    pub counted: usize,
}

/// The Unix identity rule — a requested pid matches when its stamp is empty or
/// equal; an exited process and the app itself never do — with "group g" read
/// as the tree rooted at g, taken only while g itself matched.
pub(super) fn plan_stop(procs: &[WinProc], pids: &[(u32, String)], groups: &[u32], me: u32) -> StopPlan {
    let live: Vec<&WinProc> = procs
        .iter()
        .filter(|p| !p.exited && p.pid != me)
        .filter(|p| pids.iter().any(|(pid, s)| *pid == p.pid && (s.is_empty() || *s == p.start)))
        .collect();
    let mut roots: Vec<u32> = Vec::new();
    for g in groups {
        if !roots.contains(g) && live.iter().any(|p| p.pid == *g) {
            roots.push(*g);
        }
    }
    let mut children: HashMap<u32, Vec<&WinProc>> = HashMap::new();
    for p in procs.iter().filter(|p| p.ppid != 0 && p.pid != me) {
        children.entry(p.ppid).or_default().push(p);
    }
    let mut seen: HashSet<u32> = live.iter().map(|p| p.pid).collect();
    let mut victims: Vec<(u32, u64)> = live.iter().map(|p| (p.pid, p.created)).collect();
    let mut stack = roots.clone();
    while let Some(parent) = stack.pop() {
        for c in children.get(&parent).into_iter().flatten() {
            if seen.insert(c.pid) {
                // An exited process keeps its pid while held open, so its
                // children are still reached through it.
                if !c.exited {
                    victims.push((c.pid, c.created));
                }
                stack.push(c.pid);
            }
        }
    }
    StopPlan { victims, roots, counted: live.len() }
}

/// What the snapshot and the stop need from the OS.
pub(super) trait StopOs {
    /// An open process whose pid cannot be reused while it lives.
    type Pin;
    /// The current time in FILETIME ticks.
    fn now(&self) -> u64;
    /// Every process, or `None` when the list could not be read whole.
    fn procs(&self) -> Option<Vec<RawProc>>;
    /// Open `pid` for terminate + wait if it is still the process created at
    /// `created`; `None` when it is gone or another process has the pid now.
    fn pin(&self, pid: u32, created: u64) -> Option<Self::Pin>;
    /// End the job made for `root`, if there is one. Whether it did.
    fn kill_job(&self, root: u32) -> bool;
    fn terminate(&self, pin: &Self::Pin);
    /// Wait until every pinned process has exited, at most `wait` in total.
    fn wait_gone(&self, pins: &[Self::Pin], wait: Duration);
}

pub(super) fn snapshot_with(os: &impl StopOs) -> Option<Vec<PsRow>> {
    let taken_at = os.now();
    let procs = sanitize(os.procs()?, taken_at);
    Some(to_rows(&procs, taken_at))
}

/// Stop `pids` and the trees of `groups`; returns how many requested pids matched.
pub(super) fn stop_with<O: StopOs>(
    os: &O,
    pids: &[(u32, String)],
    groups: &[u32],
    force: bool,
    wait: Duration,
    me: u32,
) -> usize {
    let taken_at = os.now();
    let Some(raw) = os.procs() else { return 0 };
    let plan = plan_stop(&sanitize(raw, taken_at), pids, groups, me);
    if plan.counted == 0 {
        return 0;
    }
    // Every victim is pinned before the first kill: a job or terminate frees
    // pids, and one reused right away must not be hit by a later step.
    let pinned: Vec<O::Pin> = plan.victims.iter().filter_map(|(pid, created)| os.pin(*pid, *created)).collect();
    for root in &plan.roots {
        os.kill_job(*root);
    }
    for pin in &pinned {
        os.terminate(pin);
    }
    if !force {
        os.wait_gone(&pinned, wait);
    }
    plan.counted
}

// Only the non-Unix arms of `ps::snapshot` and `procs::terminate_blocking`
// call these two.

/// Every process on the machine, or `None` when the list could not be read
/// whole (the caller keeps its previous view, as with `ps`).
#[cfg_attr(unix, allow(dead_code))]
pub(super) fn snapshot() -> Option<Vec<PsRow>> {
    snapshot_with(&os::Native)
}

/// Every process with its exact creation ticks ([`snapshot`] rounds them to
/// the second), to match a Restart Manager answer; `None` as [`snapshot`].
#[cfg_attr(unix, allow(dead_code))]
pub(super) fn procs_exact() -> Option<Vec<WinProc>> {
    let taken_at = os::Native.now();
    Some(sanitize(os::Native.procs()?, taken_at))
}

/// `procs::terminate_blocking` on Windows: no graceful phase (terminate, then
/// wait up to `wait` unless `force`). Returns how many requested pids matched.
#[cfg_attr(unix, allow(dead_code))]
pub(super) fn terminate_blocking(pids: &[(u32, String)], groups: &[u32], force: bool, wait: Duration) -> usize {
    stop_with(&os::Native, pids, groups, force, wait, std::process::id())
}

/// Off Windows there is nothing to read; a stub keeps the code above compiling
/// (and its core tested) on every OS. Nothing calls it there.
#[cfg(not(windows))]
mod os {
    use super::{RawProc, StopOs};
    use std::time::Duration;

    pub struct Native;

    impl StopOs for Native {
        type Pin = ();

        fn now(&self) -> u64 {
            0
        }

        fn procs(&self) -> Option<Vec<RawProc>> {
            None
        }

        fn pin(&self, _pid: u32, _created: u64) -> Option<()> {
            None
        }

        fn kill_job(&self, _root: u32) -> bool {
            false
        }

        fn terminate(&self, _pin: &()) {}

        fn wait_gone(&self, _pins: &[()], _wait: Duration) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const SEC: u64 = TICKS_PER_SEC;
    /// 2026-10-06T10:01:02Z, a Tuesday.
    const OCT_6: u64 = UNIX_EPOCH_TICKS + 1_791_280_862 * SEC;
    const STALE: &str = "Mon Jan 1 00:00:00 2001";

    fn raw(pid: u32, ppid: u32, created: u64) -> RawProc {
        RawProc { pid, ppid, created: Some(created), exe_name: format!("p{pid}.exe"), ..RawProc::default() }
    }

    /// A sanitized process created `pid` seconds after [`OCT_6`].
    fn win(pid: u32, ppid: u32) -> WinProc {
        let created = OCT_6 + u64::from(pid) * SEC;
        WinProc {
            pid,
            ppid,
            created,
            start: stamp(created).unwrap(),
            command: String::new(),
            rss_bytes: 0,
            cpu_ticks: 0,
            exited: false,
        }
    }

    fn pids_of(victims: &[(u32, u64)]) -> Vec<u32> {
        let mut pids: Vec<u32> = victims.iter().map(|(p, _)| *p).collect();
        pids.sort_unstable();
        pids
    }

    #[test]
    fn stamp_matches_ps_lstart_format() {
        let s = stamp(OCT_6 + 9_999_999).unwrap();
        assert_eq!(s, "Tue Oct 6 10:01:02 2026", "one space before a one-digit day, sub-second dropped");
        assert_eq!(super::super::ps::start_to_rfc3339(&s).as_deref(), Some("2026-10-06T10:01:02+00:00"));
        assert_eq!(stamp(OCT_6 + 20 * 86_400 * SEC).as_deref(), Some("Mon Oct 26 10:01:02 2026"));
        assert_eq!(stamp(UNIX_EPOCH_TICKS - 1), None);
        assert_eq!(stamp(0), None);
    }

    #[test]
    fn cpu_is_the_lifetime_average() {
        assert!((cpu_percent(5 * SEC, OCT_6, OCT_6 + 10 * SEC) - 50.0).abs() < 1e-4);
        assert!((cpu_percent(30 * SEC, OCT_6, OCT_6 + 10 * SEC) - 300.0).abs() < 1e-3, "several cores");
        assert_eq!(cpu_percent(5 * SEC, OCT_6, OCT_6), 0.0);
        assert_eq!(cpu_percent(5 * SEC, OCT_6, OCT_6 - SEC), 0.0);
    }

    #[test]
    fn sanitize_drops_unreadable_and_late_rows() {
        let taken = OCT_6 + 100 * SEC;
        let unreadable = RawProc { created: None, ..raw(4, 0, 0) };
        let rows = sanitize(
            vec![raw(10, 0, OCT_6), unreadable, raw(11, 0, taken + 1), raw(12, 0, taken), raw(13, 0, 5)],
            taken,
        );
        let pids: Vec<u32> = rows.iter().map(|p| p.pid).collect();
        assert_eq!(pids, [10, 12], "unknown, later-than-snapshot and pre-1970 creation times are dropped");
        assert_eq!(rows[0].start, "Tue Oct 6 10:01:02 2026");
        assert_eq!(rows[0].created, OCT_6);
    }

    #[test]
    fn sanitize_drops_a_row_whose_program_changed() {
        let mut same = raw(10, 0, OCT_6);
        same.image = Some(r"C:\Tools\P10.EXE".into());
        let mut reused = raw(11, 0, OCT_6);
        reused.image = Some(r"C:\Windows\explorer.exe".into());
        let rows = sanitize(vec![same, reused], OCT_6 + SEC);
        let pids: Vec<u32> = rows.iter().map(|p| p.pid).collect();
        assert_eq!(pids, [10], "the list named another program: the pid was reused before it was opened");
    }

    #[test]
    fn sanitize_cuts_stale_parent_links() {
        let rows = sanitize(
            vec![
                raw(1, 0, OCT_6),
                raw(2, 1, OCT_6 + SEC),     // a real child: kept
                raw(3, 9, OCT_6 + SEC),     // parent not listed
                raw(4, 5, OCT_6 + SEC),     // 5 is younger: it took the dead parent's pid
                raw(5, 0, OCT_6 + 2 * SEC), //
                raw(6, 6, OCT_6 + SEC),     // its own parent
                raw(7, 1, OCT_6),           // created in the same tick: kept
            ],
            OCT_6 + 10 * SEC,
        );
        let links: Vec<(u32, u32)> = rows.iter().map(|p| (p.pid, p.ppid)).collect();
        assert_eq!(links, [(1, 0), (2, 1), (3, 0), (4, 0), (5, 0), (6, 0), (7, 1)]);
    }

    #[test]
    fn rows_map_onto_psrow() {
        let mut a = raw(10, 0, OCT_6);
        a.exe_name = "node.exe".into();
        a.image = Some(r"C:\Program Files\nodejs\node.exe".into());
        a.rss_bytes = 4096 * 1024 + 1023;
        a.cpu_ticks = 2 * SEC;
        let mut b = raw(11, 10, OCT_6 + SEC);
        b.exited = true;
        let mut c = raw(12, 10, OCT_6 + SEC);
        c.image = Some(String::new());
        let now = OCT_6 + 4 * SEC;
        let rows = to_rows(&sanitize(vec![a, b, c], now), now);
        assert_eq!(
            rows[0],
            PsRow {
                pid: 10,
                ppid: 0,
                pgid: 10,
                start: "Tue Oct 6 10:01:02 2026".into(),
                rss_kb: 4096,
                cpu: 50.0,
                stat: String::new(),
                command: r"C:\Program Files\nodejs\node.exe".into(),
            }
        );
        assert_eq!((rows[1].pid, rows[1].ppid, rows[1].pgid), (11, 10, 11));
        assert_eq!(rows[1].command, "p11.exe", "no image path: the list's file name");
        assert!(rows[1].is_zombie() && !rows[0].is_zombie());
        assert_eq!(rows[2].command, "p12.exe", "an empty image path falls back too");
    }

    #[test]
    fn plan_matches_identity_like_unix() {
        let mut exited = win(14, 0);
        exited.exited = true;
        let procs = vec![win(10, 0), win(11, 0), win(12, 0), win(13, 0), exited];
        let requested = vec![
            (10, String::new()),     // registered, not sampled yet: trusted
            (11, win(11, 0).start),  // same stamp
            (12, STALE.to_string()), // another process has the pid now
            (13, String::new()),     // the app itself
            (14, String::new()),     // exited
            (15, String::new()),     // not running
        ];
        let plan = plan_stop(&procs, &requested, &[], 13);
        assert_eq!(plan.counted, 2);
        assert_eq!(plan.victims, [(10, win(10, 0).created), (11, win(11, 0).created)]);
        assert!(plan.roots.is_empty());
    }

    #[test]
    fn plan_walks_only_live_groups() {
        let mut exited = win(14, 11);
        exited.exited = true;
        let procs = vec![
            win(10, 0),
            win(11, 10),
            win(12, 11),
            win(13, 10), // the app: never a victim
            exited,      // walked through, not a victim
            win(15, 14),
            win(20, 0),
            win(21, 20), // 20 matched but its group was not requested
            win(30, 0),
            win(31, 30), // 30's stamp does not match
            win(41, 40), // 40 is not running
        ];
        let requested = vec![(10, String::new()), (20, String::new()), (30, STALE.to_string()), (40, String::new())];
        let plan = plan_stop(&procs, &requested, &[10, 10, 30, 40], 13);
        assert_eq!(plan.roots, [10]);
        assert_eq!(pids_of(&plan.victims), [10, 11, 12, 15, 20]);
        assert_eq!(plan.counted, 2);

        let one = plan_stop(&procs, &[(10, String::new())], &[], 13);
        assert!(one.roots.is_empty(), "stopping one process never takes its tree");
        assert_eq!(pids_of(&one.victims), [10]);

        let cycle = vec![win(50, 51), win(51, 50)];
        let plan = plan_stop(&cycle, &[(50, String::new())], &[50], 0);
        assert_eq!(pids_of(&plan.victims), [50, 51]);
    }

    #[derive(Default)]
    struct FakeOs {
        procs: Option<Vec<RawProc>>,
        /// Pids whose process changed between the snapshot and the pin.
        recycled: Vec<u32>,
        calls: RefCell<Vec<String>>,
    }

    impl FakeOs {
        fn with(procs: Vec<RawProc>) -> Self {
            Self { procs: Some(procs), ..Self::default() }
        }

        fn log(&self, call: String) {
            self.calls.borrow_mut().push(call);
        }

        fn calls(&self) -> Vec<String> {
            self.calls.borrow().clone()
        }
    }

    impl StopOs for FakeOs {
        type Pin = u32;

        fn now(&self) -> u64 {
            self.log("now".into());
            OCT_6 + 100 * SEC
        }

        fn procs(&self) -> Option<Vec<RawProc>> {
            self.log("procs".into());
            self.procs.clone()
        }

        fn pin(&self, pid: u32, _created: u64) -> Option<u32> {
            self.log(format!("pin {pid}"));
            (!self.recycled.contains(&pid)).then_some(pid)
        }

        fn kill_job(&self, root: u32) -> bool {
            self.log(format!("job {root}"));
            true
        }

        fn terminate(&self, pin: &u32) {
            self.log(format!("terminate {pin}"));
        }

        fn wait_gone(&self, pins: &[u32], wait: Duration) {
            self.log(format!("wait {pins:?} {}ms", wait.as_millis()));
        }
    }

    fn tree() -> Vec<RawProc> {
        vec![raw(10, 0, OCT_6), raw(11, 10, OCT_6 + SEC), raw(12, 11, OCT_6 + 2 * SEC)]
    }

    const WAIT: Duration = Duration::from_millis(1500);

    #[test]
    fn stop_pins_every_victim_before_killing() {
        let os = FakeOs { recycled: vec![11], ..FakeOs::with(tree()) };
        assert_eq!(stop_with(&os, &[(10, String::new())], &[10], false, WAIT, 1), 1);
        assert_eq!(
            os.calls(),
            ["now", "procs", "pin 10", "pin 11", "pin 12", "job 10", "terminate 10", "terminate 12", "wait [10, 12] 1500ms"],
            "11 changed hands after the snapshot: never terminated"
        );
    }

    #[test]
    fn force_does_not_wait_and_one_pid_takes_no_job() {
        let os = FakeOs::with(tree());
        assert_eq!(stop_with(&os, &[(11, String::new())], &[], true, WAIT, 1), 1);
        assert_eq!(os.calls(), ["now", "procs", "pin 11", "terminate 11"]);
    }

    #[test]
    fn nothing_matched_touches_nothing() {
        let os = FakeOs::with(tree());
        assert_eq!(stop_with(&os, &[(10, STALE.into()), (99, String::new())], &[10], false, WAIT, 1), 0);
        assert_eq!(os.calls(), ["now", "procs"]);

        let unreadable = FakeOs::default();
        assert_eq!(stop_with(&unreadable, &[(10, String::new())], &[10], false, WAIT, 1), 0);
        assert_eq!(unreadable.calls(), ["now", "procs"]);
    }

    #[test]
    fn snapshot_with_applies_the_rules() {
        let late = raw(11, 10, OCT_6 + 200 * SEC);
        let unreadable = RawProc { created: None, ..raw(4, 0, 0) };
        let os = FakeOs::with(vec![raw(10, 0, OCT_6), unreadable, late]);
        let rows = snapshot_with(&os).unwrap();
        assert_eq!(rows.iter().map(|r| r.pid).collect::<Vec<_>>(), [10]);
        assert_eq!(snapshot_with(&FakeOs::default()), None, "no partial list");
    }

    #[test]
    fn utf16_until_nul_stops_at_the_first_nul() {
        let buf: Vec<u16> = "node.exe\0junk".encode_utf16().collect();
        assert_eq!(utf16_until_nul(&buf), "node.exe");
        let full: Vec<u16> = "abc".encode_utf16().collect();
        assert_eq!(utf16_until_nul(&full), "abc");
        assert_eq!(utf16_until_nul(&[0xD800, 0x41, 0]), "\u{FFFD}A");
    }
}
