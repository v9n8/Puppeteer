//! An ```html block of an agent's answer, rendered on the user's click: the
//! page is written to `<run dir>/inline-html/<hash>.html` and only that folder
//! of that run is added to the asset scope; the frontend shows it in a
//! sandboxed iframe (no `allow-same-origin`, so an opaque origin).
//!
//! A `srcdoc` / `blob:` frame would inherit the app's CSP (inline scripts
//! blocked), hence the file. The asset protocol cannot add response headers,
//! so the page carries its own policy in a `<meta>` written before any byte of
//! the agent's HTML: no network, no asset files, no frames or workers.
//!
//! The command takes a run id, never a path, and resolves the run folder like
//! a run delete does, so deleting the run removes its pages. Local only: not in
//! the remote allow list. No OS-specific code: paths are joined, the write is
//! a temp file + rename.

use std::io::Write;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use tauri::{AppHandle, State};

use crate::asset_scope;
use crate::data_root::{DataRoot, Layout};
use crate::db::Db;

/// Largest page accepted, in UTF-8 bytes (`String::len`).
pub const MAX_INLINE_HTML_BYTES: usize = 2 * 1024 * 1024;
/// A run's folder holding its rendered pages.
pub const INLINE_HTML_DIR: &str = "inline-html";
/// The page's own policy. No source names a host, `'self'` or `asset:`: the
/// page reaches neither the network nor the user's files, only what it carries
/// inline (`data:` / `blob:`). `'unsafe-eval'`: chart code often builds functions,
/// which reach nothing inline script cannot.
pub const INLINE_HTML_CSP: &str = "default-src 'none'; script-src 'unsafe-inline' 'unsafe-eval'; \
style-src 'unsafe-inline'; img-src data: blob:; media-src data: blob:; font-src data:; \
connect-src 'none'; frame-src 'none'; child-src 'none'; worker-src 'none'; object-src 'none'; \
form-action 'none'; base-uri 'none'; manifest-src 'none'";

/// Why a page was not written. The frontend maps the code to a message; the
/// raw value is never shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    TooLarge,
    InvalidRun,
    UnknownRun,
    Refused,
    WriteFailed,
}

impl Refusal {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Refusal::TooLarge => "too_large",
            Refusal::InvalidRun => "invalid_run",
            Refusal::UnknownRun => "unknown_run",
            Refusal::Refused => "refused",
            Refusal::WriteFailed => "write_failed",
        }
    }
}

/// `html` with the policy as its first parsed element: right after a leading
/// `<!doctype …>` (any case) so the page keeps standards mode, else at the
/// start. A later `<meta>` of the page can only narrow it (policies
/// intersect). `charset`: the asset protocol sends `text/html` without one,
/// and the file is UTF-8.
pub(crate) fn with_csp(html: &str) -> String {
    let meta = format!(
        "<meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"{INLINE_HTML_CSP}\">"
    );
    let at = doctype_end(html).unwrap_or(0);
    let mut out = String::with_capacity(html.len() + meta.len());
    out.push_str(&html[..at]);
    out.push_str(&meta);
    out.push_str(&html[at..]);
    out
}

/// Byte offset just past a leading `<!doctype …>`, if the page starts with one.
/// Skips only what the HTML parser skips before it: one BOM, then ASCII
/// whitespace. Anything else (NBSP, VT, a second BOM) is text that opens
/// `<body>`, where a policy `<meta>` is ignored; so such a page gets the
/// policy at byte 0, in `<head>`.
fn doctype_end(html: &str) -> Option<usize> {
    let body = html.strip_prefix('\u{feff}').unwrap_or(html);
    let body = body.trim_start_matches(['\t', '\n', '\x0C', '\r', ' ']);
    let start = html.len() - body.len();
    let prefix = body.get(..9)?;
    if !prefix.eq_ignore_ascii_case("<!doctype") {
        return None;
    }
    body.find('>').map(|end| start + end + 1)
}

/// The page's file name: 8 bytes of its SHA-256 in hex, never text of the page.
pub(crate) fn file_name(html: &str) -> String {
    format!("{}.html", hex::encode(&Sha256::digest(html.as_bytes())[..8]))
}

/// True when a folder from `base` down to `dir` already exists as a symlink,
/// or `dir` is not below `base`. Checked before creating folders so a planted
/// link never makes us create one elsewhere on disk.
fn has_link_below(base: &Path, dir: &Path) -> bool {
    let Ok(rest) = dir.strip_prefix(base) else {
        return true;
    };
    let mut at = base.to_path_buf();
    rest.components().any(|part| {
        at.push(part);
        std::fs::symlink_metadata(&at).is_ok_and(|m| m.file_type().is_symlink())
    })
}

/// A regular file (not a link) at `path` holding exactly `bytes`.
fn holds(path: &Path, bytes: &[u8]) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file() && m.len() == bytes.len() as u64)
        && std::fs::read(path).is_ok_and(|on_disk| on_disk == bytes)
}

fn write_failed(path: &Path, error: &std::io::Error) -> Refusal {
    tracing::warn!(event = "inline_html_write_failed", path = %path.display(), %error);
    Refusal::WriteFailed
}

/// Write `html` (with the policy) for run `run_id` of `project`; the page's
/// path under `root.run_dir(project, run_id)`. Size first: nothing is touched
/// for a page too large. Same content, same file.
pub(crate) fn write_in(root: &DataRoot, project: &Path, run_id: &str, html: &str) -> Result<PathBuf, Refusal> {
    if html.len() > MAX_INLINE_HTML_BYTES {
        return Err(Refusal::TooLarge);
    }
    if !asset_scope::is_run_id(run_id) {
        return Err(Refusal::InvalidRun);
    }
    let dir = root.run_dir(project, run_id).join(INLINE_HTML_DIR);
    let base = match root.layout() {
        Layout::Legacy => project,
        Layout::Home => root.root(),
    };
    if has_link_below(base, &dir) {
        tracing::warn!(event = "inline_html_dir_refused", path = %dir.display());
        return Err(Refusal::Refused);
    }
    std::fs::create_dir_all(&dir).map_err(|e| write_failed(&dir, &e))?;
    let Some(real) = asset_scope::run_inline_html_dir_in(root, &dir) else {
        tracing::warn!(event = "inline_html_dir_refused", path = %dir.display());
        return Err(Refusal::Refused);
    };
    let name = file_name(html);
    let dest = real.join(&name);
    let page = with_csp(html);
    if !holds(&dest, page.as_bytes()) {
        write_new(&real, &dest, &name, page.as_bytes())?;
    }
    Ok(dir.join(name))
}

/// Temp file + rename: the final name never holds a torn page, and a link
/// planted at it is replaced, never followed (`create_new` on the temp name).
fn write_new(dir: &Path, dest: &Path, name: &str, bytes: &[u8]) -> Result<(), Refusal> {
    let tmp = dir.join(format!(".{name}.{}.tmp", uuid::Uuid::new_v4()));
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .and_then(|mut file| file.write_all(bytes));
    if let Err(error) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(write_failed(&tmp, &error));
    }
    if let Err(error) = std::fs::rename(&tmp, dest) {
        let _ = std::fs::remove_file(&tmp);
        // Windows cannot replace a file another process holds open; the same
        // page already there (written by an earlier click) is the result asked for.
        if holds(dest, bytes) {
            return Ok(());
        }
        return Err(write_failed(dest, &error));
    }
    Ok(())
}

/// Write an answer's HTML block as a page of run `run_id` and serve its
/// folder; the page's absolute path for `convertFileSrc`. Errors are the
/// [`Refusal`] codes.
#[tauri::command]
pub async fn write_inline_html(app: AppHandle, db: State<'_, Db>, run_id: String, html: String) -> Result<String, String> {
    // Before the database or the disk: a page too large costs nothing more.
    if html.len() > MAX_INLINE_HTML_BYTES {
        return Err(Refusal::TooLarge.code().to_string());
    }
    if !asset_scope::is_run_id(&run_id) {
        return Err(Refusal::InvalidRun.code().to_string());
    }
    let project: Option<String> =
        sqlx::query_scalar("SELECT p.path FROM runs r JOIN projects p ON p.id = r.project_id WHERE r.id = ?")
            .bind(&run_id)
            .fetch_optional(db.inner())
            .await
            .map_err(|error| {
                tracing::warn!(event = "inline_html_run_lookup_failed", %error);
                Refusal::WriteFailed.code().to_string()
            })?;
    let Some(project) = project else {
        return Err(Refusal::UnknownRun.code().to_string());
    };
    let root = crate::data_root::get();
    let path = tokio::task::spawn_blocking(move || write_in(&root, Path::new(&project), &run_id, &html))
        .await
        .map_err(|error| {
            tracing::warn!(event = "inline_html_write_failed", %error);
            Refusal::WriteFailed.code().to_string()
        })?
        .map_err(|refusal| refusal.code().to_string())?;
    let served = path.parent().is_some_and(|dir| asset_scope::allow_run_inline_html(&app, dir));
    if !served {
        return Err(Refusal::Refused.code().to_string());
    }
    Ok(path.to_string_lossy().into_owned())
}

#[cfg(test)]
#[path = "inline_html_tests.rs"]
mod tests;
