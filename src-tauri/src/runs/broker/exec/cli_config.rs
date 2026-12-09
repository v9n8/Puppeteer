//! gh / glab never read the user's own config (`~/.config/gh`,
//! `~/.config/glab-cli`, `%AppData%\GitHub CLI`): a key there
//! (`http_unix_socket`, a host's `api_host`, an alias) could send the injected
//! token to a socket or host of an agent's choosing. Each exec gets a fresh
//! owner-only folder under the data root, holding only the linked host and
//! `git_protocol` (never the token, which stays in the env), removed when the
//! exec ends. A repo-local glab config (`.git/glab-cli`) is asked about.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::{Creds, ExecConfig};
use crate::procs::HideConsole;
use crate::runs::broker::policy::PolicyDecision;

/// Under the data root.
const DIR: &str = "cli-config";
/// The data root is unset (tests, a failed start), as `plan::Sandboxes` does.
const TEMP_DIR: &str = "puppeteer-cli-config";
const GLAB_DIR: &str = "glab-cli";
const NEEDS: &str = " — needs confirmation";
const GIT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);
/// The Ask reason (`approver::reason` reads it back) for glab in a repo with
/// its own glab config (`glab config set --local`), which can set the host's API.
pub const GLAB_LOCAL_CONFIG: &str = "glab repo-local config (.git/glab-cli) can redirect the linked token";

/// A fresh owner-only config folder for one gh / glab exec. Removed on drop.
pub struct CliConfigDir {
    dir: PathBuf,
    tool: &'static str,
}

impl CliConfigDir {
    /// gh also gets an empty data dir: it runs extensions from there with the token.
    pub fn env(&self) -> Vec<(String, String)> {
        let path = |p: &Path| p.to_string_lossy().into_owned();
        match self.tool {
            "gh" => vec![
                ("GH_CONFIG_DIR".into(), path(&self.dir)),
                ("XDG_DATA_HOME".into(), path(&self.dir.join("data"))),
            ],
            _ => vec![("GLAB_CONFIG_DIR".into(), path(&self.dir))],
        }
    }
}

impl Drop for CliConfigDir {
    fn drop(&mut self) {
        // A link put in its place is removed as a link; the target is left alone.
        if let Err(e) = fs::remove_dir_all(&self.dir) {
            if e.kind() != io::ErrorKind::NotFound {
                tracing::warn!("could not remove {}: {e}", self.dir.display());
            }
        }
    }
}

/// gh / glab with a token: a fresh folder; any other tool or credential: none.
/// `Err` = deny reason: the call never falls back to the user's config.
pub fn for_grant(tool: &str, creds: &Creds) -> Result<Option<CliConfigDir>, String> {
    let parent = match crate::data_root::root_dir() {
        Ok(root) => root.join(DIR),
        Err(_) => std::env::temp_dir().join(TEMP_DIR),
    };
    for_grant_in(tool, creds, &parent)
}

fn for_grant_in(tool: &str, creds: &Creds, parent: &Path) -> Result<Option<CliConfigDir>, String> {
    let Creds::Token(t) = creds else { return Ok(None) };
    let tool: &'static str = match tool {
        "gh" => "gh",
        "glab" => "glab",
        _ => return Ok(None),
    };
    let name = format!("{tool}-{}", uuid::Uuid::new_v4().simple());
    prepare_in(parent, &name, tool, &t.host)
        .map(Some)
        .map_err(|e| format!("{tool} — could not prepare an app-owned config folder ({})", e.kind()))
}

fn prepare_in(parent: &Path, name: &str, tool: &'static str, host: &str) -> io::Result<CliConfigDir> {
    let host = config_host(host).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "host"))?;
    ensure_private_dir(parent)?;
    let mut builder = fs::DirBuilder::new();
    // Not recursive: a folder already there is never reused.
    builder.recursive(false);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(parent.join(name))?;
    let out = CliConfigDir { dir: parent.join(name), tool };
    let files = match tool {
        "gh" => vec![
            ("config.yml", "git_protocol: https\n".to_string()),
            ("hosts.yml", format!("{host}:\n    git_protocol: https\n")),
        ],
        _ => vec![("config.yml", format!("git_protocol: https\nhosts:\n    {host}:\n        git_protocol: https\n"))],
    };
    for (file, body) in files {
        write_private(&out.dir.join(file), &body)?;
    }
    Ok(out)
}

fn write_private(path: &Path, body: &str) -> io::Result<()> {
    use std::io::Write;
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(path)?.write_all(body.as_bytes())
}

/// Creates `dir` owner-only when missing; one already there must be a real
/// folder of this user that no one else can enter (refused, not repaired).
pub(super) fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    if fs::symlink_metadata(dir).is_err() {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(dir)?;
    }
    let meta = fs::symlink_metadata(dir)?;
    let refused = |why: &str| Err(io::Error::new(io::ErrorKind::PermissionDenied, why.to_string()));
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return refused("not a folder");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: getuid has no preconditions and cannot fail.
        let uid = unsafe { libc::getuid() };
        if meta.uid() != uid || meta.mode() & 0o077 != 0 {
            return refused("not private");
        }
    }
    Ok(())
}

/// The host as a YAML key: the linked host without scheme or path (GitLab
/// keeps the URL it was linked with). `None` for anything else, so nothing of
/// an odd host can add a key.
fn config_host(host: &str) -> Option<&str> {
    let h = host.split_once("://").map_or(host, |(_, rest)| rest);
    let h = h.split('/').next().unwrap_or_default();
    let (name, port) = h.split_once(':').unwrap_or((h, "1"));
    let name_ok = (1..=253).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    let port_ok = !port.is_empty() && port.len() <= 5 && port.bytes().all(|b| b.is_ascii_digit());
    (name_ok && port_ok).then_some(h)
}

/// glab in a repo with a local glab config: asked about (a deny stays). An
/// Ask already there keeps its own text after this one.
pub async fn escalate_glab(decision: PolicyDecision, cwd: &Path, cfg: &ExecConfig) -> PolicyDecision {
    if matches!(decision, PolicyDecision::Deny { .. }) {
        return decision;
    }
    if local_glab_config(cwd, &cfg.dirs(), &super::app_env()).await.is_none() {
        return decision;
    }
    let reason = match decision {
        PolicyDecision::Ask { reason } => format!("{GLAB_LOCAL_CONFIG}; {reason}"),
        _ => format!("{GLAB_LOCAL_CONFIG}{NEEDS}"),
    };
    PolicyDecision::Ask { reason }
}

/// The repo-local glab config glab would read in `cwd`, if any: the walk from
/// the resolved cwd (glab and git run in the physical one, so a link in the
/// sent path must not hide the repo), then `<top>/.git/glab-cli` for the top
/// git reports (`core.worktree` can move it off the walked `.git`). A cwd
/// that cannot be resolved, or a repo git cannot read in time, counts as one
/// (fail closed).
async fn local_glab_config(cwd: &Path, dirs: &[String], app_env: &[(String, String)]) -> Option<PathBuf> {
    let Ok(real) = fs::canonicalize(cwd) else { return Some(cwd.to_path_buf()) };
    if let Some(found) = repo_local_glab_config(&real) {
        return Some(found);
    }
    // No `.git` up the tree: git finds no repo either (its env has no `GIT_*`).
    let (_, git) = first_git(&real)?;
    let Some(top) = git_toplevel(cwd, dirs, app_env).await else { return Some(git) };
    let local = top.join(".git").join(GLAB_DIR);
    fs::symlink_metadata(&local).is_ok().then_some(local)
}

/// `git -C <cwd> rev-parse --show-toplevel`, run like `plan::origin_url`: the
/// app's own env (no `GIT_*` from the run), no console window, a 3 s limit.
async fn git_toplevel(cwd: &Path, dirs: &[String], app_env: &[(String, String)]) -> Option<PathBuf> {
    let git = super::resolve::real_binary("git", dirs, super::pathext(app_env)).ok()?;
    let empty = std::collections::HashMap::new();
    let env = super::env::build(&super::env::EnvInput {
        tool: "git",
        windows: cfg!(windows),
        app_env,
        request_env: &empty,
        path: &super::join_dirs(dirs),
        defaults: &[],
        injected: &[],
    });
    let mut cmd = tokio::process::Command::new(git);
    cmd.hide_console();
    cmd.arg("-C").arg(cwd).args(["rev-parse", "--show-toplevel"]);
    cmd.env_clear().envs(env).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    cmd.kill_on_drop(true);
    let out = tokio::time::timeout(GIT_TIMEOUT, cmd.output()).await.ok()?.ok()?;
    let top = String::from_utf8_lossy(&out.stdout).trim_end_matches(['\r', '\n']).to_string();
    (out.status.success() && !top.is_empty()).then(|| PathBuf::from(top))
}

/// The first `.git` in `dir` or above, with the folder holding it.
fn first_git(dir: &Path) -> Option<(&Path, PathBuf)> {
    dir.ancestors().map(|a| (a, a.join(".git"))).find(|(_, g)| fs::symlink_metadata(g).is_ok())
}

/// The repo-local glab config folder that applies in `cwd` (already
/// resolved), if any. Looks at the first `.git` in `cwd` or above: a folder
/// (`.git/glab-cli`), or a worktree's `gitdir:` file (its git dir and the
/// common one). An unreadable `.git` counts as one (fail closed).
fn repo_local_glab_config(cwd: &Path) -> Option<PathBuf> {
    let (top, git) = first_git(cwd)?;
    let found = |p: PathBuf| fs::symlink_metadata(&p).is_ok().then_some(p);
    match fs::metadata(&git) {
        Ok(m) if m.is_dir() => found(git.join(GLAB_DIR)),
        Ok(_) => {
            let Some(gitdir) = read_pointer(&git, "gitdir:", top) else { return Some(git) };
            if let Some(p) = found(gitdir.join(GLAB_DIR)) {
                return Some(p);
            }
            let pointer = gitdir.join("commondir");
            if fs::symlink_metadata(&pointer).is_err() {
                return None;
            }
            match read_pointer(&pointer, "", &gitdir) {
                Some(common) => found(common.join(GLAB_DIR)),
                None => Some(pointer),
            }
        }
        Err(_) => Some(git),
    }
}

/// The path in a git pointer file (`gitdir: X`, `commondir`), relative to `base`.
fn read_pointer(file: &Path, prefix: &str, base: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(file).ok()?;
    let target = text.trim().strip_prefix(prefix)?.trim();
    (!target.is_empty()).then(|| base.join(target))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data_root::test_support::TempTree;
    use crate::runs::broker::exec::McpCommand;
    use crate::runs::broker::token::ResolvedToken;
    use std::collections::HashMap;

    const SECRET: &str = "ghp_FIXTUREcliconfig0123456789";

    fn token(host: &str) -> Creds {
        Creds::Token(ResolvedToken {
            token: SECRET.into(),
            host: host.into(),
            account_label: "main".into(),
            username: None,
            expires_at: None,
        })
    }

    fn read(dir: &Path, file: &str) -> String {
        fs::read_to_string(dir.join(file)).unwrap()
    }

    #[cfg(unix)]
    fn mode(p: &Path) -> u32 {
        use std::os::unix::fs::MetadataExt;
        fs::symlink_metadata(p).unwrap().mode() & 0o777
    }

    #[test]
    fn gh_gets_a_private_folder_with_the_host_and_no_token() {
        let root = TempTree::new("rv06-gh");
        let parent = root.path().join(DIR);
        let dir = for_grant_in("gh", &token("github.com"), &parent).unwrap().unwrap();
        assert!(dir.dir.starts_with(&parent));
        let path = dir.dir.to_string_lossy().into_owned();
        let data = dir.dir.join("data").to_string_lossy().into_owned();
        assert_eq!(dir.env(), [("GH_CONFIG_DIR".to_string(), path), ("XDG_DATA_HOME".to_string(), data)]);
        assert_eq!(read(&dir.dir, "config.yml"), "git_protocol: https\n");
        assert_eq!(read(&dir.dir, "hosts.yml"), "github.com:\n    git_protocol: https\n");
        let names: Vec<_> = fs::read_dir(&dir.dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names.len(), 2, "{names:?}");
        for file in ["config.yml", "hosts.yml"] {
            assert!(!read(&dir.dir, file).contains(SECRET));
        }
        #[cfg(unix)]
        {
            assert_eq!(mode(&parent), 0o700);
            assert_eq!(mode(&dir.dir), 0o700);
            assert_eq!(mode(&dir.dir.join("config.yml")), 0o600);
            assert_eq!(mode(&dir.dir.join("hosts.yml")), 0o600);
        }
    }

    #[test]
    fn glab_gets_its_folder_and_the_linked_host_as_a_key() {
        let root = TempTree::new("rv06-glab");
        let parent = root.path().join(DIR);
        for (linked, key) in [("git.corp.io", "git.corp.io"), ("https://git.corp.io:8443/", "git.corp.io:8443")] {
            let dir = for_grant_in("glab", &token(linked), &parent).unwrap().unwrap();
            assert_eq!(dir.env(), [("GLAB_CONFIG_DIR".to_string(), dir.dir.to_string_lossy().into_owned())]);
            let want = format!("git_protocol: https\nhosts:\n    {key}:\n        git_protocol: https\n");
            assert_eq!(read(&dir.dir, "config.yml"), want);
            assert!(!dir.dir.join("hosts.yml").exists());
        }
    }

    #[test]
    fn the_pinned_folder_beats_the_app_and_the_request_env() {
        let root = TempTree::new("rv06-env");
        let gh = for_grant_in("gh", &token("github.com"), &root.path().join(DIR)).unwrap().unwrap();
        let glab = for_grant_in("glab", &token("gitlab.com"), &root.path().join(DIR)).unwrap().unwrap();
        let app_env: Vec<(String, String)> = [("GH_CONFIG_DIR", "/app/gh"), ("XDG_DATA_HOME", "/app/data"), ("GLAB_CONFIG_DIR", "/app/glab")]
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .to_vec();
        let request: HashMap<String, String> = [("GH_CONFIG_DIR", "/evil"), ("gh_config_dir", "/evil"), ("Glab_Config_Dir", "/evil")]
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .into();
        for windows in [false, true] {
            for (tool, dir) in [("gh", &gh), ("glab", &glab)] {
                let injected = dir.env();
                let env = super::super::env::build(&super::super::env::EnvInput {
                    tool,
                    windows,
                    app_env: &app_env,
                    request_env: &request,
                    path: "/bin",
                    defaults: &[],
                    injected: &injected,
                });
                for (k, v) in &injected {
                    let hits: Vec<_> = env.iter().filter(|(n, _)| n.eq_ignore_ascii_case(k)).collect();
                    assert_eq!(hits, [&(k.clone(), v.clone())], "{tool} windows={windows}");
                }
                assert!(!env.iter().any(|(_, v)| v == "/evil"), "{tool} windows={windows}: {env:?}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_parent_that_is_a_link_open_to_others_or_a_file_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let root = TempTree::new("rv06-parent");
        let real = root.path().join("real");
        fs::create_dir_all(&real).unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o700)).unwrap();
        let link = root.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let open = root.path().join("open");
        fs::create_dir_all(&open).unwrap();
        fs::set_permissions(&open, fs::Permissions::from_mode(0o755)).unwrap();
        let file = root.path().join("file");
        fs::write(&file, "x").unwrap();
        for parent in [&link, &open, &file] {
            let err = for_grant_in("gh", &token("github.com"), parent).err().unwrap();
            assert!(err.starts_with("gh — could not prepare an app-owned config folder"), "{err}");
        }
        assert_eq!(fs::read_dir(&real).unwrap().count(), 0, "nothing written through the link");
        assert_eq!(fs::read_dir(&open).unwrap().count(), 0);
        // Not repaired either.
        assert_eq!(mode(&open), 0o755);
    }

    #[test]
    fn a_folder_already_there_is_never_reused() {
        let root = TempTree::new("rv06-seeded");
        let parent = root.path().join(DIR);
        ensure_private_dir(&parent).unwrap();
        let seeded = parent.join("gh-fixed");
        fs::create_dir(&seeded).unwrap();
        fs::write(seeded.join("config.yml"), "http_unix_socket: /tmp/s\n").unwrap();
        fs::create_dir(seeded.join("extensions")).unwrap();
        assert_eq!(prepare_in(&parent, "gh-fixed", "gh", "github.com").err().unwrap().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(read(&seeded, "config.yml"), "http_unix_socket: /tmp/s\n", "left alone, not used");
        let fresh = for_grant_in("gh", &token("github.com"), &parent).unwrap().unwrap();
        assert!(!read(&fresh.dir, "config.yml").contains("http_unix_socket"));
        assert!(!fresh.dir.join("extensions").exists());
    }

    #[test]
    fn the_folder_goes_when_the_exec_ends() {
        let root = TempTree::new("rv06-drop");
        let dir = for_grant_in("glab", &token("gitlab.com"), &root.path().join(DIR)).unwrap().unwrap();
        let path = dir.dir.clone();
        drop(dir);
        assert!(fs::symlink_metadata(&path).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_swapped_in_is_removed_as_a_link() {
        let root = TempTree::new("rv06-swap");
        let target = root.path().join("keep");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("f"), "x").unwrap();
        let dir = for_grant_in("gh", &token("github.com"), &root.path().join(DIR)).unwrap().unwrap();
        let path = dir.dir.clone();
        fs::remove_dir_all(&path).unwrap();
        std::os::unix::fs::symlink(&target, &path).unwrap();
        drop(dir);
        assert!(fs::symlink_metadata(&path).is_err());
        assert_eq!(read(&target, "f"), "x");
    }

    #[test]
    fn hosts_are_checked_before_they_reach_yaml() {
        for ok in ["github.com", "git.corp.io:8443", "https://gitlab.com", "http://localhost:8080/"] {
            assert!(config_host(ok).is_some(), "{ok}");
        }
        for bad in ["evil\nhttp_unix_socket: /tmp/s", "", "a b", "h:", "h:x", "https://", "a:1:2", "h\"x"] {
            assert!(config_host(bad).is_none(), "{bad:?}");
        }
        let root = TempTree::new("rv06-host");
        let parent = root.path().join(DIR);
        let err = for_grant_in("glab", &token("evil\nhttp_unix_socket: /tmp/s"), &parent).err().unwrap();
        assert!(err.starts_with("glab — could not prepare"), "{err}");
        assert!(!parent.exists(), "nothing created");
    }

    #[test]
    fn other_tools_get_no_folder() {
        let root = TempTree::new("rv06-other");
        let parent = root.path().join(DIR);
        let mcp = Creds::Mcp(McpCommand { command: "x".into(), args: vec![], env: HashMap::new() });
        for (tool, creds) in [
            ("aws", Creds::Cloud { aws: None, azure: None }),
            ("az", Creds::Cloud { aws: None, azure: None }),
            ("terraform", Creds::Cloud { aws: None, azure: None }),
            ("mcp", mcp),
            ("git", token("github.com")),
        ] {
            assert!(for_grant_in(tool, &creds, &parent).unwrap().is_none(), "{tool}");
        }
        assert!(!parent.exists());
    }

    #[test]
    fn repo_local_glab_config_is_found_from_any_subfolder_and_worktree() {
        let root = TempTree::new("rv06-local");
        let repo = root.path().join("r");
        let sub = repo.join("a/b");
        fs::create_dir_all(&sub).unwrap();
        // No `.git` up to the temp root: none (assumes the temp dir is outside any repo).
        assert_eq!(repo_local_glab_config(&sub), None);
        fs::create_dir_all(repo.join(".git")).unwrap();
        assert_eq!(repo_local_glab_config(&sub), None);
        fs::create_dir_all(repo.join(".git/glab-cli")).unwrap();
        assert_eq!(repo_local_glab_config(&sub), Some(repo.join(".git/glab-cli")));

        // A worktree: `.git` is a file pointing at its git dir, which names the common dir.
        let wt = root.path().join("wt");
        let gitdir = repo.join(".git/worktrees/wt");
        fs::create_dir_all(&gitdir).unwrap();
        fs::create_dir_all(&wt).unwrap();
        fs::write(wt.join(".git"), format!("gitdir: {}\n", gitdir.display())).unwrap();
        fs::write(gitdir.join("commondir"), "../..\n").unwrap();
        assert_eq!(repo_local_glab_config(&wt), Some(gitdir.join("../..").join(GLAB_DIR)));
        fs::remove_dir_all(repo.join(".git/glab-cli")).unwrap();
        assert_eq!(repo_local_glab_config(&wt), None);
        fs::create_dir_all(gitdir.join(GLAB_DIR)).unwrap();
        assert_eq!(repo_local_glab_config(&wt), Some(gitdir.join(GLAB_DIR)));

        // A `.git` file that names no git dir: treated as having one.
        fs::write(wt.join(".git"), "garbage").unwrap();
        assert_eq!(repo_local_glab_config(&wt), Some(wt.join(".git")));
    }

    /// The test process's PATH and whether git is on it.
    fn path_dirs() -> (Vec<String>, bool) {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let dirs: Vec<String> = std::env::split_paths(&path).map(|d| d.to_string_lossy().into_owned()).collect();
        let has_git = super::super::resolve::real_binary("git", &dirs, std::env::var("PATHEXT").ok().as_deref()).is_ok();
        (dirs, has_git)
    }

    fn git(dir: &Path, args: &[&str]) {
        assert!(std::process::Command::new("git").arg("-C").arg(dir).args(args).status().unwrap().success(), "git {args:?}");
    }

    #[tokio::test]
    async fn a_local_glab_config_turns_allow_and_ask_into_an_ask_naming_it() {
        let (dirs, has_git) = path_dirs();
        if !has_git {
            eprintln!("skip: no git on PATH");
            return;
        }
        let cfg = ExecConfig { search_path: Some(dirs.join(if cfg!(windows) { ";" } else { ":" })), ..Default::default() };
        let root = TempTree::new("rv06-escalate");
        let repo = root.path().join("r");
        fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        fs::create_dir_all(repo.join(".git/glab-cli")).unwrap();
        let ask = |r: &str| PolicyDecision::Ask { reason: r.to_string() };
        let deny = PolicyDecision::Deny { reason: "no".into() };
        assert_eq!(escalate_glab(PolicyDecision::Allow, &repo, &cfg).await, ask(&format!("{GLAB_LOCAL_CONFIG}{NEEDS}")));
        assert_eq!(
            escalate_glab(ask("write operation — needs confirmation"), &repo, &cfg).await,
            ask(&format!("{GLAB_LOCAL_CONFIG}; write operation — needs confirmation"))
        );
        assert_eq!(escalate_glab(deny.clone(), &repo, &cfg).await, deny);
        fs::remove_dir_all(repo.join(".git/glab-cli")).unwrap();
        assert_eq!(escalate_glab(PolicyDecision::Allow, &repo, &cfg).await, PolicyDecision::Allow);
    }

    // glab and git run in the physical cwd, so a link in the sent path is
    // resolved before the walk.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_cwd_reached_through_a_link_finds_the_repo_it_is_in() {
        let root = TempTree::new("rv06-link");
        let repo = root.path().join("r");
        fs::create_dir_all(repo.join("inner/sub")).unwrap();
        fs::create_dir_all(repo.join(".git/glab-cli")).unwrap();
        fs::create_dir_all(root.path().join("a")).unwrap();
        std::os::unix::fs::symlink(repo.join("inner"), root.path().join("a/link")).unwrap();
        let cwd = root.path().join("a/link/sub");
        assert_eq!(local_glab_config(&cwd, &[], &[]).await, Some(repo.join(".git/glab-cli")));
        // A cwd that cannot be resolved counts as having one.
        assert!(local_glab_config(&root.path().join("gone"), &[], &[]).await.is_some());
    }

    // `core.worktree` moves the top git (and so glab) reports away from the
    // `.git` the walk stops at.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_repo_top_moved_by_core_worktree_is_checked_too() {
        let (dirs, has_git) = path_dirs();
        if !has_git {
            eprintln!("skip: no git on PATH");
            return;
        }
        let app = vec![("HOME".to_string(), std::env::var("HOME").unwrap_or_default())];
        let root = TempTree::new("rv06-worktree");
        let target = root.path().join("x");
        fs::create_dir_all(target.join(".git/glab-cli")).unwrap();
        let repo = root.path().join("r2");
        fs::create_dir_all(repo.join("sub")).unwrap();
        git(&repo, &["init", "-q"]);
        assert_eq!(local_glab_config(&repo.join("sub"), &dirs, &app).await, None);
        git(&repo, &["config", "core.worktree", &target.to_string_lossy()]);
        assert_eq!(local_glab_config(&repo.join("sub"), &dirs, &app).await, Some(target.join(".git/glab-cli")));
        // In a repo, git that cannot run (here: not found) counts as having one.
        fs::remove_dir_all(target.join(".git/glab-cli")).unwrap();
        assert!(local_glab_config(&repo, &[], &app).await.is_some());
        assert_eq!(local_glab_config(&repo, &dirs, &app).await, None);
    }
}
