//! The configured global Codex home (normally ~/.codex). Only look up file
//! metadata so the account selectors can show the CLI login without reading it.

use std::path::Path;

/// Allowed over Remote Control. Returns only whether the Host has an auth file.
#[tauri::command]
pub fn has_shared_codex_login() -> bool {
    crate::commands::instruction_checks::codex_home()
        .as_deref()
        .is_some_and(has_auth_file)
}

fn has_auth_file(home: &Path) -> bool {
    home.join("auth.json").is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needs_a_file_in_the_global_home() {
        let home = std::env::temp_dir().join(format!("puppeteer_shared_codex_test_{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let auth = home.join("auth.json");
        assert!(!has_auth_file(&home));
        std::fs::create_dir(&auth).unwrap();
        assert!(!has_auth_file(&home));
        std::fs::remove_dir(&auth).unwrap();
        std::fs::File::create(auth).unwrap();
        assert!(has_auth_file(&home));
        std::fs::remove_dir_all(home).unwrap();
    }
}
