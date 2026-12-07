//! How a run's MCP config reaches the app's loopback proxy (AU-09): an
//! HTTP / SSE server with secret headers (or the conductor) is pointed at
//! `<proxy>/mcp/<id>`, and the built-in Google server gets the proxy URL. The
//! run's proxy credential is never in a config — configs end up on the engines'
//! command lines — both engines read it from the run env by name.

use super::mcp::{McpLaunch, McpServer};
use crate::runs::broker::proxy::wiring::{PROXY_TOKEN_ENV, PROXY_URL_ENV};

/// The header carrying the run's proxy credential (`runs::broker::proxy`).
const PROXY_HEADER: &str = "X-Puppeteer-Proxy";
/// Claude expands `${VAR}` in `--mcp-config` headers from its own env.
const PROXY_TOKEN_REF: &str = "${PUPPETEER_PROXY_TOKEN}";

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
            cfg["env_vars"] = serde_json::json!([PROXY_TOKEN_ENV]);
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
}
