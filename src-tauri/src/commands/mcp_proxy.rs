//! How a run's MCP config reaches the app's loopback proxy (AU-09): an
//! HTTP / SSE server with secret headers (or the conductor) is pointed at
//! `<proxy>/mcp/<id>`, and the built-in Google server gets the proxy URL. The
//! run's proxy credential is never in a config — configs end up on the engines'
//! command lines — both engines read it from the run env by name. So does the
//! MCP launcher with the run's broker secret (`runs::broker::run_secret`).

use super::mcp::{McpLaunch, McpServer};
use crate::runs::broker::proxy::wiring::{PROXY_TOKEN_ENV, PROXY_URL_ENV};

/// The header carrying the run's proxy credential (`runs::broker::proxy`).
const PROXY_HEADER: &str = "X-Puppeteer-Proxy";
/// Claude expands `${VAR}` in `--mcp-config` headers from its own env.
const PROXY_TOKEN_REF: &str = "${PUPPETEER_PROXY_TOKEN}";
/// The ssh env `runs::ssh_access` sets on a run; `vps_run` needs both.
const SSH_ENV: [&str; 2] = ["PUPPETEER_SSH_CONFIG", "SSH_AUTH_SOCK"];

impl McpLaunch {
    /// Point an HTTP/SSE server (or the conductor, `@conductor`) at the app's
    /// proxy, which adds its secret headers: `url` → `<proxy>/mcp/<server>`
    /// plus the saved path and query. Both engines take the run's credential
    /// from their env by name — Claude `${PUPPETEER_PROXY_TOKEN}` in `headers`,
    /// Codex `env_http_headers` — so the value is on no command line. `false`
    /// (config untouched) without a proxy or a mappable URL / id.
    pub fn via_proxy(&self, cfg: &mut serde_json::Value, engine: &str, server: &str, url: &str) -> bool {
        let (Some(base), Ok(u)) = (&self.proxy_url, reqwest::Url::parse(url)) else {
            return false;
        };
        let id_ok = server == crate::runs::broker::mcp_creds::CONDUCTOR_SERVER
            || (!server.is_empty() && server.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'~')));
        if !id_ok || !matches!(u.scheme(), "http" | "https") {
            return false;
        }
        let query = u.query().map(|q| format!("?{q}")).unwrap_or_default();
        cfg["url"] = format!("{base}/mcp/{server}{}{query}", u.path()).into();
        if engine == "codex" {
            cfg["env_http_headers"] = serde_json::json!({ PROXY_HEADER: PROXY_TOKEN_ENV });
        } else {
            cfg["headers"] = serde_json::json!({ PROXY_HEADER: PROXY_TOKEN_REF });
        }
        true
    }

    /// `PUPPETEER_PROXY_URL` (not secret) for a stdio server that calls the
    /// proxy itself (the built-in Google server). Codex starts stdio servers
    /// with a minimal env, so it is set explicitly.
    pub fn proxy_env(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut env = serde_json::Map::new();
        if let Some(base) = &self.proxy_url {
            env.insert(PROXY_URL_ENV.into(), base.clone().into());
        }
        env
    }

    /// Hand such a server the run's credential by name only: a Claude stdio
    /// server inherits the CLI's env; Codex forwards the names in `env_vars`
    /// from its own env.
    pub fn pass_proxy_token(&self, cfg: &mut serde_json::Value, engine: &str) {
        if self.proxy_url.is_some() && engine == "codex" {
            forward_env_var(cfg, PROXY_TOKEN_ENV);
        }
    }

    /// Hand the MCP launcher the run's broker secret by name only, the same
    /// way: Claude's stdio servers inherit it, Codex forwards `env_vars`.
    pub fn pass_broker_secret(&self, cfg: &mut serde_json::Value, engine: &str) {
        if engine == "codex" {
            forward_env_var(cfg, crate::runs::broker::run_secret::ENV);
        }
    }

    /// Hand the built-in Puppeteer server the run's ssh config and agent by
    /// name only, so `vps_run` reaches a server as the run's own ssh does.
    /// Claude's stdio servers inherit them; Codex forwards `env_vars` and
    /// skips a name the run does not set. Third-party servers never get them.
    pub fn pass_ssh_env(&self, cfg: &mut serde_json::Value, engine: &str) {
        if engine == "codex" {
            SSH_ENV.into_iter().for_each(|name| forward_env_var(cfg, name));
        }
    }
}

/// Add `name` to the config's `env_vars`, keeping the names already there.
fn forward_env_var(cfg: &mut serde_json::Value, name: &str) {
    if !cfg["env_vars"].is_array() {
        cfg["env_vars"] = serde_json::json!([]);
    }
    if let Some(names) = cfg["env_vars"].as_array_mut() {
        if !names.iter().any(|n| n == name) {
            names.push(name.into());
        }
    }
}

/// An HTTP/SSE server with secret headers goes through the proxy. Without it
/// the server gets no secret header at all: it is refused upstream, never
/// handed the value another way.
pub(crate) fn with_secret_headers(launch: &McpLaunch, cfg: &mut serde_json::Value, engine: &str, server: &McpServer) {
    if !launch.via_proxy(cfg, engine, &server.id, server.url.as_deref().unwrap_or_default()) {
        tracing::warn!(event = "mcp_secret_headers_unproxied", server = %server.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch() -> McpLaunch {
        McpLaunch {
            node_bin: "/opt/node".into(),
            launcher: "/App Support/puppeteer-mcp-launch.mjs".into(),
            broker_sock: "/tmp/b.sock".into(),
            project_id: "p1".into(),
            run_id: "r1".into(),
            proxy_url: None,
        }
    }

    #[test]
    fn secret_headers_go_through_the_proxy_on_both_engines() {
        let mut l = launch();
        l.proxy_url = Some("http://127.0.0.1:4242".into());
        let mut claude = serde_json::json!({ "type": "http", "url": "https://mcp.example.com/v1/mcp?team=a" });
        assert!(l.via_proxy(&mut claude, "claude", "srv-1", "https://mcp.example.com/v1/mcp?team=a"));
        assert_eq!(claude["url"], "http://127.0.0.1:4242/mcp/srv-1/v1/mcp?team=a");
        // A reference the CLI expands from its env: no credential on its argv.
        assert_eq!(claude["headers"], serde_json::json!({ "X-Puppeteer-Proxy": "${PUPPETEER_PROXY_TOKEN}" }));
        assert!(claude.get("headersHelper").is_none());

        let mut codex = serde_json::json!({ "type": "http", "url": "https://mcp.example.com" });
        assert!(l.via_proxy(&mut codex, "codex", "srv-1", "https://mcp.example.com"));
        assert_eq!(codex["url"], "http://127.0.0.1:4242/mcp/srv-1/");
        assert_eq!(codex["env_http_headers"], serde_json::json!({ "X-Puppeteer-Proxy": "PUPPETEER_PROXY_TOKEN" }));
        assert!(codex.get("headers").is_none() && codex.get("puppeteer_headers_helper").is_none());

        // No proxy, an odd id or URL: untouched.
        let mut cfg = serde_json::json!({ "url": "https://x" });
        assert!(!launch().via_proxy(&mut cfg, "claude", "srv-1", "https://x"));
        assert!(!l.via_proxy(&mut cfg, "claude", "a/b", "https://x"));
        assert!(!l.via_proxy(&mut cfg, "claude", "srv-1", "file:///x"));
        assert_eq!(cfg, serde_json::json!({ "url": "https://x" }));
    }

    /// The built-in Google server gets the proxy URL, and the run's
    /// credential by name only (Claude: inherited env; Codex: `env_vars`).
    #[test]
    fn the_google_server_gets_the_credential_by_name_only() {
        let mut l = launch();
        l.proxy_url = Some("http://127.0.0.1:4242".into());
        let env = crate::commands::mcp::google_server_env(&l, vec![], "/p");
        assert_eq!(env["PUPPETEER_PROXY_URL"], "http://127.0.0.1:4242");
        assert!(!env.contains_key("PUPPETEER_PROXY_TOKEN"));
        let mut claude = serde_json::json!({ "type": "stdio", "env": env });
        l.pass_proxy_token(&mut claude, "claude");
        assert!(claude.get("env_vars").is_none());
        let mut codex = serde_json::json!({ "type": "stdio" });
        l.pass_proxy_token(&mut codex, "codex");
        assert_eq!(codex["env_vars"], serde_json::json!(["PUPPETEER_PROXY_TOKEN"]));
        let mut none = serde_json::json!({});
        launch().pass_proxy_token(&mut none, "codex");
        assert!(launch().proxy_env().is_empty() && none.get("env_vars").is_none());
    }

    /// The MCP launcher gets the run's broker secret by name only, and a name
    /// already forwarded is kept whatever the order.
    #[test]
    fn the_launcher_gets_the_broker_secret_by_name_only() {
        let mut l = launch();
        let mut claude = l.stdio_with_secret_env("srv-1");
        l.pass_broker_secret(&mut claude, "claude");
        assert!(claude.get("env_vars").is_none());
        let mut codex = l.stdio_with_secret_env("srv-1");
        l.pass_broker_secret(&mut codex, "codex");
        assert_eq!(codex["env_vars"], serde_json::json!(["PUPPETEER_BROKER_AUTH"]));

        l.proxy_url = Some("http://127.0.0.1:4242".into());
        let (mut token_first, mut secret_first) = (serde_json::json!({}), serde_json::json!({}));
        l.pass_proxy_token(&mut token_first, "codex");
        l.pass_broker_secret(&mut token_first, "codex");
        l.pass_broker_secret(&mut secret_first, "codex");
        l.pass_proxy_token(&mut secret_first, "codex");
        l.pass_proxy_token(&mut secret_first, "codex");
        assert_eq!(token_first["env_vars"], serde_json::json!(["PUPPETEER_PROXY_TOKEN", "PUPPETEER_BROKER_AUTH"]));
        assert_eq!(secret_first["env_vars"], serde_json::json!(["PUPPETEER_BROKER_AUTH", "PUPPETEER_PROXY_TOKEN"]));

        // Configs reach command lines: only the launcher, the broker
        // coordinates and (Codex) the forwarded name — no field for a value.
        for (cfg, keys) in [(&claude, vec!["args", "command", "env", "type"]), (&codex, vec!["args", "command", "env", "env_vars", "type"])] {
            let mut got: Vec<&str> = cfg.as_object().unwrap().keys().map(String::as_str).collect();
            got.sort_unstable();
            assert_eq!(got, keys);
            let env: Vec<&String> = cfg["env"].as_object().unwrap().keys().collect();
            assert_eq!(env, ["PUPPETEER_BROKER_SOCK", "PUPPETEER_PROJECT_ID", "PUPPETEER_RUN_ID"]);
        }
    }

    /// The ssh env goes to Codex by name, once, whatever the order; Claude
    /// inherits it, so its config gets no `env_vars`.
    #[test]
    fn the_ssh_env_is_forwarded_by_name_on_codex_only() {
        let l = launch();
        let mut claude = serde_json::json!({ "type": "stdio" });
        l.pass_ssh_env(&mut claude, "claude");
        assert!(claude.get("env_vars").is_none());
        let (mut ssh_first, mut secret_first) = (serde_json::json!({}), serde_json::json!({}));
        l.pass_ssh_env(&mut ssh_first, "codex");
        l.pass_broker_secret(&mut ssh_first, "codex");
        l.pass_broker_secret(&mut secret_first, "codex");
        l.pass_ssh_env(&mut secret_first, "codex");
        l.pass_ssh_env(&mut secret_first, "codex");
        assert_eq!(ssh_first["env_vars"], serde_json::json!(["PUPPETEER_SSH_CONFIG", "SSH_AUTH_SOCK", "PUPPETEER_BROKER_AUTH"]));
        assert_eq!(secret_first["env_vars"], serde_json::json!(["PUPPETEER_BROKER_AUTH", "PUPPETEER_SSH_CONFIG", "SSH_AUTH_SOCK"]));
        assert_eq!(ssh_first.as_object().unwrap().len(), 1, "names only, no value field");
    }
}
