//! The Claude fallback model a run hands its sidecar
//! (`commands::runs::apply_claude_fallback_model`), kept off models that are
//! turned off in Settings › Model or the run's project (V3-64). The setting may
//! list several models: the ones off are dropped; with none left the run gets
//! what the shared rule (`model_policy::resolve_allowed`) picks for the
//! `sonnet` alias, the same target a Save moves the setting to.
//!
//! Start and resume each call [`allowed`] once before the env is set; resume
//! hands that same value to the warm-process probe, so the probe and the spawn agree.

use crate::commands::settings::DEFAULT_CLAUDE_FALLBACK_MODEL;
use crate::db::Db;
use crate::model_policy::resolve::Catalog;
use crate::model_policy::{self, is_disabled, resolve_allowed, EnabledModels};

/// The models `value` names that are still on, when some are off; `None` when none is.
fn still_on<'a>(value: &'a str, enabled: &EnabledModels) -> Option<Vec<&'a str>> {
    let items: Vec<&str> = value.split(',').map(str::trim).filter(|m| !m.is_empty()).collect();
    items.iter().any(|m| is_disabled("claude", m, enabled)).then(|| {
        items.into_iter().filter(|m| !is_disabled("claude", m, enabled)).collect()
    })
}

/// What to hand over instead of `setting` (`None` = unset, [`DEFAULT_CLAUDE_FALLBACK_MODEL`]),
/// and why; `None` while every model it names is on. `""` = no fallback.
fn choose(setting: Option<&str>, enabled: &EnabledModels, catalog: &Catalog) -> Option<(String, &'static str)> {
    let kept = still_on(setting.unwrap_or(DEFAULT_CLAUDE_FALLBACK_MODEL), enabled)?;
    if !kept.is_empty() {
        return Some((kept.join(","), "dropped"));
    }
    let a = resolve_allowed("claude", DEFAULT_CLAUDE_FALLBACK_MODEL, enabled, catalog);
    Some((a.model.unwrap_or_default(), a.reason.as_str()))
}

/// The `claude_fallback_model` value a Claude run of `project_id` hands to
/// `apply_claude_fallback_model`: `setting` while every model it names is on.
pub async fn allowed(db: &Db, project_id: &str, setting: Option<String>) -> Option<String> {
    let value = setting.as_deref().unwrap_or(DEFAULT_CLAUDE_FALLBACK_MODEL).trim().to_string();
    if value.is_empty() {
        return setting;
    }
    let enabled = model_policy::load_enabled_for(db, project_id).await;
    // The catalog is read only when no model of the setting is left.
    let catalog = match still_on(&value, &enabled) {
        None => return setting,
        Some(kept) if !kept.is_empty() => Catalog::default(),
        Some(_) => model_policy::load_catalog(db, "claude").await,
    };
    let (to, reason) = choose(setting.as_deref(), &enabled, &catalog)?;
    tracing::info!(event = "claude_fallback_off", project_id, from = %value, to = %to, reason);
    Some(to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::models::fixtures::{memory_db, scanned_aliases, set, REAL_SCAN};
    use crate::model_policy::resolve::Reason;

    fn scan() -> Catalog {
        Catalog { ids: REAL_SCAN.iter().map(|s| s.to_string()).collect(), reported_default: Some("claude-opus-5-5".into()) }
    }

    /// The listed ids on, with the stored scan's aliases.
    fn on(ids: &[&str]) -> EnabledModels {
        EnabledModels { claude: Some(ids.iter().map(|s| s.to_string()).collect()), ..Default::default() }.with_claude_aliases(
            [("sonnet", "claude-sonnet-5-5"), ("haiku", "claude-haiku-5-5"), ("opus", "claude-opus-5-5")]
                .into_iter()
                .map(|(a, id)| (a.to_string(), id.to_string()))
                .collect(),
        )
    }

    fn without_sonnet() -> Vec<&'static str> {
        REAL_SCAN.iter().copied().filter(|id| !id.contains("sonnet")).collect()
    }

    #[test]
    fn an_off_fallback_is_dropped_or_replaced() {
        let e = on(&["claude-haiku-4-5-20251001", "claude-sonnet-5-5", "claude-opus-5-5"]);
        // Some off: the ones on, in order.
        assert_eq!(
            choose(Some("claude-opus-4-8, claude-haiku-4-5-20251001"), &e, &scan()),
            Some(("claude-haiku-4-5-20251001".to_string(), "dropped"))
        );
        // All off: the `sonnet` alias, which is on.
        assert_eq!(choose(Some("claude-opus-4-8"), &e, &scan()), Some(("sonnet".to_string(), "kept")));
        // Unset with every Sonnet off: the shared rule's pick for `sonnet`.
        let no_sonnet = on(&without_sonnet());
        let want = resolve_allowed("claude", "sonnet", &no_sonnet, &scan());
        assert_ne!(want.reason, Reason::Kept);
        assert_eq!(choose(None, &no_sonnet, &scan()), Some((want.model.clone().unwrap(), want.reason.as_str())));
        // Nothing on at all: no fallback.
        assert_eq!(choose(None, &on(&[]), &scan()), Some((String::new(), "none_left")));
        // Unset or off with its models on: unchanged.
        assert_eq!(choose(None, &e, &scan()), None);
        assert_eq!(choose(Some(""), &on(&[]), &scan()), None);
        assert_eq!(choose(Some("sonnet, claude-opus-5-5"), &e, &scan()), None);
    }

    async fn project(db: &Db, id: &str, list: Option<String>) {
        sqlx::query("INSERT INTO projects (id, name, path, created_at, enabled_models) VALUES (?, ?, ?, 'c', ?)")
            .bind(id)
            .bind(id)
            .bind(format!("/{id}"))
            .bind(list)
            .execute(db)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn an_off_fallback_never_reaches_the_env() {
        let db = memory_db().await;
        scanned_aliases(&db).await;
        let no_sonnet = serde_json::json!({ "claude": without_sonnet() }).to_string();
        project(&db, "own", Some(no_sonnet.clone())).await;
        project(&db, "free", None).await;
        // The project's own list turns Sonnet off for its runs only.
        assert_eq!(allowed(&db, "own", None).await.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(allowed(&db, "free", None).await, None);
        assert_eq!(allowed(&db, "free", Some("claude-sonnet-5".into())).await.as_deref(), Some("claude-sonnet-5"));
        // The global list applies to every project.
        set(&db, model_policy::SETTING, &no_sonnet).await;
        assert_eq!(allowed(&db, "free", None).await.as_deref(), Some("claude-opus-5-5"));
        // Nothing on: the fallback is off ("" sets no env).
        set(&db, model_policy::SETTING, r#"{"claude":[]}"#).await;
        assert_eq!(allowed(&db, "free", Some("claude-sonnet-5, sonnet".into())).await.as_deref(), Some(""));
        assert_eq!(allowed(&db, "free", Some(String::new())).await.as_deref(), Some(""));
    }

    fn section<'a>(src: &'a str, from: &str, to: &str) -> &'a str {
        let body = &src[src.find(from).unwrap_or_else(|| panic!("{from}"))..];
        &body[..body.find(to).unwrap_or_else(|| panic!("{to}"))]
    }

    /// The spawns need an AppHandle, so check in the source that start and
    /// resume settle the fallback once, before the env and the warm probe get it.
    #[test]
    fn start_and_resume_resolve_the_fallback_before_handing_it_over() {
        let src = concat!(include_str!("../commands/runs/start.rs"), include_str!("../commands/runs/resume.rs")).replace("\r\n", "\n");
        let call = "crate::runs::claude_fallback::allowed(";
        for (from, to, after) in [
            ("pub(crate) async fn start_run_inner(", "\n}\n", "apply_claude_fallback_model(&mut cmd,"),
            ("pub(crate) async fn resume_run_with(", "\n}\n", "apply_claude_fallback_model(&mut cmd,"),
            ("pub(crate) async fn resume_run_with(", "\n}\n", "warm_spawn_env("),
        ] {
            let body = section(&src, from, to);
            assert_eq!(body.matches(call).count(), 1, "{from}");
            let at = body.find(call).unwrap();
            assert!(body.find(after).is_some_and(|i| at < i), "{from}: {after}");
        }
    }
}
