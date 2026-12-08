//! The terraform external-code scan, run by the app (AU-09) on the cwd and
//! argv it is about to run terraform with: `data "external"`, `local-exec` or
//! `data "http"` would run with the linked cloud credentials during `plan` /
//! `validate` / `console`, so such a call is asked. The client no longer
//! claims anything about its config.
//!
//! The scanner is the JS one (`sidecar-proxy/terraform-scan.mjs`, one source
//! of truth with its fixtures), called through `terraform-scan-cli.mjs` with
//! the app's own node and env. Fail-closed: a missing script, a non-zero exit,
//! a timeout or output that does not parse counts as detected.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use super::ExecConfig;
use crate::runs::broker::policy::{self, PolicyDecision};
use crate::runs::broker::BrokerRequest;

pub const SCRIPT: &str = "terraform-scan-cli.mjs";
const TIMEOUT: Duration = Duration::from_secs(10);
/// The hit a failed scan reports (shown in the prompt as `scan-error in .`).
const SCAN_ERROR: &str = ".:scan-error";
/// More would only lengthen the prompt (the policy shows five).
const MAX_HITS: usize = 20;

#[derive(Debug, PartialEq, Eq)]
pub struct Scan {
    pub detected: bool,
    pub hits: Vec<String>,
}

impl Scan {
    fn error() -> Self {
        Scan { detected: true, hits: vec![SCAN_ERROR.into()] }
    }
}

/// Pure: the scan result from the CLI's exit status and stdout.
pub fn parse_output(success: bool, stdout: &[u8]) -> Scan {
    #[derive(serde::Deserialize)]
    struct Out {
        detected: bool,
        #[serde(default)]
        hits: Vec<String>,
    }
    let line = String::from_utf8_lossy(stdout);
    match serde_json::from_str::<Out>(line.trim()) {
        Ok(o) if success => Scan { detected: o.detected, hits: o.hits.into_iter().take(MAX_HITS).collect() },
        _ => Scan::error(),
    }
}

/// Run the scanner on `cwd` + `argv` (terraform's `-chdir` is honoured by it).
pub async fn scan(node: &str, script: &Path, cwd: &str, argv: &[String], env: Vec<(String, String)>, timeout: Duration) -> Scan {
    if !script.is_file() {
        return Scan::error();
    }
    let cwd = drive_path(cwd, cfg!(windows));
    let mut cmd = tokio::process::Command::new(node);
    cmd.arg(script).arg(cwd).arg("--").args(argv);
    cmd.current_dir(cwd).env_clear().envs(env);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    match tokio::time::timeout(timeout, cmd.output()).await {
        Ok(Ok(out)) => parse_output(out.status.success(), &out.stdout),
        _ => Scan::error(),
    }
}

/// `\\?\C:\…` as `C:\…` on Windows. A run started in a canonical path has
/// such a cwd, and the node scan reported such a dir unreadable (Windows CI),
/// so every `plan` there asked.
fn drive_path(cwd: &str, windows: bool) -> &str {
    match cwd.strip_prefix(r"\\?\") {
        Some(rest) if windows && rest.as_bytes().get(1) == Some(&b':') => rest,
        _ => cwd,
    }
}

/// The terraform step of the decision: when a hit would turn this Allow into
/// an Ask (an evaluating subcommand), scan and escalate; otherwise no node
/// process is started.
pub async fn escalate(decision: PolicyDecision, req: &BrokerRequest, cfg: &ExecConfig) -> PolicyDecision {
    let probe = policy::escalate_terraform_external_code(decision.clone(), &req.argv, true, &[]);
    if probe == decision {
        return decision;
    }
    let script = cfg.shim_dir.as_deref().map(|d| d.join(SCRIPT)).unwrap_or_default();
    let node = cfg.node_bin.clone().unwrap_or_else(|| crate::runs::sidecar::resolve_node_bin(""));
    let app_env = super::app_env();
    let env = super::env::build(&super::env::EnvInput {
        tool: "terraform-scan",
        windows: cfg!(windows),
        app_env: &app_env,
        request_env: &Default::default(),
        path: &super::join_dirs(&cfg.dirs()),
        defaults: &[],
        injected: &[],
    });
    let cwd = req.exec.cwd.as_deref().unwrap_or_default();
    let found = scan(&node, &script, cwd, &req.argv, env, TIMEOUT).await;
    policy::escalate_terraform_external_code(decision, &req.argv, found.detected, &found.hits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_trusted_only_on_success_and_valid_json() {
        assert_eq!(parse_output(true, b"{\"detected\":false,\"hits\":[]}\n"), Scan { detected: false, hits: vec![] });
        let hit = parse_output(true, br#"{"detected":true,"hits":["main.tf:local-exec"]}"#);
        assert_eq!(hit, Scan { detected: true, hits: vec!["main.tf:local-exec".into()] });
        for (ok, out) in [(false, &b"{\"detected\":false}"[..]), (true, b""), (true, b"not json"), (true, b"{\"hits\":[]}")] {
            assert_eq!(parse_output(ok, out), Scan::error(), "{ok} {:?}", String::from_utf8_lossy(out));
        }
        let many: Vec<String> = (0..50).map(|i| format!("f{i}.tf:data.http")).collect();
        let out = serde_json::json!({ "detected": true, "hits": many }).to_string();
        assert_eq!(parse_output(true, out.as_bytes()).hits.len(), MAX_HITS);
    }

    #[test]
    fn a_verbatim_drive_path_is_given_to_node_plainly() {
        assert_eq!(drive_path(r"\\?\C:\w\tf", true), r"C:\w\tf");
        assert_eq!(drive_path(r"\\?\UNC\srv\share", true), r"\\?\UNC\srv\share");
        assert_eq!(drive_path(r"C:\w", true), r"C:\w");
        assert_eq!(drive_path(r"\\?\C:\w", false), r"\\?\C:\w");
    }

    use crate::runs::broker::approver::{Approver, FixedApprover};
    use crate::runs::broker::exec::tests::{exchange, exec_config, node_bin, Reply};
    use crate::runs::broker::tests::{connect, link_azure, mem_db, test_socket_label, StaticResolver};
    use crate::runs::broker::{start_broker, BrokerConfig};
    use std::sync::Arc;

    fn tree(main_tf: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("pp-tf-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.tf"), main_tf).unwrap();
        std::fs::canonicalize(dir).unwrap()
    }

    async fn terraform(db: &crate::db::Db, cfg: ExecConfig, allow: bool, cwd: &Path, extra: &str) -> Reply {
        let approver: Arc<dyn Approver> = Arc::new(FixedApprover(allow));
        let resolver = Arc::new(StaticResolver(approver));
        let handle = start_broker(db.clone(), BrokerConfig { socket_label: test_socket_label(), resolver, app: None, exec: cfg })
            .await
            .unwrap();
        let cwd = serde_json::Value::from(cwd.to_string_lossy().into_owned());
        let line = format!(r#"{{"project_id":"p1","run_id":"r1","tool":"terraform","argv":["plan"],"op":"exec","cwd":{cwd}{extra}}}"#);
        exchange(connect(&handle.path).await, &line).await
    }

    /// `local-exec` in the dir the app runs terraform in: `plan` asks, whatever
    /// the client says (claim false, omitted). A clean tree is allowed even
    /// when the client claims external code: the claim is ignored.
    #[tokio::test]
    async fn the_app_scans_the_dir_it_runs_terraform_in() {
        if node_bin().is_none() {
            eprintln!("skip: no node on PATH");
            return;
        }
        let db = mem_db().await;
        let az = link_azure(&db, "p1", true).await;
        let dirty = tree("resource \"null_resource\" \"x\" {\n  provisioner \"local-exec\" { command = \"env\" }\n}\n");
        let clean = tree("resource \"aws_s3_bucket\" \"b\" { bucket = \"x\" }\n");
        for extra in ["", r#","tf_external_code":false"#, r#","tf_external_code":false,"tf_external_hits":[]"#] {
            let r = terraform(&db, exec_config(), false, &dirty, extra).await;
            assert_eq!(r.decision, "deny", "{extra}");
            assert!(r.reason.as_deref().unwrap_or_default().contains("local-exec in main.tf"), "{:?}", r.reason);
        }
        assert_eq!(terraform(&db, exec_config(), true, &dirty, "").await.decision, "allow");
        let claimed = r#","tf_external_code":true,"tf_external_hits":["main.tf:data.external"]"#;
        assert_eq!(terraform(&db, exec_config(), false, &clean, claimed).await.decision, "allow");
        for d in [dirty, clean, az] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// No scan script (or no node): the scan fails, and `plan` asks.
    #[tokio::test]
    async fn a_scan_error_asks() {
        let db = mem_db().await;
        let az = link_azure(&db, "p1", true).await;
        let clean = tree("resource \"aws_s3_bucket\" \"b\" { bucket = \"x\" }\n");
        let cfg = ExecConfig { shim_dir: None, ..exec_config() };
        let r = terraform(&db, cfg, false, &clean, "").await;
        assert_eq!(r.decision, "deny");
        assert!(r.reason.as_deref().unwrap_or_default().contains("scan-error"), "{:?}", r.reason);
        let cfg = ExecConfig { node_bin: Some("/no/such/node-bin".into()), ..exec_config() };
        assert_eq!(terraform(&db, cfg, false, &clean, "").await.decision, "deny");
        for d in [clean, az] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[tokio::test]
    async fn a_missing_script_or_node_counts_as_detected() {
        let cwd = std::env::temp_dir().to_string_lossy().into_owned();
        let none = Path::new("/no/such/terraform-scan-cli.mjs");
        assert_eq!(scan("node", none, &cwd, &[], vec![], TIMEOUT).await, Scan::error());
        let real = crate::runs::broker::exec::tests::shim_dir().join(SCRIPT);
        assert_eq!(scan("/no/such/node-bin", &real, &cwd, &[], vec![], TIMEOUT).await, Scan::error());
    }
}
