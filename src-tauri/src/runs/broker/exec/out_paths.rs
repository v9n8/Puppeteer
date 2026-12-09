//! After policy: an exec that would write a file outside the run's own
//! folders (its cwd and the extra folders it was given, taken app-side) is
//! asked, never allowed silently — `aws s3api get-object … /tmp/x`,
//! `terraform plan -out=../../x`, a symlink in the project pointing out. Only
//! escalates: a Deny stays, an Ask keeps its text after the path part. Fails
//! closed: a path that cannot be resolved counts as outside.
//!
//! The check runs before the child does, so a link the agent creates in
//! between is not seen; only sandboxing the child would close that.

use std::path::{Component, Path, PathBuf};

use super::out_args::{out_args, OutArg};
use super::ExecConfig;
use crate::runs::broker::policy::PolicyDecision;
use crate::runs::broker::BrokerRequest;

/// Start of the reason; `approver::reason` reads it back as `outsidePath`.
pub const OUTSIDE_PREFIX: &str = "path outside the run's folders: ";
const NEEDS: &str = " — needs confirmation";
/// Paths named in the reason; the rest are counted.
const MAX_SHOWN: usize = 3;

/// Escalate `decision` when an output path of the request lands outside the
/// run's folders.
pub fn check_paths(decision: PolicyDecision, req: &BrokerRequest, cfg: &ExecConfig) -> PolicyDecision {
    if matches!(decision, PolicyDecision::Deny { .. }) {
        return decision;
    }
    let outside: Vec<String> = match out_args(&req.tool, &req.argv) {
        Ok(args) if args.is_empty() => return decision,
        Ok(args) => {
            let roots: Vec<PathBuf> =
                cfg.run_roots(req.run_id.as_deref()).iter().filter_map(|r| std::fs::canonicalize(r).ok()).collect();
            let cwd = Path::new(req.exec.cwd.as_deref().unwrap_or_default());
            args.iter().filter_map(|a| outside(cwd, a, &roots)).collect()
        }
        Err(label) => vec![label],
    };
    if outside.is_empty() {
        return decision;
    }
    let mut shown: Vec<String> = outside.iter().take(MAX_SHOWN).map(|p| escape(p)).collect();
    if outside.len() > MAX_SHOWN {
        shown.push(format!("(+{} more)", outside.len() - MAX_SHOWN));
    }
    let paths = shown.join(", ");
    let reason = match decision {
        PolicyDecision::Ask { reason } => format!("{OUTSIDE_PREFIX}{paths}; {reason}"),
        _ => format!("{OUTSIDE_PREFIX}{paths}{NEEDS}"),
    };
    PolicyDecision::Ask { reason }
}

/// `None` when `arg` lands inside a root; else what the reason shows (the
/// canonical path, or the raw argument when it cannot be resolved).
fn outside(cwd: &Path, arg: &OutArg, roots: &[PathBuf]) -> Option<String> {
    let inside = |p: &Path| roots.iter().any(|r| p.starts_with(r));
    let located = if Path::new(&arg.raw).is_absolute() {
        locate(Path::new(&arg.raw), ".")
    } else {
        // A relative path counts only from dirs that are themselves inside
        // (the cwd, then a relative `-chdir`), even if `..` would walk back in.
        let cwd_in = locate(cwd, ".").filter(|c| inside(c));
        let base = match arg.base.as_deref() {
            None => cwd_in,
            Some(b) if Path::new(b).is_absolute() => locate(Path::new(b), "."),
            Some(b) => cwd_in.and_then(|c| locate(&c, b)),
        };
        match base {
            Some(b) if inside(&b) => locate(&b, &arg.raw),
            _ => return Some(arg.raw.clone()),
        }
    };
    match located {
        Some(p) if inside(&p) => None,
        Some(p) => Some(p.to_string_lossy().into_owned()),
        None => Some(arg.raw.clone()),
    }
}

/// Where `raw` (relative to `base`) really lands: its longest existing part
/// canonicalised (symlinks followed), then the missing rest. `None` when that
/// cannot be told: a rooted-but-not-absolute Windows path (`\x`, `C:x`), a
/// part that cannot be read, a dangling or looping link, `..` in the missing
/// rest, or an existing file with other hard links (one may be outside).
fn locate(base: &Path, raw: &str) -> Option<PathBuf> {
    let raw = Path::new(raw);
    if !raw.is_absolute() && (raw.has_root() || matches!(raw.components().next(), Some(Component::Prefix(_)))) {
        return None;
    }
    let full = base.join(raw);
    let comps: Vec<Component> = full.components().collect();
    let mut existing = None;
    for i in (1..=comps.len()).rev() {
        let p: PathBuf = comps[..i].iter().collect();
        match std::fs::symlink_metadata(&p) {
            Ok(_) => {
                existing = Some(i);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    let i = existing?;
    let mut out = std::fs::canonicalize(comps[..i].iter().collect::<PathBuf>()).ok()?;
    if i == comps.len() && has_other_links(&out) {
        return None;
    }
    for c in &comps[i..] {
        match c {
            Component::Normal(n) => out.push(n),
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(out)
}

#[cfg(unix)]
fn has_other_links(p: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.nlink() > 1)
}

/// Windows hard links are not checked (PENDING-CI / MANUAL).
#[cfg(not(unix))]
fn has_other_links(_: &Path) -> bool {
    false
}

/// Control characters shown escaped, so a path cannot forge prompt lines.
fn escape(p: &str) -> String {
    p.chars().map(|c| if c.is_control() { c.escape_default().to_string() } else { c.to_string() }).collect()
}
