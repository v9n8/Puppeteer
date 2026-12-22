//! After a backup import, tell every window what changed, once per area, with the events the
//! windows already listen to. Emitted from the backend so the other windows refresh too, not
//! only the one that imported.

use super::super::ImportReport;
use crate::commands::accounts_sync::{self, AccountKind};
use crate::commands::lists_sync::{self, ListKind};
use crate::db::Db;
use crate::item_links::{self, ItemKind};
use serde::Serialize;
use sqlx::Row;
use std::collections::{BTreeMap, HashMap};
use tauri::{AppHandle, Emitter};

/// `src/lib/settingsSync.ts`: the settings store re-reads.
const SETTINGS_CHANGED: &str = "settings:changed";
/// `src/lib/appearanceSync.ts`: theme, palette and language apply live.
const APPEARANCE_CHANGED: &str = "appearance:changed";

/// Report section → the account list it fills.
const ACCOUNTS: [(&str, AccountKind); 7] = [
    ("githubAccounts", AccountKind::Github),
    ("gitlabAccounts", AccountKind::Gitlab),
    ("awsAccounts", AccountKind::Aws),
    ("azureAccounts", AccountKind::Azure),
    ("googleAccounts", AccountKind::Google),
    ("claudeAccounts", AccountKind::Claude),
    ("codexAccounts", AccountKind::Codex),
];
const LISTS: [(&str, ListKind); 2] = [("mcpServers", ListKind::McpServers), ("responseStyles", ListKind::ResponseStyles)];

#[derive(Debug, PartialEq)]
pub(super) enum Refresh {
    Settings(Vec<String>),
    Appearance(Appearance),
    Account(AccountKind),
    List(ListKind),
    Notes,
}

/// `appearance:changed` payload: only what the import wrote.
#[derive(Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Appearance {
    #[serde(skip_serializing_if = "Option::is_none")]
    theme: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    color_theme: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    language: Option<String>,
}

/// Every `settings` row, to tell afterwards which ones the import wrote.
pub(super) async fn rows(db: &Db) -> Result<HashMap<String, String>, String> {
    let rows = sqlx::query("SELECT key, value FROM settings").fetch_all(db).await.map_err(|e| e.to_string())?;
    Ok(rows.iter().map(|r| (r.get("key"), r.get("value"))).collect())
}

/// Keys of `settings` (the bundle's) whose row differs between `before` and `after`.
pub(super) fn changed_keys(
    settings: &BTreeMap<String, String>,
    before: &HashMap<String, String>,
    after: &HashMap<String, String>,
) -> Vec<String> {
    settings.keys().filter(|k| before.get(*k) != after.get(*k)).cloned().collect()
}

fn touched(report: &ImportReport, section: &str) -> bool {
    report.counts.get(section).is_some_and(|c| c.created + c.updated > 0)
}

/// One refresh per area the import created or updated something in; nothing for an import that
/// changed nothing. `written`: the settings keys it wrote, `settings`: their values.
pub(super) fn plan(report: &ImportReport, written: &[String], settings: &BTreeMap<String, String>) -> Vec<Refresh> {
    let mut out = Vec::new();
    if !written.is_empty() {
        out.push(Refresh::Settings(written.to_vec()));
        let value = |key: &str| written.iter().any(|k| k == key).then(|| settings.get(key).cloned()).flatten();
        let look = Appearance { theme: value("theme"), color_theme: value("color_theme"), language: value("language") };
        if look != Appearance::default() {
            out.push(Refresh::Appearance(look));
        }
    }
    out.extend(ACCOUNTS.iter().filter(|(s, _)| touched(report, s)).map(|(_, k)| Refresh::Account(*k)));
    out.extend(LISTS.iter().filter(|(s, _)| touched(report, s)).map(|(_, k)| Refresh::List(*k)));
    if touched(report, "notes") || touched(report, "secretNotes") {
        out.push(Refresh::Notes);
    }
    out
}

/// Best effort, like the other `*:changed` events: the import itself already went through.
pub(super) fn emit(app: &AppHandle, refreshes: &[Refresh]) {
    for refresh in refreshes {
        match refresh {
            Refresh::Settings(keys) => {
                let _ = app.emit(SETTINGS_CHANGED, serde_json::json!({ "keys": keys }));
            }
            Refresh::Appearance(look) => {
                let _ = app.emit(APPEARANCE_CHANGED, look);
            }
            Refresh::Account(kind) => accounts_sync::emit_changed(app, *kind),
            Refresh::List(kind) => lists_sync::emit_changed(app, *kind),
            Refresh::Notes => item_links::emit_changed(app, Some(ItemKind::Note)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::super::Counts;

    fn report(sections: &[(&str, usize, usize, usize)]) -> ImportReport {
        let mut report = ImportReport::default();
        for (s, created, updated, unchanged) in sections {
            report.counts.insert(s.to_string(), Counts { created: *created, updated: *updated, unchanged: *unchanged });
        }
        report
    }

    #[test]
    fn one_refresh_per_touched_area_and_none_for_unchanged_ones() {
        let r = report(&[
            ("githubAccounts", 1, 0, 0),
            ("codexAccounts", 0, 2, 0),
            ("awsAccounts", 0, 0, 3),
            ("mcpServers", 2, 0, 0),
            ("responseStyles", 0, 0, 1),
            ("notes", 1, 0, 0),
            ("secretNotes", 3, 0, 0),
            ("skills", 1, 0, 0),
        ]);
        assert_eq!(
            plan(&r, &[], &BTreeMap::new()),
            [
                Refresh::Account(AccountKind::Github),
                Refresh::Account(AccountKind::Codex),
                Refresh::List(ListKind::McpServers),
                Refresh::Notes,
            ]
        );
    }

    #[test]
    fn an_import_that_changed_nothing_refreshes_nothing() {
        assert!(plan(&ImportReport::default(), &[], &BTreeMap::new()).is_empty());
        let r = report(&[("githubAccounts", 0, 0, 2), ("notes", 0, 0, 1), ("settings", 0, 0, 4)]);
        assert!(plan(&r, &[], &BTreeMap::new()).is_empty());
    }

    #[test]
    fn written_theme_and_language_apply_live_with_only_the_written_fields() {
        let settings: BTreeMap<String, String> =
            [("theme", "dark"), ("language", "vi"), ("color_theme", "rose"), ("max_runs", "3")]
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
        // `color_theme` was already "rose" here: not written, so not sent.
        let written = ["language".to_string(), "max_runs".to_string(), "theme".to_string()];
        let refreshes = plan(&ImportReport::default(), &written, &settings);
        assert_eq!(refreshes.len(), 2);
        assert_eq!(refreshes[0], Refresh::Settings(written.to_vec()));
        let Refresh::Appearance(look) = &refreshes[1] else { panic!("{refreshes:?}") };
        assert_eq!(serde_json::to_value(look).unwrap(), serde_json::json!({ "theme": "dark", "language": "vi" }));
    }

    #[test]
    fn settings_without_a_look_change_send_no_appearance_event() {
        let settings: BTreeMap<String, String> = [("max_runs".to_string(), "3".to_string())].into();
        let refreshes = plan(&ImportReport::default(), &["max_runs".to_string()], &settings);
        assert_eq!(refreshes, [Refresh::Settings(vec!["max_runs".to_string()])]);
    }

    #[test]
    fn changed_keys_are_the_bundle_keys_whose_row_moved() {
        let settings: BTreeMap<String, String> =
            [("a", "1"), ("b", "2"), ("c", "3")].into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let before: HashMap<String, String> = [("a".to_string(), "1".to_string()), ("b".to_string(), "0".to_string())].into();
        let after: HashMap<String, String> = [
            ("a".to_string(), "1".to_string()),
            ("b".to_string(), "2".to_string()),
            ("c".to_string(), "3".to_string()),
            ("other".to_string(), "x".to_string()),
        ]
        .into();
        assert_eq!(changed_keys(&settings, &before, &after), ["b", "c"]);
    }

    #[test]
    fn the_events_match_what_the_windows_listen_for() {
        // The windows listen in TS; a renamed event or payload field there would silently stop the refresh.
        let settings = include_str!("../../../../src/lib/settingsSync.ts");
        assert!(settings.contains(&format!("SETTINGS_CHANGED = '{SETTINGS_CHANGED}'")), "settings event name");
        assert!(settings.contains("keys: string[]"), "settings payload field");
        let appearance = include_str!("../../../../src/lib/appearanceSync.ts");
        assert!(appearance.contains(&format!("APPEARANCE_CHANGED = '{APPEARANCE_CHANGED}'")), "appearance event name");
        let look = Appearance { theme: Some("dark".into()), color_theme: Some("rose".into()), language: Some("vi".into()) };
        let serde_json::Value::Object(fields) = serde_json::to_value(look).unwrap() else { panic!("not an object") };
        assert_eq!(fields.len(), 3);
        for field in fields.keys() {
            assert!(appearance.contains(&format!("{field}?: string")), "appearance payload field {field}");
        }
    }

    #[test]
    fn the_import_emits_after_the_feature_switches() {
        let src = include_str!("gate.rs").replace("\r\n", "\n");
        let body = crate::commands::accounts_sync::tests::fn_body(&src, "apply");
        let applied = body.find("apply_bundle(").expect("apply_bundle call");
        let emitted = body.find("refresh::emit(").expect("refresh::emit call");
        assert!(applied < emitted, "the refresh must follow the import, feature switches included");
        let bundle = include_str!("../settings_backup.rs").replace("\r\n", "\n");
        let apply_bundle = crate::commands::accounts_sync::tests::fn_body(&bundle, "apply_bundle");
        assert!(apply_bundle.contains("features::apply::changed"));
    }
}
