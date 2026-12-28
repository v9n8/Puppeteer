//! Linux without `lsof`: who writes a dev server's log, and who listens on its
//! port, read from `/proc`.
//!
//! The parsers and matchers are pure (no `cfg`), so the `/proc` text formats are
//! tested on every OS; only the walkers that read `/proc` are Linux-only.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};

/// `st` of a listening socket in `/proc/net/tcp{,6}`.
pub(crate) const TCP_LISTEN: u8 = 0x0A;

/// One row of `/proc/net/tcp` or `/proc/net/tcp6`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TcpRow {
    /// Parsed for completeness; a port's listeners are matched by port alone.
    #[allow(dead_code)]
    pub addr: IpAddr,
    pub port: u16,
    pub state: u8,
    pub inode: u64,
}

/// The kernel prints each 32-bit word of the address as a host-order number.
fn hex_words(hex: &str) -> Option<Vec<u8>> {
    if hex.is_empty() || !hex.len().is_multiple_of(8) || !hex.is_ascii() {
        return None;
    }
    let mut bytes = Vec::with_capacity(hex.len() / 2);
    for i in (0..hex.len()).step_by(8) {
        bytes.extend(u32::from_str_radix(&hex[i..i + 8], 16).ok()?.to_ne_bytes());
    }
    Some(bytes)
}

fn parse_local(field: &str) -> Option<(IpAddr, u16)> {
    let (addr, port) = field.split_once(':')?;
    let port = u16::from_str_radix(port, 16).ok()?;
    let bytes = hex_words(addr)?;
    let addr = match bytes.len() {
        4 => IpAddr::V4(Ipv4Addr::from(<[u8; 4]>::try_from(bytes).ok()?)),
        16 => IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(bytes).ok()?)),
        _ => return None,
    };
    Some((addr, port))
}

/// `/proc/net/tcp` / `tcp6` text → its rows; the header and short or garbled
/// lines are skipped.
pub(crate) fn parse_proc_net_tcp(text: &str) -> Vec<TcpRow> {
    text.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() < 10 || !f[0].ends_with(':') {
                return None;
            }
            let (addr, port) = parse_local(f[1])?;
            let state = u8::from_str_radix(f[3], 16).ok()?;
            let inode = f[9].parse().ok()?;
            Some(TcpRow { addr, port, state, inode })
        })
        .collect()
}

/// The inodes of the sockets listening on `port`.
pub(crate) fn listening_inodes(rows: &[TcpRow], port: u16) -> BTreeSet<u64> {
    rows.iter().filter(|r| r.state == TCP_LISTEN && r.port == port && r.inode != 0).map(|r| r.inode).collect()
}

/// `socket:[123]` (an fd link's text) → `123`.
pub(crate) fn socket_inode(link: &str) -> Option<u64> {
    link.strip_prefix("socket:[")?.strip_suffix(']')?.parse().ok()
}

/// Pids with an fd on one of `inodes`, from `(pid, fd link text)` pairs.
/// Never pid 1 or `me`.
pub(crate) fn pids_for_inodes(pairs: &[(u32, String)], inodes: &BTreeSet<u64>, me: u32) -> Vec<u32> {
    let pids: BTreeSet<u32> = pairs
        .iter()
        .filter(|(pid, link)| *pid > 1 && *pid != me && socket_inode(link).is_some_and(|i| inodes.contains(&i)))
        .map(|(pid, _)| *pid)
        .collect();
    pids.into_iter().collect()
}

/// Whether `/proc/<pid>/fdinfo/<fd>` text describes an fd open for writing
/// (`O_WRONLY` or `O_RDWR`); `flags` is octal.
pub(crate) fn fdinfo_writes(text: &str) -> bool {
    text.lines()
        .find_map(|l| l.strip_prefix("flags:"))
        .and_then(|f| u32::from_str_radix(f.trim(), 8).ok())
        .is_some_and(|flags| matches!(flags & 0o3, 1 | 2))
}

/// The link text of an fd on `log`: the path, or the path with ` (deleted)`
/// when the file was removed while the server still writes it.
fn is_log_link(link: &str, log: &str) -> bool {
    link.strip_suffix(" (deleted)").unwrap_or(link) == log
}

/// Pids writing `log`, from `(pid, fd link text, fdinfo text)` rows: a reader
/// such as `tail -f` is not one. Never pid 1 or `me`.
pub(crate) fn log_holders(rows: &[(u32, String, String)], log: &str, me: u32) -> Vec<u32> {
    let pids: BTreeSet<u32> = rows
        .iter()
        .filter(|(pid, link, info)| *pid > 1 && *pid != me && is_log_link(link, log) && fdinfo_writes(info))
        .map(|(pid, ..)| *pid)
        .collect();
    pids.into_iter().collect()
}

/// Pids writing each of `logs`, from one walk of every fd: `walk` lists
/// `(pid, fd path, link text)` and runs at most once, whatever the number of
/// logs; `read_info` reads the `fdinfo` of an fd on one of them. One answer per
/// log, as [`log_holders`].
pub(crate) fn writers_by_log(
    logs: &[String],
    walk: impl FnOnce() -> Vec<(u32, PathBuf, String)>,
    read_info: impl Fn(&Path) -> Option<String>,
    me: u32,
) -> Vec<Vec<u32>> {
    if logs.is_empty() {
        return Vec::new();
    }
    let rows: Vec<(u32, String, String)> = walk()
        .into_iter()
        .filter(|(_, _, link)| logs.iter().any(|log| is_log_link(link, log)))
        .filter_map(|(pid, fd, link)| {
            // fd/<n> → fdinfo/<n>
            let info = fd.parent()?.parent()?.join("fdinfo").join(fd.file_name()?);
            Some((pid, link, read_info(&info)?))
        })
        .collect();
    logs.iter().map(|log| log_holders(&rows, log, me)).collect()
}

#[cfg(target_os = "linux")]
mod walk {
    use std::path::{Path, PathBuf};

    /// Every readable `/proc/<pid>/fd/<n>`: `(pid, fd path, link text)`. A pid
    /// of another user (or one that exited meanwhile) is skipped.
    fn fd_links() -> Vec<(u32, PathBuf, String)> {
        let Ok(procs) = std::fs::read_dir("/proc") else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for proc_dir in procs.flatten() {
            let Some(pid) = proc_dir.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else {
                continue;
            };
            let Ok(fds) = std::fs::read_dir(proc_dir.path().join("fd")) else {
                continue;
            };
            for fd in fds.flatten() {
                if let Ok(target) = std::fs::read_link(fd.path()) {
                    out.push((pid, fd.path(), target.to_string_lossy().into_owned()));
                }
            }
        }
        out
    }

    /// The writers of each of `logs`, from one `/proc` walk. `None` only when
    /// this process cannot read its own fds (no `/proc`).
    pub(crate) fn log_writers_many(logs: &[PathBuf]) -> Option<Vec<Vec<u32>>> {
        std::fs::read_dir("/proc/self/fd").ok()?;
        let logs: Vec<String> = logs
            .iter()
            .map(|log| std::fs::canonicalize(log).unwrap_or_else(|_| log.clone()).to_string_lossy().into_owned())
            .collect();
        let read_info = |info: &Path| std::fs::read_to_string(info).ok();
        Some(super::writers_by_log(&logs, fd_links, read_info, std::process::id()))
    }

    /// Pids listening on `port`; `None` when `/proc/net/tcp*` cannot be read.
    pub(crate) fn port_owners(port: u16) -> Option<Vec<u32>> {
        let v4 = std::fs::read_to_string("/proc/net/tcp");
        let v6 = std::fs::read_to_string("/proc/net/tcp6");
        if v4.is_err() && v6.is_err() {
            return None;
        }
        let mut rows = super::parse_proc_net_tcp(&v4.unwrap_or_default());
        rows.extend(super::parse_proc_net_tcp(&v6.unwrap_or_default()));
        let inodes = super::listening_inodes(&rows, port);
        if inodes.is_empty() {
            return Some(Vec::new());
        }
        let pairs: Vec<(u32, String)> = fd_links().into_iter().map(|(pid, _, link)| (pid, link)).collect();
        Some(super::pids_for_inodes(&pairs, &inodes, std::process::id()))
    }
}

#[cfg(target_os = "linux")]
pub(crate) use walk::{log_writers_many, port_owners};

#[cfg(test)]
mod tests {
    use super::*;

    const TCP: &str = include_str!("dev_server_fixtures/proc_net_tcp.txt");
    const TCP6: &str = include_str!("dev_server_fixtures/proc_net_tcp6.txt");
    const FD_WRITE: &str = include_str!("dev_server_fixtures/fdinfo_write.txt");
    const FD_RDWR: &str = include_str!("dev_server_fixtures/fdinfo_readwrite.txt");
    const FD_READ: &str = include_str!("dev_server_fixtures/fdinfo_read.txt");

    fn v4(a: [u8; 4]) -> IpAddr {
        IpAddr::V4(Ipv4Addr::from(a))
    }

    // The fixtures are x86 / ARM text: little-endian words.
    #[test]
    fn reads_ipv4_rows_and_skips_header_and_garbage() {
        let rows = parse_proc_net_tcp(TCP);
        assert_eq!(
            rows,
            [
                TcpRow { addr: v4([127, 0, 0, 1]), port: 8080, state: TCP_LISTEN, inode: 41001 },
                TcpRow { addr: v4([0, 0, 0, 0]), port: 22, state: TCP_LISTEN, inode: 41002 },
                TcpRow { addr: v4([127, 0, 0, 1]), port: 8080, state: 0x01, inode: 41003 },
            ]
        );
    }

    #[test]
    fn reads_ipv6_loopback_and_mapped_rows() {
        let rows = parse_proc_net_tcp(TCP6);
        assert_eq!(rows.len(), 3, "{rows:?}");
        assert_eq!(rows[0].addr, "::1".parse::<IpAddr>().unwrap());
        assert_eq!((rows[0].port, rows[0].state, rows[0].inode), (5173, TCP_LISTEN, 42001));
        assert_eq!(rows[1].addr, "::ffff:127.0.0.1".parse::<IpAddr>().unwrap());
        assert_eq!(rows[1].port, 8080);
    }

    #[test]
    fn only_listening_sockets_count_for_a_port() {
        let mut rows = parse_proc_net_tcp(TCP);
        rows.extend(parse_proc_net_tcp(TCP6));
        assert_eq!(listening_inodes(&rows, 8080), BTreeSet::from([41001, 42002]));
        assert_eq!(listening_inodes(&rows, 5173), BTreeSet::from([42001]));
        assert!(listening_inodes(&rows, 3000).is_empty());
    }

    #[test]
    fn maps_socket_inodes_to_pids() {
        assert_eq!(socket_inode("socket:[41001]"), Some(41001));
        assert_eq!(socket_inode("pipe:[41001]"), None);
        assert_eq!(socket_inode("/tmp/socket:[1]"), None);
        let pairs: Vec<(u32, String)> = [
            (500, "socket:[41001]"),
            (500, "socket:[42002]"),
            (600, "socket:[99]"),
            (700, "/dev/null"),
            (1, "socket:[41001]"),
            (900, "socket:[41001]"),
        ]
        .into_iter()
        .map(|(p, l)| (p, l.to_string()))
        .collect();
        assert_eq!(pids_for_inodes(&pairs, &BTreeSet::from([41001, 42002]), 900), [500]);
    }

    #[test]
    fn fdinfo_flags_tell_writers_from_readers() {
        assert!(fdinfo_writes(FD_WRITE));
        assert!(fdinfo_writes(FD_RDWR));
        assert!(!fdinfo_writes(FD_READ));
        assert!(!fdinfo_writes("pos:\t0\n"));
        assert!(!fdinfo_writes("flags:\tnot-octal\n"));
    }

    // A list of several servers reads every fd once, not once per server, and
    // each answer is what the lookup of that log alone gives.
    #[test]
    fn one_walk_answers_every_log() {
        let base = "/home/me/app/.puppeteer/dev-servers";
        let logs: Vec<String> = ["web", "api", "docs"].iter().map(|n| format!("{base}/{n}.log")).collect();
        let links: Vec<(u32, PathBuf, String)> = [
            (100, "/proc/100/fd/1", logs[0].clone()),
            (100, "/proc/100/fd/2", logs[0].clone()),
            (200, "/proc/200/fd/1", logs[1].clone()),
            (300, "/proc/300/fd/3", logs[1].clone()),
            (400, "/proc/400/fd/1", "/dev/null".to_string()),
            (500, "/proc/500/fd/1", format!("{} (deleted)", logs[0])),
            (900, "/proc/900/fd/1", logs[2].clone()),
        ]
        .into_iter()
        .map(|(p, fd, l)| (p, PathBuf::from(fd), l))
        .collect();
        let walks = std::cell::Cell::new(0);
        let walk = || {
            walks.set(walks.get() + 1);
            links.clone()
        };
        let read = std::cell::RefCell::new(Vec::new());
        let read_info = |info: &Path| {
            read.borrow_mut().push(info.to_path_buf());
            Some(if info == Path::new("/proc/300/fdinfo/3") { FD_READ } else { FD_WRITE }.to_string())
        };
        let all = writers_by_log(&logs, walk, read_info, 900);
        assert_eq!(walks.get(), 1, "one walk for three logs");
        assert_eq!(all, [vec![100, 500], vec![200], vec![]]);
        assert!(!read.borrow().contains(&PathBuf::from("/proc/400/fdinfo/1")), "fdinfo read only for a log");
        for (log, want) in logs.iter().zip(&all) {
            let alone = writers_by_log(std::slice::from_ref(log), || links.clone(), read_info, 900);
            assert_eq!(&alone[0], want, "{log}");
        }
        let none = writers_by_log(&[], || -> Vec<(u32, PathBuf, String)> { panic!("no log, no walk") }, read_info, 900);
        assert!(none.is_empty());
    }

    #[test]
    fn log_holders_keep_writers_of_this_log_only() {
        let log = "/home/me/app/.puppeteer/dev-servers/web.log";
        let rows: Vec<(u32, String, String)> = [
            (100, log.to_string(), FD_WRITE),
            (200, log.to_string(), FD_READ),
            (300, format!("{log} (deleted)"), FD_RDWR),
            (400, format!("{log}.old"), FD_WRITE),
            (1, log.to_string(), FD_WRITE),
            (900, log.to_string(), FD_WRITE),
        ]
        .into_iter()
        .map(|(p, l, i)| (p, l, i.to_string()))
        .collect();
        assert_eq!(log_holders(&rows, log, 900), [100, 300]);
    }
}
