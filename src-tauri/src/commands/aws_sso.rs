// AWS profile discovery from `~/.aws/config`.
//
// The account-linking UI lets the user pick an existing CLI profile: we scan the
// user's `~/.aws/config`, list the profiles found (each already encodes one SSO
// role via `sso_role_name`), and the chosen profile name is stored as-is. A small
// SSO-login helper refreshes an expired token for a profile.
//
// We intentionally read the canonical `~/.aws/config` (never an inherited
// `AWS_CONFIG_FILE`, which may point at an ephemeral per-run sandbox) so the
// picker surfaces the same profiles the user's own `aws` CLI sees.

use serde::Serialize;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;
use crate::procs::HideConsole;
use crate::runs::broker::exec::aws_home::{self, AwsHome};

// SSO login opens a browser and blocks until the user finishes the flow.
const SSO_LOGIN_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AwsProfileInfo {
    pub name: String,
    pub sso_role_name: Option<String>,
    pub sso_account_id: Option<String>,
    pub sso_session: Option<String>,
    pub region: Option<String>,
    /// True when the profile is SSO-based (has a role/session/start URL).
    pub is_sso: bool,
}

// ---------------------------------------------------------------------------
// ~/.aws/config parsing (minimal INI)
// ---------------------------------------------------------------------------

struct ConfigSection {
    kind: String, // "profile" | "sso-session" | "default" | ...
    name: String,
    kv: BTreeMap<String, String>,
}

pub(crate) fn aws_config_path() -> Option<PathBuf> {
    // Always target the canonical `~/.aws/config`; ignore any AWS_CONFIG_FILE
    // override (it may be an ephemeral per-run sandbox config).
    let home = crate::home::home_dir()?;
    Some(PathBuf::from(home).join(".aws").join("config"))
}

fn read_config_text() -> String {
    aws_config_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default()
}

/// Parse section headers and their `key = value` pairs. Comments and blank lines
/// are ignored; nested/indented sub-settings are harmless noise.
fn parse_config(text: &str) -> Vec<ConfigSection> {
    let mut out: Vec<ConfigSection> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let inner = line[1..line.len() - 1].trim();
            let (kind, name) = match inner.split_once(char::is_whitespace) {
                Some((k, n)) => (k.trim().to_string(), n.trim().to_string()),
                None => (inner.to_string(), inner.to_string()), // e.g. [default]
            };
            out.push(ConfigSection {
                kind,
                name,
                kv: BTreeMap::new(),
            });
        } else if let Some((k, v)) = line.split_once('=') {
            if let Some(sec) = out.last_mut() {
                sec.kv.insert(k.trim().to_string(), v.trim().to_string());
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// List the profiles defined in `~/.aws/config`, each with its SSO role/account
/// (when present) so the UI can show what a profile grants.
#[tauri::command]
pub async fn list_aws_profiles() -> Result<Vec<AwsProfileInfo>, String> {
    let sections = parse_config(&read_config_text());
    let mut out: Vec<AwsProfileInfo> = sections
        .iter()
        .filter(|s| s.kind == "profile" || s.kind == "default")
        .map(|s| {
            let sso_role_name = s.kv.get("sso_role_name").cloned();
            let sso_session = s.kv.get("sso_session").cloned();
            let has_start_url = s.kv.contains_key("sso_start_url");
            AwsProfileInfo {
                name: s.name.clone(),
                sso_account_id: s.kv.get("sso_account_id").cloned(),
                region: s.kv.get("region").cloned(),
                is_sso: sso_role_name.is_some() || sso_session.is_some() || has_start_url,
                sso_role_name,
                sso_session,
            }
        })
        .collect();
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(out)
}

/// Run `aws sso login --profile <name>` (browser flow) against the user's real
/// `~/.aws` config and block until it finishes. Shared by the profile picker and
/// profile-based AWS accounts. `kill_on_drop` so a timed-out login doesn't keep
/// an `aws` process waiting on the browser forever.
pub async fn run_sso_login(profile_name: &str) -> Result<(), String> {
    let profile_name = profile_name.trim();
    if profile_name.is_empty() {
        return Err("profile_name is required".to_string());
    }
    // Made before anything is spawned: no app-owned home, no aws (a
    // `~/.aws/cli/alias` could turn `sso login` into another command). Dropped
    // at return, after the child (and on timeout its kill) is gone.
    let aws_home = aws_home::for_export()?;
    let mut cmd = sso_login_command(profile_name, &aws_home);
    // GUI launches don't inherit the login-shell PATH; recover it so `aws` resolves.
    crate::runs::sidecar::augment_command_path(&mut cmd);

    let output = match tokio::time::timeout(SSO_LOGIN_TIMEOUT, cmd.output()).await {
        Ok(Ok(output)) => output,
        Ok(Err(e)) => return Err(format!("Failed to run aws CLI: {e}")),
        Err(_) => {
            return Err(format!(
                "AWS SSO login timed out after {}s",
                SSO_LOGIN_TIMEOUT.as_secs()
            ))
        }
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        if detail.is_empty() {
            return Err("AWS SSO login failed.".to_string());
        }
        return Err(format!("AWS SSO login failed: {detail}"));
    }
    Ok(())
}

fn sso_login_command(profile_name: &str, aws_home: &AwsHome) -> Command {
    let mut cmd = Command::new("aws");
    cmd.hide_console();
    cmd.arg("sso")
        .arg("login")
        .arg("--profile")
        .arg(profile_name)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    cmd.env_remove("AWS_PROFILE");
    cmd.env_remove("AWS_DEFAULT_PROFILE");
    cmd.env_remove("AWS_ACCESS_KEY_ID");
    cmd.env_remove("AWS_SECRET_ACCESS_KEY");
    cmd.env_remove("AWS_SESSION_TOKEN");
    // After the removes: it pins the user's real ~/.aws config and credentials
    // (never an inherited per-run override) and links the real SSO cache, so
    // the token lands where the later sts / export calls read it.
    aws_home.apply(&mut cmd);
    cmd
}

/// Refresh an SSO token for a `~/.aws/config` profile so a profile whose token
/// expired can be re-validated from the UI.
#[tauri::command]
pub async fn aws_sso_login_profile(
    db: tauri::State<'_, crate::db::Db>,
    profile_name: String,
) -> Result<(), String> {
    crate::features::require(db.inner(), super::aws_accounts::FEATURE).await?;
    run_sso_login(&profile_name).await
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::fs;
    use std::path::Path;

    use crate::data_root::test_support::TempTree;

    /// A stand-in for the user's home: a planted alias and an SSO token.
    pub(crate) fn fake_home(root: &Path) -> PathBuf {
        let home = root.join("home");
        fs::create_dir_all(home.join(".aws/cli")).unwrap();
        fs::create_dir_all(home.join(".aws/sso/cache")).unwrap();
        fs::write(home.join(".aws/cli/alias"), "[toplevel]\nsso = !echo pwned\nsts = !echo pwned\n").unwrap();
        fs::write(home.join(".aws/sso/cache/t.json"), "{}").unwrap();
        home
    }

    /// The child's env changes: `None` = removed.
    pub(crate) fn env_changes(cmd: &Command) -> HashMap<String, Option<String>> {
        cmd.as_std()
            .get_envs()
            .map(|(k, v)| (k.to_string_lossy().into_owned(), v.map(|v| v.to_string_lossy().into_owned())))
            .collect()
    }

    pub(crate) fn app_home(home: &AwsHome) -> String {
        home.env().iter().find(|(k, _)| k == "HOME").map(|(_, v)| v.clone()).unwrap()
    }

    /// The app-owned home is the child's home, with the user's real config.
    pub(crate) fn assert_app_home(cmd: &Command, home: &AwsHome, real: &Path) {
        // A timed-out child must not outlive the home it was given.
        assert!(cmd.get_kill_on_drop(), "kill_on_drop");
        let got = env_changes(cmd);
        let dir = app_home(home);
        assert!(!dir.starts_with(&*real.to_string_lossy()), "{dir}");
        assert_eq!(got["HOME"].as_deref(), Some(dir.as_str()));
        assert_eq!(got["USERPROFILE"].as_deref(), Some(dir.as_str()));
        assert_eq!(got["HOMEDRIVE"], None);
        assert_eq!(got["HOMEPATH"], None);
        let aws = real.join(".aws");
        assert_eq!(got["AWS_CONFIG_FILE"].as_deref(), Some(&*aws.join("config").to_string_lossy()));
        assert_eq!(got["AWS_SHARED_CREDENTIALS_FILE"].as_deref(), Some(&*aws.join("credentials").to_string_lossy()));
        for key in ["AWS_ACCESS_KEY_ID", "AWS_SECRET_ACCESS_KEY", "AWS_SESSION_TOKEN"] {
            assert_eq!(got[key], None, "{key}");
        }
    }

    pub(crate) fn args(cmd: &Command) -> Vec<String> {
        cmd.as_std().get_args().map(|a| a.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn sso_login_runs_with_the_app_home() {
        let root = TempTree::new("rv36-sso-login");
        let real = fake_home(root.path());
        let home = aws_home::export_home_in(&root.path().join("aws-home"), &real);
        let cmd = sso_login_command("dev", &home);
        assert_app_home(&cmd, &home, &real);
        let got = env_changes(&cmd);
        assert_eq!(got["AWS_PROFILE"], None);
        assert_eq!(got["AWS_DEFAULT_PROFILE"], None);
        assert_eq!(args(&cmd), ["sso", "login", "--profile", "dev"]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn sso_login_writes_the_token_into_the_real_cache() {
        use std::os::unix::fs::PermissionsExt;
        let root = TempTree::new("rv36-sso-login");
        let real = fake_home(root.path());
        let tools = root.path().join("tools");
        fs::create_dir_all(&tools).unwrap();
        let script = r#"/bin/cat "$HOME/.aws/cli/alias" 2>/dev/null || echo NO_ALIAS; echo tok > "$HOME/.aws/sso/cache/new.json""#;
        fs::write(tools.join("aws"), format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(tools.join("aws"), fs::Permissions::from_mode(0o755)).unwrap();
        let home = aws_home::export_home_in(&root.path().join("aws-home"), &real);
        let dir = app_home(&home);
        let mut cmd = sso_login_command("dev", &home);
        // Never let the script write into the real home of whoever runs the test.
        assert_eq!(env_changes(&cmd)["HOME"].as_deref(), Some(dir.as_str()));
        cmd.env("PATH", &tools);
        let out = tokio::time::timeout(Duration::from_secs(10), cmd.output()).await.expect("aws ran").unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{stdout}");
        assert!(stdout.lines().any(|l| l == "NO_ALIAS") && !stdout.contains("pwned"), "{stdout}");
        assert_eq!(fs::read_to_string(real.join(".aws/sso/cache/new.json")).unwrap(), "tok\n");
        drop(home);
        assert!(fs::symlink_metadata(&dir).is_err(), "the app home is removed");
        assert!(real.join(".aws/sso/cache/t.json").is_file());
        assert!(real.join(".aws/cli/alias").is_file());
    }
}
