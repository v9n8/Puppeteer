//! Managed copies whose source file is gone: a server imported from a config
//! file (S2–S4, S7–S9) whose file no longer exists. The copy keeps running with
//! its last settings; Settings › MCP marks it so the user can delete it. Nothing
//! here deletes or switches anything off.
//!
//! Only a missing file counts: an entry removed from a file that still exists
//! is not told apart from a file that could not be read. A claude.ai connector
//! (S1) is left out: a run already skips one its profile's last probe did not
//! report (`connectors::run_entry`). A copy in the Trash is not in `managed`.

use std::path::Path;

use serde::Serialize;

use super::state::ManagedServer;

/// Sources whose `source_ref` is a file path (S3: `path#<projects key>`).
const FILE_SOURCES: [&str; 6] = ["S2", "S3", "S4", "S7", "S8", "S9"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GoneCopy {
    pub server_id: String,
    pub name: String,
    /// The missing file, HOME shown as `~`.
    pub origin_label: String,
}

/// The copies of `managed` whose source file `exists` says is gone. A relative
/// or empty reference is never judged.
pub fn gone_copies(managed: &[ManagedServer], home: Option<&Path>, exists: &dyn Fn(&Path) -> bool) -> Vec<GoneCopy> {
    managed
        .iter()
        .filter_map(|server| {
            let kind = server.source_kind.as_deref()?;
            if !FILE_SOURCES.contains(&kind) {
                return None;
            }
            let reference = server.source_ref.as_deref()?;
            let file = if kind == "S3" { reference.split('#').next()? } else { reference };
            let path = Path::new(file);
            if file.is_empty() || !path.is_absolute() || exists(path) {
                return None;
            }
            Some(GoneCopy { server_id: server.id.clone(), name: server.name.clone(), origin_label: label(path, home) })
        })
        .collect()
}

/// `path` with HOME shown as `~`, joined with `/` on every OS like the discovered rows.
fn label(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) => {
            let parts: Vec<_> = rest.components().map(|c| c.as_os_str().to_string_lossy()).collect();
            format!("~/{}", parts.join("/"))
        }
        None => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copy(id: &str, kind: Option<&str>, reference: Option<&str>) -> ManagedServer {
        ManagedServer {
            id: id.to_string(),
            name: format!("{id}-name"),
            enabled: true,
            source_kind: kind.map(str::to_string),
            source_ref: reference.map(str::to_string),
            ..Default::default()
        }
    }

    #[test]
    fn a_copy_is_gone_once_its_source_file_is_removed() {
        let dir = std::env::temp_dir().join(format!("cg09-gone-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(".mcp.json");
        std::fs::write(&file, "{}").unwrap();
        let reference = file.display().to_string();
        let local = format!("{}#/work/app", dir.join(".claude.json").display());
        std::fs::write(dir.join(".claude.json"), "{}").unwrap();
        let managed = [copy("proj", Some("S4"), Some(&reference)), copy("local", Some("S3"), Some(&local))];
        let exists = |p: &Path| p.is_file();
        assert!(gone_copies(&managed, Some(&dir), &exists).is_empty(), "both files are there");

        std::fs::remove_file(&file).unwrap();
        std::fs::remove_file(dir.join(".claude.json")).unwrap();
        let gone = gone_copies(&managed, Some(&dir), &exists);
        assert_eq!(
            gone,
            vec![
                GoneCopy { server_id: "proj".into(), name: "proj-name".into(), origin_label: "~/.mcp.json".into() },
                GoneCopy { server_id: "local".into(), name: "local-name".into(), origin_label: "~/.claude.json".into() },
            ]
        );
        assert_eq!(gone_copies(&managed, None, &exists)[0].origin_label, reference, "no HOME: the full path");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn connectors_app_made_rows_and_relative_refs_are_never_gone() {
        let missing = |_: &Path| false;
        let abs = std::env::temp_dir().join("cg09-nowhere.json").display().to_string();
        let managed = [
            copy("made-here", None, None),
            copy("connector", Some("claudeai"), Some("global")),
            copy("plugin", Some("S5"), Some(&abs)),
            copy("relative", Some("S2"), Some("conf/.claude.json")),
            copy("empty", Some("S7"), Some("")),
        ];
        assert!(gone_copies(&managed, None, &missing).is_empty());
    }
}
