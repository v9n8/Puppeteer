use super::*;

#[test]
fn the_allowlist_is_remote_settable() {
    // Written out again on purpose: a key added to REMOTE_SETTABLE must be added here too.
    let expected = [
        "theme",
        "language",
        "color_theme",
        "week_start",
        "palette.config",
        "keymap.config",
        "whats_new_seen_version",
        "default_engine",
        "claude_model",
        "claude_fallback_model",
        "codex_model",
        "codex_fallback_model",
        "default_permission_mode",
        "default_effort",
        "default_style",
        "enabled_models",
        "default_max_workers",
        "worker_effort",
        "claude_subagent_model",
        "claude_subagent_effort",
        "claude_auto_compact_window",
        "claude_verify_on_stop_watched",
        "routing.policy_enabled",
        "routing.escalation_enabled",
        "routing.auto_update",
        "context_warn_percent",
        "context_limit_override",
        "budget_5h_percent",
        "budget_week_percent",
        "quota_warn_percent",
        "claude_auto_balance",
        "claude_auto_balance_min_swap_minutes",
        "claude_auto_balance_swap_threshold_pct",
        "codex_auto_balance",
        "codex_auto_balance_min_swap_minutes",
        "codex_auto_balance_swap_threshold_pct",
        "translate_engine",
        "translate_model",
        "translate_codex_model",
        "translate_target_lang",
        "translate_style",
        "quit_background_policy",
        "notes.reminder_lead_minutes",
    ];
    for key in expected {
        assert!(may_set(key), "{key}");
    }
    let mut listed = REMOTE_SETTABLE.to_vec();
    listed.sort_unstable();
    listed.dedup();
    assert_eq!(listed.len(), REMOTE_SETTABLE.len(), "a key is listed twice");
    assert_eq!(REMOTE_SETTABLE.len(), expected.len());
}

#[test]
fn the_allowlist_and_the_denylist_are_disjoint() {
    for key in REMOTE_SETTABLE {
        assert!(!denied(key), "{key} is allowlisted and denied: decide which");
    }
}

#[test]
fn local_only_keys_stay_refused() {
    for key in LOCAL_ONLY {
        assert!(!may_set(key), "{key}");
    }
    for key in [
        "remote_enabled",
        "remote_relay_url",
        "remote_login_legacy_salt",
        "feature.remote",
        "feature._seeded",
        "inbox_api_enabled",
        crate::runs::routing::update::LAST_SETTING,
        crate::runs::routing::update::PROPOSAL_SETTING,
        crate::runs::routing::update::NOTICE_SETTING,
        "claude_auto_balance_last_swap_at",
        "codex_auto_balance_last_swap_at",
        crate::commands::updates::SKIPPED_SETTING,
        "",
    ] {
        assert!(!may_set(key), "{key}");
    }
}

#[test]
fn only_exact_keys_are_allowed() {
    assert!(may_set("palette.config"));
    for key in ["palette.", "palette.later", "keymap.later", "theme.x", "xtheme"] {
        assert!(!may_set(key), "{key}");
    }
}

/// The keys of the frontend's `AppSettings` interface (`useSettingsForm.ts`).
fn form_keys(ts: &str) -> Vec<String> {
    let ts = ts.replace("\r\n", "\n");
    let body = &ts[ts.find("export interface AppSettings {").expect("AppSettings interface")..];
    let body = &body[..body.find("\n}").unwrap()];
    body.lines()
        .skip(1)
        .map(str::trim)
        .filter(|l| !l.starts_with("/") && !l.starts_with('*'))
        .filter_map(|l| l.strip_suffix(": string"))
        .map(|k| k.trim_matches('\'').to_string())
        .collect()
}

/// The value of `export const <name> = '…'` in `ts`.
fn ts_const(ts: &str, name: &str) -> String {
    let start = ts.find(&format!("export const {name} = '")).unwrap_or_else(|| panic!("{name}")) + name.len() + 17;
    ts[start..start + ts[start..].find('\'').unwrap()].to_string()
}

/// The frontend files that call `invoke('update_setting', …)`, relative to `src/`.
fn update_setting_writers() -> Vec<String> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../src");
    let mut out: Vec<String> = walkdir::WalkDir::new(&root)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| {
            let rel = e.path().strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
            let src = (rel.ends_with(".ts") || rel.ends_with(".vue")) && !rel.contains("__tests__");
            let src = if src { std::fs::read_to_string(e.path()).ok()? } else { return None };
            (src.contains("invoke('update_setting'") || src.contains("invoke(\"update_setting\"")).then_some(rel)
        })
        .collect();
    out.sort();
    out
}

/// Every key a person can reach is decided: allowlisted, or refused by a rule of `denied`
/// (`LOCAL_ONLY`, a registry key, a prefix, bookkeeping). A new one fails here until someone
/// decides whether a paired remote desktop may write it.
#[tokio::test]
async fn every_user_facing_key_is_decided() {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    let settings = crate::commands::settings::read_settings(&db).await.unwrap();
    let serde_json::Value::Object(fields) = serde_json::to_value(settings).unwrap() else { panic!("AppSettings") };

    let mut keys: Vec<String> = crate::commands::settings::PORTABLE_SETTING_KEYS.iter().map(|k| k.to_string()).collect();
    // `read_settings` maps these two rows to fields of another name.
    keys.extend(fields.keys().map(|f| match f.as_str() {
        "palette_config" => "palette.config".to_string(),
        "keymap_config" => "keymap.config".to_string(),
        f => f.to_string(),
    }));
    keys.extend(form_keys(include_str!("../../../src/components/settings/useSettingsForm.ts")));
    keys.push(ts_const(include_str!("../../../src/lib/commandPalette.ts"), "PALETTE_SETTING_KEY"));
    keys.push(ts_const(include_str!("../../../src/lib/keymap.ts"), "KEYMAP_SETTING_KEY"));
    keys.push(ts_const(include_str!("../../../src/lib/whatsNew.ts"), "SEEN_SETTING_KEY"));
    keys.push(ts_const(include_str!("../../../src/lib/remoteLegacySalt.ts"), "LEGACY_SALT_SETTING"));
    assert!(keys.len() > 100, "a source came back empty: {keys:?}");
    for key in &keys {
        assert!(
            REMOTE_SETTABLE.contains(&key.as_str()) || denied(key),
            "setting {key:?} is undecided: add it to REMOTE_SETTABLE (with a reason) or LOCAL_ONLY"
        );
    }

    // A new frontend writer may write a key none of the sources above lists.
    assert_eq!(
        update_setting_writers(),
        [
            "components/KeymapSettings.vue",
            "components/WhatsNewToast.vue",
            "components/settings/useSettingsForm.ts",
            "stores/commandPalette.ts",
            "stores/remoteControl.ts",
        ],
        "a new file calls update_setting: decide its keys here, then list it"
    );
}
