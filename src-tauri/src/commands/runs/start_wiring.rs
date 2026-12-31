use super::*;

/// Resolve the effective model from a per-run override and the per-engine
/// default. Returns None when neither is set (engine picks its own default).
/// Classify a model id to the engine that serves it, by family prefix.
///
/// Returns `None` for ids we don't recognize (a custom or newly-pinned alias)
/// so callers do NOT drop them — only a KNOWN cross-engine mismatch (a Claude id
/// handed to a Codex run, or vice versa) should be rejected.
pub(crate) fn engine_of_model(model: &str) -> Option<&'static str> {
    let m = model.trim().to_ascii_lowercase();
    if m.starts_with("claude-") || m.starts_with("claude[") || m == "claude" {
        Some("claude")
    } else if m.starts_with("gpt-") || m.starts_with("gpt[") || m == "gpt" {
        Some("codex")
    } else {
        None
    }
}

/// Resolve the model a run of `engine` should use. Single source of truth for
/// every launch/resume path (desktop sessions, conductor, workers):
///
/// 1. the explicit `override_model` — but only when it belongs to `engine` (an
///    unrecognized id is trusted and kept),
/// 2. else the engine's global default (`claude_model` / `codex_model`),
/// 3. else `None` so the engine picks its own default.
///
/// Dropping a cross-engine override is what lets a conductor spawn a worker on a
/// DIFFERENT engine without its own model leaking in: the worker falls back to
/// its own engine's global default (requirement #3).
pub(super) fn resolve_model_for_engine(
    engine: &str,
    override_model: Option<String>,
    default_model: String,
) -> Option<String> {
    override_model
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .filter(|s| match engine_of_model(s) {
            Some(e) => e == engine,
            None => true,
        })
        .or_else(|| {
            let d = default_model.trim().to_string();
            if d.is_empty() {
                None
            } else {
                Some(d)
            }
        })
}

/// The model a run falls back to without a pick: its own stored model (so a
/// resume keeps it), else the project's default for `engine`, else the global
/// one. A value known to belong to the other engine is skipped, like an override.
pub(super) fn fallback_model(engine: &str, run_model: Option<&str>, project_model: Option<&str>, global: String) -> String {
    [run_model, project_model]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|m| !m.is_empty() && engine_of_model(m).is_none_or(|e| e == engine))
        .map(str::to_string)
        .unwrap_or(global)
}

/// Resolve a run's engine: the per-run pick, else the run's own, else the
/// project's default (one of `session_defaults::ENGINES`), else `global`.
pub(super) fn resolve_engine(override_engine: Option<&str>, run_engine: Option<&str>, project: Option<&str>, global: String) -> String {
    [override_engine, run_engine]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .or_else(|| project.map(str::trim).filter(|e| crate::commands::session_defaults::ENGINES.contains(e)))
        .map(str::to_string)
        .unwrap_or(global)
}

/// Reasoning effort levels a run may ask for: the Claude Agent SDK's
/// `EffortLevel`. Each sidecar keeps only the levels its engine and model take
/// (Codex has no `max`), so the engine's default applies to the rest.
pub(crate) const EFFORT_LEVELS: &[&str] = &["low", "medium", "high", "xhigh", "max"];

/// The effort a run falls back to without a pick: its own stored level (so a
/// resume keeps it), else the project's default, else the global setting.
/// Unknown levels count as unset.
pub(crate) fn fallback_effort<'a>(run_effort: Option<&'a str>, project: Option<&'a str>, global: &'a str) -> &'a str {
    [run_effort, project]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|e| EFFORT_LEVELS.contains(e))
        .unwrap_or(global)
}

/// Resolve a run's reasoning effort: the per-run pick, else the global
/// `default_effort` setting, else `None` (the engine decides). An unknown level
/// counts as unset, like an invalid permission mode.
pub(crate) fn resolve_effort(override_effort: Option<String>, default_effort: &str) -> Option<String> {
    let valid = |s: &str| EFFORT_LEVELS.contains(&s);
    override_effort
        .map(|s| s.trim().to_string())
        .filter(|s| valid(s))
        .or_else(|| Some(default_effort.trim().to_string()).filter(|s| valid(s)))
}

/// Resolve a run's permission mode: the per-run pick, else the project's
/// default, else the global setting, else `default`. Runs store no mode of their
/// own. Unknown modes count as unset.
pub(crate) fn resolve_permission_mode(pick: Option<&str>, project: Option<&str>, global: &str) -> String {
    pick.filter(|m| is_valid_permission_mode(m))
        .map(str::to_string)
        .unwrap_or_else(|| crate::commands::session_defaults::fallback_permission_mode(project, global))
}

pub(crate) fn is_valid_permission_mode(mode: &str) -> bool {
    matches!(
        mode,
        "default" | "acceptEdits" | "bypassPermissions" | "plan" | "auto" | "dontAsk"
    )
}

/// Resolve the `sidecar-proxy/` directory holding brokered tool shims. Mirrors
/// `resolve_sidecar_script`: `PUPPETEER_SHIM_DIR` env (debug only) → bundled
/// `<resource_dir>/sidecar-proxy` → dev fallback `<crate>/../sidecar-proxy`.
pub(crate) fn resolve_shim_dir(app: &AppHandle) -> Result<PathBuf, String> {
    if let Some(p) = crate::runs::sidecar_path::dev_env_path("PUPPETEER_SHIM_DIR") {
        if p.exists() {
            return Ok(p);
        }
    }
    let bundled = app
        .path()
        .resource_dir()
        .ok()
        .map(|r| r.join("sidecar-proxy"))
        .filter(|p| p.exists());
    let dir = bundled.unwrap_or_else(|| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("sidecar-proxy")
    });
    if !dir.exists() {
        return Err(format!(
            "shim dir not found at {}. Ensure the sidecar-proxy/ directory is \
             present, or set PUPPETEER_SHIM_DIR.",
            dir.display()
        ));
    }
    Ok(dir)
}

/// Prepend the shim dir to the command's PATH so brokered tools resolve to the
/// Puppeteer shims first. Must be called AFTER `augment_command_path` so the shim
/// dir ends up ABSOLUTELY first, ahead of the real binaries in the login PATH.
/// Fails closed: without the shims first, the real tools would run unbrokered.
fn prepend_shim_path(cmd: &mut Command, shim_dir: &Path) -> Result<(), String> {
    // Read the PATH already set on the command (by augment_command_path); fall
    // back to the process PATH if it was somehow not set.
    let current = cmd
        .as_std()
        .get_envs()
        .find(|(k, _)| *k == std::ffi::OsStr::new("PATH"))
        .and_then(|(_, v)| v)
        .map(|v| v.to_os_string())
        .or_else(|| std::env::var_os("PATH"))
        .unwrap_or_default();
    let joined = crate::runs::sidecar::join_path_lists(&[shim_dir], &[current])
        .map_err(|e| format!("shim dir {} cannot go on PATH: {e}", shim_dir.display()))?;
    cmd.env("PATH", joined);
    Ok(())
}

/// The MCP map for a run on `engine` ("claude" | "codex"): the servers of the
/// run's set — the project's, with the session's own switches (`run_mcp`) — plus
/// the built-ins in that set unless switched off, and the loopback `conductor`
/// server for a conductor run. Feature switches
/// (`mcp::builtin_gates`) are read here, so a change applies from the next start
/// or resume; a live run keeps its servers. `permission_mode` hides the
/// `puppeteer` tools plan mode does not allow. `orchestration.conductor` is applied
/// earlier, by `ensure_conductor_launch`, so the server, framing and token agree.
/// Credentials are left to the broker (see `McpLaunch`), so the map is safe to
/// put on a command line.
/// Returns the map (`Null` when empty) and the servers left out: those that
/// cannot run on this machine (`mcp_preflight`) and those the engine cannot take.
/// `spawn_gate`: the gate a Claude spawn already got from its protected list
/// (`server_protection::apply`); None reads it here.
#[allow(clippy::too_many_arguments)]
pub(super) async fn assemble_run_mcp(
    app: &AppHandle,
    db: &Db,
    engine: &str,
    node_bin: &str,
    project_id: &str,
    project_path: &str,
    run_id: &str,
    is_conductor: bool,
    permission_mode: &str,
    claude_account: Option<&str>,
    spawn_gate: Option<&str>,
) -> Result<(serde_json::Value, Vec<crate::runs::mcp_blocked::McpSkip>), String> {
    use crate::commands::mcp;
    let launch = mcp::McpLaunch {
        node_bin: node_bin.to_string(),
        launcher: resolve_shim_dir(app)?.join("puppeteer-mcp-launch.mjs"),
        broker_sock: app
            .try_state::<BrokerHandle>()
            .ok_or_else(|| "credential broker not initialized".to_string())?
            .path
            .clone(),
        project_id: project_id.to_string(),
        run_id: run_id.to_string(),
        proxy_url: crate::runs::broker::proxy::run_proxy(app),
    };
    // Unreadable switches count as off, like `features::is_on`.
    let tree = crate::features::commands::load(db).await.unwrap_or_else(|e| {
        tracing::warn!(event = "features_load_failed", run_id = %run_id, error = %e);
        Vec::new()
    });
    let gates = mcp::builtin_gates(&tree, permission_mode);
    // The project's set with this session's own switches (UX-27). Unreadable:
    // no server, like an unreadable project set before.
    let selection = crate::commands::run_mcp::run_mcp_selection(db, project_id, run_id)
        .await
        .unwrap_or_else(|e| {
            tracing::warn!(event = "run_mcp_selection_failed", run_id = %run_id, error = %e);
            Default::default()
        });
    let profile = crate::mcp_discovery::connectors::run_profile(engine, claude_account);
    // A stdio server whose command is missing is left out and reported; the session still starts.
    let (kept, mut skipped) = crate::commands::mcp_preflight::runnable(db, &selection.servers).await;
    let (map, engine_skipped) = mcp::resolve_run_mcp_servers(db, &kept, engine, &launch, profile).await;
    skipped.extend(engine_skipped);
    crate::runs::mcp_blocked::on_skipped(app, run_id, &skipped);
    let map = if gates.puppeteer && selection.builtins.contains("puppeteer") {
        // Only a Claude run reaches protected servers; the MCP server reads the gate.
        let protected_gate = match crate::runs::server_protection::ProtectedServers::for_engine(engine) {
            crate::runs::server_protection::ProtectedServers::Include => match spawn_gate {
                Some(gate) => gate.to_string(),
                None => crate::runs::server_protection::gate_value(db).await,
            },
            crate::runs::server_protection::ProtectedServers::Exclude => String::new(),
        };
        mcp::with_builtin_puppeteer(
            map,
            engine,
            &launch,
            &crate::runs::sidecar::resolve_mcp_sidecar_script(app),
            &crate::runs::sidecar::resolve_db_path(app),
            project_path,
            &gates.disabled_groups,
            &protected_gate,
        )
    } else {
        map
    };
    let map = if gates.google && selection.builtins.contains("google") {
        mcp::with_builtin_google(
            db,
            map,
            engine,
            &launch,
            &crate::runs::sidecar::resolve_mcp_script(app, "google.mjs"),
            project_path,
        )
        .await
    } else {
        map
    };
    let map = match (is_conductor, app.try_state::<crate::conductor::ConductorState>()) {
        (true, Some(cst)) if engine == "codex" => {
            crate::conductor::with_conductor_codex(map, &cst.base_url(), &launch)
        }
        (true, Some(cst)) => crate::conductor::with_conductor(map, &cst.base_url(), &launch),
        _ => map,
    };
    Ok((map, skipped))
}

/// Register this run with the app-wide singleton broker and wire the broker
/// socket + shim PATH into the sidecar command. Returns a `BrokerRunGuard` to
/// store in `RunHandles`; its Drop deregisters the run (the socket itself lives
/// for the whole app and is NOT torn down per run — that is the fix for the
/// per-run "broker unreachable" race).
///
/// Fail-closed: this NEVER sets `GH_TOKEN`/`GITLAB_TOKEN` or AWS secret values
/// on the sidecar env — credentials only ever reach the real child tool via
/// shim / credential_process.
/// `servers`: whether the run's ssh config may hold protected servers.
#[allow(clippy::too_many_arguments)]
pub(super) async fn wire_broker(
    app: &AppHandle,
    db: &Db,
    cmd: &mut Command,
    run_id: &str,
    project_id: &str,
    project_path: &str,
    permission_mode: &str,
    servers: crate::runs::server_protection::ProtectedServers,
) -> Result<(BrokerRunGuard, Option<SshAccessGuard>), String> {
    // The singleton broker (and its socket) were started at app setup and live
    // in managed state. Read its stable socket path.
    let sock_path = app
        .try_state::<BrokerHandle>()
        .ok_or_else(|| "credential broker not initialized".to_string())?
        .path
        .clone();

    // Register the run as alive so its `Ask` modal can be routed. The guard
    // deregisters on Drop when the run's `RunHandles` is dropped.
    let runs = app.state::<BrokerRuns>().inner().clone();
    let proxy = crate::runs::broker::proxy::creds::mint();
    let run_secret_digest = crate::runs::broker::run_secret::wire(cmd);
    // Never inherited: the Codex sidecar makes these folders writable roots.
    cmd.env_remove(crate::data_root::run_env::ADDITIONAL_DIRS_ENV);
    let run_env = crate::data_root::run_env::run_env(db, run_id, project_path).await;
    // A broker exec writes output files only under the run's own folders.
    let mut roots = vec![std::path::PathBuf::from(project_path)];
    roots.extend(crate::data_root::run_env::additional_dirs(&run_env));
    let guard = BrokerRunGuard::register(
        runs,
        run_id.to_string(),
        BrokerRunCtx {
            cwd: Some(project_path.to_string()),
            project_id: Some(project_id.to_string()),
            permission_mode: permission_mode.to_string(),
            proxy_digest: Some(proxy.digest),
            run_secret_digest: Some(run_secret_digest),
            roots,
            ended: None, // set by `register`
        },
    );

    // Shim dir goes FIRST on PATH (after augment_command_path has run).
    let shim_dir = resolve_shim_dir(app)?;
    prepend_shim_path(cmd, &shim_dir)?;
    cmd.env("PUPPETEER_BROKER_SOCK", &sock_path);
    cmd.env("PUPPETEER_PROJECT_ID", project_id);
    // Fallback working directory for the sidecar: if `process.cwd()` throws
    // (e.g. EPERM on macOS when the project folder is TCC-protected / on a
    // network volume / was deleted), the sidecar reports the error and uses
    // this path instead of crashing at startup.
    cmd.env("PUPPETEER_PROJECT_PATH", project_path);
    // The shim echoes this back so the broker can route `Ask` to this run.
    cmd.env("PUPPETEER_RUN_ID", run_id);
    for (k, v) in run_env { cmd.env(k, v); }

    // Route `git` HTTPS auth through the Puppeteer credential helper (per-run,
    // never touching global git config) + set the commit identity from the
    // linked account.
    let helper_path = shim_dir.join("git-credential-puppeteer");
    let hooks = ai_trace_hooks(db, cmd, &shim_dir).await;
    let base = wire_git_config(cmd, &helper_path, hooks.as_deref());
    crate::runs::broker::proxy::wiring::wire(app, db, cmd, project_id, &proxy.credential, base).await;
    wire_commit_identity(cmd, db, project_id).await;

    // AWS: write a minimal per-run config; the `aws` CLI itself is broker-gated by
    // the PATH shim, which injects broker-minted credentials.
    wire_aws_config(app, db, cmd, project_id).await;

    // Azure: never let a bare `az`/SDK in the run see `~/.azure` or an inherited
    // credential env; the `az` / `terraform` shims hand the linked account's
    // config dir to their child per call.
    wire_azure_config(app, cmd);

    // ssh-transparent-connect: wire per-run transparent SSH for this project's
    // mapped VPS servers. No mapping or `infra_access.vps` off → Ok(None) (no
    // env set, no agent).
    // The shim dir is already on PATH (prepend_shim_path above), so the ssh/scp
    // shims resolve; prepare_ssh_access only adds PUPPETEER_SSH_CONFIG + SSH_AUTH_SOCK.
    // Fail-soft: a genuine setup error degrades to no-ssh rather than aborting.
    let ssh_access = match ssh_access::prepare_ssh_access(app, db, cmd, run_id, project_id, servers).await {
        Ok(guard) => guard,
        Err(e) => {
            tracing::warn!(
                event = "transparent_ssh_setup_failed",
                error = %e,
                "transparent ssh setup failed; run continues without it"
            );
            None
        }
    };

    Ok((guard, ssh_access))
}

/// [`wire_broker`] for a process that is not a run (a dev server started from
/// the Processes screen): the same shims first on PATH, broker socket, git
/// credential helper and AWS / Azure sandboxes. No run is registered, so the
/// broker denies every request from it: the shims only keep the process off
/// the user's own credentials. No per-run ssh-agent either.
pub(crate) async fn wire_tool_broker(
    app: &AppHandle,
    db: &Db,
    cmd: &mut Command,
    project_id: &str,
) -> Result<(), String> {
    let sock_path = app
        .try_state::<BrokerHandle>()
        .ok_or_else(|| "credential broker not initialized".to_string())?
        .path
        .clone();
    let shim_dir = resolve_shim_dir(app)?;
    prepend_shim_path(cmd, &shim_dir)?;
    cmd.env("PUPPETEER_BROKER_SOCK", &sock_path);
    cmd.env("PUPPETEER_PROJECT_ID", project_id);
    // No AI-trace guard: a dev server is no run.
    wire_git_config(cmd, &shim_dir.join("git-credential-puppeteer"), None);
    cmd.env_remove(AI_TRACE_GUARD_ENV);
    wire_aws_config(app, db, cmd, project_id).await;
    wire_azure_config(app, cmd);
    Ok(())
}

/// The prop that turns the AI-trace guard on for runs started afterwards.
pub(crate) const AI_TRACE_GUARD_FEATURE: &str = "sessions.ai_trace_guard";
/// Tells the gh / glab shim to scan what a write command posts (`shim-ai-trace.mjs`).
const AI_TRACE_GUARD_ENV: &str = "PUPPETEER_AI_TRACE_GUARD";

/// The run's AI-trace guard, read once at spawn (a running run keeps its setup):
/// on → the shim scan env, and the hook dir for `core.hooksPath`. A missing
/// `git-hooks/` gives no hook path: pointing git at a missing dir would switch
/// the repo's own hooks off without a word.
async fn ai_trace_hooks(db: &Db, cmd: &mut Command, shim_dir: &Path) -> Option<PathBuf> {
    if !crate::features::is_on(db, AI_TRACE_GUARD_FEATURE).await {
        cmd.env_remove(AI_TRACE_GUARD_ENV);
        return None;
    }
    cmd.env(AI_TRACE_GUARD_ENV, "1");
    let dir = shim_dir.join("git-hooks");
    if dir.is_dir() {
        return Some(dir);
    }
    tracing::warn!(event = "ai_trace_hooks_missing", dir = %dir.display());
    None
}

/// Configure `git` for this run to use the Puppeteer credential helper via
/// `GIT_CONFIG_COUNT` + `GIT_CONFIG_KEY_n`/`GIT_CONFIG_VALUE_n`. This is per-run
/// and NEVER touches `~/.gitconfig` or system config. Entries the app itself
/// was started with (`GIT_CONFIG_COUNT` in its env) are kept and these follow
/// them. Returns the total count, where the proxy entries start.
///
/// The first `credential.helper=""` entry RESETS any inherited helper chain
/// (e.g. osxkeychain), so the run can only auth via Puppeteer → fail-closed to the
/// project's account. No token is ever set in the environment here.
fn wire_git_config(cmd: &mut Command, helper_path: &Path, hooks: Option<&Path>) -> usize {
    let base = inherited_git_config_count(|name| std::env::var_os(name));
    wire_git_config_from(cmd, base, helper_path, hooks)
}

/// [`wire_git_config`] numbering its entries from `base`.
fn wire_git_config_from(cmd: &mut Command, base: usize, helper_path: &Path, hooks: Option<&Path>) -> usize {
    let entries = git_config_entries(helper_path, hooks, cfg!(windows));
    cmd.env("GIT_CONFIG_COUNT", (base + entries.len()).to_string());
    // The hook chain looks the repo's hooks up with only these inherited ones.
    cmd.env(GIT_CONFIG_BASE_ENV, base.to_string());
    for (i, (key, value)) in entries.iter().enumerate() {
        cmd.env(format!("GIT_CONFIG_KEY_{}", base + i), key);
        cmd.env(format!("GIT_CONFIG_VALUE_{}", base + i), value);
    }
    // Fail-closed: when the Puppeteer helper returns no credential (project not
    // linked to an account), git must FAIL immediately rather than fall back to
    // an interactive username/password prompt (which would hang the sidecar).
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    // A token the app was launched with would let anything in the run reach
    // GitHub / GitLab past the broker; the gh / glab shims set the project's own
    // per call. `SSH_AUTH_SOCK` stays: the user's ssh needs it.
    for key in INHERITED_GIT_TOKENS {
        cmd.env_remove(key);
    }
    base + entries.len()
}

/// Read by `sidecar-proxy/git-hooks/puppeteer-chain.sh`.
const GIT_CONFIG_BASE_ENV: &str = "PUPPETEER_GIT_CONFIG_BASE";

/// How many `GIT_CONFIG_*` entries the app's own env holds, to keep. None when
/// the app runs inside a Puppeteer run (`pnpm dev` in a session): those are that
/// run's helper and proxy entries, never meant to be inherited (`resume_env`).
/// A set git would reject (not a number, a key or a value missing) counts as
/// none: ours then replace it, as before. Pure over `env`.
fn inherited_git_config_count(env: impl Fn(&str) -> Option<std::ffi::OsString>) -> usize {
    if env("PUPPETEER_RUN_ID").is_some() {
        return 0;
    }
    let has_entry = |i: usize| {
        env(&format!("GIT_CONFIG_KEY_{i}")).is_some() && env(&format!("GIT_CONFIG_VALUE_{i}")).is_some()
    };
    let count = env("GIT_CONFIG_COUNT").and_then(|c| c.to_str()?.trim().parse::<usize>().ok());
    match count {
        Some(n) if n <= 1000 && (0..n).all(has_entry) => n,
        _ => 0,
    }
}

/// The run's git config entries, in order. Pure.
fn git_config_entries(helper: &Path, hooks: Option<&Path>, windows: bool) -> Vec<(&'static str, std::ffi::OsString)> {
    let mut entries = vec![
        // 0: reset the accumulated credential helper list (system/global).
        ("credential.helper", std::ffi::OsString::new()),
        // 1: the Puppeteer helper (absolute path → independent of PATH resolution).
        ("credential.helper", git_credential_helper(helper, windows)),
        // 2: credentials keyed per host, not per repo path.
        ("credential.useHttpPath", "false".into()),
    ];
    // 3: the AI-trace hooks, which chain to the repo's own (`git-hooks/puppeteer-chain.sh`).
    if let Some(dir) = hooks {
        entries.push(("core.hooksPath", if windows { sh_path(dir).into() } else { dir.as_os_str().to_os_string() }));
    }
    entries
}

const INHERITED_GIT_TOKENS: [&str; 4] = ["GH_TOKEN", "GITHUB_TOKEN", "GITLAB_TOKEN", "GLAB_TOKEN"];

/// The `credential.helper` value naming `helper`. git runs an absolute helper
/// path through `sh -c` when it holds a shell metacharacter, which a Windows
/// path always does (`\`), so Git for Windows' `sh` would eat the backslashes
/// (and split at a space in `C:\Users\John Doe`). There the helper is a quoted
/// `!` command with `/` separators instead; its `#!/usr/bin/env node` line runs
/// in that `sh` with the `node` that `augment_command_path` put on PATH.
fn git_credential_helper(helper: &Path, windows: bool) -> std::ffi::OsString {
    if !windows {
        return helper.as_os_str().to_os_string();
    }
    format!("!{}", crate::commands::mcp::sh_quote(&sh_path(helper))).into()
}

/// A Windows path as Git for Windows' `sh` and config read it: a canonical
/// `\\?\C:\…` loses its prefix (it means nothing to `sh`; a drive path does), and
/// `\` becomes `/`. Spaces stay: the caller quotes when a shell reads it.
fn sh_path(path: &Path) -> String {
    let path = path.to_string_lossy();
    let path: &str = match path.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest,
        _ => &path,
    };
    path.replace('\\', "/")
}

async fn wire_aws_config(_app: &AppHandle, db: &Db, cmd: &mut Command, project_id: &str) {
    // Strip inherited AWS credentials from the sidecar parent. AWS SDKs prefer
    // env credentials over credential_process, so leaving these in place would
    // bypass the broker.
    for key in [
        "AWS_ACCESS_KEY_ID",
        "AWS_SECRET_ACCESS_KEY",
        "AWS_SESSION_TOKEN",
        "AWS_PROFILE",
        "AWS_DEFAULT_PROFILE",
        "AWS_WEB_IDENTITY_TOKEN_FILE",
        "AWS_ROLE_ARN",
        "AWS_CONTAINER_CREDENTIALS_FULL_URI",
        "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
        "AWS_CONTAINER_AUTHORIZATION_TOKEN",
    ] {
        cmd.env_remove(key);
    }
    if let Some(value) = std::env::var_os("AWS_CONFIG_FILE") {
        cmd.env("PUPPETEER_ORIGINAL_AWS_CONFIG_FILE", value);
    }
    if let Some(value) = std::env::var_os("AWS_SHARED_CREDENTIALS_FILE") {
        cmd.env("PUPPETEER_ORIGINAL_AWS_SHARED_CREDENTIALS_FILE", value);
    }
    cmd.env("AWS_EC2_METADATA_DISABLED", "true");

    let app_data_dir = match crate::data_root::root_dir() {
        Ok(dir) => dir,
        Err(_) => return,
    };

    // Read-only: the sandbox files are written when the project's AWS account is
    // configured (and backfilled at startup), never here. A project with no
    // linked account shares the static `_empty` sandbox.
    let meta = match crate::runs::broker::token::resolve_aws_runtime_metadata(db, project_id).await
    {
        Ok(Some(meta)) => Some(meta),
        _ => None,
    };

    let Some(meta) = meta else {
        let empty_dir = crate::aws_sandbox::empty_aws_dir(&app_data_dir);
        cmd.env("AWS_CONFIG_FILE", empty_dir.join("config"));
        cmd.env("AWS_SHARED_CREDENTIALS_FILE", empty_dir.join("credentials"));
        cmd.env("AWS_SDK_LOAD_CONFIG", "1");
        return;
    };

    cmd.env("AWS_REGION", &meta.region);
    cmd.env("AWS_DEFAULT_REGION", &meta.region);

    // The `aws` / `terraform` shims inject broker-minted credentials into the
    // real child. SDK credential_process cannot emit a profile name, so the per-project
    // sandbox only pins a region; AWS_PROFILE is never set on the sidecar parent.
    let project_dir = crate::aws_sandbox::project_aws_dir(&app_data_dir, project_id);
    cmd.env("AWS_CONFIG_FILE", project_dir.join("config"));
    cmd.env("AWS_SHARED_CREDENTIALS_FILE", project_dir.join("credentials"));
    cmd.env("AWS_SDK_LOAD_CONFIG", "1");
}

/// Strip inherited Azure / azurerm credential env from the sidecar and point
/// `AZURE_CONFIG_DIR` at the shared EMPTY sandbox, so nothing in the run
/// authenticates to Azure except through the broker-gated shims.
fn wire_azure_config(_app: &AppHandle, cmd: &mut Command) {
    for key in crate::commands::azure_accounts::AZURE_CREDENTIAL_ENV {
        cmd.env_remove(key);
    }
    // Also any other inherited AZURE_*/ARM_* (az config overrides, azurerm
    // endpoint/environment overrides).
    for (key, _) in std::env::vars_os() {
        if key
            .to_str()
            .map(crate::commands::azure_accounts::is_azure_env)
            .unwrap_or(false)
        {
            cmd.env_remove(key);
        }
    }
    // Never leave AZURE_CONFIG_DIR unset (that means `~/.azure`), even if the
    // app data dir cannot be resolved.
    let empty_dir = match crate::data_root::root_dir() {
        Ok(app_data_dir) => crate::azure_sandbox::empty_azure_dir(&app_data_dir),
        Err(_) => std::env::temp_dir().join("puppeteer-azure-empty"),
    };
    // Normally created at startup; recreate if something removed it.
    let _ = std::fs::create_dir_all(&empty_dir);
    cmd.env("AZURE_CONFIG_DIR", empty_dir);
}

/// Set `GIT_AUTHOR_*`/`GIT_COMMITTER_*` from the project's linked account so
/// commits carry the right identity. Only sets an env var when the corresponding
/// account field is present — never fabricates a name/email. Identity resolution
/// failures degrade silently (identity is not a secret and must not fail a run).
async fn wire_commit_identity(cmd: &mut Command, db: &Db, project_id: &str) {
    let identity = crate::runs::broker::token::resolve_commit_identity(db, project_id).await;
    if let Some(name) = identity.name {
        cmd.env("GIT_AUTHOR_NAME", &name);
        cmd.env("GIT_COMMITTER_NAME", &name);
    }
    if let Some(email) = identity.email {
        cmd.env("GIT_AUTHOR_EMAIL", &email);
        cmd.env("GIT_COMMITTER_EMAIL", &email);
    }
}

#[cfg(test)]
#[path = "start_wiring_tests.rs"]
mod tests;
