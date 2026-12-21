//! Workflow configuration shared with isolated Codex logins.
use crate::commands::project_links::{link_if_free, remove_link};
use std::path::{Path, PathBuf};

/// What an account's home shares with the global Codex home, so a session run
/// under it gets the same instructions, config and prompts as one run under
/// `~/.codex`. The login (`auth.json`), the sessions and the history stay per
/// account.
const SHARED_ENTRIES: &[&str] = &["AGENTS.md", "AGENTS.override.md", "config.toml", "hooks.json", "prompts"];
const SHARED_FOLDERS: &[(&str, Option<&str>)] = &[("skills", None), ("agents", Some("toml")), ("rules", Some("rules"))];

fn shared_entry(path: &Path, extension: Option<&str>) -> bool {
    if path.file_name().is_none_or(|name| name.to_string_lossy().starts_with('.')) {
        return false;
    }
    if path.file_name().is_some_and(|name| name == "puppeteer-keychain.rules") {
        return false;
    }
    // A linked source could be backed by a different engine, project or credential file.
    std::fs::symlink_metadata(path).is_ok_and(|meta| match extension {
        Some(extension) => meta.is_file() && path.extension().is_some_and(|ext| ext == extension),
        None => meta.is_dir(),
    })
}

/// A host entry is inherited if the account has room for it or already links to it.
pub(crate) fn inherits_entry(home: &Path, host: &Path, folder: &str, name: &std::ffi::OsStr) -> bool {
    let local_dir = home.join(folder);
    let source_dir = host.join(folder);
    let extension = if folder == "prompts" { Some("md") } else {
        let Some((_, extension)) = SHARED_FOLDERS.iter().find(|(dir, _)| *dir == folder) else { return false };
        *extension
    };
    if home == host || !shared_entry(&source_dir.join(name), extension)
        || !std::fs::symlink_metadata(&source_dir).is_ok_and(|meta| meta.is_dir())
    {
        return false;
    }
    let local = local_dir.join(name);
    match std::fs::symlink_metadata(&local_dir) {
        Ok(meta) if meta.is_dir() => {}
        Ok(meta) if meta.is_symlink() => return shared_home_for(home, host, folder).is_some(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return folder == "prompts" || cfg!(unix),
        _ => return false,
    }
    match std::fs::symlink_metadata(&local) {
        Ok(meta) => meta.is_symlink() && std::fs::read_link(&local).is_ok_and(|p| p == source_dir.join(name)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => folder == "prompts" || cfg!(unix),
        Err(_) => false,
    }
}

fn link_shared_folders(home: &Path, global: &Path) {
    for (folder, _) in SHARED_FOLDERS {
        let source = global.join(folder);
        if !std::fs::symlink_metadata(&source).is_ok_and(|meta| meta.is_dir()) {
            continue;
        }
        if std::fs::symlink_metadata(home.join(folder)).is_ok_and(|meta| meta.is_symlink()) {
            continue;
        }
        for entry in std::fs::read_dir(source).into_iter().flatten().flatten() {
            let name = entry.file_name();
            if inherits_entry(home, global, folder, &name) {
                if let Err(e) = link_if_free(home, &home.join(folder).join(name), &entry.path()) {
                    tracing::warn!(event = "codex_account_link_failed", folder, error = %e);
                }
            }
        }
    }
}

/// A link Puppeteer made (its stored target is exactly `expected`) whose target is gone.
/// Only NotFound counts: any other error doesn't prove the entry was deleted.
fn is_stale_link(link: &Path, expected: &Path) -> bool {
    std::fs::symlink_metadata(link).is_ok_and(|meta| meta.is_symlink())
        && std::fs::read_link(link).is_ok_and(|target| target == expected)
        && std::fs::symlink_metadata(expected).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

fn remove_if_stale(link: &Path, expected: &Path) {
    if is_stale_link(link, expected) {
        if let Err(e) = remove_link(link) {
            tracing::warn!(event = "codex_account_unlink_failed", link = %link.display(), error = %e);
        }
    }
}

/// Drop the links to global entries deleted since they were linked. Real
/// files, user links and a shared folder the user linked whole are left alone.
fn unlink_stale_entries(home: &Path, global: &Path) {
    for name in SHARED_ENTRIES {
        remove_if_stale(&home.join(name), &global.join(name));
    }
    for (folder, _) in SHARED_FOLDERS {
        let dir = home.join(folder);
        if !std::fs::symlink_metadata(&dir).is_ok_and(|meta| meta.is_dir()) {
            continue;
        }
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            remove_if_stale(&entry.path(), &global.join(folder).join(entry.file_name()));
        }
    }
}

/// Create `home` (owner-only: it will hold the login) and link the shared
/// global entries into it. Runs on create, before a login and before every
/// run, so an entry added to `~/.codex` later is picked up and a link whose
/// global entry was deleted is removed. A link that can't be made is logged
/// and skipped: the account still works, just without it.
pub(super) fn prepare_home(home: &Path, global: Option<&Path>) -> Result<(), String> {
    std::fs::create_dir_all(home).map_err(|e| format!("{}: {e}", home.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(home, std::fs::Permissions::from_mode(0o700));
    }
    let Some(global) = global.filter(|g| *g != home) else {
        return Ok(());
    };
    // Before linking, so an entry re-created under the same name is linked again.
    unlink_stale_entries(home, global);
    for name in SHARED_ENTRIES {
        let target = global.join(name);
        if (*name == "AGENTS.override.md" && !inherits_instruction_override(home, global))
            || !std::fs::symlink_metadata(&target).is_ok_and(|meta| if *name == "prompts" { meta.is_dir() } else { meta.is_file() })
        {
            continue;
        }
        if let Err(e) = link_if_free(home, &home.join(name), &target) {
            tracing::warn!(event = "codex_account_link_failed", home = %home.display(), entry = name, error = %e);
        }
    }
    link_shared_folders(home, global);
    Ok(())
}

pub(crate) fn inherits_instruction_override(home: &Path, host: &Path) -> bool {
    std::fs::symlink_metadata(home.join("AGENTS.md")).is_err() || shared_home_for(home, host, "AGENTS.md").is_some()
}

/// Resolve a shared entry inherited from the host by the selected Codex account.
pub(crate) fn shared_home_for(home: &Path, host: &Path, entry: &str) -> Option<PathBuf> {
    if home == host {
        return None;
    }
    let target = std::fs::canonicalize(host.join(entry)).ok()?;
    let local = home.join(entry);
    match std::fs::symlink_metadata(&local) {
        Ok(meta) if meta.is_symlink() && std::fs::canonicalize(&local).ok().as_ref() == Some(&target) => Some(host.to_path_buf()),
        Err(e) if cfg!(unix) && e.kind() == std::io::ErrorKind::NotFound => Some(host.to_path_buf()),
        _ => None,
    }
}

fn hook_state(config: &Path) -> Option<toml::Table> {
    if !std::fs::metadata(config).is_ok_and(|meta| meta.is_file() && meta.len() <= 1024 * 1024) {
        return None;
    }
    let text = std::fs::read_to_string(config).ok()?;
    let mut parsed = text.parse::<toml::Table>().ok()?;
    let hooks = parsed.remove("hooks")?;
    hooks.get("state")?.as_table().cloned()
}

/// Native Codex trust keys include the source path. Translate existing host
/// approvals for shared files only, retaining the hash that Codex checks at run time.
pub(crate) fn inherited_hook_state(home: &Path, host: &Path) -> Option<String> {
    let home_real = std::fs::canonicalize(home).ok()?;
    let host_real = std::fs::canonicalize(host).ok()?;
    let global = hook_state(&host.join("config.toml"))?;
    let mut state = hook_state(&home.join("config.toml")).unwrap_or_default();
    let mut changed = false;
    for source in ["hooks.json", "config.toml"] {
        let local = home.join(source);
        if !std::fs::symlink_metadata(&local).is_ok_and(|meta| meta.is_symlink())
            || shared_home_for(home, host, source).is_none()
        {
            continue;
        }
        let prefix = format!("{}:", host_real.join(source).display());
        for (key, value) in &global {
            let Some(event) = key.strip_prefix(&prefix) else { continue };
            let Some(hash) = value.get("trusted_hash").and_then(toml::Value::as_str) else { continue };
            if !hash.strip_prefix("sha256:").is_some_and(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit())) {
                continue;
            }
            let key = format!("{}:{event}", home_real.join(source).display());
            if let toml::map::Entry::Vacant(entry) = state.entry(key) {
                entry.insert(value.clone());
                changed = true;
            }
        }
    }
    // The whole map is required: Codex splits CLI dotted keys even inside quotes.
    changed.then(|| toml::Value::Table(state).to_string())
}

pub(crate) fn apply_global_config(cmd: &mut tokio::process::Command, home: &Path) {
    let Some(global) = super::global_codex_home().filter(|global| global != home) else { return };
    if let Some(state) = inherited_hook_state(home, &global) {
        cmd.env("PUPPETEER_CODEX_HOOK_STATE", state);
    }
    cmd.env("PUPPETEER_CODEX_GLOBAL_HOME", global);
}

#[cfg(test)]
#[path = "global_tests.rs"]
mod tests;
