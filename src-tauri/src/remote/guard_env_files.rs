//! A project's dotenv files to the guard's credential rule, by file name, in any folder. Kept
//! beside `guard.rs` (that file is over the size ceiling).

/// Templates committed next to a dotenv file (`.env.example`, …): they hold no secrets.
const TEMPLATE_SUFFIXES: &[&str] = &[".example", ".sample", ".template"];

/// Whether a file named `name` is a dotenv file (`.env`, `.env.local`, `.env.production`, …):
/// where projects keep their API keys. Case-insensitive, like the rest of the guard.
pub(super) fn is_env_file(name: &str) -> bool {
    let name = name.to_lowercase();
    name == ".env" || (name.starts_with(".env.") && !TEMPLATE_SUFFIXES.iter().any(|s| name.ends_with(s)))
}

#[cfg(test)]
mod tests {
    use super::is_env_file;

    #[test]
    fn dotenv_files_but_not_their_templates() {
        for name in [".env", ".ENV", ".env.local", ".env.production", ".env.development.local", ".env."] {
            assert!(is_env_file(name), "{name}");
        }
        for name in [".env.example", ".env.sample", ".env.template", ".env.local.example", ".envrc", "env", ".environment", "x.env", ""] {
            assert!(!is_env_file(name), "{name}");
        }
    }

    /// The rule looks at the canonical path's last part: a link to a dotenv file is refused, a
    /// file inside a folder named `.env` (a Python virtualenv) is not.
    #[cfg(unix)]
    #[test]
    fn links_resolve_before_the_name_is_checked() {
        let root = std::env::temp_dir().join(format!("puppeteer-guard-env-{}", uuid::Uuid::new_v4()));
        let root = root.parent().unwrap().canonicalize().unwrap().join(root.file_name().unwrap());
        let proj = root.join("proj");
        std::fs::create_dir_all(proj.join("venv/.env/bin")).unwrap();
        std::fs::write(proj.join(".env"), b"KEY=x").unwrap();
        std::fs::write(proj.join("venv/.env/bin/python"), b"x").unwrap();
        std::os::unix::fs::symlink(proj.join(".env"), proj.join("settings.txt")).unwrap();
        let policy = super::super::SecretPaths::new(None, None);
        let refused = policy.check(&proj.join("settings.txt").to_string_lossy());
        let venv_file = policy.check(&proj.join("venv/.env/bin/python").to_string_lossy());
        let _ = std::fs::remove_dir_all(&root);
        assert!(refused.unwrap_err().starts_with("permission denied"));
        assert!(venv_file.is_ok());
    }
}
