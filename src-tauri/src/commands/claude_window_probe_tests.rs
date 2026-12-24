//! The probe process: its env, its request, how its lines are read and when it is killed.
//! A fake `sh` script stands in for `context-probe.mjs`; the Claude CLI never runs here.

use super::*;
use std::collections::HashMap;
use std::ffi::OsString;
use std::time::Instant;

const OPUS: &str = "claude-opus-5-5";
const SONNET: &str = "claude-sonnet-5-5";

fn models() -> Vec<String> {
    vec![OPUS.to_string(), SONNET.to_string()]
}

#[test]
fn probe_lines_give_a_window_an_error_or_nothing() {
    let wanted = models();
    let read = |line: &str| read_probe_line(line, &wanted);
    let ok = format!(r#"{{"type":"_puppeteer_context_window","model":"{OPUS}","reported":"{OPUS}","maxTokens":1000000}}"#);
    assert_eq!(read(&ok), ProbeLine::Window(OPUS.into(), Ok(1_000_000)));
    let failed = format!(r#"{{"type":"_puppeteer_context_window","model":"{SONNET}","error":"not logged in"}}"#);
    assert_eq!(read(&failed), ProbeLine::Window(SONNET.into(), Err("not logged in".into())));
    for max in ["0", "-1", "1.5", "\"400000\"", "null", "9007199254740992"] {
        let line = format!(r#"{{"type":"_puppeteer_context_window","model":"{OPUS}","maxTokens":{max}}}"#);
        assert!(matches!(read(&line), ProbeLine::Window(ref m, Err(_)) if m == OPUS), "{max}");
    }
    let both = format!(r#"{{"type":"_puppeteer_context_window","model":"{OPUS}","maxTokens":5,"error":"late"}}"#);
    assert_eq!(read(&both), ProbeLine::Window(OPUS.into(), Err("late".into())));
    let long = format!(r#"{{"type":"_puppeteer_context_window","model":"{OPUS}","error":"{}"}}"#, "e".repeat(500));
    let ProbeLine::Window(_, Err(e)) = read(&long) else { panic!("not an error") };
    assert_eq!(e.chars().count(), 200);
    let error = r#"{"type":"_puppeteer_context_window_error","error":"models must be 1-8 strings"}"#;
    assert_eq!(read(error), ProbeLine::AllFailed("models must be 1-8 strings".into()));
    let other_model = r#"{"type":"_puppeteer_context_window","model":"claude-haiku-5","maxTokens":5}"#;
    for ignored in ["", "noise", "{", r#"{"type":"system"}"#, other_model] {
        assert_eq!(read(ignored), ProbeLine::Ignore, "{ignored}");
    }
}

fn envs(cmd: &tokio::process::Command) -> HashMap<OsString, Option<OsString>> {
    cmd.as_std().get_envs().map(|(k, v)| (k.to_owned(), v.map(ToOwned::to_owned))).collect()
}

#[test]
fn the_probe_command_scrubs_the_env_and_sets_only_the_account_dir() {
    let script = std::env::temp_dir().join("sidecar").join("context-probe.mjs");
    let cwd = std::env::temp_dir();
    // A dir that does not exist: `apply_claude_config_dir` links nothing into it.
    let acct = std::env::temp_dir().join(format!("puppeteer-no-acct-{}", uuid::Uuid::new_v4()));
    let cmd = probe_command("node", &script, "claude", &ConfigDir::Account(acct.clone()), &cwd);
    let std = cmd.as_std();
    assert_eq!(std.get_program(), "node");
    assert_eq!(std.get_args().collect::<Vec<_>>(), [script.as_os_str()]);
    assert_eq!(std.get_current_dir(), Some(cwd.as_path()));
    let env = envs(&cmd);
    for name in crate::runs::host_session_env::HOST_SESSION_ENV {
        assert_eq!(env.get(&OsString::from(name)), Some(&None), "{name}");
    }
    for name in ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "CLAUDE_CODE_OAUTH_TOKEN"] {
        assert_eq!(env.get(&OsString::from(name)), Some(&None), "{name}");
    }
    assert_eq!(env.get(&OsString::from("CLAUDE_CONFIG_DIR")), Some(&Some(acct.clone().into_os_string())));
    assert!(!acct.exists());
    // Nothing set but the account dir and the sidecar's own group flag.
    let set: Vec<_> = env.iter().filter(|(_, v)| v.is_some()).map(|(k, _)| k.to_str().unwrap()).collect();
    let mut expected = vec!["CLAUDE_CONFIG_DIR"];
    if cfg!(unix) {
        expected.push("PUPPETEER_OWN_PROCESS_GROUP");
    }
    let mut set = set;
    set.sort();
    assert_eq!(set, expected);

    // The default login: no config dir, the inherited auth left as the CLI would see it.
    let cmd = probe_command("node", &script, "/opt/claude", &ConfigDir::Default, &cwd);
    let env = envs(&cmd);
    assert_eq!(env.get(&OsString::from("CLAUDE_CONFIG_DIR")), None);
    assert_eq!(env.get(&OsString::from("ANTHROPIC_API_KEY")), None);
    assert_eq!(env.get(&OsString::from("PUPPETEER_CLAUDE_PATH")), Some(&Some(OsString::from("/opt/claude"))));
    // `~/.claude` while Puppeteer runs with another config dir: the inherited one is removed,
    // nothing is linked or set.
    let env = envs(&probe_command("node", &script, "claude", &ConfigDir::Home, &cwd));
    assert_eq!(env.get(&OsString::from("CLAUDE_CONFIG_DIR")), Some(&None));
    assert_eq!(env.get(&OsString::from("ANTHROPIC_API_KEY")), None);
    for claude in ["claude", " "] {
        let env = envs(&probe_command("node", &script, claude, &ConfigDir::Default, &cwd));
        assert_eq!(env.get(&OsString::from("PUPPETEER_CLAUDE_PATH")), None, "{claude:?}");
    }
}

#[tokio::test]
async fn without_the_app_the_real_probe_spawns_nothing() {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    let ask = ProbeAsk { db, config: ConfigDir::Default, models: models() };
    let answers = probe_cli(ask).await;
    assert_eq!(answers, [(OPUS.to_string(), Err("app not started".to_string())), (SONNET.to_string(), Err("app not started".to_string()))]);
}

#[cfg(unix)]
fn fake(script: &str) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new("sh");
    cmd.arg("-c").arg(script);
    cmd.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
    crate::runs::sidecar::detach_process_group(&mut cmd);
    cmd.kill_on_drop(true);
    cmd
}

#[cfg(unix)]
#[tokio::test]
async fn the_runner_writes_the_request_and_reads_each_model() {
    let dir = std::env::temp_dir().join(format!("puppeteer-claude-probe-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let seen = dir.join("stdin.txt");
    let script = format!(
        r#"head -n 1 > '{}'; printf '%s\n' 'noise' '{{"type":"_puppeteer_context_window","model":"{SONNET}","error":"no login"}}' '{{"type":"_puppeteer_context_window","model":"{OPUS}","reported":"{OPUS}","maxTokens":1000000}}'; sleep 30"#,
        seen.display()
    );
    let started = Instant::now();
    let answers = run_probe(fake(&script), &models(), Duration::from_secs(20)).await;
    assert_eq!(answers, [(OPUS.to_string(), Ok(1_000_000)), (SONNET.to_string(), Err("no login".to_string()))]);
    // Done at the last answer, not at the timeout.
    assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
    // One line, no `cwd`: the probe runs in the neutral dir it was started in.
    let request = std::fs::read_to_string(&seen).unwrap();
    assert!(request.ends_with('\n') && request.lines().count() == 1, "{request:?}");
    let request: Value = serde_json::from_str(&request).unwrap();
    assert_eq!(request, serde_json::json!({"type": "context_probe", "models": [OPUS, SONNET]}));

    // A refused request fails every model; an exit before answering leaves them unanswered.
    let refused = fake(r#"head -n 1 >/dev/null; echo '{"type":"_puppeteer_context_window_error","error":"bad request"}'; exit 2"#);
    let answers = run_probe(refused, &models(), Duration::from_secs(20)).await;
    assert!(answers.iter().all(|(_, r)| r == &Err("bad request".to_string())), "{answers:?}");
    let quiet = fake(&format!(r#"head -n 1 >/dev/null; echo '{{"type":"_puppeteer_context_window","model":"{OPUS}","maxTokens":5}}'"#));
    let answers = run_probe(quiet, &models(), Duration::from_secs(20)).await;
    assert_eq!(answers, [(OPUS.to_string(), Ok(5)), (SONNET.to_string(), Err("no answer".to_string()))]);
    // A node that cannot start.
    let mut missing = tokio::process::Command::new(dir.join("no-node"));
    missing.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped());
    let answers = run_probe(missing, &models(), Duration::from_secs(20)).await;
    assert!(answers.iter().all(|(_, r)| r.as_ref().is_err_and(|e| e.starts_with("spawn"))), "{answers:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[tokio::test]
async fn the_runner_kills_a_probe_past_its_timeout() {
    let dir = std::env::temp_dir().join(format!("puppeteer-claude-probe-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let pid_file = dir.join("pid");
    let script = format!("echo $$ > '{}'; sleep 30", pid_file.display());
    let started = Instant::now();
    let answers = run_probe(fake(&script), &[OPUS.to_string()], Duration::from_millis(500)).await;
    assert_eq!(answers, [(OPUS.to_string(), Err("timed out".to_string()))]);
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    // The probe's group is gone (an orphaned `sleep` may take a moment to be reaped).
    let pid: i32 = std::fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();
    let mut gone = false;
    for _ in 0..40 {
        gone = unsafe { libc::killpg(pid, 0) } != 0;
        if gone {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(gone, "group {pid} still alive");
    let _ = std::fs::remove_dir_all(&dir);
}
