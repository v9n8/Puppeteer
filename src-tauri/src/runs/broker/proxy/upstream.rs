//! The proxy's TLS client to the account host: certificate verification on
//! (webpki roots + the OS store, loaded for this client only), redirects off
//! (a 3xx comes back to the proxy, which only keeps same-host targets),
//! connect timeout, no total timeout (a clone can take long), bodies streamed
//! both ways.
//!
//! AU-09: a second client for `http://` upstreams only — an MCP server the
//! user saved with an `http://` URL, and the loopback conductor. It never
//! goes through an env proxy (a loopback target would break).

use std::time::Duration;

use axum::http::{HeaderMap, Method};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// How the upstream client is built. The default is the app's; tests add
/// their fake upstream's CA and map account hosts onto it.
#[derive(Default, Clone)]
pub struct UpstreamOptions {
    /// Extra trusted roots, PEM (a test CA).
    pub extra_roots_pem: Vec<Vec<u8>>,
    /// Ignore the app env's `HTTPS_PROXY` / `ALL_PROXY` (tests on loopback).
    pub no_proxy: bool,
    /// Tests: connect to `value` instead of the account host `key`.
    #[cfg(test)]
    pub authority_map: std::collections::HashMap<String, String>,
    /// Tests: mint Google access tokens with this instead of Google's
    /// token endpoint (`(account_id, refresh)`).
    #[cfg(test)]
    pub google_token: Option<fn(&str, bool) -> Result<String, String>>,
}

pub struct Upstream {
    client: reqwest::Client,
    /// `http://` only (see the module doc).
    plain: reqwest::Client,
    #[cfg(test)]
    pub google_token: Option<fn(&str, bool) -> Result<String, String>>,
    #[cfg(test)]
    authority_map: std::collections::HashMap<String, String>,
}

/// Why an upstream call failed, as a fixed kind: a reqwest error can quote
/// the URL or the peer's answer, and never reaches a log or the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// DNS, connect, TLS handshake (including an untrusted certificate).
    Unreachable,
    /// The connection broke during the exchange.
    Broken,
}

impl Failure {
    pub fn reason(self, host: &str) -> String {
        match self {
            Failure::Unreachable => format!("could not reach {host} over verified HTTPS (network or certificate)"),
            Failure::Broken => format!("the connection to {host} broke"),
        }
    }
}

impl Upstream {
    pub fn new(opts: &UpstreamOptions) -> Result<Self, String> {
        let mut b = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT_TIMEOUT)
            .https_only(true)
            .tls_built_in_root_certs(true);
        // webpki roots (built in) + the OS store, read once here; a cert the
        // store holds but rustls cannot parse is skipped, as reqwest does.
        for der in rustls_native_certs::load_native_certs().certs {
            if let Ok(cert) = reqwest::Certificate::from_der(&der) {
                b = b.add_root_certificate(cert);
            }
        }
        for pem in &opts.extra_roots_pem {
            let cert = reqwest::Certificate::from_pem(pem).map_err(|_| "bad extra root certificate".to_string())?;
            b = b.add_root_certificate(cert);
        }
        if opts.no_proxy {
            b = b.no_proxy();
        }
        let client = b.build().map_err(|_| "could not build the git proxy's HTTPS client".to_string())?;
        let plain = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT_TIMEOUT)
            .no_proxy()
            .build()
            .map_err(|_| "could not build the proxy's HTTP client".to_string())?;
        Ok(Upstream {
            client,
            plain,
            #[cfg(test)]
            google_token: opts.google_token,
            #[cfg(test)]
            authority_map: opts.authority_map.clone(),
        })
    }

    /// `https://<host><path_and_query>`; `host` was checked as an account host.
    pub fn url(&self, host: &str, path_and_query: &str) -> Option<reqwest::Url> {
        #[cfg(test)]
        let host = self.authority_map.get(host).map(String::as_str).unwrap_or(host);
        reqwest::Url::parse(&format!("https://{host}{path_and_query}")).ok()
    }

    pub async fn send(
        &self,
        method: Method,
        url: reqwest::Url,
        headers: HeaderMap,
        body: Option<reqwest::Body>,
    ) -> Result<reqwest::Response, Failure> {
        let client = if url.scheme() == "http" { &self.plain } else { &self.client };
        let mut req = client.request(method, url).headers(headers);
        if let Some(body) = body {
            req = req.body(body);
        }
        req.send().await.map_err(|e| {
            if e.is_connect() || e.is_timeout() || e.is_builder() {
                Failure::Unreachable
            } else {
                Failure::Broken
            }
        })
    }
}
