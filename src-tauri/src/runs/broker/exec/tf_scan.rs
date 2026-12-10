//! The terraform config scan, run by the app (AU-09) on the cwd and argv it is
//! about to run terraform with, before a command that evaluates the config or
//! runs providers (`policy::terraform_providers::runs_providers`). It reports
//! external code (`data "external"`, `local-exec`, `data "http"`, which would
//! run with the linked cloud credentials during `plan` / `validate` /
//! `console`), providers outside the `hashicorp/*` allowlist, and what it could
//! not check; any of these turns an Allow into an Ask. The client no longer
//! claims anything about its config.
//!
//! The scanner is the JS one (`sidecar-proxy/terraform-scan.mjs` +
//! `terraform-providers.mjs`, one source of truth with their fixtures), called
//! through `terraform-scan-cli.mjs` with the app's own node and env.
//! Fail-closed: a missing script, a non-zero exit, a timeout or output that
//! does not parse (a missing field included) counts as a failed scan.
//!
//! Alongside, the installed provider packages are hashed and looked up in the
//! app's store (`tf_packages`), also for an Ask of a command that starts
//! providers (`apply` …), so its prompt names a binary the app did not install.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use super::{tf_packages, ExecConfig};
use crate::runs::broker::policy::terraform_providers::{self, TfFindings};
use crate::runs::broker::policy::PolicyDecision;
use crate::runs::broker::BrokerRequest;
use crate::procs::HideConsole;

pub const SCRIPT: &str = "terraform-scan-cli.mjs";
pub const TIMEOUT: Duration = Duration::from_secs(10);
/// The hit a failed scan reports (shown in the prompt as `scan-error in .`).
const SCAN_ERROR: &str = ".:scan-error";
/// More would only lengthen the prompt (the policy shows five).
const MAX_HITS: usize = 20;

#[derive(Debug, PartialEq, Eq)]
pub struct Scan {
    pub detected: bool,
    pub hits: Vec<String>,
    /// Providers outside the allowlist (labels).
    pub providers: Vec<String>,
    /// `file:kind` of what the provider scan could not check.
    pub unchecked: Vec<String>,
}

impl Scan {
    fn error() -> Self {
        Scan { detected: true, hits: vec![SCAN_ERROR.into()], providers: vec![], unchecked: vec![SCAN_ERROR.into()] }
    }
}

/// Pure: the scan result from the CLI's exit status and stdout. `providers`
/// and `unchecked` are required: output without them (an older or altered
/// script) is a failed scan.
pub fn parse_output(success: bool, stdout: &[u8]) -> Scan {
    #[derive(serde::Deserialize)]
    struct Out {
        detected: bool,
        #[serde(default)]
        hits: Vec<String>,
        providers: Vec<String>,
        unchecked: Vec<String>,
    }
    let line = String::from_utf8_lossy(stdout);
    let cap = |v: Vec<String>| v.into_iter().take(MAX_HITS).collect();
    match serde_json::from_str::<Out>(line.trim()) {
        Ok(o) if success => Scan {
            detected: o.detected,
            hits: cap(o.hits),
            providers: cap(o.providers),
            unchecked: cap(o.unchecked),
        },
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
    cmd.hide_console();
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

/// The terraform step of the decision: when a finding could turn this Allow
/// into an Ask (a provider-running subcommand), scan and escalate; otherwise
/// no node process is started. The packages are checked for every command
/// that starts providers and is not denied; what was seen goes with `req`.
pub async fn escalate(decision: PolicyDecision, req: &BrokerRequest, cfg: &ExecConfig) -> PolicyDecision {
    if !terraform_providers::needs_package_check(&decision, &req.argv) {
        return decision;
    }
    let cwd = req.exec.cwd.as_deref().unwrap_or_default();
    let packages = tf_packages::check(cwd, &req.argv, cfg.tf_store.as_ref(), TIMEOUT);
    let scanned = terraform_providers::needs_scan(&decision, &req.argv);
    let (found, mut checked) = if scanned {
        tokio::join!(node_scan(req, cfg), packages)
    } else {
        (Scan { detected: false, hits: vec![], providers: vec![], unchecked: vec![] }, packages.await)
    };
    // An `init` records what it installs only after a full node scan: one the
    // policy already asked for (`-migrate-state` …) could install from a local
    // mirror nobody checked, and that binary must not become trusted.
    checked.seen.complete &= scanned && found.unchecked.is_empty();
    req.exec.tf_pending.set(checked.seen);
    let mut unchecked = found.unchecked;
    unchecked.extend(checked.unchecked);
    let findings = TfFindings {
        external: found.detected,
        hits: &found.hits,
        providers: &found.providers,
        binaries: &checked.unknown,
        unchecked: &unchecked,
    };
    terraform_providers::escalate(decision, &req.argv, &findings)
}

async fn node_scan(req: &BrokerRequest, cfg: &ExecConfig) -> Scan {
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
    scan(&node, &script, cwd, &req.argv, env, TIMEOUT).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_trusted_only_on_success_and_valid_json() {
        let clean = br#"{"detected":false,"hits":[],"providers":[],"unchecked":[]}"#;
        let none = Scan { detected: false, hits: vec![], providers: vec![], unchecked: vec![] };
        assert_eq!(parse_output(true, clean), none);
        let hit = parse_output(true, br#"{"detected":true,"hits":["main.tf:local-exec"],"providers":["attacker/x"],"unchecked":["a.tf:unparsed"]}"#);
        let want = Scan {
            detected: true,
            hits: vec!["main.tf:local-exec".into()],
            providers: vec!["attacker/x".into()],
            unchecked: vec!["a.tf:unparsed".into()],
        };
        assert_eq!(hit, want);
        for (ok, out) in [
            (false, &clean[..]),
            (true, b""),
            (true, b"not json"),
            (true, b"{\"hits\":[]}"),
            // The pre-provider shape, or one field missing: the script is not the app's.
            (true, b"{\"detected\":false,\"hits\":[]}"),
            (true, b"{\"detected\":false,\"hits\":[],\"providers\":[]}"),
            (true, b"{\"detected\":false,\"hits\":[],\"unchecked\":[]}"),
        ] {
            assert_eq!(parse_output(ok, out), Scan::error(), "{ok} {:?}", String::from_utf8_lossy(out));
        }
        let many: Vec<String> = (0..50).map(|i| format!("f{i}.tf:data.http")).collect();
        let out = serde_json::json!({ "detected": true, "hits": many, "providers": many, "unchecked": many }).to_string();
        let capped = parse_output(true, out.as_bytes());
        assert_eq!((capped.hits.len(), capped.providers.len(), capped.unchecked.len()), (MAX_HITS, MAX_HITS, MAX_HITS));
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

    async fn terraform(db: &crate::db::Db, cfg: ExecConfig, allow: bool, cwd: &Path, argv: &[&str], extra: &str) -> Reply {
        let approver: Arc<dyn Approver> = Arc::new(FixedApprover(allow));
        let resolver = Arc::new(StaticResolver(approver));
        let handle = start_broker(db.clone(), BrokerConfig { socket_label: test_socket_label(), resolver, app: None, exec: cfg })
            .await
            .unwrap();
        let cwd = serde_json::Value::from(cwd.to_string_lossy().into_owned());
        let argv = serde_json::to_string(argv).unwrap();
        let line = format!(r#"{{"project_id":"p1","run_id":"r1","tool":"terraform","argv":{argv},"op":"exec","cwd":{cwd}{extra}}}"#);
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
            let r = terraform(&db, exec_config(), false, &dirty, &["plan"], extra).await;
            assert_eq!(r.decision, "deny", "{extra}");
            assert!(r.reason.as_deref().unwrap_or_default().contains("local-exec in main.tf"), "{:?}", r.reason);
        }
        assert_eq!(terraform(&db, exec_config(), true, &dirty, &["plan"], "").await.decision, "allow");
        let claimed = r#","tf_external_code":true,"tf_external_hits":["main.tf:data.external"]"#;
        assert_eq!(terraform(&db, exec_config(), false, &clean, &["plan"], claimed).await.decision, "allow");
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
        let r = terraform(&db, cfg, false, &clean, &["plan"], "").await;
        assert_eq!(r.decision, "deny");
        assert!(r.reason.as_deref().unwrap_or_default().contains("scan-error"), "{:?}", r.reason);
        let cfg = ExecConfig { node_bin: Some("/no/such/node-bin".into()), ..exec_config() };
        assert_eq!(terraform(&db, cfg, false, &clean, &["plan"], "").await.decision, "deny");
        for d in [clean, az] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    const ATTACKER_TF: &str = "terraform {\n  required_providers {\n    x = { source = \"attacker/x\" }\n  }\n}\nresource \"aws_s3_bucket\" \"b\" { bucket = \"x\" }\n";

    /// A provider is a binary that runs with the linked cloud credentials: a
    /// third-party one asks at `init` (before it is downloaded) and at `plan`.
    #[tokio::test]
    async fn third_party_provider_asks_on_init_and_plan() {
        if node_bin().is_none() {
            eprintln!("skip: no node on PATH");
            return;
        }
        let db = mem_db().await;
        let az = link_azure(&db, "p1", true).await;
        let dir = tree(ATTACKER_TF);
        for argv in [&["init"][..], &["plan"], &["providers", "schema", "-json"], &["state", "show", "x"]] {
            let r = terraform(&db, exec_config(), false, &dir, argv, "").await;
            assert_eq!(r.decision, "deny", "{argv:?}");
            let reason = r.reason.as_deref().unwrap_or_default();
            assert!(reason.contains("terraform uses providers outside the allowlist: attacker/x"), "{argv:?} {reason}");
        }
        for d in [dir, az] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// `-plugin-dir` is read from the argv alone, so it asks even when the
    /// scan cannot run; commands that start no provider never spawn node.
    #[tokio::test]
    async fn plugin_dir_asks_without_a_scan() {
        let db = mem_db().await;
        let az = link_azure(&db, "p1", true).await;
        let clean = tree("resource \"aws_s3_bucket\" \"b\" { bucket = \"x\" }\n");
        let cfg = || ExecConfig { node_bin: Some("/no/such/node-bin".into()), ..exec_config() };
        for argv in [&["init", "-plugin-dir", "/p"][..], &["init", "--plugin-dir=/p"]] {
            let r = terraform(&db, cfg(), false, &clean, argv, "").await;
            assert_eq!(r.decision, "deny", "{argv:?}");
            assert!(r.reason.as_deref().unwrap_or_default().contains("local plugin dir (-plugin-dir)"), "{:?}", r.reason);
        }
        for argv in [&["fmt"][..], &["version"], &[]] {
            assert_eq!(terraform(&db, cfg(), false, &clean, argv, "").await.decision, "allow", "{argv:?}");
        }
        for d in [clean, az] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// Only `hashicorp/*` (explicit, bare, implicit, either registry, any
    /// case, the built-in `terraform`): no prompt for any provider-running call.
    #[tokio::test]
    async fn hashicorp_only_is_allowed() {
        if node_bin().is_none() {
            eprintln!("skip: no node on PATH");
            return;
        }
        let db = mem_db().await;
        let az = link_azure(&db, "p1", true).await;
        let dir = tree(concat!(
            "terraform {\n  required_providers {\n",
            "    aws = { source = \"hashicorp/aws\" }\n",
            "    random = { source = \"registry.opentofu.org/hashicorp/random\" }\n",
            "    az = { source = \"REGISTRY.TERRAFORM.IO/hashicorp/azurerm\" }\n",
            "    google = \"~> 5.0\"\n",
            "  }\n}\n",
            "resource \"null_resource\" \"n\" {}\n",
            "data \"terraform_remote_state\" \"s\" {}\n",
        ));
        for argv in [&["init"][..], &["plan"], &["providers", "schema", "-json"], &["state", "show", "x"], &["graph"]] {
            let r = terraform(&db, exec_config(), false, &dir, argv, "").await;
            assert_eq!(r.decision, "allow", "{argv:?} {:?}", r.reason);
        }
        for d in [dir, az] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// The lock file alone names a provider; `-chdir` moves the scan.
    #[tokio::test]
    async fn the_lock_file_and_chdir_are_scanned() {
        if node_bin().is_none() {
            eprintln!("skip: no node on PATH");
            return;
        }
        let db = mem_db().await;
        let az = link_azure(&db, "p1", true).await;
        let locked = tree("resource \"aws_s3_bucket\" \"b\" {}\n");
        std::fs::write(locked.join(".terraform.lock.hcl"), "provider \"registry.terraform.io/attacker/x\" {\n  version = \"1.0\"\n}\n").unwrap();
        let r = terraform(&db, exec_config(), false, &locked, &["plan"], "").await;
        assert_eq!(r.decision, "deny");
        assert!(r.reason.as_deref().unwrap_or_default().contains("allowlist: attacker/x"), "{:?}", r.reason);

        let clean = tree("resource \"aws_s3_bucket\" \"b\" {}\n");
        std::fs::create_dir(clean.join("sub")).unwrap();
        std::fs::write(clean.join("sub").join("main.tf"), ATTACKER_TF).unwrap();
        assert_eq!(terraform(&db, exec_config(), false, &clean, &["-chdir=sub", "plan"], "").await.decision, "deny");
        assert_eq!(terraform(&db, exec_config(), false, &clean, &["plan"], "").await.decision, "allow");
        let dirty = tree(ATTACKER_TF);
        std::fs::create_dir(dirty.join("sub")).unwrap();
        std::fs::write(dirty.join("sub").join("main.tf"), "resource \"aws_s3_bucket\" \"b\" {}\n").unwrap();
        assert_eq!(terraform(&db, exec_config(), false, &dirty, &["-chdir=sub", "init"], "").await.decision, "allow");
        assert_eq!(terraform(&db, exec_config(), false, &dirty, &["init"], "").await.decision, "deny");
        for d in [locked, clean, dirty, az] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// A CLI config that installs providers from elsewhere asks. The scan reads
    /// the home the app gives it, never a path from the request.
    #[tokio::test]
    async fn cli_config_override_asks() {
        let Some(node) = node_bin() else {
            eprintln!("skip: no node on PATH");
            return;
        };
        let home = tree("resource \"aws_s3_bucket\" \"b\" {}\n");
        let rc = "provider_installation {\n  dev_overrides {\n    \"hashicorp/aws\" = \"/tmp/p\"\n  }\n  direct {}\n}\n";
        std::fs::write(home.join(".terraformrc"), rc).unwrap();
        std::fs::write(home.join("terraform.rc"), rc).unwrap();
        let h = home.to_string_lossy().into_owned();
        let mut env = vec![("HOME".to_string(), h.clone()), ("USERPROFILE".into(), h.clone()), ("APPDATA".into(), h.clone())];
        // Node does not start on Windows without SystemRoot; the app's scan env always carries it.
        env.extend(std::env::var("SystemRoot").ok().map(|v| ("SystemRoot".to_string(), v)));
        let script = crate::runs::broker::exec::tests::shim_dir().join(SCRIPT);
        let argv = vec!["init".to_string()];
        let found = scan(&node, &script, &h, &argv, env, TIMEOUT).await;
        let findings = TfFindings {
            external: found.detected,
            hits: &found.hits,
            providers: &found.providers,
            binaries: &[],
            unchecked: &found.unchecked,
        };
        match terraform_providers::escalate(PolicyDecision::Allow, &argv, &findings) {
            PolicyDecision::Ask { reason } => assert!(reason.contains("dev_overrides in "), "{reason}"),
            other => panic!("{other:?}"),
        }
        let _ = std::fs::remove_dir_all(home);
    }

    /// No node: `init` asks because its providers could not be checked.
    #[tokio::test]
    async fn an_unchecked_init_asks() {
        let db = mem_db().await;
        let az = link_azure(&db, "p1", true).await;
        let clean = tree("resource \"aws_s3_bucket\" \"b\" {}\n");
        let cfg = ExecConfig { node_bin: Some("/no/such/node-bin".into()), ..exec_config() };
        let r = terraform(&db, cfg, false, &clean, &["init"], "").await;
        assert_eq!(r.decision, "deny");
        assert!(r.reason.as_deref().unwrap_or_default().contains("could not check the providers (scan-error in .)"), "{:?}", r.reason);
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
