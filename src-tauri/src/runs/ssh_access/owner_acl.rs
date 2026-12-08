//! Owner-only access on Windows, the twin of chmod 0600 / 0700 (AU-30, FR-9).
//!
//! Win32 ssh ignores a private key that `BUILTIN\Users` can read ("UNPROTECTED
//! PRIVATE KEY FILE"), and a file under app data inherits such entries. The
//! DACL is replaced by a protected one that grants the current user full
//! control and nothing else. Off Windows this does nothing: the callers keep
//! their chmod.

use std::io;
use std::path::Path;

/// Give `path` an owner-only, non-inherited DACL (no-op off Windows).
pub(crate) fn restrict_to_owner(path: &Path) -> io::Result<()> {
    win::apply(path, path.is_dir())
}

/// SDDL of a protected DACL granting `sid` full access; a dir passes it on to
/// what is created in it.
#[cfg_attr(not(windows), allow(dead_code))] // used by `win.rs` only
pub(crate) fn owner_only_sddl(sid: &str, is_dir: bool) -> String {
    let inherit = if is_dir { "OICI" } else { "" };
    format!("D:P(A;{inherit};FA;;;{sid})")
}

#[cfg(windows)]
mod win;

/// Off Windows there is no DACL; a stub keeps `restrict_to_owner` compiling
/// on every OS.
#[cfg(not(windows))]
mod win {
    pub(super) fn apply(_path: &std::path::Path, _is_dir: bool) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_and_dir_sddl_grant_only_the_user() {
        assert_eq!(owner_only_sddl("S-1-5-21-1-2-3-1001", false), "D:P(A;;FA;;;S-1-5-21-1-2-3-1001)");
        assert_eq!(owner_only_sddl("S-1-5-21-1-2-3-1001", true), "D:P(A;OICI;FA;;;S-1-5-21-1-2-3-1001)");
    }

    #[test]
    fn off_windows_it_changes_nothing() {
        if cfg!(windows) {
            return;
        }
        let f = std::env::temp_dir().join(format!("pp-acl-{}", uuid::Uuid::new_v4().simple()));
        std::fs::write(&f, b"x").unwrap();
        let before = std::fs::metadata(&f).unwrap().permissions();
        restrict_to_owner(&f).unwrap();
        assert_eq!(std::fs::metadata(&f).unwrap().permissions(), before);
        let _ = std::fs::remove_file(&f);
    }
}
