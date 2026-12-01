//! Tool-result images kept out of the run log (CA-24).
//!
//! A Claude tool result that is a picture (a `Read` of a PNG, an MCP screenshot)
//! arrives as base64, and a live line carries it twice: in
//! `message.content[].content[].source.data` and in `tool_use_result.file.base64`.
//! Those copies were ~70% of every run log and rode each `run:event` (300–600 KB
//! per image). Before a line is logged or emitted, each image is written once to
//! `<runs>/<run_id>/images/<h>.<ext>` (`h` = first 8 bytes of the SHA-256 of the
//! decoded bytes) and the line keeps a reference instead:
//! `source: {type: "_puppeteer_file", path: "images/<h>.<ext>", media_type}`.
//!
//! - The path is relative to the run folder of the log holding the line, so a
//!   fork (which gets its own folder, see [`share_with_fork`]) still resolves.
//! - `_puppeteer_` marks an app-only record (`step_marks.rs`); the API's own
//!   `"file"` source (Files API) is left alone.
//! - A file is renamed into place before the line that names it exists, so a
//!   log never points at a missing or half-written file. If the write fails the
//!   block stays base64: nothing is lost.
//! - Old logs are never rewritten here (decision Q10); the run folder, images
//!   included, goes with the run on delete / trash purge / project purge.

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use tauri::{AppHandle, Runtime};

/// `source.type` of an image whose bytes sit in the run folder.
pub const FILE_SOURCE: &str = "_puppeteer_file";

/// The image formats saved to a file; any other type stays inline.
pub(crate) fn ext_for(media_type: &str) -> Option<&'static str> {
    match media_type {
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpg"),
        "image/gif" => Some("gif"),
        "image/webp" => Some("webp"),
        _ => None,
    }
}

/// `<runs>/<run_id>/images` for the log `<runs>/<run_id>.log`.
pub fn images_dir(log_path: &Path, run_id: &str) -> PathBuf {
    log_path.parent().unwrap_or_else(|| Path::new("")).join(run_id).join("images")
}

/// The same folder, for a log named after its run.
fn images_dir_of(log_path: &Path) -> Option<PathBuf> {
    let run_id = log_path.file_stem()?.to_str()?;
    Some(images_dir(log_path, run_id))
}

/// A file [`store`] writes: `images/<16 hex>.<ext>` under a run folder.
pub fn is_run_image(p: &Path) -> bool {
    let in_images = p.parent().and_then(|d| d.file_name()).is_some_and(|n| n == "images");
    let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let Some((stem, ext)) = name.split_once('.') else {
        return false;
    };
    in_images
        && stem.len() == 16
        && stem.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        && matches!(ext, "png" | "jpg" | "gif" | "webp")
}

/// Write `data` (base64) under `dir` once; the ref for the log, or None to keep
/// it inline (unknown type, bad base64, write failure).
fn store(dir: &Path, data: &str, media_type: &str) -> Option<String> {
    let ext = ext_for(media_type)?;
    let bytes = B64.decode(data).ok()?;
    let name = format!("{}.{ext}", hex::encode(&Sha256::digest(&bytes)[..8]));
    let dest = dir.join(&name);
    if !dest.is_file() {
        if let Err(e) = write_new(dir, &dest, &name, &bytes) {
            tracing::warn!(event = "image_asset_write_failed", dir = %dir.display(), error = %e);
            return None;
        }
    }
    Some(format!("images/{name}"))
}

/// Makes an images folder servable by the webview, see [`serve_new_folders`].
type ServeFolder = Box<dyn Fn(&Path) + Send + Sync>;

static SERVE_FOLDER: OnceLock<ServeFolder> = OnceLock::new();

/// At startup: hand every images folder a writer creates to the app's asset
/// scope, which only serves `<runs>/<id>/images` folders that existed at its
/// last refresh. A hook rather than an AppHandle parameter because the
/// rebuilt-log writer sits under the shared mirror core, which the watcher,
/// reconcile, `get_run_log` and Re-sync call without one.
pub fn serve_new_folders<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    set_serve_folder(Box::new(move |dir| crate::asset_scope::allow_run_images(&app, dir)));
}

fn set_serve_folder(serve: ServeFolder) {
    if SERVE_FOLDER.set(serve).is_err() {
        tracing::warn!(event = "image_asset_serve_hook_set_twice");
    }
}

/// Create a run's images folder and make it servable. The ONE place such a
/// folder comes into being (live stream, rebuilt log, fork); it runs before the
/// line naming an image in it is logged or emitted, so the card can load it.
/// Serving again a folder already served is a no-op in the scope.
fn ensure_images_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    if let Some(serve) = SERVE_FOLDER.get() {
        serve(dir);
    }
    Ok(())
}

/// Temp file + rename: the final name never holds a torn file.
fn write_new(dir: &Path, dest: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    ensure_images_dir(dir)?;
    let tmp = dir.join(format!(".{name}.{}.tmp", uuid::Uuid::new_v4()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, dest).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Move the base64 images of a `type:"user"` line's tool results into `dir`.
/// True when the value changed. Prompt images (not in a tool result) and any
/// source that is not base64 are left as they are.
pub fn extract_tool_result_images(v: &mut Value, dir: &Path) -> bool {
    if v.get("type").and_then(Value::as_str) != Some("user") {
        return false;
    }
    let mut changed = false;
    let blocks = v.pointer_mut("/message/content").and_then(Value::as_array_mut);
    for block in blocks.into_iter().flatten() {
        if block.get("type").and_then(Value::as_str) != Some("tool_result") {
            continue;
        }
        let items = block.get_mut("content").and_then(Value::as_array_mut);
        for item in items.into_iter().flatten() {
            if item.get("type").and_then(Value::as_str) != Some("image") {
                continue;
            }
            let Some(source) = item.get("source") else { continue };
            if source.get("type").and_then(Value::as_str) != Some("base64") {
                continue;
            }
            let (Some(data), Some(media)) = (
                source.get("data").and_then(Value::as_str),
                source.get("media_type").and_then(Value::as_str),
            ) else {
                continue;
            };
            if let Some(path) = store(dir, data, media) {
                item["source"] = json!({ "type": FILE_SOURCE, "path": path, "media_type": media });
                changed = true;
            }
        }
    }
    // The CLI's own copy of the same picture; `status` and the rest stay.
    if v.pointer("/tool_use_result/type").and_then(Value::as_str) == Some("image") {
        if let Some(file) = v.pointer_mut("/tool_use_result/file").and_then(Value::as_object_mut) {
            let found = file.get("base64").and_then(Value::as_str).zip(file.get("type").and_then(Value::as_str));
            if let Some(path) = found.and_then(|(data, media)| store(dir, data, media)) {
                file.remove("base64");
                file.insert("path".into(), Value::from(path));
                changed = true;
            }
        }
    }
    changed
}

/// The line to log and emit, and its parsed value: both rewritten when a Claude
/// line had images moved out, else returned untouched (Codex, no image, no JSON).
pub fn rewrite_line(engine: &str, line: String, mut parsed: Option<Value>, dir: &Path) -> (String, Option<Value>) {
    if engine != "claude" || !line.contains("\"base64\"") {
        return (line, parsed);
    }
    let Some(v) = parsed.as_mut() else { return (line, parsed) };
    if !extract_tool_result_images(v, dir) {
        return (line, parsed);
    }
    let line = serde_json::to_string(v).unwrap_or(line);
    (line, parsed)
}

/// A rebuilt log (mirror import / Re-sync) with its images moved to `dir`, or
/// None when no line changed. Only lines holding base64 are parsed; the rest,
/// line endings included, are copied byte for byte.
pub fn extract_log_text(log: &str, dir: &Path) -> Option<String> {
    let mut out = String::with_capacity(log.len());
    let mut changed = false;
    for piece in log.split_inclusive('\n') {
        let body = piece.trim_end_matches(['\n', '\r']);
        match rewrite_record(body, dir) {
            Some(line) => {
                out.push_str(&line);
                out.push_str(&piece[body.len()..]);
                changed = true;
            }
            None => out.push_str(piece),
        }
    }
    changed.then_some(out)
}

/// One log record with its images moved out, or None when nothing changed.
fn rewrite_record(body: &str, dir: &Path) -> Option<String> {
    if !body.contains("\"base64\"") {
        return None;
    }
    let mut v: Value = serde_json::from_str(body).ok()?;
    if !extract_tool_result_images(&mut v, dir) {
        return None;
    }
    serde_json::to_string(&v).ok()
}

/// [`extract_log_text`] for the Claude log about to be written at `log_path`,
/// off the async runtime (a rebuilt log can be several MB).
pub async fn split_rebuilt_log(engine: &str, log_path: &Path, log: &str) -> Option<String> {
    if engine != "claude" || !log.contains("\"base64\"") {
        return None;
    }
    let dir = images_dir_of(log_path)?;
    let log = log.to_owned();
    tokio::task::spawn_blocking(move || extract_log_text(&log, &dir))
        .await
        .inspect_err(|e| tracing::warn!(event = "image_asset_split_failed", error = %e))
        .ok()
        .flatten()
}

/// Give a fork its own copy of the source run's images (hard links, a copy
/// where linking fails) so its refs still resolve once the source is deleted.
/// A failure only costs the fork those pictures (the card says "not found").
pub fn share_with_fork(src_log: &Path, new_log: &Path) {
    let (Some(src), Some(dst)) = (images_dir_of(src_log), images_dir_of(new_log)) else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(&src) else {
        return;
    };
    if let Err(e) = ensure_images_dir(&dst) {
        tracing::warn!(event = "image_asset_fork_failed", dir = %dst.display(), error = %e);
        return;
    }
    for entry in entries.flatten() {
        let from = entry.path();
        if !is_run_image(&from) || !from.is_file() {
            continue;
        }
        let to = dst.join(entry.file_name());
        if std::fs::hard_link(&from, &to).is_err() && !to.exists() {
            if let Err(e) = std::fs::copy(&from, &to) {
                tracing::warn!(event = "image_asset_fork_failed", file = %from.display(), error = %e);
            }
        }
    }
}

#[cfg(test)]
#[path = "image_assets_tests.rs"]
mod tests;
