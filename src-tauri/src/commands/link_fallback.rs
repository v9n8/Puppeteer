//! Links on a Windows account that may not create symlinks (Developer Mode
//! off). Puppeteer still tries a symlink first; when Windows refuses it, a
//! folder gets an NTFS junction and a file a hard link on the same volume, else
//! a copy. Only when every way fails does the error name Developer Mode.
//!
//! The chooser, the junction buffer and the messages are plain functions,
//! tested on every OS; the Windows calls sit behind `cfg(windows)`.
// Only Windows links through the fallback; elsewhere the pure parts run in tests only.
#![cfg_attr(not(windows), allow(dead_code))]

use std::fs;
use std::path::{Component, Path, PathBuf, Prefix};

#[cfg(windows)]
mod junction_win;
#[cfg(all(test, windows))]
mod tests_windows;

/// One way to make `dest` reach `target`, in the order they are tried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Method {
    Symlink,
    Junction,
    HardLink,
    Copy,
}

/// What was made at `dest`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LinkMade {
    Symlink,
    Junction,
    HardLink,
    /// A plain copy; `note` says it does not follow edits to the source.
    Copied { note: String },
}

/// The methods to try, in order. A folder is never copied: a copied skill
/// folder could be large and would look edited to every later apply.
pub(crate) fn methods(is_dir: bool, same_volume: bool, symlink_allowed: bool) -> Vec<Method> {
    let mut out = Vec::with_capacity(3);
    if symlink_allowed {
        out.push(Method::Symlink);
    }
    if is_dir {
        out.push(Method::Junction);
    } else {
        if same_volume {
            out.push(Method::HardLink);
        }
        out.push(Method::Copy);
    }
    out
}

/// `IO_REPARSE_TAG_MOUNT_POINT`.
const MOUNT_POINT_TAG: u32 = 0xA000_0003;
/// `MAXIMUM_REPARSE_DATA_BUFFER_SIZE`.
const MAX_REPARSE_BUFFER: usize = 16 * 1024;
/// Tag, data length and reserved word before the mount-point fields.
const REPARSE_HEADER: usize = 8;
/// Substitute / print name offsets and lengths.
const MOUNT_POINT_FIELDS: usize = 8;

/// The `REPARSE_DATA_BUFFER` that makes a folder a junction to `abs_target`
/// (`C:\x`, `\\?\C:\x` or `\??\C:\x`). The substitute name is `\??\C:\x`, the
/// form std's `read_link` turns back into a plain `C:\x`, so a junction reads
/// back equal to the target it was made for. A junction cannot point at a
/// relative path or a network share, so those are refused.
pub(crate) fn mount_point_buffer(abs_target: &str) -> Result<Vec<u8>, String> {
    let plain = abs_target.replace('/', "\\");
    let plain = plain
        .strip_prefix(r"\\?\")
        .or_else(|| plain.strip_prefix(r"\??\"))
        .unwrap_or(&plain);
    let bytes = plain.as_bytes();
    let is_drive_path = bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\';
    if !is_drive_path {
        return Err(format!("a junction needs a local absolute path, not {abs_target}"));
    }
    let print: Vec<u16> = plain.encode_utf16().collect();
    let subst: Vec<u16> = r"\??\".encode_utf16().chain(print.iter().copied()).collect();
    let subst_len = subst.len() * 2;
    let print_len = print.len() * 2;
    let data_len = MOUNT_POINT_FIELDS + subst_len + 2 + print_len + 2;
    if REPARSE_HEADER + data_len > MAX_REPARSE_BUFFER {
        return Err(format!("path too long for a junction: {abs_target}"));
    }
    let mut buf = Vec::with_capacity(REPARSE_HEADER + data_len);
    buf.extend_from_slice(&MOUNT_POINT_TAG.to_le_bytes());
    for field in [data_len, 0, 0, subst_len, subst_len + 2, print_len] {
        buf.extend_from_slice(&(field as u16).to_le_bytes());
    }
    for unit in subst.iter().chain([&0]).chain(print.iter()).chain([&0]) {
        buf.extend_from_slice(&unit.to_le_bytes());
    }
    Ok(buf)
}

/// The error once every method failed. `symlink_err` is `None` when symlinks
/// were refused earlier in this session and not tried again; `last_err` is the
/// junction / hard link / copy error, `None` when nothing else was tried.
pub(crate) fn failure_message(dest: &Path, target: &Path, symlink_err: Option<&str>, last_err: Option<&str>) -> String {
    let symlink_err = symlink_err.unwrap_or("refused earlier in this session");
    match last_err {
        None => format!(
            "Cannot create symlink {} → {}: {} (Windows needs Developer Mode enabled to create symlinks)",
            dest.display(),
            target.display(),
            symlink_err
        ),
        Some(last) => format!(
            "Cannot link {} → {}: {} (symlink: {}; Windows needs Developer Mode enabled to create symlinks)",
            dest.display(),
            target.display(),
            last,
            symlink_err
        ),
    }
}

/// The note a copy carries: it will not follow edits to the source.
pub(crate) fn copy_note(dest: &Path, target: &Path) -> String {
    format!(
        "{} is a copy of {} (Windows refused a link): edits to the source are not followed",
        dest.display(),
        target.display()
    )
}

/// `target` as an absolute path: a relative one is read from `dest`'s folder,
/// as a symlink would read it. Junctions, hard links and copies need it so.
pub(crate) fn absolute_target(target: &Path, dest: &Path) -> PathBuf {
    if target.is_absolute() {
        return target.to_path_buf();
    }
    dest.parent().map_or_else(|| target.to_path_buf(), |parent| parent.join(target))
}

/// Drive letter of a `C:\…` or `\\?\C:\…` path; anything else has none.
fn drive(path: &Path) -> Option<u8> {
    match path.components().next()? {
        Component::Prefix(prefix) => match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => Some(letter.to_ascii_uppercase()),
            _ => None,
        },
        _ => None,
    }
}

/// Whether both paths sit on the same drive letter. A wrong `true` is harmless:
/// the hard link then fails and a copy follows.
pub(crate) fn same_volume(a: &Path, b: &Path) -> bool {
    matches!((drive(a), drive(b)), (Some(x), Some(y)) if x == y)
}

/// Whether `dest` is a hard link or copy Puppeteer made of `target` that is
/// still current: both regular files with the same bytes. Such a file is
/// Puppeteer's own and needs nothing, rather than being taken for the user's
/// file. Only Windows makes these, so elsewhere it is always false.
pub(crate) fn is_current_copy(dest: &Path, target: &Path) -> bool {
    cfg!(windows) && same_regular_file(dest, target)
}

fn same_regular_file(a: &Path, b: &Path) -> bool {
    let is_file = |p: &Path| fs::symlink_metadata(p).ok().filter(|m| m.file_type().is_file()).map(|m| m.len());
    match (is_file(a), is_file(b)) {
        (Some(x), Some(y)) if x == y => matches!((fs::read(a), fs::read(b)), (Ok(x), Ok(y)) if x == y),
        _ => false,
    }
}

/// A plain symlink, nothing else.
#[cfg(unix)]
pub(crate) fn try_symlink(target: &Path, dest: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, dest)
}

/// A plain symlink, nothing else.
#[cfg(windows)]
pub(crate) fn try_symlink(target: &Path, dest: &Path) -> std::io::Result<()> {
    if target.is_dir() {
        std::os::windows::fs::symlink_dir(target, dest)
    } else {
        std::os::windows::fs::symlink_file(target, dest)
    }
}

/// `ERROR_PRIVILEGE_NOT_HELD`: this account may not create symlinks.
#[cfg(windows)]
const ERROR_PRIVILEGE_NOT_HELD: i32 = 1314;

/// Set once Windows refused a symlink for lack of the right, so later links
/// skip the failing call. Not kept across restarts: Developer Mode may be
/// switched on meanwhile.
#[cfg(windows)]
static SYMLINKS_REFUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Make `dest` reach `target` and log how, when it is not a symlink.
#[cfg(windows)]
pub(crate) fn link(target: &Path, dest: &Path) -> Result<(), String> {
    use std::sync::atomic::Ordering;
    let same = same_volume(&absolute_target(target, dest), dest);
    let made = create_link_with(target, dest, !SYMLINKS_REFUSED.load(Ordering::Relaxed), same)?;
    match made {
        LinkMade::Symlink => {}
        LinkMade::Copied { note } => {
            tracing::warn!(event = "link_fallback_copy", dest = %dest.display(), target = %target.display(), note = %note)
        }
        LinkMade::Junction | LinkMade::HardLink => {
            tracing::info!(event = "link_fallback", method = ?made, dest = %dest.display(), target = %target.display())
        }
    }
    Ok(())
}

/// `link` with the account's symlink right and the volume check given, so
/// tests can force each fallback.
#[cfg(windows)]
pub(crate) fn create_link_with(
    target: &Path,
    dest: &Path,
    symlink_allowed: bool,
    same_volume: bool,
) -> Result<LinkMade, String> {
    use std::sync::atomic::Ordering;
    let abs = absolute_target(target, dest);
    let mut symlink_err = None;
    let mut last_err = None;
    for method in methods(abs.is_dir(), same_volume, symlink_allowed) {
        let made = match method {
            Method::Symlink => match try_symlink(target, dest) {
                Ok(()) => return Ok(LinkMade::Symlink),
                Err(e) => {
                    if e.raw_os_error() == Some(ERROR_PRIVILEGE_NOT_HELD) {
                        SYMLINKS_REFUSED.store(true, Ordering::Relaxed);
                    }
                    symlink_err = Some(e.to_string());
                    continue;
                }
            },
            Method::Junction => junction_win::create_junction(&abs, dest).map(|()| LinkMade::Junction),
            Method::HardLink => fs::hard_link(&abs, dest).map(|()| LinkMade::HardLink),
            Method::Copy => fs::copy(&abs, dest).map(|_| LinkMade::Copied { note: copy_note(dest, &abs) }),
        };
        match made {
            Ok(made) => return Ok(made),
            Err(e) => last_err = Some(e.to_string()),
        }
    }
    Err(failure_message(dest, target, symlink_err.as_deref(), last_err.as_deref()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use Method::*;

    #[test]
    fn the_chooser_lists_every_combination_in_order() {
        let cases = [
            ((true, true, true), vec![Symlink, Junction]),
            ((true, false, true), vec![Symlink, Junction]),
            ((true, true, false), vec![Junction]),
            ((true, false, false), vec![Junction]),
            ((false, true, true), vec![Symlink, HardLink, Copy]),
            ((false, true, false), vec![HardLink, Copy]),
            ((false, false, true), vec![Symlink, Copy]),
            ((false, false, false), vec![Copy]),
        ];
        for ((is_dir, same_volume, symlink_allowed), expected) in cases {
            assert_eq!(methods(is_dir, same_volume, symlink_allowed), expected, "{is_dir} {same_volume} {symlink_allowed}");
        }
    }

    fn u16_at(buf: &[u8], at: usize) -> usize {
        u16::from_le_bytes([buf[at], buf[at + 1]]) as usize
    }

    fn utf16(bytes: &[u8]) -> String {
        let units: Vec<u16> = bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16(&units).unwrap()
    }

    #[test]
    fn the_junction_buffer_has_the_mount_point_layout() {
        let buf = mount_point_buffer(r"C:\lib\skills").unwrap();
        assert_eq!(u32::from_le_bytes(buf[0..4].try_into().unwrap()), 0xA000_0003);
        assert_eq!(u16_at(&buf, 4), buf.len() - 8, "ReparseDataLength");
        assert_eq!(u16_at(&buf, 6), 0, "Reserved");
        let (subst_off, subst_len) = (u16_at(&buf, 8), u16_at(&buf, 10));
        let (print_off, print_len) = (u16_at(&buf, 12), u16_at(&buf, 14));
        assert_eq!(subst_off, 0);
        assert_eq!(print_off, subst_len + 2);
        let names = &buf[16..];
        assert_eq!(utf16(&names[subst_off..subst_off + subst_len]), r"\??\C:\lib\skills");
        assert_eq!(utf16(&names[print_off..print_off + print_len]), r"C:\lib\skills");
        assert_eq!(&names[subst_len..subst_len + 2], &[0, 0], "NUL after the substitute name");
        assert_eq!(&names[names.len() - 2..], &[0, 0], "NUL after the print name");
        assert_eq!(names.len(), subst_len + 2 + print_len + 2);
    }

    #[test]
    fn the_junction_buffer_takes_verbatim_and_nt_prefixes() {
        let plain = mount_point_buffer(r"C:\x").unwrap();
        assert_eq!(mount_point_buffer(r"\\?\C:\x").unwrap(), plain);
        assert_eq!(mount_point_buffer(r"\??\C:\x").unwrap(), plain);
        assert_eq!(mount_point_buffer("C:/x").unwrap(), plain);
    }

    #[test]
    fn the_junction_buffer_refuses_shares_relative_paths_and_long_paths() {
        assert!(mount_point_buffer(r"\\server\share\x").is_err());
        assert!(mount_point_buffer(r"\\?\UNC\server\share\x").is_err());
        assert!(mount_point_buffer(r"lib\skills").is_err());
        assert!(mount_point_buffer(r"C:lib").is_err());
        assert!(mount_point_buffer("/Users/me/lib").is_err());
        // 28 bytes of fields, NULs and `\??\` plus 4 per character of the print name: 4089 fit in 16 KiB.
        let fits = format!(r"C:\{}", "a".repeat(4086));
        assert_eq!(mount_point_buffer(&fits).unwrap().len(), 16 * 1024);
        let long = format!(r"C:\{}", "a".repeat(4087));
        assert!(mount_point_buffer(&long).is_err());
    }

    #[test]
    fn the_failure_names_the_fallback_error_and_developer_mode() {
        let (dest, target) = (Path::new("dest"), Path::new("target"));
        let msg = failure_message(dest, target, Some("privilege not held"), Some("access denied"));
        assert!(msg.starts_with("Cannot link dest → target: access denied"), "{msg}");
        assert!(msg.contains("symlink: privilege not held"), "{msg}");
        assert!(msg.contains("Developer Mode"), "{msg}");
        let skipped = failure_message(dest, target, None, Some("access denied"));
        assert!(skipped.contains("symlink: refused earlier in this session"), "{skipped}");
        let only_symlink = failure_message(dest, target, Some("privilege not held"), None);
        assert!(only_symlink.starts_with("Cannot create symlink dest → target: privilege not held"), "{only_symlink}");
        assert!(only_symlink.contains("Developer Mode"), "{only_symlink}");
    }

    #[test]
    fn a_copy_note_says_edits_are_not_followed() {
        let note = copy_note(Path::new("dest"), Path::new("target"));
        assert!(note.contains("dest is a copy of target"), "{note}");
        assert!(note.contains("edits to the source are not followed"), "{note}");
    }

    #[test]
    fn a_relative_target_is_read_from_the_link_folder() {
        let base = std::env::temp_dir();
        let dest = base.join("proj").join("link");
        assert_eq!(absolute_target(Path::new("../lib"), &dest), base.join("proj").join("../lib"));
        assert_eq!(absolute_target(&base.join("lib"), &dest), base.join("lib"));
    }

    #[test]
    fn same_volume_compares_drive_letters_only() {
        // On a unix host no path has a drive letter, so nothing is the same volume.
        let expect = cfg!(windows);
        assert_eq!(same_volume(Path::new(r"C:\a"), Path::new(r"c:\b")), expect);
        assert_eq!(same_volume(Path::new(r"\\?\C:\a"), Path::new(r"C:\b")), expect);
        assert!(!same_volume(Path::new(r"C:\a"), Path::new(r"D:\b")));
        assert!(!same_volume(Path::new(r"\\server\share\a"), Path::new(r"\\server\share\b")));
    }

    #[test]
    fn a_current_copy_is_a_regular_file_with_the_same_bytes() {
        let dir = std::env::temp_dir().join(format!("puppeteer-link-fallback-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let (source, copy, edited) = (dir.join("source"), dir.join("copy"), dir.join("edited"));
        fs::write(&source, "same").unwrap();
        fs::write(&copy, "same").unwrap();
        fs::write(&edited, "diff").unwrap();
        assert!(same_regular_file(&copy, &source));
        assert!(!same_regular_file(&edited, &source));
        assert!(!same_regular_file(&dir, &source), "a folder is never a copy");
        assert!(!same_regular_file(&dir.join("missing"), &source));
        assert_eq!(is_current_copy(&copy, &source), cfg!(windows), "only Windows makes copies");
        fs::remove_dir_all(&dir).unwrap();
    }
}
