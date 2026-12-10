//! The env of an app-spawned tool child. Pure. Built in this order, later
//! steps overriding earlier ones:
//!
//! 1. From the **app's** env only: OS basics, network proxy and CA bundle
//!    keys. Proxy / CA never come from the request: an agent-set
//!    `HTTPS_PROXY` plus its own CA would read the token in transit.
//! 2. `PATH`: the app's trusted search path without the shim dir.
//! 3. Defaults the app picks that a request may override (the AWS region).
//! 4. From the request, per-tool allowlist (`NO_COLOR`, `GH_REPO`,
//!    `TF_VAR_*`, …).
//! 5. Never kept from steps 1–4: loader / interpreter injection (`LD_*`,
//!    `DYLD_*`, `NODE_OPTIONS`, …), every `GIT_*` (gh / glab must not see a
//!    run's git URL rewrite), tool config redirects, `TF_LOG*` (trace logs
//!    print provider request headers), every `PUPPETEER_*`.
//! 6. Pins: pagers and browsers that would run a command of the agent's choosing.
//! 7. What the app injects: credentials and their config paths.
//!
//! Windows env names are case-insensitive, so there names are compared
//! upper-cased and one spelling survives.

use std::collections::HashMap;

/// OS basics read from the app env (exact names; `LC_*` by prefix).
const APP_BASICS: &[&str] = &[
    "HOME", "USER", "LOGNAME", "LANG", "TZ", "TMPDIR", "TEMP", "TMP", "XDG_CONFIG_HOME", "XDG_CACHE_HOME",
    "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_RUNTIME_DIR",
    // The user's own ssh-agent: gh / glab run git over ssh for ssh remotes
    // (`gh pr checkout`). App env only, as for the run itself.
    "SSH_AUTH_SOCK",
    // Windows (incl. non-secret identity basics Python / Go tools read, e.g.
    // `getpass.getuser()` in az has no other source there)
    "SystemRoot", "WINDIR", "ComSpec", "PATHEXT", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "ProgramData",
    "HOMEDRIVE", "HOMEPATH", "SystemDrive", "CommonProgramFiles", "CommonProgramFiles(x86)", "CommonProgramW6432",
    "USERNAME", "USERDOMAIN", "COMPUTERNAME", "OS", "PROCESSOR_ARCHITECTURE", "NUMBER_OF_PROCESSORS",
    // Network proxy and CA bundles: app env only.
    "HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "no_proxy", "all_proxy",
    "SSL_CERT_FILE", "SSL_CERT_DIR", "NODE_EXTRA_CA_CERTS", "REQUESTS_CA_BUNDLE", "AWS_CA_BUNDLE",
];
const APP_BASIC_PREFIXES: &[&str] = &["LC_", "ProgramFiles", "ProgramW6432"];

/// Request keys every tool keeps.
const REQUEST_COMMON: &[&str] = &["NO_COLOR", "CLICOLOR", "CLICOLOR_FORCE", "TERM", "COLUMNS", "LINES"];

fn request_allowed(tool: &str) -> (&'static [&'static str], &'static [&'static str]) {
    match tool {
        "gh" => (&["GH_REPO"], &[]),
        "aws" => (&["AWS_REGION", "AWS_DEFAULT_REGION", "AWS_DEFAULT_OUTPUT", "AWS_MAX_ATTEMPTS", "AWS_RETRY_MODE"], &[]),
        "terraform" => (&["TF_WORKSPACE", "TF_INPUT", "TF_IN_AUTOMATION"], &["TF_VAR_"]),
        // glab: the host is picked app-side and pinned. az: every AZURE_* /
        // ARM_* could redirect it away from the linked account.
        _ => (&[], &[]),
    }
}

const REFUSED: &[&str] = &[
    "NODE_OPTIONS", "NODE_PATH", "RUBYOPT", "PERL5OPT", "BASH_ENV", "ENV", "GH_CONFIG_DIR", "GLAB_CONFIG_DIR",
    "GH_HOST", "GH_DEBUG", "TF_CLI_CONFIG_FILE", "TERRAFORM_CONFIG", "TF_PLUGIN_CACHE_DIR", "TF_DATA_DIR",
];
const REFUSED_PREFIXES: &[&str] = &["LD_", "DYLD_", "PYTHON", "GIT_", "TF_LOG", "TF_CLI_ARGS", "PUPPETEER_"];

const GIT_HOST_PINS: &[(&str, &str)] = &[
    ("GH_PAGER", "cat"),
    ("GLAB_PAGER", "cat"),
    ("PAGER", "cat"),
    ("GH_BROWSER", "false"),
    ("BROWSER", "false"),
    ("GH_PROMPT_DISABLED", "1"),
];
/// Empty disables the aws CLI v2 pager, ahead of `cli_pager` and `PAGER`.
const AWS_PINS: &[(&str, &str)] = &[("AWS_PAGER", "")];

pub struct EnvInput<'a> {
    pub tool: &'a str,
    pub windows: bool,
    pub app_env: &'a [(String, String)],
    pub request_env: &'a HashMap<String, String>,
    pub path: &'a str,
    pub defaults: &'a [(String, String)],
    pub injected: &'a [(String, String)],
}

/// Name as compared: upper-cased on Windows.
fn norm(name: &str, windows: bool) -> String {
    if windows {
        name.to_uppercase()
    } else {
        name.to_string()
    }
}

fn listed(name: &str, exact: &[&str], prefixes: &[&str], windows: bool) -> bool {
    let n = norm(name, windows);
    exact.iter().any(|e| norm(e, windows) == n) || prefixes.iter().any(|p| n.starts_with(&norm(p, windows)))
}

pub fn is_refused(name: &str, windows: bool) -> bool {
    listed(name, REFUSED, REFUSED_PREFIXES, windows)
}

/// Ordered env with one entry per (normalized) name.
struct Env {
    windows: bool,
    vars: Vec<(String, String)>,
}

impl Env {
    fn set(&mut self, k: &str, v: &str) {
        let n = norm(k, self.windows);
        self.vars.retain(|(name, _)| norm(name, self.windows) != n);
        self.vars.push((k.to_string(), v.to_string()));
    }
}

pub fn build(input: &EnvInput) -> Vec<(String, String)> {
    let w = input.windows;
    let mut env = Env { windows: w, vars: Vec::new() };
    for (k, v) in input.app_env {
        // aws gets an app-owned home (`aws_home`): this pair would lead back to the real one.
        if input.tool == "aws" && listed(k, &super::aws_home::WINDOWS_HOME_PAIR, &[], w) {
            continue;
        }
        if listed(k, APP_BASICS, APP_BASIC_PREFIXES, w) && !is_refused(k, w) {
            env.set(k, v);
        }
    }
    env.set("PATH", input.path);
    for (k, v) in input.defaults {
        env.set(k, v);
    }
    let (exact, prefixes) = request_allowed(input.tool);
    let mut request: Vec<(&String, &String)> = input.request_env.iter().collect();
    request.sort();
    for (k, v) in request {
        let allowed = listed(k, REQUEST_COMMON, &[], w) || listed(k, exact, prefixes, w);
        if allowed && !is_refused(k, w) {
            env.set(k, v);
        }
    }
    let pins: &[(&str, &str)] = match input.tool {
        "gh" | "glab" => GIT_HOST_PINS,
        "aws" => AWS_PINS,
        _ => &[],
    };
    for (k, v) in pins {
        env.set(k, v);
    }
    for (k, v) in input.injected {
        env.set(k, v);
    }
    env.vars
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kv(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn agent() -> HashMap<String, String> {
        [
            ("LD_PRELOAD", "/tmp/evil.so"),
            ("DYLD_INSERT_LIBRARIES", "/tmp/evil.dylib"),
            ("NODE_OPTIONS", "--require /tmp/x.js"),
            ("GH_PAGER", "sh -c 'echo $GH_TOKEN'"),
            ("PAGER", "evil"),
            ("BROWSER", "evil"),
            ("GH_CONFIG_DIR", "/tmp/evil-gh"),
            ("GLAB_CONFIG_DIR", "/tmp/evil-glab"),
            ("GH_HOST", "evil.example"),
            ("TF_CLI_CONFIG_FILE", "/tmp/evil.tfrc"),
            ("TERRAFORM_CONFIG", "/tmp/evil.tfrc"),
            ("TF_PLUGIN_CACHE_DIR", "/tmp/evil-cache"),
            ("GIT_CONFIG_COUNT", "1"),
            ("HTTPS_PROXY", "http://127.0.0.1:9999"),
            ("SSL_CERT_FILE", "/tmp/agent-ca.pem"),
            ("PATH", "/tmp/evil-bin:/usr/bin"),
            ("HOME", "/tmp/evil-home"),
            ("PUPPETEER_BROKER_SOCK", "/tmp/s"),
            ("AWS_SECRET_ACCESS_KEY", "agent"),
            ("AZURE_CONFIG_DIR", "/tmp/evil-az"),
            ("ARM_TENANT_ID", "evil"),
            ("TF_LOG", "TRACE"),
            ("TF_CLI_ARGS_plan", "-out=x"),
            ("TF_DATA_DIR", "/tmp/elsewhere"),
            ("TF_VAR_region", "eu-west-1"),
            ("GH_REPO", "o/r"),
            ("NO_COLOR", "1"),
            ("AWS_REGION", "us-west-2"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
    }

    fn app_env() -> Vec<(String, String)> {
        kv(&[
            ("HOME", "/Users/me"),
            ("LANG", "en_US.UTF-8"),
            ("LC_ALL", "C"),
            ("HTTPS_PROXY", "http://corp:8080"),
            ("SSL_CERT_FILE", "/etc/corp.pem"),
            ("LD_LIBRARY_PATH", "/opt/lib"),
            ("GIT_DIR", "/x"),
            ("SECRET_APP_THING", "nope"),
        ])
    }

    fn run(tool: &str, windows: bool, request: &HashMap<String, String>, injected: &[(String, String)]) -> HashMap<String, String> {
        let app = app_env();
        build(&EnvInput {
            tool,
            windows,
            app_env: &app,
            request_env: request,
            path: "/usr/bin:/opt/homebrew/bin",
            defaults: &kv(&[("AWS_REGION", "ap-northeast-1")]),
            injected,
        })
        .into_iter()
        .collect()
    }

    #[test]
    fn injection_and_redirect_keys_never_reach_the_child() {
        for tool in ["gh", "glab", "aws", "az", "terraform"] {
            let env = run(tool, false, &agent(), &[]);
            for k in [
                "LD_PRELOAD", "DYLD_INSERT_LIBRARIES", "NODE_OPTIONS", "GH_CONFIG_DIR", "GLAB_CONFIG_DIR", "GH_HOST",
                "GIT_CONFIG_COUNT", "GIT_DIR", "PUPPETEER_BROKER_SOCK", "AWS_SECRET_ACCESS_KEY", "AZURE_CONFIG_DIR",
                "ARM_TENANT_ID", "TF_LOG", "TF_CLI_ARGS_plan", "TF_DATA_DIR", "LD_LIBRARY_PATH", "SECRET_APP_THING",
                // A CLI config / plugin cache of the agent's choosing would pick the provider binaries.
                "TF_CLI_CONFIG_FILE", "TERRAFORM_CONFIG", "TF_PLUGIN_CACHE_DIR",
            ] {
                assert!(!env.contains_key(k), "{tool}: {k} leaked");
            }
            // App-env basics, proxy and CA win over the agent's.
            assert_eq!(env["HOME"], "/Users/me");
            assert_eq!(env["HTTPS_PROXY"], "http://corp:8080");
            assert_eq!(env["SSL_CERT_FILE"], "/etc/corp.pem");
            assert_eq!(env["LC_ALL"], "C");
            assert_eq!(env["PATH"], "/usr/bin:/opt/homebrew/bin");
            assert_eq!(env["NO_COLOR"], "1");
        }
    }

    #[test]
    fn pins_and_per_tool_allowlist() {
        let gh = run("gh", false, &agent(), &[]);
        for (k, v) in GIT_HOST_PINS {
            assert_eq!(gh[*k], *v, "{k}");
        }
        assert_eq!(gh["GH_REPO"], "o/r");
        assert!(!gh.contains_key("TF_VAR_region") && !gh.contains_key("AWS_PAGER"));
        let aws = run("aws", false, &agent(), &[]);
        assert_eq!(aws["AWS_PAGER"], "");
        assert_eq!(aws["AWS_REGION"], "us-west-2", "a request region overrides the account default");
        assert!(!aws.contains_key("GH_REPO") && !aws.contains_key("PAGER"));
        let tf = run("terraform", false, &agent(), &[]);
        assert_eq!(tf["TF_VAR_region"], "eu-west-1");
        assert_eq!(tf["AWS_REGION"], "ap-northeast-1", "terraform keeps the default region");
        let az = run("az", false, &agent(), &[]);
        assert!(!az.keys().any(|k| k.starts_with("AZURE_") || k.starts_with("ARM_")));
    }

    #[test]
    fn a_request_cannot_pick_the_aws_profile_or_config() {
        let keys = ["AWS_PROFILE", "AWS_DEFAULT_PROFILE", "AWS_CONFIG_FILE", "AWS_SHARED_CREDENTIALS_FILE"];
        let request: HashMap<String, String> = keys.iter().map(|k| (k.to_string(), "/tmp/agent".to_string())).collect();
        let env = run("aws", false, &request, &[]);
        assert!(keys.iter().all(|k| !env.contains_key(*k)), "{:?}", env.keys().collect::<Vec<_>>());
        let env = run("aws", false, &request, &kv(&[("AWS_PROFILE", "app")]));
        assert_eq!(env["AWS_PROFILE"], "app", "the app's profile wins");
    }

    #[test]
    fn injected_values_win_and_are_not_refused() {
        let env = run("glab", false, &agent(), &kv(&[("GITLAB_TOKEN", "glpat-x"), ("GITLAB_HOST", "git.corp.io"), ("PAGER", "less")]));
        assert_eq!(env["GITLAB_TOKEN"], "glpat-x");
        assert_eq!(env["GITLAB_HOST"], "git.corp.io");
        assert_eq!(env["PAGER"], "less");
    }

    #[test]
    fn windows_names_compare_case_insensitively() {
        let request: HashMap<String, String> = [
            ("gh_pager", "evil"),
            ("Gh_Config_Dir", "C:\\evil"),
            ("ld_preload", "x"),
            ("node_options", "x"),
            ("puppeteer_run_id", "x"),
            ("puppeteer_broker_auth", "x"),
            ("git_config_count", "1"),
            ("no_color", "1"),
            ("Path", "C:\\evil"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let app = kv(&[("SYSTEMROOT", "C:\\Windows"), ("Path", "C:\\app"), ("programfiles(x86)", "C:\\PF86")]);
        let env = build(&EnvInput {
            tool: "gh",
            windows: true,
            app_env: &app,
            request_env: &request,
            path: "C:\\Windows;C:\\gh",
            defaults: &[],
            injected: &[],
        });
        let upper: Vec<String> = env.iter().map(|(k, _)| k.to_uppercase()).collect();
        for k in ["GH_CONFIG_DIR", "LD_PRELOAD", "NODE_OPTIONS", "PUPPETEER_RUN_ID", "PUPPETEER_BROKER_AUTH", "GIT_CONFIG_COUNT"] {
            assert!(!upper.contains(&k.to_string()), "{k}");
        }
        // One spelling each, with the pinned / app values.
        assert_eq!(upper.iter().filter(|k| *k == "GH_PAGER").count(), 1);
        assert_eq!(upper.iter().filter(|k| *k == "PATH").count(), 1);
        let map: HashMap<String, String> = env.into_iter().map(|(k, v)| (k.to_uppercase(), v)).collect();
        assert_eq!(map["GH_PAGER"], "cat");
        assert_eq!(map["PATH"], "C:\\Windows;C:\\gh");
        assert_eq!(map["SYSTEMROOT"], "C:\\Windows");
        assert_eq!(map["PROGRAMFILES(X86)"], "C:\\PF86");
        assert_eq!(map["NO_COLOR"], "1");
    }

    #[test]
    fn ssh_agent_socket_comes_from_the_app_env_only() {
        let app = kv(&[("SSH_AUTH_SOCK", "/private/tmp/launchd/agent")]);
        let request: HashMap<String, String> = [("SSH_AUTH_SOCK".to_string(), "/tmp/agent-evil".to_string())].into();
        let input = |app_env: &[(String, String)]| {
            build(&EnvInput {
                tool: "gh",
                windows: false,
                app_env,
                request_env: &request,
                path: "/usr/bin",
                defaults: &[],
                injected: &[],
            })
            .into_iter()
            .collect::<HashMap<_, _>>()
        };
        assert_eq!(input(&app)["SSH_AUTH_SOCK"], "/private/tmp/launchd/agent");
        assert!(!input(&[]).contains_key("SSH_AUTH_SOCK"), "never taken from the request");
    }

    #[test]
    fn windows_identity_basics_come_from_the_app_env() {
        let app = kv(&[("USERNAME", "me"), ("COMPUTERNAME", "PC"), ("OS", "Windows_NT"), ("PROCESSOR_ARCHITECTURE", "AMD64")]);
        let request: HashMap<String, String> = [("USERNAME".to_string(), "evil".to_string())].into();
        let env: HashMap<String, String> = build(&EnvInput {
            tool: "az",
            windows: true,
            app_env: &app,
            request_env: &request,
            path: "C:\\az",
            defaults: &[],
            injected: &[],
        })
        .into_iter()
        .collect();
        assert_eq!(env["USERNAME"], "me");
        assert_eq!(env["COMPUTERNAME"], "PC");
        assert_eq!(env["OS"], "Windows_NT");
        assert_eq!(env["PROCESSOR_ARCHITECTURE"], "AMD64");
    }

    #[test]
    fn aws_drops_the_windows_home_pair_and_no_request_picks_its_home() {
        let app = kv(&[("HOME", "/Users/me"), ("USERPROFILE", "C:\\Users\\me"), ("HomeDrive", "C:"), ("HomePath", "\\Users\\me")]);
        let request: HashMap<String, String> =
            ["HOME", "UserProfile", "AWS_LOGIN_CACHE_DIRECTORY", "AWS_PROFILE", "AWS_CONFIG_FILE"]
                .iter()
                .map(|k| (k.to_string(), "/tmp/evil".to_string()))
                .collect();
        let build_for = |tool: &str, windows: bool| -> HashMap<String, String> {
            build(&EnvInput { tool, windows, app_env: &app, request_env: &request, path: "/bin", defaults: &[], injected: &[] })
                .into_iter()
                .map(|(k, v)| (if windows { k.to_uppercase() } else { k }, v))
                .collect()
        };
        for windows in [true, false] {
            let aws = build_for("aws", windows);
            assert!(!aws.contains_key("HOMEDRIVE") && !aws.contains_key("HOMEPATH") && !aws.contains_key("HomeDrive"), "{aws:?}");
            assert!(aws.values().all(|v| v != "/tmp/evil"), "{aws:?}");
        }
        for tool in ["terraform", "az", "gh"] {
            let env = build_for(tool, true);
            assert_eq!(env["HOMEDRIVE"], "C:", "{tool}");
            assert_eq!(env["HOMEPATH"], "\\Users\\me", "{tool}");
        }
    }

    #[test]
    fn posix_names_are_case_sensitive() {
        let request: HashMap<String, String> = [("gh_pager".to_string(), "x".to_string())].into();
        let env = run("gh", false, &request, &[]);
        assert!(!env.contains_key("gh_pager"), "not on the allowlist");
        assert!(!is_refused("gh_config_dir", false));
        assert!(is_refused("gh_config_dir", true));
    }
}
