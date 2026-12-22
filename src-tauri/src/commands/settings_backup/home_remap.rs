//! Moving a backup's project paths from the exporting machine's home to this one's, between any
//! two of Windows, macOS and Linux. Works on text, not `Path`: `Path` follows the running OS, so
//! macOS could not split `C:\Users\a`. The path's shape decides, never the running OS, so every
//! direction is tested on any machine. A module of its own because `settings_backup.rs` is over
//! the file-size cap.

use crate::runs::bin_locations::Os;
use std::borrow::Cow;

#[cfg(test)]
#[path = "home_remap_tests.rs"]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PathStyle {
    Windows,
    Unix,
    /// Relative, a URL, empty: not an absolute path of any OS.
    Other,
}

/// `\\?\C:\x` → `C:\x`, `\\?\UNC\srv\share` → `\\srv\share`.
fn strip_verbatim(path: &str) -> Cow<'_, str> {
    let Some(rest) = path.strip_prefix(r"\\?\") else {
        return Cow::Borrowed(path);
    };
    match rest.get(..4) {
        Some(unc) if unc.eq_ignore_ascii_case(r"UNC\") => Cow::Owned(format!(r"\\{}", &rest[4..])),
        _ => Cow::Borrowed(rest),
    }
}

/// Windows = `X:` alone or followed by `\` / `/`, or `\\…` (UNC, verbatim); Unix = starts with `/`.
/// `\\?\Volume{…}\x` too: no drive letter, but Windows-only all the same.
pub(super) fn style_of(path: &str) -> PathStyle {
    let b = path.as_bytes();
    let drive = b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':';
    if path.starts_with(r"\\") || (drive && matches!(b.get(2), None | Some(b'\\' | b'/'))) {
        PathStyle::Windows
    } else if path.starts_with('/') {
        PathStyle::Unix
    } else {
        PathStyle::Other
    }
}

/// Whether `path` belongs to another OS than `os`: a folder there can't be found or created here.
pub(super) fn is_foreign(path: &str, os: Os) -> bool {
    match style_of(path) {
        PathStyle::Windows => os != Os::Windows,
        PathStyle::Unix => os == Os::Windows,
        PathStyle::Other => false,
    }
}

/// This machine's home, or `None` when it is not written the way `os` writes paths: under Git Bash,
/// Windows `HOME` is `/c/Users/b`, which Windows would read as `\c\Users\b` on the current drive,
/// so a path remapped onto it could not be found or imported. Without a home, paths stay as they are.
pub(super) fn native_home(home: Option<&str>, os: Os) -> Option<&str> {
    home.filter(|h| !is_foreign(h, os))
}

/// An absolute path split into its root (`C:`, `\\srv\share`, `/`) and its non-empty components.
struct Parsed {
    style: PathStyle,
    root: String,
    comps: Vec<String>,
    /// Ends with a separator: kept on a remapped path.
    trailing: bool,
}

fn parse(path: &str) -> Option<Parsed> {
    let path = strip_verbatim(path);
    let style = style_of(&path);
    // `\` is a legal file-name character on Unix, so only Windows splits on both.
    let seps: &[char] = match style {
        PathStyle::Windows => &['\\', '/'],
        PathStyle::Unix => &['/'],
        PathStyle::Other => return None,
    };
    let trailing = path.ends_with(seps);
    let mut comps = path.split(seps).filter(|c| !c.is_empty()).map(str::to_string);
    let root = match style {
        PathStyle::Unix => "/".to_string(),
        _ if path.starts_with(r"\\") => {
            let server = comps.next()?;
            match comps.next() {
                Some(share) => format!(r"\\{server}\{share}"),
                None => format!(r"\\{server}"),
            }
        }
        _ => comps.next()?,
    };
    Some(Parsed { style, root, comps: comps.collect(), trailing })
}

/// Windows names compare case-insensitively (`Ä` = `ä` too); Unix names byte for byte.
fn same(style: PathStyle, a: &str, b: &str) -> bool {
    match style {
        PathStyle::Windows => a == b || a.to_lowercase() == b.to_lowercase(),
        _ => a == b,
    }
}

fn starts_with(path: &Parsed, home: &Parsed) -> bool {
    path.style == home.style
        && same(home.style, &path.root, &home.root)
        && path.comps.len() >= home.comps.len()
        && path.comps.iter().zip(&home.comps).all(|(p, h)| same(home.style, p, h))
}

/// `path` moved from the exporting machine's home `from` to this one's `to`, written the way `to`
/// is (`C:\Users\a\x` → `/Users/b/x`, `/home/a/x` → `C:\Users\b\x`). A path outside `from`, or a
/// root / missing home, comes back unchanged.
pub(super) fn remap_home(path: &str, from: Option<&str>, to: Option<&str>) -> String {
    let parsed = (from.and_then(parse), to.and_then(parse), parse(path));
    let (Some(from), Some(to), Some(p)) = parsed else {
        return path.to_string();
    };
    let same_home = from.comps.len() == to.comps.len() && starts_with(&to, &from);
    if from.comps.is_empty() || to.comps.is_empty() || same_home || !starts_with(&p, &from) {
        return path.to_string();
    }
    let rest = to.comps.iter().chain(&p.comps[from.comps.len()..]);
    let sep = if to.style == PathStyle::Windows { r"\" } else { "/" };
    let mut out = match to.style {
        PathStyle::Unix => String::new(),
        _ => to.root.clone(),
    };
    for comp in rest {
        out.push_str(sep);
        out.push_str(comp);
    }
    if p.trailing {
        out.push_str(sep);
    }
    out
}
