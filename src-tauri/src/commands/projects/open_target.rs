//! What "Open in folder" / "Open in terminal" accept. `open` / `explorer` / `xdg-open` run what
//! they are given like a double-click, so a file (`x.command`) or an app bundle (`x.app`, which
//! is a directory) would be executed. A remote desktop can upload either into a project folder.

use std::path::Path;

/// `Ok` only for a folder that is not an app bundle, judged after following symlinks.
pub(super) fn ensure_openable_dir(path: &Path) -> Result<(), String> {
    let canonical = path
        .canonicalize()
        .map_err(|_| format!("Path does not exist: {}", path.display()))?;
    if !canonical.is_dir() {
        return Err(format!("Not a folder: {}", path.display()));
    }
    if is_app_bundle(path) || is_app_bundle(&canonical) {
        return Err(format!("Refusing to open an app bundle: {}", path.display()));
    }
    Ok(())
}

fn is_app_bundle(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("app"))
}

#[cfg(test)]
mod tests {
    use super::ensure_openable_dir;
    use std::fs;
    use std::path::PathBuf;

    struct Fx {
        base: PathBuf,
    }

    impl Drop for Fx {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.base);
        }
    }

    fn fx() -> Fx {
        let base = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("puppeteer-open-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(base.join("proj")).unwrap();
        fs::write(base.join("proj/evil.command"), "#!/bin/sh\n").unwrap();
        fs::create_dir_all(base.join("proj/Evil.app")).unwrap();
        fs::create_dir_all(base.join("proj/Upper.APP")).unwrap();
        Fx { base }
    }

    fn err(r: Result<(), String>) -> String {
        r.expect_err("expected the path to be refused")
    }

    #[test]
    fn accepts_a_directory() {
        let f = fx();
        assert_eq!(ensure_openable_dir(&f.base.join("proj")), Ok(()));
    }

    #[cfg(unix)]
    #[test]
    fn accepts_a_symlink_to_a_directory() {
        let f = fx();
        let link = f.base.join("proj-link");
        std::os::unix::fs::symlink(f.base.join("proj"), &link).unwrap();
        assert_eq!(ensure_openable_dir(&link), Ok(()));
    }

    #[test]
    fn refuses_a_file() {
        let f = fx();
        assert!(err(ensure_openable_dir(&f.base.join("proj/evil.command"))).starts_with("Not a folder:"));
    }

    #[cfg(unix)]
    #[test]
    fn refuses_a_symlink_to_a_file() {
        let f = fx();
        let link = f.base.join("proj/link");
        std::os::unix::fs::symlink(f.base.join("proj/evil.command"), &link).unwrap();
        assert!(err(ensure_openable_dir(&link)).starts_with("Not a folder:"));
    }

    #[test]
    fn refuses_an_app_bundle() {
        let f = fx();
        for name in ["proj/Evil.app", "proj/Upper.APP"] {
            let e = err(ensure_openable_dir(&f.base.join(name)));
            assert!(e.starts_with("Refusing to open an app bundle:"), "{name}: {e}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn refuses_a_symlink_to_an_app_bundle() {
        let f = fx();
        let link = f.base.join("proj/x");
        std::os::unix::fs::symlink(f.base.join("proj/Evil.app"), &link).unwrap();
        assert!(err(ensure_openable_dir(&link)).starts_with("Refusing to open an app bundle:"));
    }

    #[test]
    fn refuses_a_missing_path() {
        let f = fx();
        assert!(err(ensure_openable_dir(&f.base.join("nope"))).starts_with("Path does not exist:"));
    }
}
