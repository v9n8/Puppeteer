//! Tells every window that the MCP server list, the response styles or the
//! model catalog changed, so a copy loaded elsewhere (the main window while
//! Settings has its own window) re-reads it. Emitted from the write commands
//! themselves, not the UI, so a change made by a remote Controller refreshes the
//! desktop windows too; saving a server an agent proposed is its approval, so
//! that save emits as well. `src/lib/listsSync.ts` listens.

use serde::Serialize;
use tauri::{AppHandle, Emitter};

pub const CHANGED_EVENT: &str = "lists:changed";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ListKind {
    McpServers,
    ResponseStyles,
    ModelCatalog,
}

#[derive(Debug, Clone, Serialize)]
struct Changed {
    kind: ListKind,
}

/// Best effort: the write already succeeded, a missed event only delays a list.
pub fn emit_changed(app: &AppHandle, kind: ListKind) {
    let _ = app.emit(CHANGED_EVENT, Changed { kind });
    crate::config_health::request_scan(app, "lists_changed");
}

/// The MCP server list changed (short on purpose: `commands/mcp.rs` is over the file-size cap).
pub fn mcp_changed(app: &AppHandle) {
    emit_changed(app, ListKind::McpServers);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_names_the_kind_as_the_ui_expects() {
        let kind = |k| serde_json::to_value(Changed { kind: k }).unwrap();
        assert_eq!(kind(ListKind::McpServers), serde_json::json!({ "kind": "mcp_servers" }));
        assert_eq!(kind(ListKind::ResponseStyles), serde_json::json!({ "kind": "response_styles" }));
        assert_eq!(kind(ListKind::ModelCatalog), serde_json::json!({ "kind": "model_catalog" }));
    }

    #[test]
    fn every_list_write_command_emits_its_own_kind() {
        use crate::commands::accounts_sync::tests::fn_body;
        let mcp = "mcp_changed(&app);";
        let styles = "emit_changed(&app, ListKind::ResponseStyles);";
        let catalog = "emit_changed(&app, ListKind::ModelCatalog);";
        let files = [
            (include_str!("mcp.rs"), &["create_mcp_server", "update_mcp_server", "delete_mcp_server"][..], mcp),
            (include_str!("mcp_export.rs"), &["import_mcp_server"], mcp),
            (include_str!("mcp_impact.rs"), &["disable_mcp_server"], mcp),
            (include_str!("../mcp_discovery/commands.rs"), &["import_discovered_mcp", "sync_discovered_mcp"], mcp),
            (include_str!("../mcp_discovery/connectors.rs"), &["set_mcp_connector_enabled", "set_mcp_connector_access"], mcp),
            (include_str!("response_styles.rs"), &["create_response_style", "update_response_style", "delete_response_style", "restore_builtin_styles"], styles),
            (include_str!("models.rs"), &["refresh_codex_models"], catalog),
            (include_str!("claude_model_list.rs"), &["discover_claude_models"], catalog),
        ];
        for (src, fns, emit) in files {
            let src = src.replace("\r\n", "\n");
            for name in fns {
                assert!(fn_body(&src, name).contains(emit), "{name} must call {emit}");
            }
        }
    }
}
