//! Windows: who listens on a port, from `netstat -ano`, to name the owner when
//! a dev server's declared port is taken. Who the server is comes from the
//! processes holding its log (`dev_server_rm`), never from the port: any
//! program may listen there. The parser is pure (no `cfg`); only the runner is
//! Windows-only.

#![cfg_attr(not(windows), allow(dead_code))]

use std::collections::BTreeSet;

/// The port of `addr:port` / `[v6]:port`.
fn port_of(addr: &str) -> Option<u16> {
    addr.rsplit_once(':')?.1.parse().ok()
}

/// `netstat -ano` text → `(local port, pid)` of the listening TCP sockets
/// (IPv4 and IPv6). Listening is read from the foreign address (`*:0`), not
/// the state column, which Windows localizes.
pub(crate) fn parse_netstat_ano(text: &str) -> Vec<(u16, u32)> {
    let rows: BTreeSet<(u16, u32)> = text
        .lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() < 5 || !f[0].eq_ignore_ascii_case("tcp") || port_of(f[2]) != Some(0) {
                return None;
            }
            let pid: u32 = f[f.len() - 1].parse().ok()?;
            (pid != 0).then_some((port_of(f[1])?, pid))
        })
        .collect();
    rows.into_iter().collect()
}

#[cfg(windows)]
mod run {
    use crate::procs::HideConsole;
    use std::time::Duration;

    const NETSTAT_TIMEOUT: Duration = Duration::from_secs(5);

    /// `%SystemRoot%\System32\netstat.exe`, never one found on PATH.
    fn netstat() -> std::path::PathBuf {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        std::path::Path::new(&root).join("System32").join("netstat.exe")
    }

    async fn listening(proto: &str) -> Option<Vec<(u16, u32)>> {
        let out = tokio::process::Command::new(netstat())
            .hide_console()
            .args(["-ano", "-p", proto])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .output();
        let out = tokio::time::timeout(NETSTAT_TIMEOUT, out).await.ok()?.ok()?;
        out.status.success().then(|| super::parse_netstat_ano(&String::from_utf8_lossy(&out.stdout)))
    }

    /// Pids listening on `port`; `None` when netstat answers for neither IPv4 nor IPv6.
    pub(crate) async fn port_owners(port: u16) -> Option<Vec<u32>> {
        let (v4, v6) = tokio::join!(listening("TCP"), listening("TCPv6"));
        if v4.is_none() && v6.is_none() {
            return None;
        }
        let mut pids: Vec<u32> =
            v4.into_iter().chain(v6).flatten().filter(|(p, _)| *p == port).map(|(_, pid)| pid).collect();
        pids.sort_unstable();
        pids.dedup();
        Some(pids)
    }
}

#[cfg(windows)]
pub(crate) use run::port_owners;

#[cfg(test)]
mod tests {
    use super::*;

    const NETSTAT: &str = include_str!("dev_server_fixtures/netstat_ano.txt");

    #[test]
    fn reads_listening_ipv4_and_ipv6_rows_only() {
        let rows = parse_netstat_ano(NETSTAT);
        assert_eq!(rows, [(135, 1044), (3000, 8800), (5173, 7400), (8080, 6200)]);
        assert_eq!(parse_netstat_ano(&NETSTAT.replace('\n', "\r\n")), rows, "CRLF as netstat prints it");
        assert!(parse_netstat_ano("").is_empty());
    }
}
