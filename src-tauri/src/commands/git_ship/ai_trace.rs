//! The AI-trace check of the commit dialog: DV-44's detector
//! (`sidecar-proxy/ai-trace.mjs`) through `ai-trace-cli.mjs`, run with the
//! app's own node, so runs and the dialog use one detector. Always on (the
//! `sessions.ai_trace_guard` toggle governs runs only) and fail-closed: a
//! missing script, a non-zero exit, a timeout or output that does not parse
//! refuses the commit / PR.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use tokio::io::AsyncWriteExt;

use crate::procs::HideConsole;

pub const SCRIPT: &str = "ai-trace-cli.mjs";
const TIMEOUT: Duration = Duration::from_secs(10);
/// More hits only lengthen the dialog.
const MAX_HITS: usize = 20;

/// One traced line: which text (`message`, `title`, `body`), its 1-based line.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct TraceHit {
    pub field: String,
    pub line: u32,
    pub text: String,
}

/// A message without its trace lines (DV-44 `stripAiTraces`).
#[derive(Debug, PartialEq, Eq)]
pub struct Stripped {
    pub text: String,
    /// The subject itself is a trace: the draft is refused, not cut.
    pub subject_trace: Option<String>,
}

fn failed(why: &str) -> String {
    format!("AI trace check could not run: {why}")
}

/// Pure: the hits of a `find` answer, in the order of `fields`. Every field
/// must be answered; anything else is a failed check.
pub fn parse_find(success: bool, stdout: &[u8], fields: &[&str]) -> Result<Vec<TraceHit>, String> {
    #[derive(Deserialize)]
    struct Hit {
        line: u32,
        text: String,
    }
    #[derive(Deserialize)]
    struct Out {
        hits: std::collections::HashMap<String, Vec<Hit>>,
    }
    if !success {
        return Err(failed("the checker exited with an error"));
    }
    let out: Out = serde_json::from_slice(stdout.trim_ascii()).map_err(|_| failed("unreadable answer"))?;
    let mut all = Vec::new();
    for f in fields {
        let hits = out.hits.get(*f).ok_or_else(|| failed("incomplete answer"))?;
        all.extend(hits.iter().map(|h| TraceHit { field: f.to_string(), line: h.line, text: h.text.clone() }));
    }
    all.truncate(MAX_HITS);
    Ok(all)
}

/// Pure: a `strip` answer.
pub fn parse_strip(success: bool, stdout: &[u8]) -> Result<Stripped, String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Out {
        text: String,
        subject_trace: Option<String>,
    }
    if !success {
        return Err(failed("the checker exited with an error"));
    }
    let out: Out = serde_json::from_slice(stdout.trim_ascii()).map_err(|_| failed("unreadable answer"))?;
    Ok(Stripped { text: out.text, subject_trace: out.subject_trace })
}

/// Run the CLI with `input` on stdin; `(success, stdout)`.
async fn run_cli(node: &str, script: &Path, input: &serde_json::Value) -> Result<(bool, Vec<u8>), String> {
    if !script.is_file() {
        return Err(failed("checker not found"));
    }
    let mut cmd = tokio::process::Command::new(node);
    cmd.arg(script);
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    cmd.hide_console();
    let mut child = cmd.spawn().map_err(|_| failed("node could not start"))?;
    let mut stdin = child.stdin.take().ok_or_else(|| failed("no stdin"))?;
    let bytes = input.to_string().into_bytes();
    let run = async move {
        stdin.write_all(&bytes).await.map_err(|_| failed("could not send the text"))?;
        drop(stdin);
        child.wait_with_output().await.map_err(|_| failed("no answer"))
    };
    match tokio::time::timeout(TIMEOUT, run).await {
        Ok(Ok(out)) => Ok((out.status.success(), out.stdout)),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(failed("timed out")),
    }
}

/// The node binary and the CLI path the app uses.
async fn checker(app: &AppHandle, db: &crate::db::Db) -> Result<(String, std::path::PathBuf), String> {
    let dir = crate::commands::runs::resolve_shim_dir(app).map_err(|_| failed("checker not found"))?;
    let node_path: String = sqlx::query_scalar("SELECT value FROM settings WHERE key = 'node_path'")
        .fetch_optional(db)
        .await
        .ok()
        .flatten()
        .unwrap_or_default();
    Ok((crate::runs::sidecar::resolve_node_bin(&node_path), dir.join(SCRIPT)))
}

/// The traced lines of each `(field, text)`.
pub async fn find(app: &AppHandle, db: &crate::db::Db, texts: &[(&str, &str)]) -> Result<Vec<TraceHit>, String> {
    let (node, script) = checker(app, db).await?;
    let map: serde_json::Map<String, serde_json::Value> =
        texts.iter().map(|(k, v)| (k.to_string(), serde_json::Value::String(v.to_string()))).collect();
    let input = serde_json::json!({ "op": "find", "texts": map });
    let (ok, out) = run_cli(&node, &script, &input).await?;
    let fields: Vec<&str> = texts.iter().map(|(k, _)| *k).collect();
    parse_find(ok, &out, &fields)
}

/// `text` without its trace lines.
pub async fn strip(app: &AppHandle, db: &crate::db::Db, text: &str) -> Result<Stripped, String> {
    let (node, script) = checker(app, db).await?;
    let (ok, out) = run_cli(&node, &script, &serde_json::json!({ "op": "strip", "text": text })).await?;
    parse_strip(ok, &out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_output_is_trusted_only_when_complete() {
        let out = br#"{"hits":{"message":[{"line":3,"text":"Co-Authored-By: X"}],"body":[]}}"#;
        let hits = parse_find(true, out, &["message", "body"]).unwrap();
        assert_eq!(hits, [TraceHit { field: "message".into(), line: 3, text: "Co-Authored-By: X".into() }]);
        assert!(parse_find(false, out, &["message"]).is_err());
        assert!(parse_find(true, out, &["message", "title"]).is_err(), "a field not answered");
        for bad in [&b""[..], b"not json", b"{}", b"{\"hits\":[]}"] {
            assert!(parse_find(true, bad, &["message"]).is_err());
        }
    }

    #[test]
    fn strip_output_is_trusted_only_when_complete() {
        let s = parse_strip(true, br#"{"text":"fix: a\n","removed":["x"],"subjectTrace":null}"#).unwrap();
        assert_eq!(s, Stripped { text: "fix: a\n".into(), subject_trace: None });
        let t = parse_strip(true, br#"{"text":"x","removed":[],"subjectTrace":"Generated with X"}"#).unwrap();
        assert_eq!(t.subject_trace.as_deref(), Some("Generated with X"));
        assert!(parse_strip(false, br#"{"text":"x","subjectTrace":null}"#).is_err());
        assert!(parse_strip(true, b"{}").is_err());
    }

    /// The real CLI and detector, when node is on this machine.
    #[tokio::test]
    async fn the_cli_finds_a_trailer_in_a_message() {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../sidecar-proxy").join(SCRIPT);
        let node = crate::runs::sidecar::resolve_node_bin("");
        let input = serde_json::json!({ "op": "find", "texts": { "message": "fix: a\n\nCo-Authored-By: Claude <noreply@anthropic.com>\n" } });
        let Ok((ok, out)) = run_cli(&node, &script, &input).await else { return };
        let hits = parse_find(ok, &out, &["message"]).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].line, 3);
        assert!(run_cli(&node, Path::new("/no/such/ai-trace-cli.mjs"), &input).await.is_err());
    }
}
