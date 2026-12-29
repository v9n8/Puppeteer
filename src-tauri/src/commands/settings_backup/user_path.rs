//! Paths that file commands get from the webview. The UI picks them in a dialog, but the command
//! takes any string, so a compromised webview could overwrite `~/.zshrc` (and chmod it 0600) or
//! read `~/.ssh/config`. A command only touches the file kinds it owns, never through a symlink.

use std::path::Path;

/// Where to write a `.{ext}` file asked for as `path`: no extension → `.{ext}` appended (a dotfile
/// such as `.zshrc` has none for `Path`, so it becomes `.zshrc.json` and the original is untouched);
/// any other extension, or a symlink at the final path → refused. `ext` matches case-insensitively.
/// No file name (`""`, a trailing separator, `.` / `..`) → refused, not turned into a hidden `.{ext}`.
pub(crate) fn for_write(path: &str, ext: &str) -> Result<String, String> {
    if matches!(path.rsplit(std::path::is_separator).next().unwrap_or_default(), "" | "." | "..") {
        return Err(format!("{path}: not a file name"));
    }
    let path = match Path::new(path).extension() {
        None => format!("{path}.{ext}"),
        Some(e) if e.eq_ignore_ascii_case(ext) => path.to_string(),
        Some(_) => return Err(format!("{path}: only a .{ext} file can be saved here")),
    };
    not_a_symlink(&path)?;
    Ok(path)
}

/// `path` if it names a file with one of `exts` (case-insensitive) and is not a symlink.
pub(crate) fn for_read<'a>(path: &'a str, exts: &[&str]) -> Result<&'a str, String> {
    let known = Path::new(path).extension().is_some_and(|e| exts.iter().any(|x| e.eq_ignore_ascii_case(x)));
    if !known {
        return Err(format!("{path}: only a .{} file can be opened here", exts.join(" or .")));
    }
    not_a_symlink(path)?;
    Ok(path)
}

/// `symlink_metadata` does not follow the link, so a link to any file is caught (a dangling one too).
/// A path that does not exist yet (a new export) or cannot be stat'ed is left to the open that follows.
fn not_a_symlink(path: &str) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(format!("{path}: a symbolic link is not accepted")),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("puppeteer-user-path-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn at(dir: &Path, name: &str) -> String {
        dir.join(name).to_string_lossy().into_owned()
    }

    #[test]
    fn a_path_without_an_extension_gets_one() {
        let dir = temp_dir();
        assert_eq!(for_write(&at(&dir, ".zshrc"), "json"), Ok(at(&dir, ".zshrc.json")));
        assert_eq!(
            for_write(&at(&dir, "backup"), "puppeteer-backup"),
            Ok(at(&dir, "backup.puppeteer-backup"))
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_path_without_a_file_name_is_refused() {
        let dir = temp_dir();
        let sep = std::path::MAIN_SEPARATOR;
        for path in [String::new(), format!("{}{sep}", dir.display()), at(&dir, "."), at(&dir, "..")] {
            let err = for_write(&path, "json").unwrap_err();
            assert_eq!(err, format!("{path}: not a file name"));
        }
        assert!(!dir.join(".json").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn another_extension_is_refused_and_case_does_not_matter() {
        let dir = temp_dir();
        let err = for_write(&at(&dir, "a.txt"), "json").unwrap_err();
        assert!(err.contains("a.txt") && err.contains(".json"), "{err}");
        // `a.` has an empty extension: refused, not silently renamed.
        assert!(for_write(&at(&dir, "a."), "json").is_err());
        assert_eq!(for_write(&at(&dir, "A.JSON"), "json"), Ok(at(&dir, "A.JSON")));

        let backup = &["puppeteer-backup", "json"];
        let conf = at(&dir, "x.conf");
        let err = for_read(&conf, backup).unwrap_err();
        assert!(err.contains("x.conf") && err.contains(".puppeteer-backup or .json"), "{err}");
        let mixed = at(&dir, "b.Puppeteer-Backup");
        assert_eq!(for_read(&mixed, backup), Ok(mixed.as_str()));
        assert!(for_read(&at(&dir, "config"), &["json"]).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_is_refused_for_read_and_write() {
        let dir = temp_dir();
        let target = dir.join("target.json");
        std::fs::write(&target, "keep").unwrap();
        let link = at(&dir, "l.json");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let err = for_write(&link, "json").unwrap_err();
        assert!(err.contains("l.json"), "{err}");
        let err = for_read(&link, &["json"]).unwrap_err();
        assert!(err.contains("l.json"), "{err}");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");

        let dangling = at(&dir, "gone.json");
        std::os::unix::fs::symlink(dir.join("missing.json"), &dangling).unwrap();
        assert!(for_write(&dangling, "json").is_err());
        assert!(for_read(&dangling, &["json"]).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // A link swapped in after the check above must still not be followed by the writer.
    #[cfg(unix)]
    #[test]
    fn the_private_writer_does_not_follow_a_link() {
        let dir = temp_dir();
        let target = dir.join("real");
        std::fs::write(&target, "keep").unwrap();
        let link = at(&dir, "out.json");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let err = super::super::write_private_file(&link, b"new").unwrap_err();
        assert!(err.contains("out.json"), "{err}");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // `export_settings_backup` needs an AppHandle (no mock runtime here): its path check is pinned on the source.
    #[test]
    fn the_backup_export_checks_its_path() {
        let src = include_str!("../settings_backup.rs").replace("\r\n", "\n");
        let body = crate::commands::accounts_sync::tests::fn_body(&src, "export_settings_backup");
        assert!(body.contains("write_private_file(&user_path::for_write(&path, \"puppeteer-backup\")?,"), "{body}");
    }

    #[test]
    fn a_backup_is_read_only_from_a_backup_file() {
        let dir = temp_dir();
        let conf = dir.join("x.conf");
        std::fs::write(&conf, "{}").unwrap();
        let err = super::super::read_bundle(&conf.to_string_lossy()).err().unwrap();
        assert!(err.contains("x.conf") && !err.contains("Not a Puppeteer"), "{err}");

        // The same content in a `.json` file gets past the path check to the format check.
        let json = dir.join("x.json");
        std::fs::write(&json, "{}").unwrap();
        let err = super::super::read_bundle(&json.to_string_lossy()).err().unwrap();
        assert_eq!(err, "Not a Puppeteer settings backup file");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
