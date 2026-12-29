//! A project's own Claude settings (`.claude/settings.json`, `.claude/settings.local.json`,
//! plus the git root's or main checkout's `settings.local.json`) can approve tools, set env
//! and run hooks or helper commands. The CLI applies most of
//! them even in a folder nobody trusted (AF-22 probe), so a cloned repo could run commands
//! with no prompt. A run applies them only after the user approved that exact content;
//! otherwise it starts with [`ENV`], under which the CLI ignores the project's files but
//! still loads its CLAUDE.md, skills and commands. A project agent's own `permissionMode`
//! counts too (module `agents`): the CLI applies it in a run that is not untrusted.

use crate::commands::library_disk::config::{read_project_settings, read_root_local_settings};
use crate::db::Db;
use crate::secret_paths::SecretPaths;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use tauri::{AppHandle, State};

#[path = "project_trust_details.rs"]
mod details;
pub use details::KeyDetail;

#[path = "project_trust_agents.rs"]
mod agents;

/// Under it no persisted workspace trust counts, so the CLI ignores the project's settings.
pub const ENV: &str = "CLAUDE_CODE_IGNORE_PERSISTED_TRUST";

/// Keys that grant or run something. "a.b" = key b inside object a. Keys that only
/// restrict (`permissions.deny`) or that the run overrides (`permissions.defaultMode`,
/// project MCP servers under `strictMcpConfig`) are left out.
pub const SENSITIVE_KEYS: [&str; 13] = [
    "permissions.allow",
    "permissions.additionalDirectories",
    "env",
    "apiKeyHelper",
    "awsAuthRefresh",
    "awsCredentialExport",
    "gcpAuthRefresh",
    "otelHeadersHelper",
    "proxyAuthHelper",
    "statusLine",
    "hooks",
    "enabledPlugins",
    "extraKnownMarketplaces",
];

const CHANGED: &str = "project_settings_changed: The project's Claude settings changed after they were shown.";

/// Run-log lines of a resume that ignores the project's settings, so the user learns why
/// approved tools ask again. English like the other `[log:*]` lines; no key, file or value.
const UNAPPROVED_NOTE: &str = "[log:warn] The project's Claude settings are not applied to this turn: their content is not approved (it changed after the approval, or was never approved). Start a new session in this project to review and approve them.\n";
const UNREADABLE_NOTE: &str = "[log:warn] The project's Claude settings are not applied to this turn: a settings or agent file could not be read (a link out of the project, invalid JSON, or an agent file that is not readable text).\n";

/// Run → the settings hash whose [`UNAPPROVED_NOTE`] its log holds (a [`NoteClaim`] gives
/// back a note that never reached a kept log). A run left
/// untrusted resumes cold on most turns (the warm process lives ~2 min), and the same line
/// every turn was noise: one per content is enough, new content gets its own. In memory
/// only: after an app restart each run notes once more.
static NOTED: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Remember `hash` as noted for `run_id`; true when it differs from the last one.
fn should_note(run_id: &str, hash: &str) -> bool {
    let mut noted = NOTED.lock().unwrap_or_else(|e| e.into_inner());
    noted.insert(run_id.to_string(), hash.to_string()).as_deref() != Some(hash)
}

fn forget_note(run_id: &str) {
    NOTED.lock().unwrap_or_else(|e| e.into_inner()).remove(run_id);
}

/// The note a resume claimed in [`for_resume`]. A warm adopt, a stopped launch or an error
/// writes no log line that stays, so dropping the claim hands the note to the next resume;
/// [`NoteClaim::keep`] once the run's log is registered.
pub struct NoteClaim(Option<String>);

impl NoteClaim {
    pub fn new(run_id: &str, claimed: bool) -> Self {
        Self(claimed.then(|| run_id.to_string()))
    }

    pub fn keep(mut self) {
        self.0 = None;
    }
}

impl Drop for NoteClaim {
    fn drop(&mut self) {
        if let Some(run_id) = self.0.take() {
            forget_note(&run_id);
        }
    }
}

/// What a start must do about the project's settings. `details` shows what each key grants
/// for the dialog: env names only, never a value; every text redacted and capped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Check {
    /// No sensitive key: nothing to ask.
    NoQuestion,
    /// The content the user approved, unchanged.
    Trusted,
    /// Sensitive keys the user has not approved in this content.
    MustAsk { keys: Vec<String>, files: Vec<String>, hash: String, details: Vec<KeyDetail> },
    /// A file Puppeteer won't or can't read (a link out of the project, bad JSON): nothing
    /// safe to show, so the run ignores the project's settings.
    Unreadable,
}

/// How a Claude sidecar is spawned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Trusted,
    Untrusted,
}

impl Mode {
    /// Trusted removes [`ENV`], so a value in the app's own env never decides.
    pub fn apply(self, cmd: &mut tokio::process::Command) {
        match self {
            Mode::Trusted => cmd.env_remove(ENV),
            Mode::Untrusted => cmd.env(ENV, "1"),
        };
    }
}

/// Whether a value grants anything: empty or off values don't.
fn grants(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(on) => *on,
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        Value::Number(_) => true,
    }
}

fn value_at<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    match key.split_once('.') {
        Some((outer, inner)) => map.get(outer).and_then(Value::as_object).and_then(|o| o.get(inner)),
        None => map.get(key),
    }
}

fn holds(map: &Map<String, Value>, key: &str) -> bool {
    value_at(map, key).is_some_and(grants)
}

/// The folder whose `settings.local.json` the CLI applies on top of the run folder's own
/// files, as `projectSources` in `sidecar/run-settings.mjs` (probed on CLI 2.1.346): the first
/// folder up from the run folder's real path holding a `.git`, or its main checkout when that
/// is a worktree. `None` when no `.git` is up the tree or that folder is the run folder.
fn local_root(dir: &Path) -> Option<PathBuf> {
    let real = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let top = real.ancestors().find(|a| a.join(".git").exists())?;
    let root = worktree_main(top).unwrap_or_else(|| top.to_path_buf());
    (root != real).then_some(root)
}

/// The main checkout of the worktree whose root is `root`, by the CLI's rules (`worktreeMain`
/// in `sidecar/run-settings.mjs`): the `.git` file's `gitdir:` is `<common>/worktrees/<name>`,
/// its `commondir` leads to `<common>` and its `gitdir` back to this `.git`.
fn worktree_main(root: &Path) -> Option<PathBuf> {
    let real = |p: PathBuf| fs::canonicalize(&p).unwrap_or(p);
    let text = |p: PathBuf| fs::read_to_string(p).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    let dot_git = root.join(".git");
    let line = text(dot_git.clone())?.lines().find_map(|l| l.strip_prefix("gitdir:").map(|g| g.trim().to_string()))?;
    let gitdir = real(root.join(line));
    let (common, back) = (text(gitdir.join("commondir"))?, text(gitdir.join("gitdir"))?);
    let common = real(gitdir.join(common));
    if gitdir.parent() != Some(common.join("worktrees").as_path()) || real(gitdir.join(back)) != real(dot_git) {
        return None;
    }
    common.parent().map(Path::to_path_buf)
}

/// The files the CLI applies in `dir`: their sensitive keys and the hash of their content.
/// Never asks the DB.
fn read(dir: &Path, secret: &SecretPaths) -> Check {
    // (name shown, name hashed, content, keys looked up) of each file present, in the CLI's order.
    let mut layers: Vec<(String, String, Map<String, Value>, &[&str])> = Vec::new();
    for (rel, read) in read_project_settings(dir, secret) {
        let Ok(map) = read else { return Check::Unreadable };
        layers.extend(map.map(|map| (rel.to_string(), rel.to_string(), map, &SENSITIVE_KEYS[..])));
    }
    if let Some(root) = local_root(dir) {
        let (rel, read) = read_root_local_settings(&root, secret);
        let Ok(map) = read else { return Check::Unreadable };
        // Hashed under the run folder's own name, and left out when it equals that file: a
        // worktree has no copy of the main checkout's gitignored file and the same copy of a
        // committed one, so a worker there matches what was approved in the project folder.
        if let Some(map) = map.filter(|map| !layers.iter().any(|(_, r, own, _)| r == rel && own == map)) {
            layers.push((root.join(rel).display().to_string(), rel.to_string(), map, &SENSITIVE_KEYS[..]));
        }
    }
    // Last, so a project whose agents raise no mode hashes as it did before they counted.
    let Some(agent_layers) = agents::layers(dir, secret) else { return Check::Unreadable };
    layers.extend(agent_layers.into_iter().map(|(shown, rel, map)| (shown, rel, map, agents::KEYS)));
    let mut keys: Vec<&str> = Vec::new();
    let mut files = Vec::new();
    let mut details = Vec::new();
    // serde_json re-serialises the parsed map, so a whitespace edit keeps the hash and any
    // value change asks again.
    let mut content = String::new();
    for (shown, rel, map, looked_up) in layers {
        let found: Vec<&str> = looked_up.iter().copied().filter(|k| holds(&map, k)).collect();
        details.extend(details::for_keys(&shown, &map, &found));
        if !found.is_empty() {
            files.push(shown);
        }
        keys.extend(found);
        content.push_str(&rel);
        content.push('\n');
        content.push_str(&Value::Object(map).to_string());
        content.push('\n');
    }
    if keys.is_empty() {
        return Check::NoQuestion;
    }
    let keys = SENSITIVE_KEYS.iter().chain(agents::KEYS).filter(|k| keys.contains(k)).map(|k| k.to_string()).collect();
    Check::MustAsk { keys, files, hash: crate::commands::memory::hash(content.as_bytes()), details }
}

/// The files of `dir` against the row `project_id` holds.
pub async fn check(db: &Db, secret: &SecretPaths, project_id: &str, dir: &Path) -> Result<Check, String> {
    let read = read(dir, secret);
    let hash = match &read {
        Check::MustAsk { hash, .. } => hash.clone(),
        _ => return Ok(read),
    };
    let approved: Option<String> = sqlx::query_scalar("SELECT content_hash FROM project_settings_trust WHERE project_id = ?")
        .bind(project_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(if approved == Some(hash) { Check::Trusted } else { read })
}

/// The start gate. A watched start of content nobody approved is refused with the key and
/// file names, so the composer can ask; `choice` "decline" starts it untrusted. A start
/// nobody watches (schedule, Remote, Conductor worker) never asks: trusted only for
/// approved content.
pub async fn for_start(
    db: &Db,
    secret: &SecretPaths,
    project_id: &str,
    cwd: &Path,
    engine: &str,
    watched: bool,
    choice: Option<&str>,
) -> Result<Mode, String> {
    let declined = match choice {
        None => false,
        Some("decline") => true,
        Some(_) => return Err("project_settings_choice_invalid: A start takes only \"decline\" as its choice.".to_string()),
    };
    // The files are Claude Code's; Codex does not read them.
    if engine != "claude" {
        return Ok(Mode::Trusted);
    }
    if declined {
        return Ok(Mode::Untrusted);
    }
    Ok(match check(db, secret, project_id, cwd).await? {
        Check::NoQuestion | Check::Trusted => Mode::Trusted,
        Check::MustAsk { keys, files, .. } if watched => {
            return Err(format!("project_settings_untrusted: {}", json!({ "keys": keys, "files": files })));
        }
        Check::MustAsk { .. } | Check::Unreadable => Mode::Untrusted,
    })
}

/// A resume carries no choice: the stored decision, never a question or an error. An
/// untrusted decision comes with the run-log line that says why; none when the DB read
/// failed, which is logged here and says nothing about the files. The unapproved note comes
/// once per run and content (`should_note`).
pub async fn for_resume(db: &Db, secret: &SecretPaths, run_id: &str, project_id: &str, cwd: &Path, engine: &str) -> (Mode, Option<&'static str>) {
    if engine != "claude" {
        return (Mode::Trusted, None);
    }
    match check(db, secret, project_id, cwd).await {
        Ok(Check::NoQuestion | Check::Trusted) => (Mode::Trusted, None),
        Ok(Check::MustAsk { hash, .. }) => (Mode::Untrusted, should_note(run_id, &hash).then_some(UNAPPROVED_NOTE)),
        Ok(Check::Unreadable) => (Mode::Untrusted, Some(UNREADABLE_NOTE)),
        Err(error) => {
            tracing::warn!(event = "project_trust_read_failed", project_id, error = %error);
            (Mode::Untrusted, None)
        }
    }
}

/// Approve the content the user saw: `content_hash` must be what the files hold now.
pub async fn approve(db: &Db, secret: &SecretPaths, project_id: &str, dir: &Path, content_hash: &str) -> Result<(), String> {
    let hex = content_hash.len() == 64 && content_hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if !hex {
        return Err("project_settings_hash_invalid: The settings hash is not a sha256.".to_string());
    }
    match read(dir, secret) {
        Check::NoQuestion => Ok(()),
        Check::MustAsk { hash, .. } if hash == content_hash => {
            sqlx::query(
                "INSERT INTO project_settings_trust (project_id, content_hash, approved_at) VALUES (?, ?, ?)
                 ON CONFLICT(project_id) DO UPDATE SET content_hash = excluded.content_hash, approved_at = excluded.approved_at",
            )
            .bind(project_id)
            .bind(content_hash)
            .bind(chrono::Utc::now().to_rfc3339())
            .execute(db)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
        }
        _ => Err(CHANGED.to_string()),
    }
}

/// The folder of every watched start: a run works elsewhere only in a worker's worktree.
/// Refused like a start for a project in the Trash or without its folder, so the dialog
/// never asks for a project that cannot run.
async fn project_dir(db: &Db, project_id: &str) -> Result<PathBuf, String> {
    crate::commands::runs::preflight::check_project_ready(db, project_id).await?;
    sqlx::query_scalar::<_, String>("SELECT path FROM projects WHERE id = ?")
        .bind(project_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?
        .map(PathBuf::from)
        .ok_or_else(|| "project not found".to_string())
}

/// What a start of the project would face, for the composer's question.
#[tauri::command]
pub async fn project_settings_status(app: AppHandle, db: State<'_, Db>, project_id: String) -> Result<Check, String> {
    let dir = project_dir(db.inner(), &project_id).await?;
    check(db.inner(), &SecretPaths::for_app(&app), &project_id, &dir).await
}

/// The user trusts the content shown with `content_hash`.
#[tauri::command]
pub async fn approve_project_settings(app: AppHandle, db: State<'_, Db>, project_id: String, content_hash: String) -> Result<(), String> {
    let dir = project_dir(db.inner(), &project_id).await?;
    approve(db.inner(), &SecretPaths::for_app(&app), &project_id, &dir, &content_hash).await
}

#[cfg(test)]
#[path = "project_trust_tests.rs"]
mod tests;
