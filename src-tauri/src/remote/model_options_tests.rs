use super::*;
use crate::commands::models::fixtures::{add_account, memory_db, scanned, scanned_aliases, set};
use crate::remote::protocol::StreamPayload;

#[tokio::test]
async fn legacy_rows_offer_the_controller_nothing() {
    let db = memory_db().await;
    set(&db, "codex_models_cache_by_account", r#"{"default":{"account_key":"default","account_label":"Global","source":"codex debug models","refreshed_at":"t","models":[{"value":"gpt-5.5","label":"gpt-5.5","description":null}],"error":null,"error_at":null}}"#).await;
    let frame = catalog_frame(&db).await.unwrap();
    assert!(frame.engines.is_empty());
    assert!(frame.codex_models.is_empty());
    assert!(frame.model_sources.is_empty());
    assert_eq!(frame.default_engine.as_deref(), Some("claude"));
}

#[tokio::test]
async fn the_frame_carries_verified_sources_defaults_and_project_overrides() {
    let db = memory_db().await;
    add_account(&db, "claude", "a1", true).await;
    add_account(&db, "claude", "a2", false).await;
    scanned(&db, "claude", &["claude-opus-5-5[1m]", "claude-opus-5-5"], Some("claude-opus-5-5")).await;
    add_account(&db, "codex", "x1", true).await;
    add_account(&db, "codex", "x2", false).await;
    scanned(&db, "codex", &["gpt-6.2-sol", "gpt-6.2-astra"], None).await;
    let mut caches = models::snapshot(&db).await.unwrap().codex;
    caches.get_mut("x1").unwrap().models[0].context_window = Some(600_000);
    caches.get_mut("x1").unwrap().models[0].effort_levels = vec!["medium".into(), "high".into()];
    caches.get_mut("x2").unwrap().models[0].context_window = Some(500_000);
    set(&db, "codex_models_cache_by_account", &serde_json::to_string(&caches).unwrap()).await;
    set(&db, "enabled_models", r#"{"claude":["claude-opus-5-5"],"codex":["gpt-6.2-sol"]}"#).await;
    sqlx::query(
        "INSERT INTO projects (id, name, path, created_at, default_engine_override, default_model_claude, claude_account_id) VALUES ('p1', 'p', '/p', 'c', 'claude', 'claude-opus-5-5', 'a1')",
    )
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p2', 'q', '/q', 'c')").execute(&db).await.unwrap();

    let frame = catalog_frame(&db).await.unwrap();
    let engines: Vec<_> = frame.engines.iter().map(|e| (e.id.as_str(), e.default_model.as_deref(), e.models.len())).collect();
    assert_eq!(engines, [("claude", Some("claude-opus-5-5"), 1), ("codex", Some("gpt-6.2-sol"), 1)]);
    // Rows before the enabled filter, which the controller applies per project.
    assert_eq!(frame.claude_models.len(), 2);
    let sources: Vec<_> = frame.model_sources.iter().map(|s| (s.engine.as_str(), s.account_id.as_deref())).collect();
    assert_eq!(sources, [("claude", Some("a1")), ("claude", Some("a2")), ("codex", Some("x1")), ("codex", Some("x2"))]);
    assert_eq!(frame.model_sources[0].reported_default.as_deref(), Some("claude-opus-5-5"));
    assert_eq!(frame.project_defaults.keys().collect::<Vec<_>>(), ["p1"]);
    assert_eq!(frame.project_defaults["p1"].claude_account_id.as_deref(), Some("a1"));

    let payload = StreamPayload::EngineModelOptions {
        engines: frame.engines,
        claude_models: frame.claude_models,
        codex_models: frame.codex_models,
        claude_accounts: Vec::new(),
        codex_accounts: Vec::new(),
        enabled_models: None,
        project_enabled_models: Default::default(),
        default_permission_mode: None,
        project_permission_modes: Default::default(),
        model_sources: frame.model_sources,
        project_defaults: frame.project_defaults,
        default_engine: frame.default_engine,
    };
    let json = serde_json::to_value(&payload).unwrap();
    assert_eq!(json["model_sources"][2], serde_json::json!({
        "engine": "codex", "account_id": "x1",
        "models": [{ "value": "gpt-6.2-sol", "label": "gpt-6.2-sol", "effort_levels": ["medium", "high"], "context_window": 600000 }],
        "default_model": "gpt-6.2-sol", "reported_default": null,
    }));
    assert_eq!(json["codex_models"].as_array().unwrap().len(), 2);
    assert_eq!(json["codex_models"][0]["context_window"], 600000);
    assert!(json["codex_models"][1].get("context_window").is_none());
    // Codex reasoning levels reach the controller on both paths; a row without any has no key.
    assert_eq!(json["codex_models"][0]["effort_levels"], serde_json::json!(["medium", "high"]));
    assert!(json["codex_models"][1].get("effort_levels").is_none());
    assert!(json["model_sources"][0]["models"][0].get("effort_levels").is_none());
    assert_eq!(json["model_sources"][3]["models"].as_array().unwrap().len(), 1);
    assert_eq!(json["model_sources"][3]["models"][0]["context_window"], 500000);
    assert_eq!(json["default_engine"], "claude");
    assert_eq!(json["project_defaults"]["p1"]["model_claude"], "claude-opus-5-5");
    let round_trip: StreamPayload = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(serde_json::to_value(round_trip).unwrap(), json);
    // An older host's frame still reads, without the new fields.
    let old: StreamPayload = serde_json::from_value(serde_json::json!({ "kind": "engine_model_options", "engines": [] })).unwrap();
    assert!(matches!(old, StreamPayload::EngineModelOptions { ref model_sources, default_engine: None, .. } if model_sources.is_empty()));
}

/// A Project default saved as a Claude alias reaches the controller as the id its
/// account's scan maps it to, since the controller matches defaults by exact id.
#[tokio::test]
async fn a_project_default_alias_is_sent_as_its_mapped_id() {
    let db = memory_db().await;
    add_account(&db, "claude", "a1", true).await;
    scanned_aliases(&db).await;
    for (id, model) in [("p1", "sonnet"), ("p2", "opusplan"), ("p3", "claude-haiku-5-5")] {
        sqlx::query("INSERT INTO projects (id, name, path, created_at, default_model_claude) VALUES (?, ?, ?, 'c', ?)")
            .bind(id)
            .bind(id)
            .bind(format!("/{id}"))
            .bind(model)
            .execute(&db)
            .await
            .unwrap();
    }
    let defaults = catalog_frame(&db).await.unwrap().project_defaults;
    let sent: Vec<_> = defaults.values().map(|d| d.model_claude.as_deref()).collect();
    assert_eq!(sent, [Some("claude-sonnet-5-5"), Some("opusplan"), Some("claude-haiku-5-5")]);
}
