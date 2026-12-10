//! Per-tool pieces of an app-spawned child: what the app injects into its env
//! (credentials, their config paths, pins) and which values the relayed
//! output is redacted for. Also glab's target host, picked app-side so the
//! request cannot claim it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::Creds;
use crate::runs::broker::policy::api_call;
use crate::runs::broker::token::{ResolvedAwsCredentials, ResolvedAzureAccount};
use crate::procs::HideConsole;

/// What the app adds to a child's env. Never `Debug` / `Serialize`: it holds secrets.
#[derive(Default)]
pub struct Injected {
    /// Values a request may override (the AWS region).
    pub defaults: Vec<(String, String)>,
    pub vars: Vec<(String, String)>,
    /// Exact values masked in the relayed output (stderr only for an MCP server).
    pub secrets: Vec<String>,
}

impl Injected {
    fn set(&mut self, k: &str, v: impl Into<String>) {
        self.vars.push((k.to_string(), v.into()));
    }
}

/// App data dirs the child env points at. `None` when the data root is not
/// set (tests, a failed start): then a fixed empty temp path is used, so a
/// child never falls back to `~/.aws` or `~/.azure`.
pub struct Sandboxes {
    pub data_root: Option<PathBuf>,
}

impl Sandboxes {
    pub fn current() -> Self {
        Self { data_root: crate::data_root::root_dir().ok() }
    }
    fn aws_dir(&self, project_id: Option<&str>) -> PathBuf {
        match (&self.data_root, project_id) {
            (Some(root), Some(p)) => crate::aws_sandbox::project_aws_dir(root, p),
            (Some(root), None) => crate::aws_sandbox::empty_aws_dir(root),
            (None, _) => std::env::temp_dir().join("puppeteer-aws-empty"),
        }
    }
    fn empty_azure_dir(&self) -> PathBuf {
        match &self.data_root {
            Some(root) => crate::azure_sandbox::empty_azure_dir(root),
            None => std::env::temp_dir().join("puppeteer-azure-empty"),
        }
    }
}

/// Whether the resolved credentials can run `tool` at all (else the call is
/// denied before `allow` is sent). Mirrors the shim's old "credential
/// unavailable" exits.
pub fn usable(tool: &str, creds: &Creds) -> bool {
    match (tool, creds) {
        ("gh" | "glab", Creds::Token(_)) => true,
        ("aws", Creds::Cloud { aws: Some(a), .. }) => aws_usable(a),
        ("az", Creds::Cloud { azure: Some(_), .. }) => true,
        ("terraform", Creds::Cloud { aws, azure }) => aws.as_ref().is_some_and(aws_usable) || azure.is_some(),
        ("mcp", Creds::Mcp(_)) => true,
        _ => false,
    }
}

fn aws_usable(a: &ResolvedAwsCredentials) -> bool {
    (a.access_key_id.is_some() && a.secret_access_key.is_some()) || a.profile_name.is_some()
}

/// The env the app injects for `tool`. `app_env` gives the user's original
/// AWS config paths for profile mode.
pub fn injected(
    tool: &str,
    project_id: &str,
    creds: &Creds,
    app_env: &[(String, String)],
    boxes: &Sandboxes,
) -> Injected {
    let mut out = Injected::default();
    match creds {
        Creds::Token(t) => {
            out.secrets.push(t.token.clone());
            if tool == "gh" {
                out.set("GH_TOKEN", t.token.clone());
            } else {
                out.set("GITLAB_TOKEN", t.token.clone());
                // glab must never send the token to another host.
                out.set("GITLAB_HOST", t.host.clone());
            }
        }
        Creds::Cloud { aws, azure } => {
            if matches!(tool, "aws" | "terraform") {
                match aws {
                    Some(a) => inject_aws(&mut out, a, project_id, app_env, boxes),
                    None => {
                        let dir = boxes.aws_dir(None);
                        out.set("AWS_CONFIG_FILE", path_str(&dir.join("config")));
                        out.set("AWS_SHARED_CREDENTIALS_FILE", path_str(&dir.join("credentials")));
                        out.set("AWS_EC2_METADATA_DISABLED", "true");
                    }
                }
            }
            if matches!(tool, "az" | "terraform") {
                inject_azure(&mut out, tool, azure.as_ref(), boxes);
            }
        }
        Creds::Mcp(m) => {
            let mut env: Vec<(&String, &String)> = m.env.iter().collect();
            env.sort();
            for (k, v) in env {
                out.set(k, v.clone());
                out.secrets.push(v.clone());
            }
        }
    }
    out
}

fn inject_aws(
    out: &mut Injected,
    a: &ResolvedAwsCredentials,
    project_id: &str,
    app_env: &[(String, String)],
    boxes: &Sandboxes,
) {
    out.defaults.push(("AWS_REGION".into(), a.region.clone()));
    out.defaults.push(("AWS_DEFAULT_REGION".into(), a.region.clone()));
    out.set("AWS_EC2_METADATA_DISABLED", "true");
    if let (Some(id), Some(secret)) = (&a.access_key_id, &a.secret_access_key) {
        let dir = boxes.aws_dir(Some(project_id));
        out.set("AWS_CONFIG_FILE", path_str(&dir.join("config")));
        out.set("AWS_SHARED_CREDENTIALS_FILE", path_str(&dir.join("credentials")));
        out.set("AWS_SDK_LOAD_CONFIG", "1");
        out.set("AWS_ACCESS_KEY_ID", id.clone());
        out.set("AWS_SECRET_ACCESS_KEY", secret.clone());
        out.secrets.push(secret.clone());
        if let Some(session) = &a.session_token {
            out.set("AWS_SESSION_TOKEN", session.clone());
            out.secrets.push(session.clone());
        }
    } else if let Some(profile) = &a.profile_name {
        // Profile mode reads the user's own AWS config (as the run's
        // `PUPPETEER_ORIGINAL_AWS_*` did); unset there → the CLI default.
        out.set("AWS_PROFILE", profile.clone());
        for key in ["AWS_CONFIG_FILE", "AWS_SHARED_CREDENTIALS_FILE"] {
            if let Some((_, v)) = app_env.iter().find(|(k, _)| k == key) {
                out.set(key, v.clone());
            }
        }
    }
}

fn inject_azure(out: &mut Injected, tool: &str, azure: Option<&ResolvedAzureAccount>, boxes: &Sandboxes) {
    match azure {
        Some(az) => {
            out.set("AZURE_CONFIG_DIR", az.config_dir.clone());
            if tool == "terraform" {
                // azurerm authenticates through Azure CLI against this dir.
                if let Some(t) = &az.tenant_id {
                    out.set("ARM_TENANT_ID", t.clone());
                }
                if let Some(s) = &az.subscription_id {
                    out.set("ARM_SUBSCRIPTION_ID", s.clone());
                }
            }
        }
        // terraform without a linked Azure account: the empty sandbox, so
        // azurerm never falls back to `~/.azure`.
        None => out.set("AZURE_CONFIG_DIR", path_str(&boxes.empty_azure_dir())),
    }
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Host of a git remote URL: `scheme://[user@]host[:port]/...` or scp-like
/// `[user@]host:path`. Lower-cased; `None` when it is neither.
pub fn remote_host(url: &str) -> Option<String> {
    let u = url.trim();
    if u.is_empty() {
        return None;
    }
    if let Some(i) = u.find("://") {
        let scheme = &u[..i];
        if !scheme.is_empty() && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c)) {
            let rest = &u[i + 3..];
            let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
            let host_port = authority.rsplit('@').next().unwrap_or("");
            let host = if host_port.starts_with('[') {
                host_port.split_inclusive(']').next().unwrap_or("")
            } else {
                host_port.split(':').next().unwrap_or("")
            };
            return (!host.is_empty()).then(|| host.to_lowercase());
        }
    }
    // scp-like: `[user@]host:path`, not `host://`; a one-letter host is a
    // Windows drive (`C:\path`).
    let (before, _) = u.split_once(':')?;
    let host = before.rsplit_once('@').map_or(before, |(_, h)| h);
    let user_ok = before.rsplit_once('@').is_none_or(|(user, _)| !user.contains('/'));
    (host.len() > 1 && !host.contains('/') && user_ok).then(|| host.to_lowercase())
}

/// The GitLab host a glab call targets: the host a `glab api` call names
/// (`--hostname`, an absolute URL), then a URL given to `-R` / `--repo`, then
/// the request's `GITLAB_HOST` / `GL_HOST` (read for the pick only; the child
/// gets the token's host), then the cwd's `origin`. `None` when unknown.
pub fn glab_target_host(argv: &[String], env: &HashMap<String, String>, origin: impl FnOnce() -> Option<String>) -> Option<String> {
    // An unreadable named host (`Err`) falls through: the policy denies it.
    if let Ok(Some(h)) = api_call::named_host(argv) {
        return Some(h);
    }
    for (i, a) in argv.iter().enumerate() {
        let v = if a == "-R" || a == "--repo" {
            argv.get(i + 1).map(String::as_str)
        } else if let Some(v) = a.strip_prefix("--repo=") {
            Some(v)
        } else if a.starts_with("-R") && a.len() > 2 {
            Some(&a[2..])
        } else {
            None
        };
        if let Some(v) = v {
            let names_host = v.contains("://") || v.split('/').next().is_some_and(|s| s.contains('@'));
            if let Some(h) = names_host.then(|| remote_host(v)).flatten() {
                return Some(h);
            }
        }
    }
    for key in ["GITLAB_HOST", "GL_HOST"] {
        if let Some(h) = env.get(key).and_then(|v| remote_host(v)) {
            return Some(h);
        }
    }
    let raw = env.get("GITLAB_HOST").or_else(|| env.get("GL_HOST")).map(|v| v.trim().to_lowercase());
    if let Some(h) = raw.filter(|h| !h.is_empty()) {
        return Some(h);
    }
    origin().and_then(|u| remote_host(&u))
}

/// `git -C <cwd> remote get-url origin`, run by the app with its own env (no
/// `GIT_*`, so a run's URL rewrite never shows) and a 3 s limit.
pub async fn origin_url(cwd: &Path, dirs: &[String], app_env: &[(String, String)]) -> Option<String> {
    let git = super::resolve::real_binary("git", dirs, super::pathext(app_env)).ok()?;
    let empty = HashMap::new();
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
    cmd.arg("-C").arg(cwd).args(["remote", "get-url", "origin"]);
    cmd.env_clear().envs(env).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    cmd.kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(3), cmd.output()).await.ok()?.ok()?;
    let url = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !url.is_empty()).then_some(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::broker::token::ResolvedToken;

    fn token(host: &str) -> Creds {
        Creds::Token(ResolvedToken {
            token: "ghp_FIXTURE0123456789".into(),
            host: host.into(),
            account_label: "main".into(),
            username: None,
            expires_at: None,
        })
    }

    fn aws_keys() -> ResolvedAwsCredentials {
        ResolvedAwsCredentials {
            account_label: "prod".into(),
            auth_method: "access_key".into(),
            account_id: None,
            arn: None,
            region: "ap-northeast-1".into(),
            access_key_id: Some("AKIAFIXTURE".into()),
            secret_access_key: Some("SECRETFIXTUREKEY0123".into()),
            session_token: Some("SESSIONFIXTURETOKEN".into()),
            profile_name: None,
        }
    }

    fn map(v: &[(String, String)]) -> HashMap<String, String> {
        v.iter().cloned().collect()
    }

    fn boxes() -> Sandboxes {
        Sandboxes { data_root: Some(PathBuf::from("/data")) }
    }

    #[test]
    fn gh_and_glab_get_their_token_and_glab_its_host() {
        let gh = injected("gh", "p1", &token("github.com"), &[], &boxes());
        assert_eq!(map(&gh.vars)["GH_TOKEN"], "ghp_FIXTURE0123456789");
        assert_eq!(gh.secrets, vec!["ghp_FIXTURE0123456789"]);
        let glab = injected("glab", "p1", &token("git.corp.io"), &[], &boxes());
        let v = map(&glab.vars);
        assert_eq!(v["GITLAB_TOKEN"], "ghp_FIXTURE0123456789");
        assert_eq!(v["GITLAB_HOST"], "git.corp.io");
        assert!(!v.contains_key("GH_TOKEN"));
    }

    #[test]
    fn aws_keys_mode_uses_the_project_sandbox() {
        let creds = Creds::Cloud { aws: Some(aws_keys()), azure: None };
        let i = injected("aws", "p1", &creds, &[], &boxes());
        let v = map(&i.vars);
        assert_eq!(v["AWS_ACCESS_KEY_ID"], "AKIAFIXTURE");
        assert_eq!(v["AWS_SECRET_ACCESS_KEY"], "SECRETFIXTUREKEY0123");
        assert_eq!(v["AWS_SESSION_TOKEN"], "SESSIONFIXTURETOKEN");
        assert_eq!(v["AWS_EC2_METADATA_DISABLED"], "true");
        assert!(Path::new(&v["AWS_CONFIG_FILE"]).ends_with("aws-projects/p1/config"), "{}", v["AWS_CONFIG_FILE"]);
        assert!(!v.contains_key("AWS_PROFILE"));
        assert_eq!(map(&i.defaults)["AWS_REGION"], "ap-northeast-1");
        assert_eq!(i.secrets, vec!["SECRETFIXTUREKEY0123", "SESSIONFIXTURETOKEN"]);
    }

    #[test]
    fn aws_profile_mode_uses_the_users_own_config() {
        let mut a = aws_keys();
        a.access_key_id = None;
        a.secret_access_key = None;
        a.session_token = None;
        a.profile_name = Some("sso-dev".into());
        let app = vec![("AWS_CONFIG_FILE".to_string(), "/Users/me/.aws/custom".to_string())];
        let i = injected("aws", "p1", &Creds::Cloud { aws: Some(a), azure: None }, &app, &boxes());
        let v = map(&i.vars);
        assert_eq!(v["AWS_PROFILE"], "sso-dev");
        assert_eq!(v["AWS_CONFIG_FILE"], "/Users/me/.aws/custom");
        assert!(!v.contains_key("AWS_SHARED_CREDENTIALS_FILE") && !v.contains_key("AWS_SECRET_ACCESS_KEY"));
        assert!(i.secrets.is_empty());
    }

    #[test]
    fn terraform_gets_azure_ids_and_sandboxes_for_what_is_not_linked() {
        let az = ResolvedAzureAccount {
            config_dir: "/data/azure/acc".into(),
            tenant_id: Some("ten-1".into()),
            subscription_id: Some("sub-1".into()),
        };
        let i = injected("terraform", "p1", &Creds::Cloud { aws: None, azure: Some(az) }, &[], &boxes());
        let v = map(&i.vars);
        assert_eq!(v["AZURE_CONFIG_DIR"], "/data/azure/acc");
        assert_eq!(v["ARM_TENANT_ID"], "ten-1");
        assert_eq!(v["ARM_SUBSCRIPTION_ID"], "sub-1");
        assert!(Path::new(&v["AWS_CONFIG_FILE"]).ends_with("aws-projects/_empty/config"));
        let i = injected("terraform", "p1", &Creds::Cloud { aws: Some(aws_keys()), azure: None }, &[], &boxes());
        assert!(map(&i.vars)["AZURE_CONFIG_DIR"].contains("_empty"));
    }

    #[test]
    fn an_mcp_server_gets_its_secret_env_and_it_is_redacted() {
        let m = Creds::Mcp(super::super::McpCommand {
            command: "npx".into(),
            args: vec![],
            env: HashMap::from([("API_KEY".to_string(), "mcp-FIXTURE-0123456789".to_string()), ("MODE".to_string(), "x".to_string())]),
        });
        assert!(usable("mcp", &m));
        assert!(!usable("gh", &m) && !usable("mcp", &token("github.com")));
        let i = injected("mcp", "p1", &m, &[], &boxes());
        assert_eq!(i.vars, vec![("API_KEY".to_string(), "mcp-FIXTURE-0123456789".to_string()), ("MODE".to_string(), "x".to_string())]);
        assert!(i.secrets.contains(&"mcp-FIXTURE-0123456789".to_string()));
    }

    #[test]
    fn usable_matches_the_old_credential_unavailable_exits() {
        let mut none = aws_keys();
        none.access_key_id = None;
        none.profile_name = None;
        assert!(usable("gh", &token("github.com")));
        assert!(!usable("aws", &Creds::Cloud { aws: Some(none), azure: None }));
        assert!(!usable("az", &Creds::Cloud { aws: None, azure: None }));
        assert!(!usable("terraform", &Creds::Cloud { aws: None, azure: None }));
        assert!(usable("terraform", &Creds::Cloud { aws: Some(aws_keys()), azure: None }));
        assert!(!usable("gh", &Creds::Cloud { aws: Some(aws_keys()), azure: None }));
    }

    #[test]
    fn remote_host_shapes() {
        assert_eq!(remote_host("https://GitHub.com/o/r.git").as_deref(), Some("github.com"));
        assert_eq!(remote_host("ssh://git@gitlab.com:2222/g/r").as_deref(), Some("gitlab.com"));
        assert_eq!(remote_host("git@git.corp.io:group/r.git").as_deref(), Some("git.corp.io"));
        assert_eq!(remote_host("https://u:p@h.io/x").as_deref(), Some("h.io"));
        assert_eq!(remote_host("group/repo"), None);
        assert_eq!(remote_host("C:\\path"), None);
        assert_eq!(remote_host(""), None);
    }

    #[test]
    fn glab_target_host_order() {
        let argv = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let env = |k: &str, v: &str| HashMap::from([(k.to_string(), v.to_string())]);
        let origin = || Some("git@git.corp.io:g/r.git".to_string());
        assert_eq!(glab_target_host(&argv(&["mr", "list", "-R", "https://gitlab.com/g/r"]), &env("GITLAB_HOST", "x.io"), origin).as_deref(), Some("gitlab.com"));
        assert_eq!(glab_target_host(&argv(&["mr", "list", "--repo=git@a.io:g/r"]), &HashMap::new(), origin).as_deref(), Some("a.io"));
        assert_eq!(glab_target_host(&argv(&["mr", "list", "-R", "g/r"]), &env("GITLAB_HOST", "https://x.io"), origin).as_deref(), Some("x.io"));
        assert_eq!(glab_target_host(&argv(&["mr", "list"]), &env("GL_HOST", "Y.io"), origin).as_deref(), Some("y.io"));
        assert_eq!(glab_target_host(&argv(&["mr", "list"]), &HashMap::new(), origin).as_deref(), Some("git.corp.io"));
        assert_eq!(glab_target_host(&argv(&["mr", "list"]), &HashMap::new(), || None), None);
    }

    #[test]
    fn glab_target_host_takes_the_api_host() {
        let argv = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let env = HashMap::from([("GITLAB_HOST".to_string(), "x.io".to_string())]);
        let origin = || Some("git@git.corp.io:g/r.git".to_string());
        assert_eq!(glab_target_host(&argv(&["api", "--hostname", "evil.tld", "projects"]), &env, origin).as_deref(), Some("evil.tld"));
        assert_eq!(glab_target_host(&argv(&["api", "https://Evil.tld:8443/api/v4/projects"]), &env, origin).as_deref(), Some("evil.tld"));
        assert_eq!(glab_target_host(&argv(&["api", "projects"]), &env, origin).as_deref(), Some("x.io"));
        assert_eq!(glab_target_host(&argv(&["mr", "list", "--hostname", "evil.tld"]), &env, origin).as_deref(), Some("x.io"));
    }

    #[test]
    fn glab_target_host_takes_a_leading_padded_or_header_host() {
        let argv = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let env = HashMap::from([("GITLAB_HOST".to_string(), "x.io".to_string())]);
        let origin = || Some("git@git.corp.io:g/r.git".to_string());
        let mut got = Vec::new();
        for parts in [
            &["--hostname", "evil.tld", "api", "projects"][..],
            &["--hostname=evil.tld", "api", "projects"],
            &["api", " https://evil.tld/x"],
            &["api", "-H", "Host: evil.tld", "projects"],
        ] {
            got.push(glab_target_host(&argv(parts), &env, origin));
        }
        assert_eq!(got, vec![Some("evil.tld".to_string()); 4]);
    }

    // The app asks git for the real origin with its own env: a run's
    // `GIT_CONFIG_*` URL rewrite (AU-08) is never in it.
    #[cfg(unix)]
    #[tokio::test]
    async fn origin_url_reads_the_real_remote() {
        let Some(path) = std::env::var("PATH").ok() else { return };
        let dirs: Vec<String> = path.split(':').map(str::to_string).collect();
        if super::super::resolve::real_binary("git", &dirs, None).is_err() {
            eprintln!("skip: no git on PATH");
            return;
        }
        let dir = std::env::temp_dir().join(format!("pp-origin-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let ok = std::process::Command::new("git").arg("-C").arg(&dir).args(["init", "-q"]).status().unwrap().success()
            && std::process::Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(["remote", "add", "origin", "https://gitlab.example.com/g/r.git"])
                .status()
                .unwrap()
                .success();
        assert!(ok);
        let app = vec![("HOME".to_string(), std::env::var("HOME").unwrap_or_default())];
        let url = origin_url(&dir, &dirs, &app).await;
        assert_eq!(url.as_deref(), Some("https://gitlab.example.com/g/r.git"));
        assert_eq!(origin_url(&std::env::temp_dir().join("pp-no-such-dir"), &dirs, &app).await, None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
