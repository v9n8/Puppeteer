//! Thread sources (DV-91): the gates of the shared and Slack-only commands, rows
//! of an off source, the per-source translate default and the reply check.

use super::*;
use crate::slack_threads::sources;

#[test]
fn translate_default_follows_the_source_unless_a_setting_says_otherwise() {
    for (source, stored, want) in [
        ("slack", None, true),
        ("telegram", None, false),
        ("discord", None, false),
        ("slack", Some("false"), false),
        ("telegram", Some("true"), true),
        ("telegram", Some(" true "), true),
        ("slack", Some("garbage"), true),
        ("telegram", Some(""), false),
    ] {
        assert_eq!(sources::translate_default_from(source, stored), want, "{source} {stored:?}");
    }
    assert!(crate::commands::settings::is_portable_setting("threads.translate_default.slack"));
    assert!(crate::commands::settings::is_portable_setting("threads.translate_default.telegram"));
}

#[tokio::test]
async fn translate_default_reads_the_stored_setting() {
    let db = memory_db().await;
    assert!(sources::translate_default(&db, "slack").await);
    assert!(!sources::translate_default(&db, "telegram").await);
    crate::commands::settings::set_setting(&db, "threads.translate_default.slack", "false")
        .await
        .unwrap();
    assert!(!sources::translate_default(&db, "slack").await);
}

#[tokio::test]
async fn shared_gate_opens_with_any_source_and_slack_gate_with_slack_only() {
    let db = memory_db().await;
    assert_eq!(sources::require_shared(&db).await.unwrap(), vec!["slack"]);
    assert!(sources::require_slack(&db).await.is_ok());

    set_slack(&db, false).await;
    set_prop(&db, "telegram", true).await;
    assert_eq!(sources::require_shared(&db).await.unwrap(), vec!["telegram"]);
    assert_eq!(
        sources::require_slack(&db).await.unwrap_err(),
        "feature_disabled: integrations.slack"
    );

    set_prop(&db, "telegram", false).await;
    assert_eq!(
        sources::require_shared(&db).await.unwrap_err(),
        "feature_disabled: integrations.slack, integrations.discord, integrations.telegram"
    );
    let busy = sources::shared_gate(Err("pool timed out".into())).unwrap_err();
    assert_eq!(busy, "database_busy: pool timed out");
    assert_eq!(sources::prop_of("discord"), Some("integrations.discord"));
    assert_eq!(sources::prop_of("matrix"), None);
}

#[tokio::test]
async fn rows_of_an_off_source_are_hidden_and_answer_not_found() {
    let db = memory_db().await;
    source_row(&db, "s-row", "slack", "C1", Some(LINK)).await;
    source_row(&db, "t-row", "telegram", "tg:1", None).await;
    set_slack(&db, false).await;
    set_prop(&db, "telegram", true).await;

    let on = sources::require_shared(&db).await.unwrap();
    let all = store::list(&db, None, None).await.unwrap();
    assert_eq!(all.len(), 2);
    let shown = sources::keep_enabled(all, &on);
    assert_eq!(
        shown.iter().map(|t| (t.id.as_str(), t.source.as_str(), t.translate)).collect::<Vec<_>>(),
        vec![("t-row", "telegram", false)]
    );

    assert!(sources::require_visible(&db, "t-row", &on).await.is_ok());
    let hidden = sources::require_visible(&db, "s-row", &on).await.unwrap_err();
    let missing = sources::require_visible(&db, "nope", &on).await.unwrap_err();
    assert_eq!(hidden.code, "not_found");
    assert_eq!(missing.code, "not_found");
    let ids: Vec<String> = ["s-row", "nope", "t-row"].map(String::from).to_vec();
    assert_eq!(sources::visible_ids(&db, &ids, &on).await.unwrap(), vec!["t-row"]);
}

#[tokio::test]
async fn a_file_of_a_hidden_thread_is_not_found() {
    let db = memory_db().await;
    source_row(&db, "s-row", "slack", "C1", Some(LINK)).await;
    sqlx::query(
        "INSERT INTO slack_files (id, thread_id, slack_file_id, message_ts, name, size, \
         download_status, created_at) VALUES ('f1', 's-row', 'F1', ?, 'a.png', 1, 'done', 'x')",
    )
    .bind(ROOT)
    .execute(&db)
    .await
    .unwrap();
    assert!(sources::require_visible_file(&db, "f1", &["slack"]).await.is_ok());
    let e = sources::require_visible_file(&db, "f1", &["telegram"]).await.unwrap_err();
    assert_eq!(e.code, "not_found");
}

#[tokio::test]
async fn reply_on_a_non_slack_row_is_refused_before_any_request() {
    let env = Env::new("reply-source").await;
    source_row(&env.db, "t-row", "telegram", "tg:1", Some(LINK)).await;
    let e = env.state.post_reply("t-row", "hi").await.unwrap_err();
    assert_eq!(e.code, "reply_unsupported");
    assert!(env.mock.requests("").is_empty());
    assert!(env.mock.with(|d| d.posted.is_empty()));
    assert!(sources::check_reply("slack").is_ok());
    assert_eq!(sources::check_reply("discord").unwrap_err().code, "reply_unsupported");
}

#[tokio::test]
async fn a_new_slack_thread_takes_the_slack_translate_default() {
    let env = Env::new("add-default").await;
    let id = env.add(LINK).await;
    let s = store::get_summary(&env.db, &id).await.unwrap();
    assert_eq!((s.source.as_str(), s.translate), ("slack", true));

    crate::commands::settings::set_setting(&env.db, "threads.translate_default.slack", "false")
        .await
        .unwrap();
    let other = env.add(&LINK.replace("C0B83GHDTFG", "C0000000009")).await;
    assert!(!store::get_summary(&env.db, &other).await.unwrap().translate);
    // An existing row keeps its switch on re-import.
    env.add(LINK).await;
    assert!(store::get_summary(&env.db, &id).await.unwrap().translate);
}

/// Body of `pub async fn <name>` in `src` (up to the next command).
fn body<'a>(src: &'a str, name: &str) -> &'a str {
    let start = src
        .find(&format!("pub async fn {name}("))
        .unwrap_or_else(|| panic!("command {name} not found"));
    let rest = &src[start..];
    let end = rest.find("#[tauri::command]").unwrap_or(rest.len());
    &rest[..end]
}

#[test]
fn every_thread_command_has_the_right_gate() {
    let threads = include_str!("../../commands/slack_threads.rs");
    let translate = include_str!("../../commands/thread_translate.rs");
    let shared = [
        (threads, "list_slack_threads"),
        (threads, "get_slack_thread"),
        (threads, "open_slack_file"),
        (threads, "mark_slack_thread_seen"),
        (threads, "rename_slack_thread"),
        (threads, "set_slack_thread_project"),
        (threads, "reorder_slack_threads"),
        (threads, "delete_slack_threads"),
        (threads, "link_slack_thread_run"),
        (threads, "unlink_slack_thread_run"),
        (threads, "list_slack_thread_runs"),
        (threads, "list_run_slack_threads"),
        (translate, "set_slack_thread_translate"),
        (translate, "retry_failed_translations"),
        (translate, "get_thread_translate_defaults"),
        (translate, "set_thread_translate_default"),
    ];
    for (src, name) in shared {
        let b = body(src, name);
        assert!(b.contains("shared(") || b.contains("shared_row("), "{name}: no shared gate");
        assert!(!b.contains("slack_only(") && !b.contains("require_slack("), "{name}: Slack gate");
    }
    // Refresh and re-translate follow the row's own source (an imported thread
    // answers `reimport_required` with Slack off).
    for name in ["refresh_slack_thread", "retranslate_slack_thread"] {
        let b = body(threads, name);
        assert!(b.contains("shared_row(&state, &id)"), "{name}: no row gate");
        assert!(!b.contains("slack_only(") && !b.contains("slack_row("), "{name}: Slack gate");
    }
    let slack_only = [
        "add_slack_thread",
        "translate_slack_reply",
        "post_slack_thread_reply",
        "get_slack_token_status",
        "check_slack_dm_scopes",
        "list_slack_channel_sources",
        "validate_slack_channel_source",
    ];
    for name in slack_only {
        let b = body(threads, name);
        assert!(
            b.contains("slack_only(&state)") || b.contains("slack_row(&state") || b.contains("require_slack("),
            "{name}: no Slack gate"
        );
    }
    // Per-id Slack commands also hide rows of a source that is off.
    {
        let name = "post_slack_thread_reply";
        assert!(body(threads, name).contains("slack_row(&state, &id)"), "{name}: no row gate");
    }
    let row_gate = &threads[threads.find("async fn slack_row(").unwrap()..];
    assert!(row_gate[..row_gate.find("\n}").unwrap()].contains("shared_row(state, id)"));
    assert!(!threads.contains("fn require("));
}
