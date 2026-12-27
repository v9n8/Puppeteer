//! Direct launch for `npx`-based stdio MCP servers.
//!
//! A server configured as `npx [-y] <pkg>[@ver] …` costs every run an extra
//! `npm exec` wrapper process (~90–120 MB RSS) that does nothing but sit between
//! the engine and the real server for the whole session, and `@latest` makes npm
//! hit the registry on every spawn. Puppeteer instead installs the package once into
//! `<app data>/mcp-packages/<spec>/` and launches its bin directly.
//!
//! Never blocks or breaks a run: when the package isn't installed yet the
//! original `npx` command is used unchanged and an install starts in the
//! background, so the NEXT run gets the direct launch. Floating specs (no
//! version, a dist-tag like `latest`, or a range) are re-installed in the
//! background once the install is older than `REFRESH_AFTER`; the current
//! install keeps being used meanwhile. Anything this module doesn't fully
//! understand (unknown npx flags, `-p`, git/path specs) is left to `npx`.
//!
//! A spec npm refused to install (npm ran and exited non-zero, e.g. an unknown
//! package), with no earlier install to fall back on, is remembered in memory
//! ([`failed_spec`]): the run start leaves that server out with `install_failed`
//! (its `npx` would fail the same way, silently) and retries the install after
//! [`RETRY_AFTER`] until one succeeds. A failure `npx` need not share (npm could
//! not start, the timeout, the folder swap) is only logged: the run keeps `npx`.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use crate::procs::dev_server_launch::{resolve_launch, Launch};
use crate::procs::HideConsole;

/// Re-install a floating spec in the background once its install is this old.
const REFRESH_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

/// Written after a successful install; its mtime is the install time.
const MARKER: &str = ".puppeteer-installed";

static ROOT: OnceLock<PathBuf> = OnceLock::new();

/// Specs with an install in flight, so concurrent runs don't race npm.
static INSTALLING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

/// A failed install is tried again by a run start once it is this old.
const RETRY_AFTER: Duration = Duration::from_secs(5 * 60);

/// Specs whose last install failed, and when. Not stored: an app restart tries again.
static FAILED: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Set once at startup to `<app data>/mcp-packages`.
pub fn set_root(dir: PathBuf) {
    let _ = ROOT.set(dir);
}

/// An `npx` invocation this module can launch directly.
#[derive(Debug, PartialEq, Eq)]
struct NpxCall {
    /// Package spec as written, e.g. `@playwright/mcp@latest`.
    spec: String,
    /// Package name without the version, e.g. `@playwright/mcp`.
    name: String,
    /// Whether the spec can resolve to a newer version over time.
    floating: bool,
    /// Arguments passed through to the package's bin.
    args: Vec<String>,
}

/// Parse `npx` + args into a launchable call. None when the command isn't npx
/// or uses anything beyond `-y`/`--yes`/`-q`/`--quiet`/`--` before the package.
fn parse_npx(command: &str, args: &[String]) -> Option<NpxCall> {
    let file = Path::new(command.trim()).file_name()?.to_str()?;
    if file != "npx" {
        return None;
    }
    let mut it = args.iter();
    let spec = loop {
        let a = it.next()?;
        match a.as_str() {
            "-y" | "--yes" | "-q" | "--quiet" | "--" => continue,
            s if s.starts_with('-') => return None,
            s => break s.to_string(),
        }
    };
    let (name, version) = split_spec(&spec)?;
    let floating = !version.as_deref().is_some_and(is_exact_version);
    Some(NpxCall {
        name: name.to_string(),
        spec,
        floating,
        args: it.cloned().collect(),
    })
}

/// Split `name[@version]` (scoped or not). None for paths, URLs, git specs.
fn split_spec(spec: &str) -> Option<(&str, Option<String>)> {
    if spec.is_empty() || spec.contains(':') || spec.starts_with('.') || spec.starts_with('/') {
        return None;
    }
    let (scope_len, rest) = match spec.strip_prefix('@') {
        Some(r) => {
            let slash = r.find('/')?;
            (slash + 2, &r[slash + 1..])
        }
        None => (0, spec),
    };
    if rest.is_empty() || rest.contains('/') {
        return None;
    }
    match rest.find('@') {
        Some(at) => {
            let end = scope_len + at;
            let version = &spec[end + 1..];
            if version.is_empty() {
                return None;
            }
            Some((&spec[..end], Some(version.to_string())))
        }
        None => Some((spec, None)),
    }
}

fn is_exact_version(v: &str) -> bool {
    let core = v.split(['-', '+']).next().unwrap_or("");
    let parts: Vec<&str> = core.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// The bin `npx <name>` runs, from the installed package.json: a string `bin`
/// is named after the package; a map uses its only entry, else the entry named
/// after the package (as npx does).
fn bin_name(name: &str, manifest: &serde_json::Value) -> Option<String> {
    let unscoped = name.rsplit('/').next().unwrap_or(name);
    match manifest.get("bin")? {
        serde_json::Value::String(_) => Some(unscoped.to_string()),
        serde_json::Value::Object(map) if map.len() == 1 => map.keys().next().cloned(),
        serde_json::Value::Object(map) => map.contains_key(unscoped).then(|| unscoped.to_string()),
        _ => None,
    }
}

/// Install directory for a spec (`/` in scoped names flattened).
fn install_dir(root: &Path, spec: &str) -> PathBuf {
    root.join(spec.replace('/', "+"))
}

/// The installed bin for `call`, if present.
fn installed_bin(dir: &Path, call: &NpxCall) -> Option<PathBuf> {
    if !dir.join(MARKER).exists() {
        return None;
    }
    let manifest_path = dir
        .join("node_modules")
        .join(&call.name)
        .join("package.json");
    let manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(manifest_path).ok()?).ok()?;
    let bin = dir
        .join("node_modules")
        .join(".bin")
        .join(bin_name(&call.name, &manifest)?);
    bin.exists().then_some(bin)
}

fn is_stale(dir: &Path) -> bool {
    std::fs::metadata(dir.join(MARKER))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_none_or(|age| age > REFRESH_AFTER)
}

/// Rewrite an `npx` stdio server to launch its installed bin directly.
/// Returns None (keep the configured command) when not applicable or not
/// installed yet; schedules a background install / refresh as needed.
pub fn direct_launch(command: &str, args: &[String]) -> Option<(String, Vec<String>)> {
    let call = parse_npx(command, args)?;
    let root = ROOT.get()?;
    let dir = install_dir(root, &call.spec);
    let bin = installed_bin(&dir, &call);
    if bin.is_none() || (call.floating && is_stale(&dir)) {
        schedule_install(call.spec.clone(), dir);
    }
    let bin = bin?;
    Some((bin.to_string_lossy().into_owned(), call.args))
}

/// Install `spec` into `dir` in the background (once at a time per spec).
/// Failures are logged; runs keep using `npx` until an install succeeds.
fn schedule_install(spec: String, dir: PathBuf) {
    let installing = INSTALLING.get_or_init(Default::default);
    if !installing.lock().unwrap().insert(spec.clone()) {
        return;
    }
    tokio::spawn(async move {
        let result = install(&spec, &dir).await;
        installing.lock().unwrap().remove(&spec);
        note_install_result(&spec, &result);
        match result {
            Ok(()) => tracing::info!(event = "mcp_package_installed", spec = %spec),
            Err(e) => {
                tracing::warn!(event = "mcp_package_install_failed", spec = %spec, error = %e)
            }
        }
    });
}

/// Why an install failed.
#[derive(Debug)]
enum InstallError {
    /// npm ran and exited non-zero: the run's `npx` would hit the same refusal.
    Refused(String),
    /// npm could not start or timed out, or the folder could not be written or
    /// swapped: this app's problem, not one `npx` shares.
    Local(String),
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            InstallError::Refused(e) | InstallError::Local(e) => f.write_str(e),
        }
    }
}

/// Remember an install of `spec` that npm refused, until one succeeds. A local
/// failure leaves the memory as it is.
fn note_install_result(spec: &str, result: &Result<(), InstallError>) {
    let mut failed = FAILED.lock().unwrap_or_else(|e| e.into_inner());
    match result {
        Ok(()) => {
            failed.remove(spec);
        }
        Err(InstallError::Refused(_)) => {
            failed.insert(spec.to_string(), Instant::now());
        }
        Err(InstallError::Local(_)) => {}
    }
}

/// The npm spec of an `npx` server whose install failed and that has no
/// earlier install to launch instead; None otherwise (not `npx`, installed,
/// never failed).
pub fn failed_spec(command: &str, args: &[String]) -> Option<String> {
    let call = parse_npx(command, args)?;
    if !FAILED.lock().unwrap_or_else(|e| e.into_inner()).contains_key(&call.spec) {
        return None;
    }
    let installed = ROOT.get().is_some_and(|root| installed_bin(&install_dir(root, &call.spec), &call).is_some());
    (!installed).then_some(call.spec)
}

/// Install a failed `spec` again once its failure is [`RETRY_AFTER`] old, so a
/// later start can take the server again.
pub fn retry_failed(spec: &str) {
    let due = FAILED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(spec)
        .is_some_and(|at| at.elapsed() >= RETRY_AFTER);
    if let (true, Some(root)) = (due, ROOT.get()) {
        schedule_install(spec.to_string(), install_dir(root, spec));
    }
}

/// Install into a fresh staging dir, then swap it in, so a run spawning
/// mid-install never sees a half-written tree (it falls back to `npx` during the
/// brief swap). Servers already running keep their open files.
async fn install(spec: &str, dir: &Path) -> Result<(), InstallError> {
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default();
    let sibling = |tag: &str| {
        let name = dir.file_name().unwrap_or_default().to_string_lossy();
        dir.with_file_name(format!("{name}.{tag}-{stamp}"))
    };
    let staging = sibling("staging");
    let result = install_into(spec, &staging).await.and_then(|()| {
        let old = sibling("old");
        if dir.exists() {
            std::fs::rename(dir, &old).map_err(|e| InstallError::Local(e.to_string()))?;
        }
        std::fs::rename(&staging, dir).map_err(|e| InstallError::Local(e.to_string()))?;
        let _ = std::fs::remove_dir_all(&old);
        Ok(())
    });
    let _ = std::fs::remove_dir_all(&staging);
    result
}

/// npm as this OS starts it. On Windows `npm` is `npm.cmd`, which
/// `Command::new("npm")` never finds (std only tries `.exe`): look it up on the
/// child's PATH with PATHEXT; a shim runs as node + its script or as the `.cmd`
/// through std, never `cmd /c`. Elsewhere the PATH hit, as before.
fn npm_launch(path_var: Option<&OsStr>, exts: &[String]) -> Result<Launch, InstallError> {
    // A miss is the helper's only failure, and its text names the dev server's PATH.
    resolve_launch("npm", path_var, exts)
        .map_err(|_| InstallError::Local("npm not runnable: `npm` was not found on PATH".to_string()))
}

async fn install_into(spec: &str, dir: &Path) -> Result<(), InstallError> {
    std::fs::create_dir_all(dir).map_err(|e| InstallError::Local(e.to_string()))?;
    // npm is looked up on the same PATH the child gets (`augment_command_path`'s),
    // since a command's program is fixed before its env is set.
    let path = crate::runs::sidecar::augmented_path();
    let exts = crate::runs::bin_locations::path_exts_here();
    let npm = npm_launch(path.clone().or_else(|| std::env::var_os("PATH")).as_deref(), &exts)?;
    let mut cmd = tokio::process::Command::new(&npm.program);
    cmd.hide_console();
    // No `--ignore-scripts`: the `npx -y` fallback runs the same install scripts,
    // and without them native packages (`sharp`) install broken, so a refusal we
    // could remember turns into a failure at launch.
    cmd.args(&npm.pre_args)
        .arg("install")
        .arg("--prefix")
        .arg(dir)
        .args(["--no-audit", "--no-fund", "--omit=dev", "--loglevel=error"])
        .arg(spec)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    if let Some(p) = &path {
        cmd.env("PATH", p);
    }
    let run = tokio::time::timeout(Duration::from_secs(300), cmd.output()).await.ok();
    npm_outcome(run)?;
    std::fs::write(dir.join(MARKER), spec).map_err(|e| InstallError::Local(e.to_string()))
}

/// What one `npm install` run (`None` = timed out) means for the install.
fn npm_outcome(run: Option<std::io::Result<std::process::Output>>) -> Result<(), InstallError> {
    let out = run
        .ok_or_else(|| InstallError::Local("npm install timed out".to_string()))?
        .map_err(|e| InstallError::Local(format!("npm not runnable: {e}")))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let last = stderr
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("");
        return Err(InstallError::Refused(format!("npm install exited with {}: {}", out.status, last)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    /// An npm run that ended with `code`.
    fn ran(code: i32) -> Option<std::io::Result<std::process::Output>> {
        #[cfg(unix)]
        let status = <std::process::ExitStatus as std::os::unix::process::ExitStatusExt>::from_raw(code << 8);
        #[cfg(windows)]
        let status = <std::process::ExitStatus as std::os::windows::process::ExitStatusExt>::from_raw(code as u32);
        Some(Ok(std::process::Output { status, stdout: Vec::new(), stderr: b"npm ERR! 404 Not Found\n".to_vec() }))
    }

    #[test]
    fn only_an_install_npm_refused_is_remembered() {
        let spec = "cg09-kinds-mcp@1.0.0";
        let args = s(&["-y", spec]);
        let not_found = || Some(Err(std::io::Error::new(std::io::ErrorKind::NotFound, "program not found")));
        // npm could not start (not on PATH) or timed out: the run keeps `npx`.
        for (run, what) in [(not_found(), "spawn failure"), (None, "timeout")] {
            let outcome = npm_outcome(run);
            assert!(matches!(outcome, Err(InstallError::Local(_))), "{what}: {outcome:?}");
            note_install_result(spec, &outcome);
            assert_eq!(failed_spec("npx", &args), None, "{what}");
        }
        note_install_result(spec, &Err(InstallError::Local("rename failed".into())));
        assert_eq!(failed_spec("npx", &args), None, "folder swap");
        assert!(npm_outcome(ran(0)).is_ok());
        // npm ran and refused: `npx` would fail the same way.
        let refused = npm_outcome(ran(1));
        assert!(matches!(&refused, Err(InstallError::Refused(e)) if e.ends_with("npm ERR! 404 Not Found")), "{refused:?}");
        note_install_result(spec, &refused);
        assert_eq!(failed_spec("npx", &args).as_deref(), Some(spec), "non-zero exit");
        note_install_result(spec, &Err(InstallError::Local("npm install timed out".into())));
        assert_eq!(failed_spec("npx", &args).as_deref(), Some(spec), "a later local failure keeps it");
        note_install_result(spec, &Ok(()));
    }

    /// Node's own `npm.cmd`: it names its script through variables, so no
    /// script can be read out of it.
    const NODE_NPM_CMD: &str = "@ECHO OFF\r\nSETLOCAL\r\nSET \"NODE_EXE=%~dp0\\node.exe\"\r\nIF NOT EXIST \"%NODE_EXE%\" (\r\n  SET \"NODE_EXE=node\"\r\n)\r\nSET \"NPM_PREFIX_JS=%~dp0\\node_modules\\npm\\bin\\npm-prefix.js\"\r\nSET \"NPM_CLI_JS=%~dp0\\node_modules\\npm\\bin\\npm-cli.js\"\r\nFOR /F \"delims=\" %%F IN ('CALL \"%NODE_EXE%\" \"%NPM_PREFIX_JS%\"') DO (\r\n  SET \"NPM_PREFIX_NPM_CLI_JS=%%F\\node_modules\\npm\\bin\\npm-cli.js\"\r\n)\r\nIF EXIST \"%NPM_PREFIX_NPM_CLI_JS%\" (\r\n  SET \"NPM_CLI_JS=%NPM_PREFIX_NPM_CLI_JS%\"\r\n)\r\n\"%NODE_EXE%\" \"%NPM_CLI_JS%\" %*\r\n";
    /// A cmd-shim style `npm.cmd` (nvm-windows, a global `npm i -g npm`).
    const SHIM_NPM_CMD: &str = "@ECHO off\r\nSETLOCAL\r\nIF EXIST \"%dp0%\\node.exe\" (\r\n  SET \"_prog=%dp0%\\node.exe\"\r\n) ELSE (\r\n  SET \"_prog=node\"\r\n)\r\n\"%_prog%\"  \"%dp0%\\node_modules\\npm\\bin\\npm-cli.js\" %*\r\n";

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("puppeteer mcp_packages {}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// An executable file (the mode bit matters off Windows).
    fn exe(path: &Path, text: &str) -> PathBuf {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        path.to_path_buf()
    }

    /// PATHEXT as Windows has it, passed in so the test runs on every OS.
    fn windows_exts() -> Vec<String> {
        s(&[".EXE", ".CMD", ""])
    }

    #[test]
    fn npm_resolves_through_pathext_to_the_cmd_shim() {
        let root = scratch("pathext");
        let empty = root.join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        let nodejs = root.join("nodejs");
        let path = std::env::join_paths([&empty, &nodejs]).unwrap();

        // Laid out like Node's installer, so the scripts its `SET` lines name exist.
        let node = exe(&nodejs.join("node.exe"), "");
        let script = exe(&nodejs.join("node_modules/npm/bin/npm-cli.js"), "");
        exe(&nodejs.join("node_modules/npm/bin/npm-prefix.js"), "");

        // Node's own `npm.cmd` names no script it runs, so std runs the `.cmd`.
        let cmd = exe(&nodejs.join("npm.CMD"), NODE_NPM_CMD);
        let npm = npm_launch(Some(&path), &windows_exts()).unwrap();
        assert_eq!(npm, Launch { program: cmd, pre_args: vec![] });

        // A cmd-shim: node and its script, no batch file in between.
        exe(&nodejs.join("npm.CMD"), SHIM_NPM_CMD);
        let npm = npm_launch(Some(&path), &windows_exts()).unwrap();
        assert_eq!(npm, Launch { program: node, pre_args: vec![script] });
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn npm_missing_from_path_is_a_local_failure() {
        let root = scratch("missing");
        let path = std::env::join_paths([&root]).unwrap();
        let npm = npm_launch(Some(&path), &windows_exts());
        // Not remembered (see `note_install_result`): the run keeps `npx`.
        assert!(
            matches!(&npm, Err(InstallError::Local(e)) if e == "npm not runnable: `npm` was not found on PATH"),
            "{npm:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_failed_install_is_remembered_until_one_succeeds() {
        let args = s(&["-y", "cg09-remembered-mcp@1.0.0"]);
        assert_eq!(failed_spec("npx", &args), None, "never failed");
        note_install_result("cg09-remembered-mcp@1.0.0", &Err(InstallError::Refused("npm ERR! 404".into())));
        assert_eq!(failed_spec("npx", &args).as_deref(), Some("cg09-remembered-mcp@1.0.0"));
        assert_eq!(failed_spec("node", &args), None, "only npx servers are installed");
        note_install_result("cg09-remembered-mcp@1.0.0", &Ok(()));
        assert_eq!(failed_spec("npx", &args), None, "a later install succeeded");
    }

    #[test]
    fn parses_common_npx_forms() {
        let c = parse_npx("npx", &s(&["@playwright/mcp@latest"])).unwrap();
        assert_eq!(c.name, "@playwright/mcp");
        assert!(c.floating);
        assert!(c.args.is_empty());

        let c = parse_npx(
            "/opt/node/bin/npx",
            &s(&["-y", "slack-mcp-server@latest", "--transport", "stdio"]),
        )
        .unwrap();
        assert_eq!(c.spec, "slack-mcp-server@latest");
        assert_eq!(c.name, "slack-mcp-server");
        assert_eq!(c.args, s(&["--transport", "stdio"]));

        let c = parse_npx("npx", &s(&["--yes", "--", "@scope/pkg@1.2.3", "-v"])).unwrap();
        assert_eq!(c.name, "@scope/pkg");
        assert!(!c.floating);
        assert_eq!(c.args, s(&["-v"]));

        let c = parse_npx("npx", &s(&["chrome-devtools-mcp"])).unwrap();
        assert!(c.floating);
        assert!(parse_npx("npx", &s(&["pkg@^1.2.0"])).unwrap().floating);
    }

    #[test]
    fn leaves_unsupported_invocations_to_npx() {
        assert!(parse_npx("node", &s(&["server.js"])).is_none());
        assert!(parse_npx("npx", &s(&[])).is_none());
        assert!(parse_npx("npx", &s(&["-p", "pkg", "bin"])).is_none());
        assert!(parse_npx("npx", &s(&["--package=pkg", "bin"])).is_none());
        assert!(parse_npx("npx", &s(&["github:user/repo"])).is_none());
        assert!(parse_npx("npx", &s(&["./local"])).is_none());
        assert!(parse_npx("npx", &s(&["@scope"])).is_none());
        assert!(parse_npx("npx", &s(&["pkg@"])).is_none());
    }

    #[test]
    fn picks_the_bin_npx_would_run() {
        let one = serde_json::json!({ "bin": { "playwright-mcp": "cli.js" } });
        assert_eq!(
            bin_name("@playwright/mcp", &one).as_deref(),
            Some("playwright-mcp")
        );
        let string = serde_json::json!({ "bin": "index.js" });
        assert_eq!(bin_name("@scope/tool", &string).as_deref(), Some("tool"));
        let many = serde_json::json!({ "bin": { "a": "a.js", "tool": "t.js" } });
        assert_eq!(bin_name("tool", &many).as_deref(), Some("tool"));
        let ambiguous = serde_json::json!({ "bin": { "a": "a.js", "b": "b.js" } });
        assert_eq!(bin_name("tool", &ambiguous), None);
        assert_eq!(bin_name("tool", &serde_json::json!({})), None);
    }

    #[test]
    fn launches_installed_bin_with_passthrough_args() {
        let root = std::env::temp_dir().join(format!("puppeteer-mcp-pkg-{}", std::process::id()));
        let call = parse_npx("npx", &s(&["-y", "@scope/tool@1.0.0", "--port", "1"])).unwrap();
        let dir = install_dir(&root, &call.spec);
        assert!(dir.ends_with("@scope+tool@1.0.0"));
        assert!(installed_bin(&dir, &call).is_none());

        let pkg = dir.join("node_modules/@scope/tool");
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::write(pkg.join("package.json"), r#"{"bin":{"tool":"cli.js"}}"#).unwrap();
        std::fs::create_dir_all(dir.join("node_modules/.bin")).unwrap();
        std::fs::write(dir.join("node_modules/.bin/tool"), "").unwrap();
        // No marker yet: a half-finished install is not used.
        assert!(installed_bin(&dir, &call).is_none());
        std::fs::write(dir.join(MARKER), &call.spec).unwrap();
        assert_eq!(
            installed_bin(&dir, &call),
            Some(dir.join("node_modules/.bin/tool"))
        );
        assert!(!is_stale(&dir));

        let _ = std::fs::remove_dir_all(&root);
    }
}
