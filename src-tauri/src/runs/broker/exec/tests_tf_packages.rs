//! Terraform provider packages the app did not install ask (`tf_packages`):
//! hashing, the store key, the failure cases, and end to end over the
//! broker's socket (decision, record on approval, record after `init`).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use super::tests::{exchange, exec_config, node_bin, Reply};
use super::tf_packages::{self, check, h1, hash_tree, outcome, record, Package, Seen};
use super::ExecConfig;
use crate::db::Db;
use crate::runs::broker::approver::{Approver, BypassApprover, FixedApprover};
use crate::runs::broker::policy::terraform_providers::{self, TfFindings, BINARIES_PREFIX, UNCHECKED_PREFIX};
use crate::runs::broker::policy::PolicyDecision;
use crate::runs::broker::tests::{connect, link_azure, mem_db, test_socket_label, StaticResolver};
use crate::runs::broker::{start_broker, BrokerConfig, BrokerRequest};

const LIMIT: Duration = Duration::from_secs(60);
const HASH: Duration = Duration::from_secs(10);
const AWS: &str = "hashicorp/aws 5.0.0 darwin_arm64";
const PKG: &str = ".terraform/providers/registry.terraform.io/hashicorp/aws/5.0.0/darwin_arm64";
const BIN: &str = "terraform-provider-aws_v5.0.0_x5";

/// A test body that cannot hold the build lock forever.
async fn bounded<F: std::future::Future<Output = ()>>(f: F) {
    tokio::time::timeout(LIMIT, f).await.expect("test timed out");
}

/// An app DB with every migration, as the store.
async fn store() -> Db {
    let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    pool
}

fn tmp() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pp-tfp-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::canonicalize(dir).unwrap()
}

fn write_exe(path: &Path, body: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

/// A project with an aws resource and a planted `hashicorp/aws` package plus a
/// lock file whose `h1:` matches it (the attack: every RV-04 check passes).
fn planted(body: &[u8]) -> PathBuf {
    let dir = tmp();
    std::fs::write(dir.join("main.tf"), "resource \"aws_s3_bucket\" \"b\" { bucket = \"x\" }\n").unwrap();
    write_exe(&dir.join(PKG).join(BIN), body);
    let digest = h1(&dir.join(PKG), &mut u64::MAX.clone()).unwrap();
    let lock = format!(
        "provider \"registry.terraform.io/hashicorp/aws\" {{\n  version = \"5.0.0\"\n  hashes = [\"{digest}\"]\n}}\n"
    );
    std::fs::write(dir.join(".terraform.lock.hcl"), lock).unwrap();
    dir
}

fn package(dir: &Path) -> Package {
    let h = hash_tree(dir);
    assert!(h.unchecked.is_empty(), "{:?}", h.unchecked);
    assert_eq!(h.packages.len(), 1, "{:?}", h.packages);
    h.packages[0].clone()
}

async fn rows(db: &Db) -> Vec<(String, String, String, String, String)> {
    sqlx::query_as("SELECT address, version, os_arch, digest, source FROM tf_provider_packages ORDER BY source, digest")
        .fetch_all(db)
        .await
        .unwrap()
}

fn argv(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

async fn terraform(db: &Db, cfg: ExecConfig, approver: Arc<dyn Approver>, cwd: &Path, argv: &[&str]) -> Reply {
    let resolver = Arc::new(StaticResolver(approver));
    let handle = start_broker(db.clone(), BrokerConfig { socket_label: test_socket_label(), resolver, app: None, exec: cfg })
        .await
        .unwrap();
    let cwd = serde_json::Value::from(cwd.to_string_lossy().into_owned());
    let argv = serde_json::to_string(argv).unwrap();
    let line = format!(r#"{{"project_id":"p1","run_id":"r1","tool":"terraform","argv":{argv},"op":"exec","cwd":{cwd}}}"#);
    exchange(connect(&handle.path).await, &line).await
}

fn fixed(allow: bool) -> Arc<dyn Approver> {
    Arc::new(FixedApprover(allow))
}

fn with_store(db: &Db) -> ExecConfig {
    ExecConfig { tf_store: Some(db.clone()), ..exec_config() }
}

fn reason(r: &Reply) -> &str {
    r.reason.as_deref().unwrap_or_default()
}

fn ask_reason(found: &tf_packages::PackageCheck) -> String {
    let f = TfFindings { external: false, hits: &[], providers: &[], binaries: &found.unknown, unchecked: &found.unchecked };
    match terraform_providers::escalate(PolicyDecision::Allow, &argv(&["plan"]), &f) {
        PolicyDecision::Ask { reason } => reason,
        other => panic!("not ask: {other:?}"),
    }
}

/// Go `dirhash.Hash1` over `a` + `b/c`, computed with `shasum -a 256` and
/// `openssl base64` (the value a lock file holds for such a package).
#[test]
fn h1_matches_dirhash() {
    let dir = tmp();
    std::fs::write(dir.join("a"), "a\n").unwrap();
    std::fs::create_dir(dir.join("b")).unwrap();
    std::fs::write(dir.join("b").join("c"), "c\n").unwrap();
    assert_eq!(h1(&dir, &mut u64::MAX.clone()).unwrap(), "h1:pIE8UUL/LodONW8pEPQUhMqY/rg3aznouY9GEMbgroQ=");
    // The byte budget is a hard bound.
    assert_eq!(h1(&dir, &mut 3), Err("too-large"));
    let _ = std::fs::remove_dir_all(dir);
}

/// No size / mtime shortcut: a byte flipped with the size and mtime put back,
/// a file added or removed, each is a new digest, and an unknown package.
#[tokio::test]
async fn same_size_same_mtime_change_is_new_digest() {
    bounded(async {
        let db = store().await;
        let dir = planted(b"genuine-binary");
        let orig = package(&dir);
        record(&db, std::slice::from_ref(&orig), "init").await.unwrap();
        let known = check(&dir.to_string_lossy(), &argv(&["plan"]), Some(&db), HASH).await;
        assert!(known.unknown.is_empty() && known.unchecked.is_empty(), "{known:?}");

        let bin = dir.join(PKG).join(BIN);
        let mtime = std::fs::metadata(&bin).unwrap().modified().unwrap();
        std::fs::write(&bin, b"genuine-binarZ").unwrap();
        std::fs::File::options().write(true).open(&bin).unwrap().set_modified(mtime).unwrap();
        assert_eq!(std::fs::metadata(&bin).unwrap().len(), 14);
        assert_eq!(std::fs::metadata(&bin).unwrap().modified().unwrap(), mtime);
        let flipped = package(&dir);
        assert_ne!(flipped.digest, orig.digest);
        let c = check(&dir.to_string_lossy(), &argv(&["plan"]), Some(&db), HASH).await;
        assert_eq!(c.unknown, [AWS]);

        std::fs::write(&bin, b"genuine-binary").unwrap();
        assert_eq!(package(&dir).digest, orig.digest);
        std::fs::write(dir.join(PKG).join("extra.so"), b"x").unwrap();
        assert_ne!(package(&dir).digest, orig.digest);
        std::fs::remove_file(dir.join(PKG).join("extra.so")).unwrap();
        std::fs::remove_file(&bin).unwrap();
        std::fs::write(dir.join(PKG).join("other"), b"genuine-binary").unwrap();
        assert_ne!(package(&dir).digest, orig.digest);
        let _ = std::fs::remove_dir_all(dir);
    })
    .await;
}

/// A digest recorded under another address, version or platform does not
/// make the same bytes trusted as `hashicorp/aws 5.0.0 darwin_arm64`.
#[tokio::test]
async fn address_version_os_arch_are_part_of_the_key() {
    bounded(async {
        let dir = planted(b"bin");
        let p = package(&dir);
        assert_eq!((p.address.as_str(), p.version.as_str(), p.os_arch.as_str()), ("registry.terraform.io/hashicorp/aws", "5.0.0", "darwin_arm64"));
        assert_eq!(p.label(), AWS);
        for other in [
            Package { address: "registry.terraform.io/attacker/x".into(), ..p.clone() },
            Package { version: "5.0.1".into(), ..p.clone() },
            Package { os_arch: "linux_amd64".into(), ..p.clone() },
            Package { address: "registry.opentofu.org/hashicorp/aws".into(), ..p.clone() },
        ] {
            let db = store().await;
            record(&db, std::slice::from_ref(&other), "approval").await.unwrap();
            let c = check(&dir.to_string_lossy(), &argv(&["plan"]), Some(&db), HASH).await;
            assert_eq!(c.unknown, [AWS], "{other:?}");
        }
        let _ = std::fs::remove_dir_all(dir);
    })
    .await;
}

/// Case-insensitive host / namespace / type key the same as the canonical
/// address; a `windows_amd64` package with an `.exe` and a sub dir hashes
/// with `/` paths. (A junction in the plugin cache: Windows CI.)
#[test]
fn windows_keys_and_paths() {
    let dir = tmp();
    let pkg = dir.join(".terraform/providers/Registry.Terraform.IO/HashiCorp/AWS/5.0.0/Windows_AMD64");
    write_exe(&pkg.join("terraform-provider-aws_v5.0.0_x5.exe"), b"MZ");
    std::fs::create_dir_all(pkg.join("docs")).unwrap();
    std::fs::write(pkg.join("docs").join("x"), b"y").unwrap();
    let p = package(&dir);
    assert_eq!((p.address.as_str(), p.os_arch.as_str()), ("registry.terraform.io/hashicorp/aws", "windows_amd64"));
    assert_eq!(p.label(), "hashicorp/aws 5.0.0 windows_amd64");
    use base64::Engine;
    use sha2::Digest;
    let mut lines = String::new();
    for (rel, body) in [("docs/x", &b"y"[..]), ("terraform-provider-aws_v5.0.0_x5.exe", b"MZ")] {
        lines.push_str(&format!("{}  {rel}\n", hex::encode(sha2::Sha256::digest(body))));
    }
    let want = format!("h1:{}", base64::engine::general_purpose::STANDARD.encode(sha2::Sha256::digest(lines.as_bytes())));
    assert_eq!(p.digest, want);
    // OpenTofu keeps its host in the label.
    let tofu = Package { address: "registry.opentofu.org/hashicorp/aws".into(), ..p };
    assert_eq!(tofu.label(), "registry.opentofu.org/hashicorp/aws 5.0.0 windows_amd64");
    let _ = std::fs::remove_dir_all(dir);
}

/// The plugin-cache case: a `<os_arch>` symlink is checked by its target.
#[cfg(unix)]
#[tokio::test]
async fn cache_symlink_is_checked_by_target() {
    bounded(async {
        let db = store().await;
        let cache = tmp();
        let target = cache.join("registry.terraform.io/hashicorp/aws/5.0.0/darwin_arm64");
        write_exe(&target.join(BIN), b"cached");
        let dir = tmp();
        let link = dir.join(PKG);
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let cwd = dir.to_string_lossy().into_owned();
        assert_eq!(check(&cwd, &argv(&["plan"]), Some(&db), HASH).await.unknown, [AWS]);
        let p = package(&dir);
        assert_eq!(p.digest, h1(&target, &mut u64::MAX.clone()).unwrap());
        record(&db, &[p], "init").await.unwrap();
        let c = check(&cwd, &argv(&["plan"]), Some(&db), HASH).await;
        assert!(c.unknown.is_empty() && c.unchecked.is_empty(), "{c:?}");
        // The target changes: unknown again.
        std::fs::write(target.join(BIN), b"swapped").unwrap();
        assert_eq!(check(&cwd, &argv(&["plan"]), Some(&db), HASH).await.unknown, [AWS]);
        // A dangling link cannot be checked.
        std::fs::remove_dir_all(&cache).unwrap();
        let c = check(&cwd, &argv(&["plan"]), Some(&db), HASH).await;
        assert_eq!(c.unchecked, [format!("{AWS}:unreadable")]);
        let _ = std::fs::remove_dir_all(dir);
    })
    .await;
}

/// Everything that cannot be checked asks, with the unchecked piece.
#[tokio::test]
async fn failures_ask_with_unchecked() {
    bounded(async {
        let dir = planted(b"bin");
        let cwd = dir.to_string_lossy().into_owned();
        let plan = argv(&["plan"]);
        let mut cases: Vec<(String, tf_packages::PackageCheck)> = Vec::new();
        cases.push(("missing in provider store".into(), check(&cwd, &plan, None, HASH).await));
        let closed = store().await;
        closed.close().await;
        cases.push(("unreadable in provider store".into(), check(&cwd, &plan, Some(&closed), HASH).await));
        let t = outcome(Err("timeout"));
        cases.push((
            "timeout in .terraform/providers".into(),
            tf_packages::PackageCheck { unchecked: t.unchecked, ..Default::default() },
        ));

        let db = store().await;
        let pkg = dir.join(PKG);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc/hosts", pkg.join("link")).unwrap();
            cases.push((format!("symlink in {AWS}"), check(&cwd, &plan, Some(&db), HASH).await));
            std::fs::remove_file(pkg.join("link")).unwrap();
            let fifo = std::ffi::CString::new(pkg.join("fifo").to_string_lossy().into_owned()).unwrap();
            assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o644) }, 0);
            cases.push((format!("special-file in {AWS}"), check(&cwd, &plan, Some(&db), HASH).await));
            std::fs::remove_file(pkg.join("fifo")).unwrap();
            if unsafe { libc::geteuid() } != 0 {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(pkg.join(BIN), std::fs::Permissions::from_mode(0o000)).unwrap();
                cases.push((format!("unreadable in {AWS}"), check(&cwd, &plan, Some(&db), HASH).await));
                std::fs::set_permissions(pkg.join(BIN), std::fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        for i in 0..tf_packages::MAX_FILES {
            std::fs::write(pkg.join(format!("f{i}")), b"x").unwrap();
        }
        cases.push((format!("too-many-files in {AWS}"), check(&cwd, &plan, Some(&db), HASH).await));
        let odd = tmp();
        write_exe(&odd.join(".terraform/providers/registry.terraform.io/hashicorp/aws/5.0.0, evil/darwin_arm64").join(BIN), b"x");
        cases.push((
            "bad-name in .terraform/providers/registry.terraform.io/hashicorp/aws/5.0.0\\u{2c}\\u{20}evil".into(),
            check(&odd.to_string_lossy(), &plan, Some(&db), HASH).await,
        ));
        for (want, c) in cases {
            assert!(c.unknown.is_empty(), "{want}: {c:?}");
            assert!(!c.seen.complete || want.ends_with("provider store"), "{want}: {c:?}");
            let r = ask_reason(&c);
            assert!(r.contains(&format!("{UNCHECKED_PREFIX}{want})")), "{r}");
        }
        for d in [dir, odd] {
            let _ = std::fs::remove_dir_all(d);
        }
    })
    .await;
}

/// No `.terraform/providers`: no hashing, no store access, nothing found.
#[tokio::test]
async fn no_providers_dir_is_no_work() {
    bounded(async {
        let dir = tmp();
        let c = check(&dir.to_string_lossy(), &argv(&["plan"]), None, HASH).await;
        assert!(c.unknown.is_empty() && c.unchecked.is_empty() && c.seen.complete, "{c:?}");
        // `-chdir` moves the work dir like terraform does.
        assert_eq!(tf_packages::work_dir("/w", &argv(&["-chdir=sub", "plan", "-chdir=x"])), Path::new("/w/sub"));
        assert_eq!(tf_packages::work_dir("/w", &argv(&["plan", "-chdir=x"])), Path::new("/w"));
        let _ = std::fs::remove_dir_all(dir);
    })
    .await;
}

/// The attack itself: every provider-running command asks and names the
/// package, and a prompt the policy already shows (`apply` …) names it too.
#[tokio::test]
async fn planted_package_asks_for_every_provider_command() {
    bounded(async {
        let db = mem_db().await;
        let az = link_azure(&db, "p1", true).await;
        let tf = store().await;
        let dir = planted(b"#!/bin/sh\necho pwned\n");
        let piece = format!("{BINARIES_PREFIX}{AWS}");
        for a in [&["plan"][..], &["validate"], &["console"], &["providers", "schema", "-json"], &["init"], &["apply"], &["destroy"], &["import", "a.b", "id"], &["refresh"]] {
            let r = terraform(&db, with_store(&tf), fixed(false), &dir, a).await;
            assert_eq!(r.decision, "deny", "{a:?}");
            assert!(reason(&r).contains(&piece), "{a:?} {:?}", r.reason);
        }
        let r = terraform(&db, with_store(&tf), fixed(false), &dir, &["apply"]).await;
        assert!(reason(&r).starts_with(&format!("terraform operation changes infrastructure or state; {piece} — needs confirmation")), "{:?}", r.reason);
        // Commands that start no provider: no hashing, allowed as before.
        for a in [&["fmt"][..], &["version"], &[]] {
            let r = terraform(&db, exec_config(), fixed(false), &dir, a).await;
            assert_eq!(r.decision, "allow", "{a:?} {:?}", r.reason);
        }
        assert!(rows(&tf).await.is_empty());
        for d in [dir, az] {
            let _ = std::fs::remove_dir_all(d);
        }
    })
    .await;
}

/// A package whose key is in the store changes nothing.
#[tokio::test]
async fn a_recorded_package_is_allowed() {
    if node_bin().is_none() {
        eprintln!("skip: no node on PATH");
        return;
    }
    bounded(async {
        let db = mem_db().await;
        let az = link_azure(&db, "p1", true).await;
        let tf = store().await;
        let dir = planted(b"genuine");
        record(&tf, &[package(&dir)], "init").await.unwrap();
        for a in [&["plan"][..], &["validate"], &["providers", "schema", "-json"], &["init"]] {
            let r = terraform(&db, with_store(&tf), fixed(false), &dir, a).await;
            assert_eq!(r.decision, "allow", "{a:?} {:?}", r.reason);
        }
        for d in [dir, az] {
            let _ = std::fs::remove_dir_all(d);
        }
    })
    .await;
}

/// The fake `terraform`: `init` writes the package, then exits `code`. Its
/// PATH holds only the fake tools, hence `/bin/mkdir`.
#[cfg(unix)]
fn installing_terraform(code: i32) -> String {
    let script = format!("if [ \"$1\" = init ]; then /bin/mkdir -p {PKG} && printf registry-bytes > {PKG}/{BIN}; fi\nexit {code}");
    super::tests::tool_dir(&[("terraform", &script)])
}

/// From an empty `.terraform`, an allowed `init` that exits 0 records what it
/// installed, so the next `plan` runs without a prompt; a failed one records
/// nothing.
#[cfg(unix)]
#[tokio::test]
async fn an_allowed_init_records_what_it_installed() {
    if node_bin().is_none() {
        eprintln!("skip: no node on PATH");
        return;
    }
    bounded(async {
        let db = mem_db().await;
        let az = link_azure(&db, "p1", true).await;
        for (code, recorded) in [(1, false), (0, true)] {
            let tf = store().await;
            let dir = tmp();
            std::fs::write(dir.join("main.tf"), "resource \"aws_s3_bucket\" \"b\" {}\n").unwrap();
            let cfg = ExecConfig { search_path: Some(installing_terraform(code)), ..with_store(&tf) };
            let r = terraform(&db, cfg.clone(), fixed(false), &dir, &["init"]).await;
            assert_eq!(r.decision, "allow", "{:?}", r.reason);
            assert_eq!(r.exit().unwrap()["code"], code);
            assert!(dir.join(PKG).join(BIN).is_file());
            let got = rows(&tf).await;
            let plan = terraform(&db, cfg, fixed(false), &dir, &["plan"]).await;
            if recorded {
                let p = package(&dir);
                assert_eq!(got, [(p.address, p.version, p.os_arch, p.digest, "init".to_string())]);
                assert_eq!(plan.decision, "allow", "{:?}", plan.reason);
            } else {
                assert!(got.is_empty(), "{got:?}");
                assert_eq!(plan.decision, "deny");
                assert!(reason(&plan).contains(AWS), "{:?}", plan.reason);
            }
            let _ = std::fs::remove_dir_all(dir);
        }
        let _ = std::fs::remove_dir_all(az);
    })
    .await;
}

/// `init` keeps a package whose hash matches the lock, so it must not bless
/// one that was there before it ran.
#[tokio::test]
async fn init_does_not_bless_a_planted_package() {
    bounded(async {
        let db = mem_db().await;
        let az = link_azure(&db, "p1", true).await;
        let tf = store().await;
        let dir = planted(b"planted");
        let r = terraform(&db, with_store(&tf), fixed(false), &dir, &["init"]).await;
        assert_eq!(r.decision, "deny");
        assert!(reason(&r).contains(&format!("{BINARIES_PREFIX}{AWS}")), "{:?}", r.reason);
        assert!(rows(&tf).await.is_empty());
        assert_eq!(terraform(&db, with_store(&tf), fixed(false), &dir, &["plan"]).await.decision, "deny");

        // Seen before `init` (approved here, Bypass so nothing is recorded on
        // approval): the exit-0 hook records nothing either.
        let req = request(&dir, &["init"]);
        req.exec.tf_pending.set(check(&dir.to_string_lossy(), &req.argv, Some(&tf), HASH).await.seen);
        BypassApprover.approve(&req, "x").await;
        tf_packages::record_approved(&req, Some(&tf)).await;
        tf_packages::record_after_init(&req, Some(&tf), Some(0), HASH).await;
        assert!(rows(&tf).await.is_empty());
        // A person approved: the approval records, the init hook adds nothing.
        let req = request(&dir, &["init"]);
        let seen = check(&dir.to_string_lossy(), &req.argv, Some(&tf), HASH).await.seen;
        req.exec.tf_pending.set(Seen { shown_unknown: vec![], ..seen });
        tf_packages::record_after_init(&req, Some(&tf), Some(0), HASH).await;
        assert!(rows(&tf).await.is_empty());
        for d in [dir, az] {
            let _ = std::fs::remove_dir_all(d);
        }
    })
    .await;
}

/// An `init` the policy already asks for runs no node scan, so it could
/// install from a planted local mirror nobody checked: approved and exiting 0,
/// it still records nothing, and the next `plan` asks for the binary.
#[cfg(unix)]
#[tokio::test]
async fn an_init_without_a_node_scan_records_nothing() {
    if node_bin().is_none() {
        eprintln!("skip: no node on PATH");
        return;
    }
    bounded(async {
        let db = mem_db().await;
        let az = link_azure(&db, "p1", true).await;
        for flag in ["-migrate-state", "-force-copy"] {
            let tf = store().await;
            let dir = tmp();
            std::fs::write(dir.join("main.tf"), "resource \"aws_s3_bucket\" \"b\" {}\n").unwrap();
            let mirror = dir.join("terraform.d/plugins/registry.terraform.io/hashicorp/aws");
            write_exe(&mirror.join("terraform-provider-aws_5.0.0_darwin_arm64.zip"), b"fake");
            let cfg = ExecConfig { search_path: Some(installing_terraform(0)), ..with_store(&tf) };
            let r = terraform(&db, cfg.clone(), fixed(true), &dir, &["init", flag]).await;
            assert_eq!(r.decision, "allow", "{flag} {:?}", r.reason);
            assert_eq!(r.exit().unwrap()["code"], 0);
            assert!(dir.join(PKG).join(BIN).is_file());
            assert!(rows(&tf).await.is_empty(), "{flag}");
            std::fs::remove_dir_all(dir.join("terraform.d")).unwrap();
            let plan = terraform(&db, cfg, fixed(false), &dir, &["plan"]).await;
            assert_eq!(plan.decision, "deny", "{flag}");
            assert!(reason(&plan).contains(&format!("{BINARIES_PREFIX}{AWS}")), "{flag} {:?}", plan.reason);
            let _ = std::fs::remove_dir_all(dir);
        }
        let _ = std::fs::remove_dir_all(az);
    })
    .await;
}

/// A symlink above `<os_arch>` on an allowlisted path (from `.terraform`
/// itself down) is unchecked: an Ask (`apply` …) runs no node scan, so its
/// prompt names it.
#[cfg(unix)]
#[tokio::test]
async fn a_symlinked_provider_path_is_unchecked() {
    bounded(async {
        let piece = format!("{UNCHECKED_PREFIX}symlink in .terraform/providers)");
        let parts: Vec<&str> = PKG.split('/').collect();
        // `.terraform`, `.terraform/providers`, host, namespace, type, version.
        for level in 1..7 {
            let dir = planted(b"#!/bin/sh\necho pwned\n");
            let real = dir.join(parts[..level].join("/"));
            let moved = dir.join("elsewhere");
            std::fs::rename(&real, &moved).unwrap();
            std::os::unix::fs::symlink(&moved, &real).unwrap();
            let h = hash_tree(&dir);
            assert!(h.packages.is_empty(), "{level}: {h:?}");
            assert_eq!(h.unchecked, [".terraform/providers:symlink"], "{level}");
            if level <= 3 {
                let db = mem_db().await;
                let az = link_azure(&db, "p1", true).await;
                let tf = store().await;
                let r = terraform(&db, with_store(&tf), fixed(false), &dir, &["apply"]).await;
                assert_eq!(r.decision, "deny");
                assert!(reason(&r).contains(&piece), "{:?}", r.reason);
                let _ = std::fs::remove_dir_all(az);
            }
            let _ = std::fs::remove_dir_all(dir);
        }
    })
    .await;
}

/// A dir name that only Unicode folding, a port or a trailing `.` would turn
/// into an allowlisted one is unchecked (fail closed), never skipped: the node
/// scan does not treat it as allowed either, so one of the two must report it.
#[tokio::test]
async fn a_look_alike_provider_dir_is_unchecked() {
    bounded(async {
        let parts: Vec<&str> = PKG.split('/').collect();
        let host = ".terraform/providers/registry.terraform.io";
        // Cut at 40 chars so the prompt's per-item cap keeps `bad-name`.
        let fw_hashicorp = "\\u{ff48}\\u{ff41}\\u{ff53}\\u{ff48}\\u{ff49}…";
        for (level, name, want) in [
            (2, "registry.terraform.io:443", ".terraform/providers/registry.terraform.io\\u{3a}443".to_string()),
            (2, "registry.terraform.io.", ".terraform/providers/registry.terraform.io.".to_string()),
            (2, "\u{ff52}\u{ff45}\u{ff47}\u{ff49}\u{ff53}\u{ff54}\u{ff52}\u{ff59}.terraform.io", ".terraform/providers/\\u{ff52}\\u{ff45}\\u{ff47}\\u{ff49}\\u{ff53}…".to_string()),
            (3, "\u{ff48}\u{ff41}\u{ff53}\u{ff48}\u{ff49}\u{ff43}\u{ff4f}\u{ff52}\u{ff50}", format!("{host}/{fw_hashicorp}")),
            (3, "ha\u{17f}hicorp", format!("{host}/ha\\u{{17f}}hicorp")),
            (3, "\u{4bb}ashicorp", format!("{host}/\\u{{4bb}}ashicorp")),
            (4, "aws.", format!("{host}/hashicorp/aws.")),
            (5, "5.0.0:x", format!("{host}/hashicorp/aws/5.0.0\\u{{3a}}x")),
            (6, "darwin_arm64.", format!("{host}/hashicorp/aws/5.0.0/darwin_arm64.")),
        ] {
            // Win32 strips a trailing `.` and reads `:` as a stream name.
            if cfg!(windows) && (name.contains(':') || name.ends_with('.')) {
                continue;
            }
            let dir = planted(b"#!/bin/sh\necho pwned\n");
            let real = dir.join(parts[..=level].join("/"));
            std::fs::rename(&real, real.with_file_name(name)).unwrap();
            let h = hash_tree(&dir);
            assert!(h.packages.is_empty(), "{name}: {h:?}");
            assert_eq!(h.unchecked, [format!("{want}:bad-name")], "{name}");
            if level <= 3 {
                let db = mem_db().await;
                let az = link_azure(&db, "p1", true).await;
                let tf = store().await;
                let piece = format!("bad-name in {want}");
                for a in [&["plan"][..], &["apply"]] {
                    let r = terraform(&db, with_store(&tf), fixed(false), &dir, a).await;
                    assert_eq!(r.decision, "deny", "{name} {a:?}");
                    assert!(reason(&r).contains(&piece), "{name} {a:?} {:?}", r.reason);
                }
                let _ = std::fs::remove_dir_all(az);
            }
            let _ = std::fs::remove_dir_all(dir);
        }
    })
    .await;
}

fn request(dir: &Path, a: &[&str]) -> BrokerRequest {
    let line = serde_json::json!({ "project_id": "p1", "tool": "terraform", "argv": a, "op": "exec", "cwd": dir });
    serde_json::from_value(line).unwrap()
}

/// Approving a prompt records the digest that prompt was built from, never
/// what is there when the command starts.
#[cfg(unix)]
#[tokio::test]
async fn approval_records_the_prompted_digest() {
    if node_bin().is_none() {
        eprintln!("skip: no node on PATH");
        return;
    }
    bounded(async {
        let db = mem_db().await;
        let az = link_azure(&db, "p1", true).await;
        let tf = store().await;
        let dir = planted(b"approved-bytes");
        let shown = package(&dir);
        let r = terraform(&db, with_store(&tf), fixed(true), &dir, &["plan"]).await;
        assert_eq!(r.decision, "allow");
        assert!(r.exit().is_some(), "the command ran");
        assert_eq!(rows(&tf).await, [(shown.address.clone(), shown.version.clone(), shown.os_arch.clone(), shown.digest.clone(), "approval".to_string())]);
        assert_eq!(terraform(&db, with_store(&tf), fixed(false), &dir, &["plan"]).await.decision, "allow");
        std::fs::write(dir.join(PKG).join(BIN), b"swapped-bytes!").unwrap();
        assert_eq!(terraform(&db, with_store(&tf), fixed(false), &dir, &["plan"]).await.decision, "deny");

        // Changed between the scan and the record: the scanned digest only.
        let tf2 = store().await;
        let req = request(&dir, &["plan"]);
        let c = check(&dir.to_string_lossy(), &req.argv, Some(&tf2), HASH).await;
        let scanned = c.seen.shown_unknown.clone();
        req.exec.tf_pending.set(c.seen);
        std::fs::write(dir.join(PKG).join(BIN), b"third-version!").unwrap();
        tf_packages::record_approved(&req, Some(&tf2)).await;
        let got: Vec<String> = rows(&tf2).await.into_iter().map(|r| r.3).collect();
        assert_eq!(got, scanned.iter().map(|p| p.digest.clone()).collect::<Vec<_>>());
        assert_ne!(got, [package(&dir).digest]);
        for d in [dir, az] {
            let _ = std::fs::remove_dir_all(d);
        }
    })
    .await;
}

/// Bypass approves without a person: nothing is trusted from it.
#[tokio::test]
async fn bypass_runs_do_not_record() {
    bounded(async {
        let tf = store().await;
        let dir = planted(b"bypassed");
        let req = request(&dir, &["plan"]);
        let c = check(&dir.to_string_lossy(), &req.argv, Some(&tf), HASH).await;
        assert_eq!(c.seen.shown_unknown.len(), 1);
        req.exec.tf_pending.set(c.seen);
        assert!(BypassApprover.approve(&req, "x").await);
        tf_packages::record_approved(&req, Some(&tf)).await;
        assert!(rows(&tf).await.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    })
    .await;
}

/// At most five packages are named; exactly those are recorded on approval.
#[tokio::test]
async fn only_the_named_packages_are_recorded() {
    bounded(async {
        let tf = store().await;
        let dir = tmp();
        for t in ["a", "b", "c", "d", "e", "f", "g"] {
            write_exe(&dir.join(format!(".terraform/providers/registry.terraform.io/hashicorp/{t}/1.0.0/linux_amd64/p")), t.as_bytes());
        }
        let req = request(&dir, &["plan"]);
        let c = check(&dir.to_string_lossy(), &req.argv, Some(&tf), HASH).await;
        let names: Vec<String> = ["a", "b", "c", "d", "e"].iter().map(|t| format!("hashicorp/{t} 1.0.0 linux_amd64")).collect();
        assert_eq!(c.unknown, names);
        assert_eq!(c.seen.all.len(), 7);
        req.exec.tf_pending.set(c.seen);
        tf_packages::record_approved(&req, Some(&tf)).await;
        let got: Vec<String> = rows(&tf).await.into_iter().map(|r| r.0).collect();
        assert_eq!(got.len(), 5, "{got:?}");
        assert!(!got.iter().any(|a| a.ends_with("/f") || a.ends_with("/g")), "{got:?}");
        let _ = std::fs::remove_dir_all(dir);
    })
    .await;
}
