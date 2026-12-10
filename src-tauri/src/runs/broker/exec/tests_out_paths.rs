//! An exec that writes a file outside the run's folders is asked: the path
//! check (`out_paths`) on real temp trees, then once through the broker's
//! socket.

use std::path::{Path, PathBuf};

use super::out_args::AWS_OUTFILE_OPS;
use super::out_paths::OUTSIDE_PREFIX;
use super::{check_paths, ExecConfig, ExecFields};
use crate::runs::broker::policy::{evaluate_policy, PolicyDecision};
use crate::runs::broker::BrokerRequest;
use crate::runs::{new_broker_runs, BrokerRunCtx};

/// `<tmp>/pp-out-<id>/{root,other}`, canonical: `root` is the run's folder,
/// `other` is outside it. Removed on drop.
struct Tree {
    root: PathBuf,
    other: PathBuf,
}

impl Tree {
    fn new() -> Self {
        let base = std::fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!("pp-out-{}", uuid::Uuid::new_v4().simple()));
        let (root, other) = (base.join("root"), base.join("other"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        Tree { root, other }
    }

    fn cfg(&self) -> ExecConfig {
        cfg_with("r1", vec![self.root.clone()])
    }

    /// The policy's decision for `tool argv` in `cwd`, then the path check.
    fn decide(&self, tool: &str, cwd: &Path, argv: &[&str]) -> PolicyDecision {
        decide_with(&self.cfg(), tool, cwd, argv)
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.root.parent().unwrap());
    }
}

fn cfg_with(run: &str, roots: Vec<PathBuf>) -> ExecConfig {
    let runs = new_broker_runs();
    runs.lock().unwrap().insert(run.into(), BrokerRunCtx { roots, ..Default::default() });
    ExecConfig { runs: Some(runs), ..Default::default() }
}

fn request(tool: &str, cwd: &Path, argv: &[&str]) -> BrokerRequest {
    BrokerRequest {
        project_id: "p1".into(),
        tool: tool.into(),
        argv: argv.iter().map(|a| a.to_string()).collect(),
        run_id: Some("r1".into()),
        exec: ExecFields { op: Some("exec".into()), cwd: Some(cwd.to_string_lossy().into_owned()), ..Default::default() },
        ..Default::default()
    }
}

fn decide_with(cfg: &ExecConfig, tool: &str, cwd: &Path, argv: &[&str]) -> PolicyDecision {
    let req = request(tool, cwd, argv);
    check_paths(evaluate_policy(tool, &req.argv), &req, cfg)
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// The `Ask` reason, or a panic naming what came instead.
fn asked(d: PolicyDecision) -> String {
    match d {
        PolicyDecision::Ask { reason } => reason,
        other => panic!("expected Ask, got {other:?}"),
    }
}

fn get_object(out: &str) -> Vec<&str> {
    vec!["s3api", "get-object", "--bucket", "b", "--key", "k", out]
}

#[test]
fn an_outfile_inside_the_run_is_allowed() {
    let t = Tree::new();
    let out = s(&t.root.join("out.bin"));
    assert_eq!(t.decide("aws", &t.root, &get_object(&out)), PolicyDecision::Allow);
    // Relative, in a dir that does not exist yet.
    assert_eq!(t.decide("aws", &t.root, &get_object("new/dir/out.bin")), PolicyDecision::Allow);
    assert_eq!(t.decide("aws", &t.root, &get_object("./out.bin")), PolicyDecision::Allow);
}

#[test]
fn an_outfile_outside_the_run_asks_and_names_the_path() {
    let t = Tree::new();
    let file = t.other.join("existing");
    std::fs::write(&file, "x").unwrap();
    for out in [t.other.join("x"), file.clone(), t.other.clone()] {
        let reason = asked(t.decide("aws", &t.root, &get_object(&s(&out))));
        assert_eq!(reason, format!("{OUTSIDE_PREFIX}{} — needs confirmation", s(&out)));
    }
    // `..` out of the cwd, also through a dir that does not exist.
    let reason = asked(t.decide("aws", &t.root, &get_object("../other/x")));
    assert!(reason.contains(&s(&t.other.join("x"))), "{reason}");
    // Unix cannot tell where `..` after the missing `new` leads, so it shows the raw argument;
    // Windows folds `..` by name before any lookup, so it resolves and names the real path.
    let reason = asked(t.decide("aws", &t.root, &get_object("new/../../other/x")));
    let shown = if cfg!(windows) { s(&t.other.join("x")) } else { "new/../../other/x".to_string() };
    assert!(reason.contains(&shown), "{reason}");
}

#[test]
fn a_cwd_outside_the_run_asks_for_any_relative_path() {
    let t = Tree::new();
    asked(t.decide("aws", &t.other, &get_object("out.bin")));
    // Walking back in from outside still asks.
    asked(t.decide("aws", &t.other, &get_object("../root/out.bin")));
    // An absolute path inside does not depend on the cwd (terraform: `-out` is
    // the only candidate; aws would also count `b`, `k` as relative paths).
    let inside = format!("-out={}", s(&t.root.join("p.plan")));
    assert_eq!(t.decide("terraform", &t.other, &["plan", &inside]), PolicyDecision::Allow);
    let reason = asked(t.decide("aws", &t.other, &get_object(&s(&t.root.join("out.bin")))));
    assert_eq!(reason, format!("{OUTSIDE_PREFIX}b, k — needs confirmation"));
}

#[test]
fn a_dash_named_outfile_cannot_walk_out_unasked() {
    let t = Tree::new();
    std::fs::create_dir_all(t.root.join("-x")).unwrap();
    for tail in [&["--", "-x/../../.zshrc"][..], &["-x y/../../../out"], &["--", "-x/../in"]] {
        let argv: Vec<&str> = ["s3api", "get-object", "--bucket", "b", "--key", "k"].iter().chain(tail).copied().collect();
        let d = t.decide("aws", &t.root, &argv);
        if tail.contains(&"-x/../in") {
            assert_eq!(d, PolicyDecision::Allow, "{tail:?}");
        } else {
            assert!(!matches!(d, PolicyDecision::Allow), "{tail:?}: {d:?}");
        }
    }
    // A dir named like a flag with a value: the whole token is the outfile.
    std::fs::create_dir_all(t.root.join("--zz=a b")).unwrap();
    for out in ["--zz=a b/../../.zshrc", "--zz=a b/../../../out"] {
        let d = t.decide("aws", &t.root, &get_object(out));
        assert!(!matches!(d, PolicyDecision::Allow), "{out}: {d:?}");
    }
    assert_eq!(t.decide("aws", &t.root, &get_object("--zz=a b/out")), PolicyDecision::Allow);
    asked(t.decide("terraform", &t.root, &["providers", "mirror", "--", "-x/../../m"]));
    assert_eq!(t.decide("terraform", &t.root, &["providers", "mirror", "--", "-x/m"]), PolicyDecision::Allow);
}

#[test]
fn an_unknown_run_or_no_runs_asks() {
    let t = Tree::new();
    let out = s(&t.root.join("out.bin"));
    let argv = get_object(&out);
    asked(decide_with(&cfg_with("other-run", vec![t.root.clone()]), "aws", &t.root, &argv));
    asked(decide_with(&ExecConfig::default(), "aws", &t.root, &argv));
    // A root that does not exist covers nothing.
    asked(decide_with(&cfg_with("r1", vec![t.root.join("missing")]), "aws", &t.root, &argv));
}

#[test]
fn every_aws_outfile_operation_is_checked() {
    let t = Tree::new();
    let out = s(&t.other.join("o"));
    for (svc, op) in AWS_OUTFILE_OPS {
        let d = t.decide("aws", &t.root, &[svc, op, &out]);
        assert!(matches!(d, PolicyDecision::Ask { .. }), "{svc} {op}: {d:?}");
    }
    // The format and region flags are not paths.
    let a = ["--output", "json", "s3api", "get-object", "--region", "/x", "--bucket", "b", "--key", "k", "o"];
    assert_eq!(t.decide("aws", &t.root, &a), PolicyDecision::Allow);
    // Not an outfile operation: nothing to check.
    assert_eq!(t.decide("aws", &t.root, &["ec2", "describe-instances", &out]), PolicyDecision::Allow);
}

#[test]
fn an_s3_copy_keeps_asking_and_gains_the_path() {
    let t = Tree::new();
    let out = s(&t.other.join("x"));
    let reason = asked(t.decide("aws", &t.root, &["s3", "cp", "s3://b/k", &out]));
    assert_eq!(reason, format!("{OUTSIDE_PREFIX}{out}; aws s3 write operation — needs confirmation"));
    let reason = asked(t.decide("aws", &t.root, &["s3", "cp", "s3://b/k", "local"]));
    assert_eq!(reason, "aws s3 write operation — needs confirmation");
}

#[test]
fn terraform_output_paths_and_working_dirs() {
    let t = Tree::new();
    std::fs::create_dir_all(t.root.join("sub")).unwrap();
    let outside = s(&t.other.join("p"));
    for flag in ["-out=", "--out=", "-generate-config-out=", "-state-out="] {
        asked(t.decide("terraform", &t.root, &["plan", &format!("{flag}{outside}")]));
        assert_eq!(t.decide("terraform", &t.root, &["plan", &format!("{flag}p")]), PolicyDecision::Allow);
    }
    asked(t.decide("terraform", &t.root, &["plan", "-out", &outside]));
    // `-chdir` moves where a relative path lands.
    let reason = asked(t.decide("terraform", &t.root, &["-chdir=sub", "plan", "-out=../../other/p"]));
    assert!(reason.contains(&outside), "{reason}");
    assert_eq!(t.decide("terraform", &t.root, &["-chdir=sub", "plan", "-out=../p"]), PolicyDecision::Allow);
    asked(t.decide("terraform", &t.root, &["providers", "mirror", &s(&t.other)]));
    assert_eq!(t.decide("terraform", &t.root, &["providers", "mirror", "mirror-dir"]), PolicyDecision::Allow);
    // Commands that write the working dir: it must be the run's.
    for argv in [&["providers", "lock"][..], &["init"], &["get"], &["workspace", "select", "dev"], &["fmt"]] {
        assert_eq!(t.decide("terraform", &t.root, argv), PolicyDecision::Allow, "{argv:?}");
        asked(t.decide("terraform", &t.other, argv));
    }
    let chdir_out = format!("-chdir={}", s(&t.other));
    asked(t.decide("terraform", &t.root, &[&chdir_out, "init"]));
    asked(t.decide("terraform", &t.root, &["fmt", &s(&t.other)]));
    assert_eq!(t.decide("terraform", &t.other, &["fmt", "-"]), PolicyDecision::Allow);
    let reason = asked(t.decide("terraform", &t.root, &["-chdir=sub", "-chdir=.", "plan"]));
    assert!(reason.contains("-chdir given twice"), "{reason}");
}

#[test]
fn no_allowed_gh_or_glab_command_writes_outside() {
    let t = Tree::new();
    let p = s(&t.other.join("P"));
    let forms: Vec<Vec<String>> = vec![
        vec!["-o".into(), p.clone()],
        vec![format!("-o{p}")],
        vec![format!("-o={p}")],
        vec!["--output".into(), p.clone()],
        vec![format!("--output={p}")],
        vec!["-O".into(), p.clone()],
        vec!["-D".into(), p.clone()],
        vec!["--dir".into(), p.clone()],
    ];
    let groups = ["pr", "mr", "issue", "repo", "project", "run", "ci", "release", "api"];
    let actions = ["list", "view", "diff", "status", "checks", "download", "repos/o/r"];
    for tool in ["gh", "glab"] {
        for group in groups {
            for action in actions {
                for form in &forms {
                    let mut argv = vec![group, action];
                    argv.extend(form.iter().map(String::as_str));
                    let d = t.decide(tool, &t.root, &argv);
                    assert!(d != PolicyDecision::Allow, "{tool} {argv:?}");
                }
            }
        }
    }
    // A format value resolves inside the cwd.
    assert_eq!(t.decide("glab", &t.root, &["mr", "list", "--output", "json"]), PolicyDecision::Allow);
    let policy = evaluate_policy("gh", &["release".to_string(), "download".into()]);
    assert_eq!(t.decide("gh", &t.root, &["release", "download", "-D", "dl"]), policy);
}

#[test]
fn a_deny_stays_and_an_ask_keeps_its_text() {
    let t = Tree::new();
    let p = s(&t.other.join("t"));
    assert!(matches!(t.decide("gh", &t.root, &["auth", "token", "-o", &p]), PolicyDecision::Deny { .. }));
    let reason = asked(t.decide("gh", &t.root, &["release", "download", "-D", &p]));
    assert!(reason.starts_with(&format!("{OUTSIDE_PREFIX}{p}; ")), "{reason}");
    assert!(reason.ends_with(" — needs confirmation") && !reason.ends_with(" — needs confirmation — needs confirmation"));
}

#[test]
fn the_reason_names_three_paths_and_escapes_control_characters() {
    let t = Tree::new();
    let paths: Vec<String> = (0..5).map(|i| s(&t.other.join(format!("f{i}")))).collect();
    let mut argv = vec!["s3", "cp"];
    argv.extend(paths.iter().map(String::as_str));
    let reason = asked(t.decide("aws", &t.root, &argv));
    assert!(reason.contains(&format!("{}, {}, {}, (+2 more); ", paths[0], paths[1], paths[2])), "{reason}");
    let odd = s(&t.other.join("a\nb"));
    let reason = asked(t.decide("aws", &t.root, &get_object(&odd)));
    assert!(!reason.contains('\n') && reason.contains("a\\nb"), "{reason}");
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    #[test]
    fn a_symlink_in_the_run_pointing_out_asks() {
        let t = Tree::new();
        symlink(&t.other, t.root.join("link")).unwrap();
        let reason = asked(t.decide("aws", &t.root, &get_object("link/x")));
        assert!(reason.contains(&s(&t.other.join("x"))), "{reason}");
        // A link that stays inside is fine.
        std::fs::create_dir_all(t.root.join("in")).unwrap();
        symlink(t.root.join("in"), t.root.join("inlink")).unwrap();
        assert_eq!(t.decide("aws", &t.root, &get_object("inlink/x")), PolicyDecision::Allow);
    }

    #[test]
    fn a_dangling_link_or_a_hard_link_asks() {
        let t = Tree::new();
        symlink(t.other.join("missing"), t.root.join("dangle")).unwrap();
        asked(t.decide("aws", &t.root, &get_object("dangle")));
        let target = t.other.join("target");
        std::fs::write(&target, "x").unwrap();
        std::fs::hard_link(&target, t.root.join("hl")).unwrap();
        asked(t.decide("aws", &t.root, &get_object("hl")));
        std::fs::write(t.root.join("plain"), "x").unwrap();
        assert_eq!(t.decide("aws", &t.root, &get_object("plain")), PolicyDecision::Allow);
    }

    #[test]
    fn an_unreadable_parent_asks() {
        let t = Tree::new();
        let locked = t.root.join("locked");
        std::fs::create_dir_all(locked.join("d")).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        let d = t.decide("aws", &t.root, &get_object("locked/d/x"));
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        asked(d);
    }

    /// Through the broker's socket: the path part reaches the deny reason.
    #[tokio::test]
    async fn the_broker_asks_before_terraform_writes_outside() {
        use crate::runs::broker::approver::{Approver, FixedApprover};
        use crate::runs::broker::exec::tests::{exchange, exec_config};
        use crate::runs::broker::tests::{connect, link_azure, mem_db, test_socket_label, StaticResolver};
        use crate::runs::broker::{start_broker, BrokerConfig};
        use std::sync::Arc;

        let t = Tree::new();
        let db = mem_db().await;
        let az = link_azure(&db, "p1", true).await;
        let approver: Arc<dyn Approver> = Arc::new(FixedApprover(false));
        let resolver = Arc::new(StaticResolver(approver));
        let exec = ExecConfig { runs: t.cfg().runs, ..exec_config() };
        let handle = start_broker(db, BrokerConfig { socket_label: test_socket_label(), resolver, app: None, exec })
            .await
            .unwrap();
        let line = |dir: &Path| {
            let argv = serde_json::to_string(&["fmt".to_string(), s(dir)]).unwrap();
            let cwd = serde_json::Value::from(s(&t.root));
            format!(r#"{{"project_id":"p1","run_id":"r1","tool":"terraform","argv":{argv},"op":"exec","cwd":{cwd}}}"#)
        };
        let r = exchange(connect(&handle.path).await, &line(&t.other)).await;
        assert_eq!(r.decision, "deny");
        assert!(r.reason.as_deref().unwrap_or_default().starts_with(&format!("{OUTSIDE_PREFIX}{}", s(&t.other))), "{:?}", r.reason);
        let r = exchange(connect(&handle.path).await, &line(&t.root)).await;
        assert_eq!(r.decision, "allow", "{:?}", r.reason);
        let _ = std::fs::remove_dir_all(az);
    }
}
