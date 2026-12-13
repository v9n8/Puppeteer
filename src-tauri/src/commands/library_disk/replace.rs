//! Putting a copied or imported entry in place without losing the one it replaces. The new entry
//! is built in a hidden folder beside the destination (scans skip dot entries); only once it is
//! complete does the old entry move aside, the new one take its name, and the old one go to the
//! trash (a link is just removed). A step that fails puts the old entry back.

use super::*;

/// Refuse a skill folder holding anything but regular files and folders: a nested link would
/// copy content from outside the item into an independent one.
pub(crate) fn check_tree(root: &Path) -> Result<(), String> {
    for entry in walkdir::WalkDir::new(root).follow_root_links(false) {
        let entry = entry.map_err(|e| e.to_string())?;
        let kind = entry.file_type();
        if !kind.is_file() && !kind.is_dir() {
            return Err(format!("{} holds a link or special file — Puppeteer won't copy it", root.display()));
        }
    }
    Ok(())
}

/// Write the entry `dest` with `prepare` (given a path to create the file or folder at), in place
/// of `existing` when set (the entry there now, maybe under another case), else refused when the
/// name is taken meanwhile.
pub(crate) fn install(
    dest: &Path,
    existing: Option<&Path>,
    trash: Trash,
    prepare: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let parent = dest.parent().ok_or("Missing destination folder")?;
    let stage = parent.join(format!(".library-{}", uuid::Uuid::new_v4()));
    let new = stage.join(".new");
    fs::create_dir(&stage).map_err(|e| format!("{}: {}", stage.display(), e))?;
    let result = (|| {
        prepare(&new)?;
        let Some(old) = existing else {
            if fs::symlink_metadata(dest).is_ok() {
                return Err(format!("{EXISTS}: {} already exists", dest.display()));
            }
            // In the file case, install only if the destination is still free. A
            // rename could silently overwrite a file created after the check.
            let installed = if new.is_file() { fs::hard_link(&new, dest) } else { fs::rename(&new, dest) };
            return installed.map_err(|e| format!("{}: {}", dest.display(), e));
        };
        let meta = fs::symlink_metadata(old).map_err(|e| format!("{}: {}", old.display(), e))?;
        let link = meta.file_type().is_symlink();
        let same_type = (meta.is_file() && new.is_file()) || (meta.is_dir() && new.is_dir() && old.join("SKILL.md").is_file());
        if !link && !same_type {
            return Err(format!("{} is not the kind of entry being written — left as is", old.display()));
        }
        let backup = stage.join(old.file_name().ok_or("Missing file name")?);
        fs::rename(old, &backup).map_err(|e| format!("{}: {}", old.display(), e))?;
        let result = fs::rename(&new, dest).map_err(|e| format!("{}: {}", dest.display(), e)).and_then(|_| {
            let removed = if link { remove_link(&backup) } else { trash(&backup) };
            if removed.is_err() {
                fs::rename(dest, &new).map_err(|e| format!("Restore failed: {e}"))?;
            }
            removed
        });
        if result.is_err() {
            fs::rename(&backup, old).map_err(|e| format!("The original is kept at {}: {e}", backup.display()))?;
        }
        result
    })();
    if fs::symlink_metadata(&new).is_ok() {
        let _ = if new.is_dir() { fs::remove_dir_all(&new) } else { fs::remove_file(&new) };
    }
    // Not emptied when a rollback failed: the original stays there.
    let _ = fs::remove_dir(&stage);
    result
}
