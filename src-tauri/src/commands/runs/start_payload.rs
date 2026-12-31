//! What a run start carries (`start_run`, the Conductor, Remote Control,
//! schedules). Kept beside `runs.rs`, which is over the file size cap.

use serde::Deserialize;

use super::ImageAttachment;

#[derive(Debug, Deserialize)]
pub struct StartRunPayload {
    pub run_id: String,
    pub engine_override: Option<String>,
    /// Per-run override of permission mode. When None we fall back to the
    /// project's default, else settings.default_permission_mode.
    pub permission_mode_override: Option<String>,
    /// Custom user prompt to use instead of the default analyze/review template.
    /// The file reference is still appended automatically.
    pub prompt_override: Option<String>,
    /// The account the caller showed for this launch. None delegates account
    /// resolution to the host; empty means the native CLI profile.
    pub expected_account_id: Option<String>,
    /// Per-run model override. When None/empty we fall back to the run's own
    /// model, else the project's, else the per-engine default model setting
    /// (claude_model / codex_model); empty means engine default.
    pub model_override: Option<String>,
    /// Per-run reasoning effort. When None/empty we fall back to the run's own,
    /// else the project's, else the `default_effort` setting; empty there means
    /// the engine's default.
    #[serde(default)]
    pub effort_override: Option<String>,
    /// Per-run response style (UX-17): a built-in key or a style id. When
    /// None/empty the run keeps its own stored style, else the default style.
    #[serde(default)]
    pub style_override: Option<String>,
    /// Images pasted into the composer for the first turn.
    #[serde(default)]
    pub images: Vec<ImageAttachment>,
    /// Proceed even when the global token budget is exceeded (user confirmed).
    #[serde(default)]
    pub override_budget: bool,
    /// Extra text appended to the system prompt, on top of any git-account
    /// context. Used by the Conductor to inject role/orchestration framing.
    #[serde(default)]
    pub append_system_prompt: Option<String>,
    /// When set, this run is a Conductor: inject the loopback `conductor` MCP
    /// server (Streamable HTTP) carrying this bearer token so the run can drive
    /// worker sessions via the `session_*` tools. `None` for ordinary runs.
    #[serde(default)]
    pub conductor_token: Option<String>,
    /// Nobody watches this turn: a schedule fired it or Remote Control started
    /// it. It gets the `runs::unattended` limits.
    #[serde(default)]
    pub unattended: bool,
    /// "decline": start without the project's own Claude settings (the user chose so in
    /// the trust dialog). None: the stored decision (`runs::project_trust`).
    #[serde(default)]
    pub project_settings_choice: Option<String>,
    /// `[log:info]` lines the caller resolved before the start (a schedule's pins),
    /// put in the fresh run log next to the start's own notes. Never from IPC.
    #[serde(skip)]
    pub log_notes: Vec<String>,
}
