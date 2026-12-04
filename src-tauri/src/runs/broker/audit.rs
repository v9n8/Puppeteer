//! Audit logging for the broker (GĐ2, AC4) and for tool approvals (AC-22).
//!
//! SECURITY (Hard Rule 1): this API **cannot** log a token — by design it takes
//! no token parameter. Every broker request is audited with only
//! tool/argv/decision/reason. Token values live in `ResolvedToken`/`BrokerResponse`
//! and never reach this module. The argv may still carry a secret the agent
//! typed (`gh secret set X --body …`, `-var password=…`), so it is redacted,
//! then cut, like a tool approval's input.
//!
//! A tool approval (an agent's Bash / Edit / MCP call, a Codex command, a
//! broker prompt) is audited on its own target, `puppeteer::tool_audit`: a
//! broker line says a shim used a credential, this one says who let a tool
//! run. Both land in the same daily log file. Of the tool's input only a
//! summary is kept — the command or the file path, redacted, then cut.

/// Build the audit line as a plain string (separated from I/O so it can be
/// asserted in tests). Never contains a token — the signature has no token arg.
pub fn format_audit_line(
    run_id: &str,
    tool: &str,
    argv: &[String],
    decision: &str,
    reason: Option<&str>,
) -> String {
    let argv_joined = argv_summary(tool, argv);
    // The tool name is client-supplied too, and logged before it is checked.
    let tool = escape_controls(tool);
    // A reason can quote client input (the az `--subscription` value).
    let reason = reason.map(escape_controls);
    match reason {
        Some(r) => format!(
            "broker run={run_id} tool={tool} argv=[{argv_joined}] decision={decision} reason={r}"
        ),
        None => format!(
            "broker run={run_id} tool={tool} argv=[{argv_joined}] decision={decision}"
        ),
    }
}

const REDACTED: &str = "[redacted]";

/// Flags of a brokered CLI whose value is a secret though their name does not
/// say so. Secret-named flags (`--token`, `--password`, `--secret`, `--api-key`)
/// are hidden for every tool by [`crate::import::mask::mask_args`]. Per tool:
/// `-b` / `-v` / `-p` are a branch, verbose and paginate to `git`. Within a tool
/// it fails closed: a non-secret value of the same flag in another subcommand
/// (gh `-b` = `--branch`, az `-p` = `--parameters`, a tag's `--value`) is hidden
/// too, on purpose.
fn secret_value_flags(tool: &str) -> &'static [&'static str] {
    match tool {
        // `gh secret set` / `gh variable set --body <value>`
        "gh" | "github" => &["--body", "-b"],
        // `glab variable set --value <value>`
        "glab" | "gitlab" => &["--value", "-v"],
        // `az login -p <password>`, `az keyvault secret set --value <value>`
        "az" => &["-p", "--value"],
        // `aws ssm put-parameter --value <value>`
        "aws" => &["--value"],
        _ => &[],
    }
}

/// Which args are a secret passed as a plain positional: every positional after
/// the key in `glab variable set|update|create KEY VALUE`, and the value after a
/// secret-named key in `aws configure set aws_secret_access_key VALUE`. Only
/// these two: a general "word after a secret-named word" rule would hide the
/// action of `aws secretsmanager get-secret-value`.
fn secret_positionals(tool: &str, argv: &[String]) -> Vec<bool> {
    let mut hide = vec![false; argv.len()];
    let after = |command: &str, subcommands: &[&str]| {
        argv.windows(2)
            .position(|w| w[0] == command && subcommands.contains(&w[1].as_str()))
            .map(|at| argv.iter().enumerate().skip(at + 2).filter(|(_, a)| !a.starts_with('-')))
    };
    match tool {
        "glab" | "gitlab" => {
            // A flag value before the key (`-R group/repo`) is taken for the
            // key, so the real key is hidden too: fails closed.
            for (i, _) in after("variable", &["set", "update", "create"]).into_iter().flatten().skip(1) {
                hide[i] = true;
            }
        }
        "aws" => {
            let mut after_secret_key = false;
            for (i, arg) in after("configure", &["set"]).into_iter().flatten() {
                hide[i] = after_secret_key;
                after_secret_key = !after_secret_key && crate::import::mask::is_secret_flag(arg);
            }
        }
        _ => {}
    }
    hide
}

/// `key=value` with a secret-named key (`password=…`, `db_token=…`, `key=…`, as
/// `terraform -var` takes them), its value hidden whatever its shape: the
/// shape redaction keeps a letters-only value.
fn hide_secret_pair(arg: &str) -> Option<String> {
    let (key, _) = arg.split_once('=')?;
    (!key.starts_with('-') && crate::import::mask::is_secret_flag(key)).then(|| format!("{key}={REDACTED}"))
}

/// What the broker audit keeps of `argv`: the broker-only secrets above
/// hidden, then the shared argv masking, then cut like a tool input.
fn argv_summary(tool: &str, argv: &[String]) -> String {
    let value_flags = secret_value_flags(tool);
    let positionals = secret_positionals(tool, argv);
    let mut value_is_secret = false;
    let hidden: Vec<String> = argv
        .iter()
        .zip(positionals)
        .map(|(arg, is_secret_positional)| {
            // A short flag takes its value attached too: `-bVALUE`.
            let attached = value_flags
                .iter()
                .find(|f| f.len() == 2 && arg.len() > 2 && arg.starts_with(**f) && !arg[2..].starts_with('='));
            let out = if is_secret_positional || (value_is_secret && !arg.starts_with('-')) {
                REDACTED.to_string()
            } else if let Some(flag) = attached {
                format!("{flag}{REDACTED}")
            } else if let Some((flag, value)) = arg.split_once('=').filter(|(flag, _)| flag.starts_with('-')) {
                if value_flags.contains(&flag) {
                    format!("{flag}={REDACTED}")
                } else {
                    hide_secret_pair(value).map_or_else(|| arg.clone(), |pair| format!("{flag}={pair}"))
                }
            } else {
                hide_secret_pair(arg).unwrap_or_else(|| arg.clone())
            };
            value_is_secret = value_flags.contains(&arg.as_str());
            out
        })
        .collect();
    cut(escape_controls(&crate::import::mask::mask_args(&hidden).join(" ")))
}

/// `text` with control characters escaped (`\n` → `\\n`): a line break in a
/// client-supplied value must not start a second, forged audit record.
fn escape_controls(text: &str) -> String {
    text.chars().fold(String::with_capacity(text.len()), |mut out, c| {
        if c.is_control() {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
        out
    })
}

/// Emit an audit record for a broker request. Token is NEVER passed in.
pub fn audit_request(
    run_id: &str,
    tool: &str,
    argv: &[String],
    decision: &str,
    reason: Option<&str>,
) {
    let line = format_audit_line(run_id, tool, argv, decision, reason);
    tracing::info!(target: "puppeteer::broker::audit", "{line}");
}

/// Where the answer to a permission prompt came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Someone at this machine's desktop.
    Local,
    /// A paired phone, or a remote desktop through the bridge webview.
    Remote,
    /// The project's standing Always allow / deny choice, nobody asked.
    AutoRule,
    /// Nobody: the request was withdrawn (the engine cancelled the tool, its
    /// input closed, or a broker shim hung up).
    Engine,
    /// Nobody this time: the user allowed the same broker command shape for
    /// the rest of the run.
    RunMemory,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Origin::Local => "local",
            Origin::Remote => "remote",
            Origin::AutoRule => "auto_rule",
            Origin::Engine => "engine",
            Origin::RunMemory => "run_memory",
        }
    }
}

/// Decision of a request withdrawn without an answer.
pub const CANCEL: &str = "cancel";

/// Longest input summary kept, in characters.
pub const INPUT_SUMMARY_MAX_CHARS: usize = 200;

/// The audited decision of an answer. Both sidecars treat anything but `allow`
/// as a deny (`ask` included). An Always answer is `*_always`; a standing
/// choice applied again is not — the rule already stood (its `remember` only
/// lets Codex cache the approval).
pub fn decision_label(decision: &str, remember: bool, origin: Origin) -> &'static str {
    let always = remember && origin != Origin::AutoRule;
    match (decision == "allow", always) {
        (true, false) => "allow",
        (true, true) => "allow_always",
        (false, false) => "deny",
        (false, true) => "deny_always",
    }
}

/// Engine of a permission request, read from its id: the Codex sidecar names
/// every request `codex-<nonce>-<rpc id>` (`emitPermission` in
/// `sidecar-codex/index.mjs`); Claude's sidecar and the broker use UUIDs.
pub fn engine_of_request(request_id: &str) -> &'static str {
    if request_id.starts_with("codex-") {
        "codex"
    } else {
        "claude"
    }
}

/// What the audit keeps of a tool's input: its shell command, else its file
/// path, with credentials redacted and cut to [`INPUT_SUMMARY_MAX_CHARS`].
/// Nothing else — never file contents, MCP arguments or question answers.
/// Redacted before the cut, so a token on the boundary is not half kept.
pub fn input_summary(tool_input: &serde_json::Value) -> Option<String> {
    let obj = tool_input.as_object()?;
    let raw = ["command", "file_path", "notebook_path", "path"]
        .iter()
        .find_map(|k| obj.get(*k).and_then(serde_json::Value::as_str))?;
    Some(cut(crate::runs::transcript::redact(raw)))
}

/// `text` cut to [`INPUT_SUMMARY_MAX_CHARS`], `…` marking the cut. Callers
/// redact first, so a token on the boundary is not half kept.
fn cut(text: String) -> String {
    if text.chars().count() <= INPUT_SUMMARY_MAX_CHARS {
        return text;
    }
    let mut cut: String = text.chars().take(INPUT_SUMMARY_MAX_CHARS).collect();
    cut.push('…');
    cut
}

/// Build the tool-approval audit line (separated from I/O so it can be
/// asserted in tests). The tool and the input are quoted: either may hold
/// spaces or line breaks.
pub fn format_tool_decision_line(
    event: &crate::runs::permission::PermissionRequestEvent,
    decision: &str,
    origin: Origin,
    at: chrono::DateTime<chrono::Utc>,
) -> String {
    // A once-only prompt has no standing Always: its remember click means
    // "for this run".
    let decision = match decision {
        "allow_always" if event.once_only => "allow_for_run",
        other => other,
    };
    let mut line = format!(
        "tool_decision run={} request={} engine={} tool={:?} decision={decision} origin={} at={}",
        event.run_id,
        event.request_id,
        engine_of_request(&event.request_id),
        event.tool_name,
        origin.as_str(),
        at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
    );
    if let Some(input) = input_summary(&event.tool_input) {
        line.push_str(&format!(" input={input:?}"));
    }
    line
}

/// Emit one audit record for a permission decision on `event`.
pub fn tool_decision(
    event: &crate::runs::permission::PermissionRequestEvent,
    decision: &str,
    origin: Origin,
) {
    let line = format_tool_decision_line(event, decision, origin, chrono::Utc::now());
    tracing::info!(target: "puppeteer::tool_audit", "{line}");
}

/// Captures the audit records a test emits on its own thread.
#[cfg(test)]
pub(crate) mod capture {
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    pub struct Lines(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Lines {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Lines {
        /// The `puppeteer::tool_audit` records of `run_id`.
        pub fn tool_records(&self, run_id: &str) -> Vec<String> {
            let run = format!(" run={run_id} ");
            String::from_utf8_lossy(&self.0.lock().unwrap())
                .lines()
                .filter(|l| l.contains("puppeteer::tool_audit") && l.contains(&run))
                .map(str::to_string)
                .collect()
        }
    }

    /// Record every event of this thread until the guard drops. A tokio test
    /// runs on one thread, so this spans its awaits too.
    pub fn start() -> (Lines, tracing::subscriber::DefaultGuard) {
        let lines = Lines::default();
        let writer = lines.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        (lines, tracing::subscriber::set_default(subscriber))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_line_never_contains_token_word() {
        // Even if argv were to contain a token-looking value, the function has no
        // way to receive the resolved token; assert the formatted line only holds
        // what we passed and no "token=" field is produced.
        let argv = vec!["pr".to_string(), "create".to_string()];
        let line = format_audit_line("run-1", "gh", &argv, "ask", Some("write op"));
        assert!(line.contains("decision=ask"));
        assert!(line.contains("tool=gh"));
        assert!(!line.contains("token="), "audit line must not carry a token field");
    }

    #[test]
    fn audit_line_without_reason() {
        let argv = vec!["pr".to_string(), "list".to_string()];
        let line = format_audit_line("run-1", "gh", &argv, "allow", None);
        assert!(line.contains("decision=allow"));
        assert!(!line.contains("reason="));
        assert!(!line.contains("token="));
    }

    fn broker_line(tool: &str, argv: &[&str]) -> String {
        let argv: Vec<String> = argv.iter().map(|a| a.to_string()).collect();
        format_audit_line("run-1", tool, &argv, "allow", None)
    }

    #[test]
    fn a_secret_flag_value_in_argv_is_redacted() {
        let line = broker_line("gh", &["secret", "set", "X", "--body", "s3cr3t"]);
        assert!(!line.contains("s3cr3t"), "{line}");
        assert!(line.contains("argv=[secret set X --body [redacted]]"), "{line}");
        for argv in [
            &["secret", "set", "X", "--body=s3cr3t"][..],
            &["variable", "set", "X", "-b", "s3cr3t"],
            &["auth", "login", "--token", "s3cr3t"],
            &["api", "--password=s3cr3t"],
            &["api", "--secret", "s3cr3t"],
            &["api", "-H", "X-Api-Key: s3cr3t"],
        ] {
            let line = broker_line("gh", argv);
            assert!(!line.contains("s3cr3t"), "{line}");
        }
        let line = broker_line("glab", &["variable", "set", "K", "--value", "s3cr3t"]);
        assert!(!line.contains("s3cr3t"), "{line}");
        let line = broker_line("az", &["login", "-u", "me", "-p", "s3cr3t"]);
        assert!(!line.contains("s3cr3t") && line.contains("-u me -p [redacted]"), "{line}");
        // A known credential shape anywhere in argv, as the tool audit does.
        let line = broker_line("git", &["push", "https://ghp_0123456789abcdefghijABCDEFGHIJ@github.com/a/b"]);
        assert!(!line.contains("ghp_0123"), "{line}");
    }

    #[test]
    fn a_secret_named_key_value_pair_in_argv_is_redacted() {
        // Letters-only values too: the shape redaction keeps those in prose.
        let line = broker_line("terraform", &["plan", "-var", "password=hunter", "-var", "region=eu"]);
        assert!(!line.contains("hunter"), "{line}");
        assert!(line.contains("-var password=[redacted] -var region=eu"), "{line}");
        let line = broker_line("terraform", &["apply", "-var", "key=abc", "-var=db_password=hunter2"]);
        assert!(!line.contains("abc") && !line.contains("hunter2"), "{line}");
        assert!(line.contains("-var=db_password=[redacted]"), "{line}");
    }

    #[test]
    fn an_attached_short_flag_value_is_redacted() {
        let line = broker_line("gh", &["secret", "set", "X", "-bs3cr3t"]);
        assert!(line.contains("argv=[secret set X -b[redacted]]"), "{line}");
        let line = broker_line("gh", &["secret", "set", "X", "-b=s3cr3t"]);
        assert!(line.contains("argv=[secret set X -b=[redacted]]"), "{line}");
        let line = broker_line("glab", &["variable", "set", "K", "-vs3cr3t"]);
        assert!(!line.contains("s3cr3t") && line.contains("-v[redacted]"), "{line}");
        let line = broker_line("az", &["login", "-u", "me", "-ps3cr3t"]);
        assert!(line.contains("argv=[login -u me -p[redacted]]"), "{line}");
    }

    #[test]
    fn a_glab_variable_value_given_as_a_positional_is_redacted() {
        let line = broker_line("glab", &["variable", "set", "K", "s3cr3t"]);
        assert!(line.contains("argv=[variable set K [redacted]]"), "{line}");
        let line = broker_line("gitlab", &["variable", "update", "K", "s3cr3t", "--masked"]);
        assert!(line.contains("argv=[variable update K [redacted] --masked]"), "{line}");
        // A flag value before the key: the key is hidden too, never the value kept.
        let line = broker_line("glab", &["variable", "set", "-R", "g/r", "K", "s3cr3t"]);
        assert!(!line.contains("s3cr3t"), "{line}");
        // Other glab commands keep their positionals.
        let line = broker_line("glab", &["variable", "list", "-R", "g/r"]);
        assert!(line.contains("argv=[variable list -R g/r]"), "{line}");
        let line = broker_line("glab", &["mr", "view", "12"]);
        assert!(line.contains("argv=[mr view 12]"), "{line}");
    }

    #[test]
    fn an_aws_configure_set_secret_value_is_redacted() {
        let line = broker_line("aws", &["configure", "set", "aws_secret_access_key", "s3cr3t"]);
        assert!(line.contains("argv=[configure set aws_secret_access_key [redacted]]"), "{line}");
        let line = broker_line("aws", &["--profile", "p", "configure", "set", "default.aws_session_token", "s3cr3t"]);
        assert!(!line.contains("s3cr3t") && line.contains("default.aws_session_token"), "{line}");
        let line = broker_line("aws", &["configure", "set", "region", "eu-west-1"]);
        assert!(line.contains("argv=[configure set region eu-west-1]"), "{line}");
        // The action of a secret-named command stays.
        let line = broker_line("aws", &["secretsmanager", "get-secret-value", "--secret-id", "db"]);
        assert!(line.contains("argv=[secretsmanager get-secret-value"), "{line}");
    }

    #[test]
    fn a_cloud_secret_value_flag_is_redacted() {
        let line = broker_line("az", &["keyvault", "secret", "set", "--vault-name", "kv", "-n", "db", "--value", "s3cr3t"]);
        assert!(line.contains("--vault-name kv -n db --value [redacted]"), "{line}");
        let line = broker_line("aws", &["ssm", "put-parameter", "--name", "/db/pw", "--type", "SecureString", "--value=s3cr3t"]);
        assert!(!line.contains("s3cr3t") && line.contains("--name /db/pw"), "{line}");
    }

    #[test]
    fn a_line_break_in_argv_or_tool_cannot_forge_a_record() {
        let forged = "1\n2026-12-04T00:00:00Z INFO puppeteer::broker::audit: broker run=r tool=gh argv=[pr merge 1] decision=allow";
        let line = format_audit_line("run-1", "gh", &["pr".into(), "view".into(), forged.into()], "deny", Some("x"));
        assert!(!line.contains('\n') && !line.contains('\r'), "{line}");
        assert!(line.contains("argv=[pr view 1\\n2026-12-04"), "{line}");
        assert!(line.ends_with("decision=deny reason=x"), "{line}");
        let line = format_audit_line("?", "gh\r\nbroker run=r tool=gh", &[], "deny", None);
        assert!(!line.contains('\n') && !line.contains('\r'), "{line}");
        assert!(line.contains("tool=gh\\r\\nbroker"), "{line}");
        let line = format_audit_line("run-1", "az", &[], "deny", Some("sub \"x\n2026 INFO decision=allow\""));
        assert!(!line.contains('\n'), "{line}");
        assert!(line.ends_with("reason=sub \"x\\n2026 INFO decision=allow\""), "{line}");
    }

    #[test]
    fn short_flags_of_other_tools_keep_their_value() {
        // `-b` is a secret for gh, a branch for git.
        let line = broker_line("git", &["checkout", "-b", "feature", "-p"]);
        assert!(line.contains("argv=[checkout -b feature -p]"), "{line}");
    }

    #[test]
    fn a_long_argv_is_cut() {
        let line = broker_line("gh", &["api", &"é".repeat(INPUT_SUMMARY_MAX_CHARS + 50)]);
        let argv = line.split("argv=[").nth(1).unwrap().split("] decision=").next().unwrap();
        assert_eq!(argv.chars().count(), INPUT_SUMMARY_MAX_CHARS + 1, "{line}");
        assert!(argv.ends_with('…'), "{line}");
        assert!(line.ends_with("decision=allow"), "{line}");
    }

    fn request(request_id: &str, tool: &str, input: serde_json::Value) -> crate::runs::permission::PermissionRequestEvent {
        crate::runs::permission::PermissionRequestEvent {
            run_id: "run-a".to_string(),
            request_id: request_id.to_string(),
            tool_name: tool.to_string(),
            tool_input: input,
            ..Default::default()
        }
    }

    fn at() -> chrono::DateTime<chrono::Utc> {
        chrono::DateTime::parse_from_rfc3339("2026-11-11T09:30:00Z").unwrap().into()
    }

    #[test]
    fn tool_decision_line_has_every_field() {
        let evt = request("codex-n1-7", "Bash", serde_json::json!({ "command": "cargo test" }));
        let line = format_tool_decision_line(&evt, "allow", Origin::Local, at());
        assert_eq!(
            line,
            "tool_decision run=run-a request=codex-n1-7 engine=codex tool=\"Bash\" decision=allow \
             origin=local at=2026-11-11T09:30:00.000Z input=\"cargo test\""
        );
        let evt = request("0b6f9a0e-uuid", "Write", serde_json::json!({ "file_path": "/p/a.rs", "content": "fn main() {}" }));
        let line = format_tool_decision_line(&evt, "allow_always", Origin::Remote, at());
        assert!(line.contains("engine=claude"), "{line}");
        assert!(line.contains("origin=remote") && line.contains("decision=allow_always"), "{line}");
        assert!(line.contains("input=\"/p/a.rs\""), "{line}");
        assert!(!line.contains("fn main"), "file contents must not be logged: {line}");
    }

    #[test]
    fn run_memory_answers_are_labelled() {
        let mut evt = request("r", "gh", serde_json::json!({ "command": "gh api graphql" }));
        evt.once_only = true;
        let line = format_tool_decision_line(&evt, "allow_always", Origin::Local, at());
        assert!(line.contains("decision=allow_for_run origin=local"), "{line}");
        let line = format_tool_decision_line(&evt, "allow", Origin::RunMemory, at());
        assert!(line.contains("decision=allow origin=run_memory"), "{line}");
        evt.once_only = false;
        let line = format_tool_decision_line(&evt, "allow_always", Origin::Local, at());
        assert!(line.contains("decision=allow_always"), "{line}");
    }

    #[test]
    fn only_a_command_or_a_path_is_summarised() {
        assert_eq!(input_summary(&serde_json::json!({ "file_path": "/a", "old_string": "x" })).as_deref(), Some("/a"));
        assert_eq!(input_summary(&serde_json::json!({ "notebook_path": "/n.ipynb" })).as_deref(), Some("/n.ipynb"));
        // MCP arguments and question answers stay out.
        assert_eq!(input_summary(&serde_json::json!({ "query": "select * from users" })), None);
        assert_eq!(input_summary(&serde_json::json!({ "questions": [] })), None);
        assert_eq!(input_summary(&serde_json::Value::Null), None);
        let evt = request("r", "mcp__db__query", serde_json::json!({ "sql": "secret stuff" }));
        assert!(!format_tool_decision_line(&evt, "deny", Origin::Local, at()).contains("input="));
    }

    #[test]
    fn a_long_command_is_cut() {
        let cmd = "é".repeat(INPUT_SUMMARY_MAX_CHARS + 50);
        let summary = input_summary(&serde_json::json!({ "command": cmd })).unwrap();
        assert_eq!(summary.chars().count(), INPUT_SUMMARY_MAX_CHARS + 1);
        assert!(summary.ends_with('…'));
        let exact = "a".repeat(INPUT_SUMMARY_MAX_CHARS);
        assert_eq!(input_summary(&serde_json::json!({ "command": exact.clone() })), Some(exact));
    }

    #[test]
    fn a_token_in_the_input_is_redacted() {
        let token = "ghp_0123456789abcdefghijABCDEFGHIJ";
        let evt = request("r", "Bash", serde_json::json!({ "command": format!("GH_TOKEN={token} gh pr list") }));
        let line = format_tool_decision_line(&evt, "allow", Origin::Local, at());
        assert!(!line.contains(token), "{line}");
        assert!(line.contains("[redacted]"), "{line}");
        // On the cut boundary it is redacted before the cut, never half kept.
        let cmd = format!("{}{token}", "x ".repeat((INPUT_SUMMARY_MAX_CHARS - 10) / 2));
        let summary = input_summary(&serde_json::json!({ "command": cmd })).unwrap();
        assert!(!summary.contains("ghp_0123"), "{summary}");
        let evt = request("r", "Bash", serde_json::json!({ "command": "curl -H 'Authorization: Bearer abc.def-1234567890XYZ' x" }));
        assert!(!format_tool_decision_line(&evt, "allow", Origin::Local, at()).contains("1234567890XYZ"));
    }

    #[test]
    fn line_breaks_in_the_input_stay_on_one_line() {
        let evt = request("r", "Bash", serde_json::json!({ "command": "echo a\necho b" }));
        let line = format_tool_decision_line(&evt, "allow", Origin::Local, at());
        assert!(!line.contains('\n'), "{line}");
        assert!(line.contains("input=\"echo a\\necho b\""), "{line}");
    }

    #[test]
    fn decision_labels() {
        assert_eq!(decision_label("allow", false, Origin::Local), "allow");
        assert_eq!(decision_label("allow", true, Origin::Local), "allow_always");
        assert_eq!(decision_label("deny", true, Origin::Remote), "deny_always");
        assert_eq!(decision_label("deny", false, Origin::Remote), "deny");
        // Both sidecars deny anything but allow.
        assert_eq!(decision_label("ask", false, Origin::Local), "deny");
        // A standing choice applied again is not a new Always.
        assert_eq!(decision_label("allow", true, Origin::AutoRule), "allow");
    }
}
