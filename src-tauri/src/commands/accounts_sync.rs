//! Tells every window that one kind of account list changed, so a list loaded
//! elsewhere (the main window while Settings has its own window) re-reads it.
//! Emitted from the write commands themselves, not the UI, so a change made by
//! a remote Controller refreshes the desktop windows too. `src/lib/accountsSync.ts`
//! listens.

use serde::Serialize;
use tauri::{AppHandle, Emitter};

pub const CHANGED_EVENT: &str = "accounts:changed";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AccountKind {
    Github,
    Gitlab,
    Aws,
    Azure,
    Google,
    Claude,
    Codex,
}

#[derive(Debug, Clone, Serialize)]
struct Changed {
    kind: AccountKind,
}

/// Best effort: the write already succeeded, a missed event only delays a list.
pub fn emit_changed(app: &AppHandle, kind: AccountKind) {
    let _ = app.emit(CHANGED_EVENT, Changed { kind });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_names_the_kind_as_the_ui_expects() {
        let json = serde_json::to_value(Changed { kind: AccountKind::Github }).unwrap();
        assert_eq!(json, serde_json::json!({ "kind": "github" }));
        let json = serde_json::to_value(Changed { kind: AccountKind::Codex }).unwrap();
        assert_eq!(json, serde_json::json!({ "kind": "codex" }));
    }
}
