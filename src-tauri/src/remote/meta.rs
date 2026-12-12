//! Per-run engine/model/permission-mode selection — the single source of truth
//! shared between the desktop composer and a remote controller.
//!
//! Both surfaces write their selection through [`apply_run_meta`], which:
//!   1. merges the patch into the in-memory [`RunMetaStore`] (so a freshly
//!      pairing controller can be handed the current snapshot), then
//!   2. emits `run:meta:<run_id>` to the desktop webview (so the OTHER surface's
//!      change reflects in the composer), and
//!   3. publishes [`RemoteRunEvent::Meta`] onto the [`RemoteBus`] (so the forwarder
//!      seals it to the controller).
//!
//! The result is lock-step, bidirectional, realtime sync: whoever changes a
//! selector, both composers converge on the same values.

use crate::remote::bus::{RemoteBus, RemoteRunEvent};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, State};

/// A run's current selector state. Fields are `Option` so a partial patch (e.g.
/// only the permission mode changed) never clobbers the others with a blank.
#[derive(Debug, Clone, Default, Serialize)]
pub struct RunMeta {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
}

/// Tauri-managed store of the latest selection per run id.
#[derive(Default)]
pub struct RunMetaStore {
    inner: Mutex<HashMap<String, RunMeta>>,
}

impl RunMetaStore {
    /// The current snapshot for `run_id`, if any surface has published one.
    pub fn get(&self, run_id: &str) -> Option<RunMeta> {
        self.inner.lock().ok()?.get(run_id).cloned()
    }

    /// Merge a patch into the stored meta and return the merged result. `None`
    /// fields in the patch leave the existing value untouched; a `Some("")` also
    /// leaves it untouched (blank means "no opinion", not "clear").
    pub fn merge(
        &self,
        run_id: &str,
        engine: Option<String>,
        model: Option<String>,
        permission_mode: Option<String>,
    ) -> RunMeta {
        // A poisoned lock means some other thread panicked mid-merge. The map
        // holds plain composer selections with no cross-entry invariant, so the
        // worst case is one stale field — far better than taking the whole app
        // down over a UI selector.
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let entry = guard.entry(run_id.to_string()).or_default();
        if let Some(v) = engine.filter(|s| !s.trim().is_empty()) {
            entry.engine = Some(v);
        }
        if let Some(v) = model.filter(|s| !s.trim().is_empty()) {
            entry.model = Some(v);
        }
        if let Some(v) = permission_mode.filter(|s| !s.trim().is_empty()) {
            entry.permission_mode = Some(v);
        }
        crate::runs::codex_plan_mode::note_selected(run_id, entry.permission_mode.as_deref());
        entry.clone()
    }
}

/// Merge a selection patch and fan it out to BOTH surfaces (desktop event +
/// controller bus). Called by the desktop command below and by the remote
/// `set_run_meta` handler, so a change from either side reaches the other.
pub fn apply_run_meta(
    app: &AppHandle,
    store: &RunMetaStore,
    bus: &RemoteBus,
    run_id: &str,
    engine: Option<String>,
    model: Option<String>,
    permission_mode: Option<String>,
) -> RunMeta {
    store.apply_run_meta(app, bus, run_id, engine, model, permission_mode, None)
}

#[derive(Clone, Serialize)]
struct DesktopMeta<'a> {
    #[serde(flatten)]
    selection: &'a RunMeta,
    origin: Option<String>,
}

impl RunMetaStore {
    #[allow(clippy::too_many_arguments)]
    fn apply_run_meta(
        &self,
        app: &AppHandle,
        bus: &RemoteBus,
        run_id: &str,
        engine: Option<String>,
        model: Option<String>,
        permission_mode: Option<String>,
        origin: Option<String>,
    ) -> RunMeta {
        let merged = self.merge(run_id, engine, model, permission_mode);
        // Reflect on the desktop composer (the origin ignores its own echo).
        let _ = app.emit(&format!("run:meta:{run_id}"), DesktopMeta { selection: &merged, origin });
        // Reflect on the controller (no-op when no forwarder is subscribed).
        bus.publish(RemoteRunEvent::Meta {
            run_id: run_id.to_string(),
            engine: merged.engine.clone(),
            model: merged.model.clone(),
            permission_mode: merged.permission_mode.clone(),
        });
        merged
    }
}

/// Desktop-side command: the composer pushes a pick the user made (engine/model/
/// permission) here so the store stays authoritative and the controller mirrors
/// it; it returns the run's stored picks. With nothing to change it only reads.
/// A remote desktop's refused mode is refused whole (`permission_ceiling`).
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn set_run_meta(
    app: AppHandle,
    webview: tauri::Webview,
    db: State<'_, crate::db::Db>,
    store: State<'_, RunMetaStore>,
    bus: State<'_, RemoteBus>,
    run_id: String,
    origin: Option<String>,
    engine: Option<String>,
    model: Option<String>,
    permission_mode: Option<String>,
) -> Result<RunMeta, String> {
    // A view opening the run reads the picks other surfaces made; nothing changes.
    if engine.is_none() && model.is_none() && permission_mode.is_none() {
        return Ok(store.get(&run_id).unwrap_or_default());
    }
    use crate::remote::permission_ceiling as ceiling;
    if ceiling::meta_refused(crate::remote::guard::from_remote_bridge(&webview), permission_mode.as_deref()) {
        return Err(ceiling::refuse_meta(&app, db.inner(), &run_id, permission_mode.as_deref().unwrap_or_default()).await);
    }
    // Nothing is stored or broadcast for a selection the run could not start with.
    crate::commands::runs::session_selection::check_patch(db.inner(), &run_id, engine.as_deref(), model.as_deref()).await?;
    store.apply_run_meta(
        &app,
        &bus,
        &run_id,
        engine,
        model,
        permission_mode,
        origin,
    );
    Ok(store.get(&run_id).unwrap_or_default())
}

/// Fill a snapshot's blank engine / model from the run's own row: what the run
/// continues with while no surface has picked one. The saved model stands in only
/// for the engine it ran on, as the desktop composer's model menu shows it — so a
/// controller resolves a `[1m]` run to the 1M context window, not 200K.
pub fn with_run_fallback(
    mut meta: RunMeta,
    run_engine: Option<String>,
    run_model: Option<String>,
) -> RunMeta {
    let blank = |v: &Option<String>| v.as_deref().unwrap_or("").trim().is_empty();
    if blank(&meta.engine) {
        meta.engine = run_engine.clone();
    }
    if blank(&meta.model) && meta.engine == run_engine {
        meta.model = run_model;
    }
    meta
}

#[cfg(test)]
mod tests {
    use super::{with_run_fallback, RunMeta};

    fn s(v: &str) -> Option<String> {
        Some(v.to_string())
    }

    #[test]
    fn no_pick_takes_the_runs_saved_model() {
        let m = with_run_fallback(RunMeta::default(), s("claude"), s("claude-opus-5-5[1m]"));
        assert_eq!(m.engine.as_deref(), Some("claude"));
        assert_eq!(m.model.as_deref(), Some("claude-opus-5-5[1m]"));
    }

    #[test]
    fn a_pick_wins_over_the_saved_model() {
        let picked = RunMeta { engine: s("claude"), model: s("claude-opus-5-5"), permission_mode: None };
        let m = with_run_fallback(picked, s("claude"), s("claude-opus-5-5[1m]"));
        assert_eq!(m.model.as_deref(), Some("claude-opus-5-5"));
    }

    #[test]
    fn another_engine_picked_does_not_take_the_saved_model() {
        let picked = RunMeta { engine: s("codex"), model: None, permission_mode: None };
        let m = with_run_fallback(picked, s("claude"), s("claude-opus-5-5[1m]"));
        assert_eq!(m.engine.as_deref(), Some("codex"));
        assert_eq!(m.model, None);
    }
}
