//! Test helpers: a throwaway CA, a fake TLS upstream that records what it
//! got, and a proxy wired to one live run.

use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, Method};
use axum::response::Response;
use tokio_rustls::rustls;

use super::{start_proxy, ProxyConfig, ProxyHandle, UpstreamOptions};
use crate::runs::broker::approver::Approver;
use crate::runs::broker::{ApproverResolver, BrokerRequest};
use crate::runs::{new_broker_runs, BrokerRunCtx, BrokerRunGuard, BrokerRuns};

/// A CA and a leaf for `localhost` / `127.0.0.1` it signed.
pub struct TestCa {
    pub ca_pem: String,
    leaf: rustls::pki_types::CertificateDer<'static>,
    key: Vec<u8>,
}

pub fn test_ca() -> TestCa {
    let ca_key = rcgen::KeyPair::generate().unwrap();
    let mut ca = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
    ca.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    ca.distinguished_name.push(rcgen::DnType::CommonName, "Puppeteer test CA");
    let ca_cert = ca.self_signed(&ca_key).unwrap();
    let leaf_key = rcgen::KeyPair::generate().unwrap();
    let leaf = rcgen::CertificateParams::new(vec!["localhost".to_string(), "127.0.0.1".to_string()])
        .unwrap()
        .signed_by(&leaf_key, &ca_cert, &ca_key)
        .unwrap();
    TestCa { ca_pem: ca_cert.pem(), leaf: leaf.der().clone(), key: leaf_key.serialize_der() }
}

/// One request the fake upstream got.
#[derive(Clone, Debug)]
pub struct Seen {
    pub method: Method,
    /// `path?query`
    pub uri: String,
    pub headers: HeaderMap,
    pub body: Bytes,
}

impl Seen {
    pub fn auth(&self) -> Option<String> {
        self.headers.get("authorization").and_then(|v| v.to_str().ok()).map(str::to_string)
    }
}

pub type Handler = Arc<dyn Fn(Seen) -> Pin<Box<dyn Future<Output = Response> + Send>> + Send + Sync>;

pub fn handler<F, Fut>(f: F) -> Handler
where
    F: Fn(Seen) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Response> + Send + 'static,
{
    Arc::new(move |s| Box::pin(f(s)))
}

/// A TLS server on `127.0.0.1:<port>` with `ca`'s leaf. `seen` lists every
/// HTTP request it received (none when the client refused the handshake).
pub struct FakeUpstream {
    pub addr: SocketAddr,
    pub seen: Arc<Mutex<Vec<Seen>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for FakeUpstream {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl FakeUpstream {
    pub fn authority(&self) -> String {
        format!("localhost:{}", self.addr.port())
    }
    pub fn requests(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }
}

pub async fn fake_upstream(ca: &TestCa, on: Handler) -> FakeUpstream {
    let cfg = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(
            vec![ca.leaf.clone()],
            rustls::pki_types::PrivateKeyDer::Pkcs8(rustls::pki_types::PrivatePkcs8KeyDer::from(ca.key.clone())),
        )
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(cfg));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen: Arc<Mutex<Vec<Seen>>> = Default::default();
    let seen2 = seen.clone();
    let task = tokio::spawn(async move {
        loop {
            let Ok((tcp, _)) = listener.accept().await else { return };
            let (acceptor, on, seen) = (acceptor.clone(), on.clone(), seen2.clone());
            tokio::spawn(async move {
                let Ok(tls) = acceptor.accept(tcp).await else { return };
                let svc = hyper::service::service_fn(move |req: hyper::Request<hyper::body::Incoming>| {
                    let (on, seen) = (on.clone(), seen.clone());
                    async move {
                        let (parts, body) = req.into_parts();
                        let body = axum::body::to_bytes(Body::new(body), usize::MAX).await.unwrap_or_default();
                        let s = Seen {
                            method: parts.method,
                            uri: parts.uri.path_and_query().map(|p| p.to_string()).unwrap_or_default(),
                            headers: parts.headers,
                            body,
                        };
                        seen.lock().unwrap().push(s.clone());
                        Ok::<_, std::convert::Infallible>(on(s).await)
                    }
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(hyper_util::rt::TokioIo::new(tls), svc)
                    .await;
            });
        }
    });
    FakeUpstream { addr, seen, task }
}

/// [`fake_upstream`] without TLS (an `http://` MCP server, the conductor).
pub async fn fake_plain_upstream(on: Handler) -> FakeUpstream {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen: Arc<Mutex<Vec<Seen>>> = Default::default();
    let seen2 = seen.clone();
    let task = tokio::spawn(async move {
        loop {
            let Ok((tcp, _)) = listener.accept().await else { return };
            let (on, seen) = (on.clone(), seen2.clone());
            tokio::spawn(async move {
                let svc = hyper::service::service_fn(move |req: hyper::Request<hyper::body::Incoming>| {
                    let (on, seen) = (on.clone(), seen.clone());
                    async move {
                        let (parts, body) = req.into_parts();
                        let body = axum::body::to_bytes(Body::new(body), usize::MAX).await.unwrap_or_default();
                        let s = Seen {
                            method: parts.method,
                            uri: parts.uri.path_and_query().map(|p| p.to_string()).unwrap_or_default(),
                            headers: parts.headers,
                            body,
                        };
                        seen.lock().unwrap().push(s.clone());
                        Ok::<_, std::convert::Infallible>(on(s).await)
                    }
                });
                let _ = hyper::server::conn::http1::Builder::new().serve_connection(hyper_util::rt::TokioIo::new(tcp), svc).await;
            });
        }
    });
    FakeUpstream { addr, seen, task }
}

/// Records every approve call and answers `allow`.
pub struct Recorder {
    pub allow: bool,
    pub calls: Mutex<Vec<(Vec<String>, String)>>,
}

impl Recorder {
    pub fn new(allow: bool) -> Arc<Self> {
        Arc::new(Recorder { allow, calls: Mutex::new(Vec::new()) })
    }
    pub fn calls(&self) -> Vec<(Vec<String>, String)> {
        self.calls.lock().unwrap().clone()
    }
}

#[async_trait]
impl Approver for Recorder {
    async fn approve(&self, req: &BrokerRequest, reason: &str) -> bool {
        self.calls.lock().unwrap().push((req.argv.clone(), reason.to_string()));
        self.allow
    }
}

/// Resolves the live runs of `runs` to one approver.
pub struct OneApprover {
    pub approver: Arc<dyn Approver>,
    pub runs: BrokerRuns,
}

#[async_trait]
impl ApproverResolver for OneApprover {
    async fn resolve(&self, run_id: Option<&str>) -> Option<Arc<dyn Approver>> {
        let live = self.runs.lock().ok()?.contains_key(run_id?);
        live.then(|| self.approver.clone())
    }
    fn run_project(&self, run_id: &str) -> Option<String> {
        self.runs.lock().ok()?.get(run_id)?.project_id.clone()
    }
}

/// A proxy with one live run of project `p1`; `credential` is its
/// credential. Keep `guard` alive for as long as the run should live.
pub struct Harness {
    pub proxy: ProxyHandle,
    pub credential: String,
    pub guard: Option<BrokerRunGuard>,
    /// The ship dialog's push credentials this proxy accepts.
    pub app_pushes: super::app_push::AppPushes,
}

impl Harness {
    pub fn base(&self) -> String {
        self.proxy.base_url()
    }
}

pub async fn harness(db: crate::db::Db, approver: Arc<dyn Approver>, ca: &TestCa, map: &[(&str, String)]) -> Harness {
    let runs = new_broker_runs();
    let minted = super::creds::mint();
    let guard = BrokerRunGuard::register(
        runs.clone(),
        // Unique: dropping a run's guard kills the exec children of that run
        // id, which must never hit a parallel test's run.
        format!("px-{}", uuid::Uuid::new_v4().simple()),
        BrokerRunCtx { project_id: Some("p1".into()), proxy_digest: Some(minted.digest), ..Default::default() },
    );
    let upstream = UpstreamOptions {
        extra_roots_pem: vec![ca.ca_pem.clone().into_bytes()],
        no_proxy: true,
        authority_map: map.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
        google_token: None,
    };
    let resolver = Arc::new(OneApprover { approver, runs: runs.clone() });
    let app_pushes = super::app_push::AppPushes::default();
    let proxy = start_proxy(ProxyConfig { db, resolver, runs: runs.clone(), upstream, conductor: None, app_pushes: app_pushes.clone() })
        .await
        .unwrap();
    Harness { proxy, credential: minted.credential, guard: Some(guard), app_pushes }
}
