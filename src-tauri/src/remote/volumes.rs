//! Which mounted volumes a remote desktop may reach, per OS (used by
//! [`crate::remote::fs_policy`]).
//!
//! - macOS: everything below `/Volumes`.
//! - Linux (and the other Unixes): below `/media/<user>`, `/run/media/<user>`
//!   (this user only; none when the user is unknown) and `/mnt` (not under WSL,
//!   where `/mnt/c` is the Windows system drive).
//! - Windows: each local drive root (`D:\`) but the system drive and HOME's
//!   drive (they hold Windows and every user's home); never a network drive,
//!   a `subst` drive, a UNC or device path.
//!
//! The rules are pure: the OS and the environment come in as values, and paths
//! are text, so every OS is pinned by tests on any host (`std::path` parses
//! `C:\` only on Windows). The `*_here` shims read this machine.

use std::path::{Path, PathBuf};

use crate::runs::bin_locations::{current_os, Os};

/// Where macOS mounts external / network volumes. The boot volume's entry
/// there is a symlink to `/`, resolved (and so not matched) before the check.
pub(crate) const MAC_VOLUMES: &str = "/Volumes";

/// What the volume rules need to know about this machine.
#[derive(Debug, Clone)]
pub(crate) struct Machine {
    pub os: Os,
    /// Linux: the user name, when it is one plain path component.
    pub user: Option<String>,
    /// Windows: upper-case; `C` when `%SystemDrive%` is unset or malformed.
    pub system_drive: char,
    /// Windows: the drive of `%SystemRoot%` (else `%windir%`), refused too when
    /// `%SystemDrive%` is missing or differs.
    pub windows_drive: Option<char>,
    /// Windows: HOME's drive letter.
    pub home_drive: Option<char>,
    /// Linux: running under WSL.
    pub wsl: bool,
}

impl Machine {
    /// `env` gives a variable; `home` is HOME as text.
    pub(crate) fn from_env(os: Os, env: &dyn Fn(&str) -> Option<String>, home: Option<&str>) -> Machine {
        let linux = os == Os::Linux;
        let windows = os == Os::Windows;
        // `$USER` first; an odd value is not replaced by `$LOGNAME` (doubt → refuse).
        let user = env("USER").filter(|v| !v.is_empty()).or_else(|| env("LOGNAME"));
        Machine {
            os,
            user: user.filter(|u| linux && is_plain_component(u)),
            system_drive: env("SystemDrive").and_then(|v| bare_drive(&v)).unwrap_or('C'),
            windows_drive: env("SystemRoot").or_else(|| env("windir")).and_then(|v| drive_letter(&v)),
            home_drive: home.filter(|_| windows).and_then(drive_letter),
            wsl: linux && env("WSL_DISTRO_NAME").is_some(),
        }
    }

    /// This machine. WSL is also seen from the kernel, as a launcher may clear the env.
    pub(crate) fn here(home: Option<&Path>) -> Machine {
        let mut machine = Machine::from_env(current_os(), &|name| std::env::var(name).ok(), home.and_then(Path::to_str));
        if machine.os == Os::Linux && !machine.wsl {
            machine.wsl = std::fs::read_to_string("/proc/sys/kernel/osrelease").is_ok_and(|r| is_wsl_kernel(&r));
        }
        machine
    }
}

/// The kernel release (`/proc/sys/kernel/osrelease`) is WSL's: `…-microsoft-standard-WSL2`, `…-Microsoft` (WSL1).
fn is_wsl_kernel(release: &str) -> bool {
    release.to_ascii_lowercase().contains("microsoft")
}

/// Non-empty, not `.` / `..`, no separator or NUL.
fn is_plain_component(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', '\0'])
}

/// `D:` or `D:\` → `D`.
fn bare_drive(value: &str) -> Option<char> {
    let letter = drive_letter(value)?;
    (value.len() <= 3).then_some(letter)
}

/// `C:\…`, `c:/…`, `C:`, `\\?\C:\…` → `C`. UNC, device and relative paths → None.
pub(crate) fn drive_letter(path: &str) -> Option<char> {
    let rest = path.strip_prefix(r"\\?\").unwrap_or(path).as_bytes();
    let letter = *rest.first()?;
    let drive = letter.is_ascii_alphabetic() && rest.get(1) == Some(&b':') && matches!(rest.get(2), None | Some(b'\\' | b'/'));
    drive.then(|| char::from(letter.to_ascii_uppercase()))
}

/// Folders whose children are mounted volumes: writable roots. Windows has
/// none: its drives are roots themselves ([`drive_roots_here`]).
pub(crate) fn volume_folders(machine: &Machine) -> Vec<String> {
    match machine.os {
        Os::Mac => vec![MAC_VOLUMES.to_string()],
        Os::Windows => Vec::new(),
        Os::Linux => {
            let mut out: Vec<String> = Vec::new();
            if let Some(user) = &machine.user {
                out.push(format!("/media/{user}"));
                out.push(format!("/run/media/{user}"));
            }
            if !machine.wsl {
                out.push("/mnt".to_string());
            }
            out
        }
    }
}

/// Never a project root: they open many volumes, or other users' volumes.
/// Windows: a drive root has no parent, which already makes it too wide.
pub(crate) fn too_wide_folders(machine: &Machine) -> Vec<String> {
    match machine.os {
        Os::Mac => vec![MAC_VOLUMES.to_string()],
        Os::Windows => Vec::new(),
        Os::Linux => {
            // `/run` too: it holds `/run/user/<uid>` (keyring, agent sockets).
            let mut out: Vec<String> = ["/media", "/run/media", "/mnt", "/run"].map(String::from).into();
            if let Some(user) = &machine.user {
                out.push(format!("/media/{user}"));
                out.push(format!("/run/media/{user}"));
            }
            out
        }
    }
}

/// A Windows drive's kind (`GetDriveTypeW`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DriveKind {
    Removable,
    Fixed,
    Remote,
    CdRom,
    RamDisk,
    Other,
}

pub(crate) fn drive_kind(code: u32) -> DriveKind {
    match code {
        2 => DriveKind::Removable,
        3 => DriveKind::Fixed,
        4 => DriveKind::Remote,
        5 => DriveKind::CdRom,
        6 => DriveKind::RamDisk,
        _ => DriveKind::Other,
    }
}

/// Windows: the letters of `mask` (`GetLogicalDrives`, bit 0 = `A`) that are
/// volume roots — local drives but the system drive and HOME's drive.
pub(crate) fn volume_drives(machine: &Machine, mask: u32, kind: &dyn Fn(char) -> DriveKind) -> Vec<char> {
    (0..26u8)
        .filter(|bit| mask & (1 << bit) != 0)
        .map(|bit| char::from(b'A' + bit))
        .filter(|&l| l != machine.system_drive && Some(l) != machine.windows_drive && Some(l) != machine.home_drive)
        .filter(|&l| matches!(kind(l), DriveKind::Removable | DriveKind::Fixed | DriveKind::CdRom | DriveKind::RamDisk))
        .collect()
}

/// Windows: `canonical` (as `std::fs::canonicalize` returns it) is exactly
/// `\\?\<letter>:\`. A mapped drive resolves to `\\?\UNC\…`, a `subst` drive to
/// its folder; any other form is refused.
pub(crate) fn is_drive_root(canonical: &str, letter: char) -> bool {
    canonical
        .strip_prefix(r"\\?\")
        .and_then(|rest| rest.strip_suffix(r":\"))
        .is_some_and(|l| l.len() == 1 && l.eq_ignore_ascii_case(letter.encode_utf8(&mut [0; 4])))
}

/// Canonical roots of this machine's volume drives (Windows); empty elsewhere.
/// Network drives are dropped before any I/O on them, so a disconnected one
/// never stalls a remote call.
pub(crate) fn drive_roots_here(machine: &Machine) -> Vec<PathBuf> {
    if machine.os != Os::Windows {
        return Vec::new();
    }
    volume_drives(machine, logical_drives(), &|l| drive_kind(drive_type(l)))
        .into_iter()
        .filter_map(|l| {
            let path = PathBuf::from(format!(r"{l}:\")).canonicalize().ok()?;
            is_drive_root(path.to_str()?, l).then_some(path)
        })
        .collect()
}

#[cfg(windows)]
fn logical_drives() -> u32 {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetLogicalDrives() -> u32;
    }
    // SAFETY: no arguments; returns a bit mask (0 on failure).
    unsafe { GetLogicalDrives() }
}

#[cfg(windows)]
fn drive_type(letter: char) -> u32 {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    let root: Vec<u16> = format!(r"{letter}:\").encode_utf16().chain([0]).collect();
    // SAFETY: `root` is a NUL-terminated UTF-16 string that outlives the call.
    unsafe { GetDriveTypeW(root.as_ptr()) }
}

#[cfg(not(windows))]
fn logical_drives() -> u32 {
    0
}

#[cfg(not(windows))]
fn drive_type(_letter: char) -> u32 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine(os: Os, vars: &[(&str, &str)], home: Option<&str>) -> Machine {
        let env = |name: &str| vars.iter().find(|(k, _)| *k == name).map(|(_, v)| v.to_string());
        Machine::from_env(os, &env, home)
    }

    fn strings(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn mac_volumes_unchanged() {
        let m = machine(Os::Mac, &[("USER", "bob")], Some("/Users/bob"));
        assert_eq!(volume_folders(&m), strings(&["/Volumes"]));
        assert_eq!(too_wide_folders(&m), strings(&["/Volumes"]));
        assert!(drive_roots_here(&m).is_empty());
    }

    #[test]
    fn linux_volume_folders_for_current_user() {
        let m = machine(Os::Linux, &[("USER", "bob"), ("LOGNAME", "carol")], Some("/home/bob"));
        let folders = volume_folders(&m);
        assert_eq!(folders, strings(&["/media/bob", "/run/media/bob", "/mnt"]));
        let wide = too_wide_folders(&m);
        for p in ["/media", "/media/bob", "/run/media", "/run/media/bob", "/mnt"] {
            assert!(wide.contains(&p.to_string()), "{p}");
        }
        for p in ["/media/alice", "/run/media/alice", "/media/carol"] {
            assert!(!folders.contains(&p.to_string()) && !wide.contains(&p.to_string()), "{p}");
        }
        // `$LOGNAME` when `$USER` is unset or empty.
        for vars in [&[("LOGNAME", "carol")][..], &[("USER", ""), ("LOGNAME", "carol")][..]] {
            assert_eq!(volume_folders(&machine(Os::Linux, vars, None))[0], "/media/carol");
        }
    }

    #[test]
    fn linux_unknown_or_odd_user_opens_no_media() {
        let mut cases: Vec<Vec<(&str, &str)>> = vec![vec![]];
        for odd in ["", ".", "..", "a/b", r"a\b", "a\0b"] {
            cases.push(vec![("USER", odd)]);
            cases.push(vec![("LOGNAME", odd)]);
        }
        // An odd `$USER` is not replaced by `$LOGNAME`.
        cases.push(vec![("USER", ".."), ("LOGNAME", "carol")]);
        for vars in cases {
            let m = machine(Os::Linux, &vars, None);
            assert_eq!(m.user, None, "{vars:?}");
            assert_eq!(volume_folders(&m), strings(&["/mnt"]), "{vars:?}");
            assert_eq!(too_wide_folders(&m), strings(&["/media", "/run/media", "/mnt", "/run"]), "{vars:?}");
        }
    }

    #[test]
    fn linux_wsl_keeps_mnt_closed() {
        let m = machine(Os::Linux, &[("USER", "bob"), ("WSL_DISTRO_NAME", "Ubuntu")], None);
        assert!(m.wsl);
        assert_eq!(volume_folders(&m), strings(&["/media/bob", "/run/media/bob"]));
        assert!(too_wide_folders(&m).contains(&"/mnt".to_string()));
        // Only Linux reads it.
        assert!(!machine(Os::Mac, &[("WSL_DISTRO_NAME", "Ubuntu")], None).wsl);
    }

    #[test]
    fn wsl_kernels_are_recognised() {
        for release in ["5.15.153.1-microsoft-standard-WSL2\n", "4.4.0-19041-Microsoft"] {
            assert!(is_wsl_kernel(release), "{release}");
        }
        for release in ["6.8.0-generic", "", "6.1.0-rpi"] {
            assert!(!is_wsl_kernel(release), "{release}");
        }
    }

    #[test]
    fn windows_machine_from_env() {
        assert_eq!(machine(Os::Windows, &[("SystemDrive", "D:")], None).system_drive, 'D');
        assert_eq!(machine(Os::Windows, &[("SystemDrive", r"e:\")], None).system_drive, 'E');
        for odd in ["xyz", "", r"\\srv\c", "D:x"] {
            assert_eq!(machine(Os::Windows, &[("SystemDrive", odd)], None).system_drive, 'C', "{odd}");
        }
        assert_eq!(machine(Os::Windows, &[], None).system_drive, 'C');
        let m = machine(Os::Windows, &[("SystemRoot", r"D:\Windows"), ("windir", r"E:\Windows")], None);
        assert_eq!((m.system_drive, m.windows_drive), ('C', Some('D')));
        assert_eq!(machine(Os::Windows, &[("windir", r"e:\WINDOWS")], None).windows_drive, Some('E'));
        assert_eq!(machine(Os::Windows, &[], Some(r"C:\Users\bob")).home_drive, Some('C'));
        assert_eq!(machine(Os::Windows, &[], Some(r"\\?\d:\Users\bob")).home_drive, Some('D'));
        assert_eq!(machine(Os::Windows, &[], Some(r"\\srv\home\bob")).home_drive, None);
        // Windows has no user / WSL rule, and no volume folders.
        let m = machine(Os::Windows, &[("USER", "bob"), ("WSL_DISTRO_NAME", "x")], Some(r"C:\Users\bob"));
        assert_eq!((m.user.as_deref(), m.wsl), (None, false));
        assert!(volume_folders(&m).is_empty() && too_wide_folders(&m).is_empty());
    }

    #[test]
    fn windows_volume_drives() {
        let bit = |l: char| 1u32 << (l as u8 - b'A');
        let mask = bit('A') | bit('C') | bit('D') | bit('E') | bit('Z');
        let kind = |l: char| match l {
            'C' | 'D' => DriveKind::Fixed,
            'E' => DriveKind::Removable,
            'Z' => DriveKind::Remote,
            _ => DriveKind::Other,
        };
        let m = machine(Os::Windows, &[], Some(r"C:\Users\bob"));
        assert_eq!(volume_drives(&m, mask, &kind), ['D', 'E']);
        let m = machine(Os::Windows, &[("SystemDrive", "D:")], Some(r"C:\Users\bob"));
        assert_eq!(volume_drives(&m, mask, &kind), ['E']);
        // Windows on `D:` with `%SystemDrive%` missing: `%SystemRoot%` (else `%windir%`) still names it.
        for var in ["SystemRoot", "windir"] {
            let m = machine(Os::Windows, &[(var, r"D:\Windows")], Some(r"\\srv\home\bob"));
            assert_eq!(volume_drives(&m, mask, &kind), ['E'], "{var}");
        }
        // HOME on a share: only the system drive is left out.
        let m = machine(Os::Windows, &[], Some(r"\\srv\home\bob"));
        assert_eq!(volume_drives(&m, mask | bit('F') | bit('G'), &|l| match l {
            'F' => DriveKind::CdRom,
            'G' => DriveKind::RamDisk,
            l => kind(l),
        }), ['D', 'E', 'F', 'G']);
    }

    #[test]
    fn windows_drive_kind_codes() {
        use DriveKind::*;
        let kinds: Vec<DriveKind> = (0..8).map(drive_kind).collect();
        assert_eq!(kinds, [Other, Other, Removable, Fixed, Remote, CdRom, RamDisk, Other]);
    }

    #[test]
    fn windows_only_verbatim_drive_roots() {
        assert!(is_drive_root(r"\\?\D:\", 'D'));
        assert!(is_drive_root(r"\\?\d:\", 'D'));
        assert!(is_drive_root(r"\\?\D:\", 'd'));
        for canonical in [
            r"\\?\E:\",
            r"\\?\UNC\srv\share\",
            r"\\?\D:\sub",
            r"\\?\Volume{00000000-0000-0000-0000-000000000000}\",
            r"\\?\GLOBALROOT\Device\HarddiskVolume3\",
            r"\\.\PhysicalDrive0",
            r"\\.\D:\",
            r"\\srv\share\",
            r"D:\",
            r"D:",
            r"\\?\DD:\",
        ] {
            assert!(!is_drive_root(canonical, 'D'), "{canonical}");
        }
    }

    #[test]
    fn drive_letter_forms() {
        for (path, letter) in [(r"C:\x", 'C'), ("c:/x", 'C'), (r"\\?\C:\x", 'C'), ("d:", 'D')] {
            assert_eq!(drive_letter(path), Some(letter), "{path}");
        }
        for path in [r"\\srv\s", r"rel\x", "/x", "", r"\\.\C:\x", "C:x", "1:\\"] {
            assert_eq!(drive_letter(path), None, "{path}");
        }
    }
}
