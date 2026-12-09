//! Slack files come from other people: an executable must not run from one
//! click in the app, and every download is marked as coming from the internet.
//!
//! - [`is_risky_file`]: extension check (pure, OS-independent — a file can be
//!   forwarded to another OS); the UI reveals such files instead of opening them.
//! - [`quarantine`]: macOS `com.apple.quarantine` on the saved file, so
//!   Gatekeeper asks before anything in it runs; a no-op elsewhere.

use std::path::Path;

// What macOS, Windows and Linux run, install, mount or follow on open (shortcut
// and disk-image types included). Scripts that need an
// explicit interpreter (`py`, `rb`, `pl`) are left out.
const MACOS: &[&str] = &[
    "terminal", "command", "app", "scpt", "scptd", "workflow", "action", "pkg", "dmg", "dylib",
    "tool", "sh", "bash", "zsh", "webloc", "inetloc", "fileloc", "iso", "img",
];
const WINDOWS: &[&str] = &[
    "exe", "bat", "cmd", "com", "scr", "msi", "msp", "ps1", "psm1", "vbs", "vbe", "js", "jse",
    "wsf", "wsh", "hta", "lnk", "cpl", "reg", "jar", "dll", "pif",
    "url", "appref-ms", "application", "settingcontent-ms", "msc", "chm", "iso", "img", "vhd",
    "vhdx",
];
const LINUX: &[&str] = &["sh", "bash", "desktop", "run", "appimage", "bin", "jar"];

/// True when the final extension of `name` (its last path segment) is one the
/// OS would run. Trailing dots and spaces are ignored, as Windows drops them.
pub fn is_risky_file(name: &str) -> bool {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let base = base.trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    match base.rfind('.') {
        Some(i) if i > 0 => {
            let ext = base[i + 1..].to_ascii_lowercase();
            [MACOS, WINDOWS, LINUX]
                .iter()
                .any(|list| list.contains(&ext.as_str()))
        }
        _ => false,
    }
}

/// Mark a downloaded file as from the internet (macOS); other OSes: `Ok`.
#[cfg(target_os = "macos")]
pub fn quarantine(path: &Path) -> std::io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // flags;time(hex);agent;uuid — 0081 is what browsers write for downloads.
    let value = format!("0081;{secs:08x};Puppeteer;");
    let c_path = CString::new(path.as_os_str().as_bytes())
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    let name = c"com.apple.quarantine";
    // SAFETY: both strings are NUL-terminated and outlive the call; the value
    // pointer/length pair describes `value`'s bytes.
    let rc = unsafe {
        libc::setxattr(
            c_path.as_ptr(),
            name.as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
            0,
        )
    };
    if rc == -1 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub fn quarantine(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_risky_names() {
        for name in [
            "a.EXE",
            "report.pdf.exe",
            "x.exe.",
            "x.exe ",
            "run.command",
            "Tool.APP",
            "a.desktop",
            "x.AppImage",
            "lib.jar",
            "setup.msi",
            "install.sh",
            "dir/sub\\evil.ps1",
            "a.URL",
            "b.webloc",
            "c.inetloc",
            "d.fileloc",
            "e.appref-ms",
            "f.application",
            "g.settingcontent-ms",
            "h.MSC",
            "i.chm",
            "j.ISO",
            "k.img",
            "l.vhd",
            "m.VHDX",
        ] {
            assert!(is_risky_file(name), "{name} should be risky");
        }
        for name in [
            "archive.tar.gz",
            "noext",
            "bashrc",
            ".bashrc",
            "x.exe_",
            "a.py",
            "notes.md",
            "shot.png",
            "exe",
            "",
            "...",
        ] {
            assert!(!is_risky_file(name), "{name} should not be risky");
        }
    }

    #[test]
    fn classifies_cleaned_saved_names() {
        use crate::slack_threads::files::safe_file_name;
        assert!(is_risky_file(&safe_file_name("my tool.command")));
        assert!(is_risky_file(&safe_file_name("..hidden.exe")));
        assert!(!is_risky_file(&safe_file_name("x.exe ")));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn quarantine_sets_xattr() {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let dir = std::env::temp_dir().join(format!("rv32-quarantine-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("run.command");
        std::fs::write(&p, b"echo hi").unwrap();
        quarantine(&p).unwrap();
        let c_path = CString::new(p.as_os_str().as_bytes()).unwrap();
        let mut buf = [0u8; 128];
        let n = unsafe {
            libc::getxattr(
                c_path.as_ptr(),
                c"com.apple.quarantine".as_ptr(),
                buf.as_mut_ptr().cast(),
                buf.len(),
                0,
                0,
            )
        };
        assert!(n > 0, "xattr missing: {}", std::io::Error::last_os_error());
        let v = std::str::from_utf8(&buf[..n as usize]).unwrap();
        assert!(v.starts_with("0081;") && v.ends_with(";Puppeteer;"), "{v}");
        assert_eq!(std::fs::read(&p).unwrap(), b"echo hi");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn quarantine_of_a_missing_file_errs_or_is_a_no_op() {
        let r = quarantine(Path::new("/nonexistent-rv32/x.bin"));
        if cfg!(target_os = "macos") {
            assert!(r.is_err());
        } else {
            assert!(r.is_ok());
        }
    }

    #[tokio::test]
    async fn file_rows_carry_the_risky_flag() {
        let db = crate::slack_threads::tests::memory_db().await;
        let row = |name: &'static str, path: Option<&'static str>, status: &'static str| {
            sqlx::query(
                "SELECT 'id' AS id, 'F1' AS slack_file_id, NULL AS message_ts, ?1 AS name, \
                 NULL AS title, NULL AS mime, NULL AS filetype, 1 AS size, ?2 AS file_path, \
                 ?3 AS download_status, NULL AS download_error, NULL AS width, NULL AS height, \
                 NULL AS permalink",
            )
            .bind(name)
            .bind(path)
            .bind(status)
        };
        let app = Path::new("/data");
        for (name, path, status, risky) in [
            ("run.command", Some("t/files/F1/run.command"), "done", true),
            ("log.pdf", Some("t/files/F1/log.pdf"), "done", false),
            ("setup.exe", None, "error", true),
        ] {
            let r = row(name, path, status).fetch_one(&db).await.unwrap();
            let f = crate::slack_threads::store::row_to_file(app, &r);
            assert_eq!(f.is_risky, risky, "{name}");
        }
    }
}
