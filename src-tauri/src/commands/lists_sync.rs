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
}
