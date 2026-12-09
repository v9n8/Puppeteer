//! Terraform provider packages the app trusts. The agent can write the project
//! dir, so it can plant a fake `hashicorp/aws` binary under
//! `.terraform/providers` with a lock file hashed over it: the address is
//! allowlisted and Terraform's own checksum check agrees. The app therefore
//! keeps its own store (`tf_provider_packages`, app DB) of packages keyed by
//! `(address, version, os_arch, h1 digest)`, and a provider-running command
//! whose work dir holds a package not in it asks.
//!
//! A package enters the store only when a person approved a prompt that named
//! it (the digest the prompt was built from, never a re-hash), or when an
//! `init` the broker ran exits 0 and created it (a package already there
//! before that `init` is never blessed by it). The lock file is never read:
//! it is agent-writable. Every failure (a bound, an odd file, the store) is
//! reported as unchecked, which asks. Whether a cache symlink is the
//! legitimate one stays the node scan's job (`terraform-provider-install.mjs`).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

use base64::Engine;
use sha2::{Digest, Sha256};

use crate::db::Db;
use crate::runs::broker::policy::terraform_providers;
use crate::runs::broker::BrokerRequest;

pub const MAX_ENTRIES: usize = 256;
pub const MAX_PACKAGES: usize = 32;
pub const MAX_FILES: usize = 64;
pub const MAX_DEPTH: usize = 8;
pub const MAX_TOTAL_BYTES: u64 = 4 << 30;
/// The prompt names this many; only those are recorded on approval.
const SHOWN: usize = 5;
const HOSTS: [&str; 2] = ["registry.terraform.io", "registry.opentofu.org"];
const LAYOUT: &str = ".terraform/providers";
const STORE: &str = "provider store";

/// One installed package. Every label part passed `name_ok`, so the label
/// cannot fake the `; ` / `, ` separators of the prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub address: String,
    pub version: String,
    pub os_arch: String,
    pub digest: String,
}

impl Package {
    /// `hashicorp/aws 5.0.0 darwin_arm64` (the host is kept for OpenTofu's).
    pub fn label(&self) -> String {
        let name = self.address.strip_prefix("registry.terraform.io/").unwrap_or(&self.address);
        format!("{name} {} {}", self.version, self.os_arch)
    }
}

/// What one walk of `.terraform/providers` found.
#[derive(Debug, Default)]
pub struct Hashed {
    pub packages: Vec<Package>,
    /// `file:kind`, like the node scan's.
    pub unchecked: Vec<String>,
}

/// The packages seen when the decision was made.
#[derive(Debug, Default, Clone)]
pub struct Seen {
    pub all: Vec<Package>,
    /// The unknown packages the prompt names.
    pub shown_unknown: Vec<Package>,
    /// Every package could be hashed.
    pub complete: bool,
}

/// Carried by the request from the decision to `serve`. Set app-side only.
#[derive(Debug, Default)]
pub struct Pending {
    seen: OnceLock<Seen>,
    unattended: AtomicBool,
}

impl Pending {
    pub fn set(&self, seen: Seen) {
        let _ = self.seen.set(seen);
    }
    pub fn seen(&self) -> Option<&Seen> {
        self.seen.get()
    }
    /// The Ask was approved without a person (Bypass): nothing is recorded.
    pub fn mark_unattended(&self) {
        self.unattended.store(true, Ordering::SeqCst);
    }
    fn is_unattended(&self) -> bool {
        self.unattended.load(Ordering::SeqCst)
    }
}

/// The package step of a decision.
#[derive(Debug, Default)]
pub struct PackageCheck {
    /// Labels of unknown packages (at most `SHOWN`, sorted).
    pub unknown: Vec<String>,
    pub unchecked: Vec<String>,
    pub seen: Seen,
}

/// terraform's working dir: `-chdir=<dir>` before the subcommand, else `cwd`
/// (as `terraformWorkDir` in `sidecar-proxy/terraform-scan.mjs`).
pub fn work_dir(cwd: &str, argv: &[String]) -> PathBuf {
    for a in argv {
        if !a.starts_with('-') {
            break;
        }
        if let Some(dir) = a.strip_prefix("--chdir=").or_else(|| a.strip_prefix("-chdir=")) {
            return Path::new(cwd).join(dir);
        }
    }
    PathBuf::from(cwd)
}

/// Strict ASCII only: no Unicode folding (fullwidth, `ſ`, Cyrillic look-alikes)
/// or `:port` / trailing `.` can turn a dir name into an allowlisted one, and
/// the node scan refuses the same names.
fn name_ok(name: &str, extra: &[char]) -> bool {
    (1..=64).contains(&name.len())
        && !name.starts_with('.')
        && !name.ends_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') || extra.contains(&c))
}

/// `<parent>/<name>:bad-name`, the name escaped so a prompt shows what is on
/// disk (no look-alike glyphs, no `, ` that would split the list) and cut so
/// the prompt's per-item cap keeps the `:bad-name`.
fn bad_name(out: &mut Hashed, parent: &str, name: &str) {
    let mut shown: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+') { c.to_string() } else { format!("\\u{{{:x}}}", c as u32) })
        .collect();
    if shown.len() > 40 {
        shown.truncate(40);
        shown.push('…');
    }
    out.unchecked.push(format!("{parent}/{shown}:bad-name"));
}

/// Sub dirs of `dir` (symlinks too: the caller decides), capped.
fn list(dir: &Path, rel: &str, out: &mut Hashed) -> Option<Vec<(String, std::fs::FileType, PathBuf)>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => {
            out.unchecked.push(format!("{rel}:unreadable"));
            return None;
        }
    };
    let mut items = Vec::new();
    for entry in entries {
        if items.len() == MAX_ENTRIES {
            out.unchecked.push(format!("{LAYOUT}:too-many-entries"));
            return None;
        }
        let Ok(entry) = entry else {
            out.unchecked.push(format!("{rel}:unreadable"));
            return None;
        };
        let Ok(kind) = entry.file_type() else {
            out.unchecked.push(format!("{rel}:unreadable"));
            return None;
        };
        let Ok(name) = entry.file_name().into_string() else {
            out.unchecked.push(format!("{rel}:bad-name"));
            continue;
        };
        items.push((name, kind, entry.path()));
    }
    items.sort_by(|a, b| a.0.cmp(&b.0));
    Some(items)
}

/// A real dir to descend into; a symlink is noted as unchecked, a file skipped.
fn plain_dir(kind: std::fs::FileType, out: &mut Hashed) -> bool {
    if kind.is_symlink() {
        out.unchecked.push(format!("{LAYOUT}:symlink"));
    }
    kind.is_dir()
}

/// Hash every allowlisted package under `<work>/.terraform/providers`
/// (`<host>/<ns>/<type>/<version>/<os_arch>`). Other addresses and files are
/// the node scan's findings, not repeated here. A symlink on an allowlisted
/// path above `<os_arch>` (from `.terraform` itself down) is unchecked: an Ask
/// (`apply` …) runs no node scan, so its prompt must name it.
pub fn hash_tree(work: &Path) -> Hashed {
    let mut out = Hashed::default();
    let base = work.join(".terraform").join("providers");
    for path in [work.join(".terraform"), base.clone()] {
        match std::fs::symlink_metadata(&path) {
            Ok(m) if m.is_dir() => {}
            Ok(m) if m.file_type().is_symlink() => {
                out.unchecked.push(format!("{LAYOUT}:symlink"));
                return out;
            }
            Ok(_) => return out,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return out,
            Err(_) => {
                out.unchecked.push(format!("{LAYOUT}:unreadable"));
                return out;
            }
        }
    }
    let mut budget = MAX_TOTAL_BYTES;
    let Some(hosts) = list(&base, LAYOUT, &mut out) else { return out };
    for (host, kind, host_dir) in hosts {
        // A file is not a provider tree (`.DS_Store`); any other odd name is
        // unchecked rather than skipped (the node scan may read it as allowed).
        if !(kind.is_dir() || kind.is_symlink()) {
            continue;
        }
        if !name_ok(&host, &[]) {
            bad_name(&mut out, LAYOUT, &host);
            continue;
        }
        if !HOSTS.iter().any(|h| h.eq_ignore_ascii_case(&host)) || !plain_dir(kind, &mut out) {
            continue;
        }
        let host_rel = format!("{LAYOUT}/{host}");
        let Some(nss) = list(&host_dir, LAYOUT, &mut out) else { return out };
        for (ns, kind, ns_dir) in nss {
            if !(kind.is_dir() || kind.is_symlink()) {
                continue;
            }
            if !name_ok(&ns, &[]) {
                bad_name(&mut out, &host_rel, &ns);
                continue;
            }
            if !ns.eq_ignore_ascii_case("hashicorp") || !plain_dir(kind, &mut out) {
                continue;
            }
            let ns_rel = format!("{host_rel}/{ns}");
            let Some(types) = list(&ns_dir, LAYOUT, &mut out) else { return out };
            for (ty, kind, ty_dir) in types {
                if !plain_dir(kind, &mut out) {
                    continue;
                }
                if !name_ok(&ty, &[]) {
                    bad_name(&mut out, &ns_rel, &ty);
                    continue;
                }
                let ty_rel = format!("{ns_rel}/{ty}");
                let address = format!("{}/hashicorp/{}", host.to_ascii_lowercase(), ty.to_ascii_lowercase());
                let Some(versions) = list(&ty_dir, LAYOUT, &mut out) else { return out };
                for (version, kind, version_dir) in versions {
                    if !plain_dir(kind, &mut out) {
                        continue;
                    }
                    if !name_ok(&version, &['+']) {
                        bad_name(&mut out, &ty_rel, &version);
                        continue;
                    }
                    let version_rel = format!("{ty_rel}/{version}");
                    let Some(platforms) = list(&version_dir, LAYOUT, &mut out) else { return out };
                    for (os_arch, kind, dir) in platforms {
                        if !(kind.is_dir() || kind.is_symlink()) {
                            continue;
                        }
                        if !name_ok(&os_arch, &['+']) {
                            bad_name(&mut out, &version_rel, &os_arch);
                            continue;
                        }
                        if out.packages.len() == MAX_PACKAGES {
                            out.unchecked.push(format!("{LAYOUT}:too-many-packages"));
                            return out;
                        }
                        let mut pkg = Package { address: address.clone(), version: version.clone(), os_arch: os_arch.to_ascii_lowercase(), digest: String::new() };
                        // The plugin-cache case: checked by what the link points at.
                        let root = if kind.is_symlink() { std::fs::canonicalize(&dir).ok().filter(|t| t.is_dir()) } else { Some(dir) };
                        let digest = match root {
                            Some(root) => h1(&root, &mut budget),
                            None => Err("unreadable"),
                        };
                        match digest {
                            Ok(d) => {
                                pkg.digest = d;
                                out.packages.push(pkg);
                            }
                            Err(kind) => {
                                out.unchecked.push(format!("{}:{kind}", pkg.label()));
                                if kind == "too-large" {
                                    return out;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

/// Terraform's `h1:` package hash (Go `dirhash.Hash1`): one
/// `"<sha256 hex>  <slash path>\n"` line per regular file, sorted by path,
/// then `h1:` + base64(sha256(lines)). Symlinks and special files inside the
/// package are refused rather than followed.
pub fn h1(dir: &Path, budget: &mut u64) -> Result<String, &'static str> {
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    for entry in walkdir::WalkDir::new(dir).follow_links(false).min_depth(1).max_depth(MAX_DEPTH) {
        let entry = entry.map_err(|_| "unreadable")?;
        let kind = entry.file_type();
        if kind.is_dir() {
            if entry.depth() == MAX_DEPTH {
                return Err("too-deep");
            }
            continue;
        }
        if kind.is_symlink() {
            return Err("symlink");
        }
        if !kind.is_file() {
            return Err("special-file");
        }
        if files.len() == MAX_FILES {
            return Err("too-many-files");
        }
        let rel = entry.path().strip_prefix(dir).map_err(|_| "unreadable")?;
        let mut parts = Vec::new();
        for c in rel.components() {
            match c.as_os_str().to_str() {
                Some(s) if !s.contains('\n') => parts.push(s),
                _ => return Err("bad-name"),
            }
        }
        files.push((parts.join("/"), entry.into_path()));
    }
    files.sort();
    let mut lines = Vec::new();
    for (rel, path) in files {
        let sum = hash_file(&path, budget)?;
        lines.extend_from_slice(format!("{}  {rel}\n", hex::encode(sum)).as_bytes());
    }
    Ok(format!("h1:{}", base64::engine::general_purpose::STANDARD.encode(Sha256::digest(&lines))))
}

fn open_file(path: &Path) -> std::io::Result<std::fs::File> {
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    // No following a link swapped in after the walk, no blocking on a FIFO.
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    opts.open(path)
}

fn hash_file(path: &Path, budget: &mut u64) -> Result<[u8; 32], &'static str> {
    let file = open_file(path).map_err(|_| "unreadable")?;
    // The handle, not the walk's lstat, decides: the entry may have been swapped.
    if !file.metadata().map_err(|_| "unreadable")?.is_file() {
        return Err("special-file");
    }
    let mut hasher = Sha256::new();
    let read = std::io::copy(&mut file.take(budget.saturating_add(1)), &mut hasher).map_err(|_| "unreadable")?;
    if read > *budget {
        return Err("too-large");
    }
    *budget -= read;
    Ok(hasher.finalize().into())
}

/// A walk that did not finish (`kind`: `timeout`, `hash-error`).
pub fn outcome(res: Result<Hashed, &'static str>) -> Hashed {
    res.unwrap_or_else(|kind| Hashed { packages: vec![], unchecked: vec![format!("{LAYOUT}:{kind}")] })
}

async fn hash_bounded(work: PathBuf, timeout: Duration) -> Hashed {
    // Every bound is finite and no open blocks, so a task left behind by the
    // timeout still ends on its own.
    let task = tokio::task::spawn_blocking(move || hash_tree(&work));
    outcome(match tokio::time::timeout(timeout, task).await {
        Ok(Ok(h)) => Ok(h),
        Ok(Err(_)) => Err("hash-error"),
        Err(_) => Err("timeout"),
    })
}

/// Whether each package is in the store.
pub async fn known(db: &Db, packages: &[Package]) -> Result<Vec<bool>, sqlx::Error> {
    let mut out = Vec::with_capacity(packages.len());
    for p in packages {
        let row = sqlx::query(
            "SELECT 1 FROM tf_provider_packages WHERE address = ? AND version = ? AND os_arch = ? AND digest = ?",
        )
        .bind(&p.address)
        .bind(&p.version)
        .bind(&p.os_arch)
        .bind(&p.digest)
        .fetch_optional(db)
        .await?;
        out.push(row.is_some());
    }
    Ok(out)
}

pub async fn record(db: &Db, packages: &[Package], source: &str) -> Result<(), sqlx::Error> {
    let now = chrono::Utc::now().to_rfc3339();
    for p in packages {
        sqlx::query(
            "INSERT OR IGNORE INTO tf_provider_packages (address, version, os_arch, digest, source, created_at) VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(&p.address)
        .bind(&p.version)
        .bind(&p.os_arch)
        .bind(&p.digest)
        .bind(source)
        .bind(&now)
        .execute(db)
        .await?;
    }
    Ok(())
}

/// Hash the work dir and look every package up. No `.terraform/providers`
/// → no store access.
pub async fn check(cwd: &str, argv: &[String], store: Option<&Db>, timeout: Duration) -> PackageCheck {
    let hashed = hash_bounded(work_dir(cwd, argv), timeout).await;
    let mut out = PackageCheck { unchecked: hashed.unchecked, ..Default::default() };
    out.seen.complete = out.unchecked.is_empty();
    if hashed.packages.is_empty() {
        return out;
    }
    let found = match store {
        None => Err("missing"),
        Some(db) => known(db, &hashed.packages).await.map_err(|_| "unreadable"),
    };
    match found {
        Ok(found) => {
            let mut unknown: Vec<&Package> =
                hashed.packages.iter().zip(found).filter(|(_, k)| !k).map(|(p, _)| p).collect();
            unknown.sort_by_key(|p| p.label());
            for p in unknown {
                let label = p.label();
                if !out.unknown.contains(&label) {
                    if out.unknown.len() == SHOWN {
                        break;
                    }
                    out.unknown.push(label);
                }
                out.seen.shown_unknown.push(p.clone());
            }
        }
        Err(kind) => out.unchecked.push(format!("{STORE}:{kind}")),
    }
    out.seen.all = hashed.packages;
    out
}

/// A person approved a prompt naming unknown packages: record exactly the
/// digests that prompt was built from. A changed package has another digest
/// and asks again.
pub async fn record_approved(req: &BrokerRequest, store: Option<&Db>) {
    let pending = &req.exec.tf_pending;
    let (Some(seen), Some(db)) = (pending.seen(), store) else { return };
    if req.tool != "terraform" || pending.is_unattended() || seen.shown_unknown.is_empty() {
        return;
    }
    if let Err(e) = record(db, &seen.shown_unknown, "approval").await {
        let labels: Vec<String> = seen.shown_unknown.iter().map(Package::label).collect();
        tracing::warn!(?labels, "terraform provider packages not recorded: {e}");
    }
}

/// After an `init` the broker ran exits 0: record the packages it created or
/// changed. Anything present before it was seen at decision time and stays
/// out; an incomplete pre-scan records nothing.
pub async fn record_after_init(req: &BrokerRequest, store: Option<&Db>, code: Option<i32>, timeout: Duration) {
    let pending = &req.exec.tf_pending;
    let (Some(seen), Some(db)) = (pending.seen(), store) else { return };
    if req.tool != "terraform" || code != Some(0) || !terraform_providers::is_init(&req.argv) {
        return;
    }
    if pending.is_unattended() || !seen.complete {
        return;
    }
    let cwd = req.exec.cwd.as_deref().unwrap_or_default();
    let now = hash_bounded(work_dir(cwd, &req.argv), timeout).await;
    let new: Vec<Package> = now.packages.into_iter().filter(|p| !seen.all.contains(p)).collect();
    if new.is_empty() {
        return;
    }
    if let Err(e) = record(db, &new, "init").await {
        let labels: Vec<String> = new.iter().map(Package::label).collect();
        tracing::warn!(?labels, "terraform provider packages not recorded: {e}");
    }
}
