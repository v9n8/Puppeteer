//! UX-103: today's date and the git state, sent before the message of every
//! Claude and Codex turn as a `<current_state>` block.
//!
//! The sidecar runs the `claude_code` preset with `snapshot: true`: the system
//! prompt of a session's first turn, environment section included (date,
//! branch, `git status`, recent commits), is sent again on every later turn and
//! resume. A session opened yesterday, or before a commit or a branch switch,
//! would read the old state. This block is part of the message, not of the
//! system prompt, so it is fresh each turn and the prompt cache stays whole.
//!
//! Every Claude turn with tools, started or resumed, gets [`ENV`] set here; the
//! sidecar puts it before the first message unless that is a slash command or a
//! tool-less side task (`startQuery` in `sidecar/main.mjs`). Follow-ups, steers
//! and queued messages belong to the turn in flight and get none. Side tasks
//! (`commands::translate`) spawn on their own and never get it. A transcript
//! read back drops it (`conductor::strip_session_framing`).
//!
//! A Codex sidecar serves many turns, so an env set at spawn would go stale:
//! there the block rides each turn's `prompt` line instead ([`now`],
//! `runs::codex_turn_state`), with the same exceptions.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;
use crate::procs::HideConsole;

pub const ENV: &str = "PUPPETEER_TURN_STATE";
pub const OPEN: &str = "<current_state>";
pub const CLOSE: &str = "</current_state>";

/// For both git calls together: a huge repo or a hung git costs the turn at
/// most this, then the block carries the date alone.
const GIT_BUDGET: Duration = Duration::from_secs(3);
/// Changed paths listed; the rest are only counted.
const MAX_PATHS: usize = 30;
/// `log.showSignature` would run `gpg.program`.
const LOG_ARGS: [&str; 4] = ["log", "-5", "--no-show-signature", "--format=%h %s"];
/// Checking a submodule's work tree runs git in it under its own config and
/// filters, which [`safe_args`] does not reach. Its new commits still show.
const STATUS_ARGS: [&str; 4] = ["status", "--porcelain=v1", "--branch", "--ignore-submodules=dirty"];

/// What `git status` and `git log` said, as the block shows it.
#[derive(Debug, Default, PartialEq)]
pub struct GitState {
    /// `None`: HEAD is detached.
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub staged: Vec<String>,
    pub modified: Vec<String>,
    pub untracked: Vec<String>,
    /// `<sha> <subject>`, newest first.
    pub commits: Vec<String>,
}

/// Parse `git status --porcelain=v1 --branch`. `commits` stays empty.
pub fn parse_status(porcelain: &str) -> GitState {
    let mut state = GitState::default();
    for line in porcelain.lines() {
        if let Some(head) = line.strip_prefix("## ") {
            parse_head(head, &mut state);
            continue;
        }
        let (Some(code), Some(path)) = (line.get(..2), line.get(3..)) else { continue };
        let path = path.to_string();
        if code == "??" {
            state.untracked.push(path);
            continue;
        }
        let mut code = code.chars();
        let (x, y) = (code.next().unwrap_or(' '), code.next().unwrap_or(' '));
        if x != ' ' {
            state.staged.push(path.clone());
        }
        if y != ' ' {
            state.modified.push(path);
        }
    }
    state
}

/// `main...origin/main [ahead 1, behind 2]`, `main`, `HEAD (no branch)`,
/// `No commits yet on main` (older git: `Initial commit on main`).
fn parse_head(head: &str, state: &mut GitState) {
    if head.starts_with("HEAD (no branch)") {
        return;
    }
    let head = ["No commits yet on ", "Initial commit on "]
        .iter()
        .find_map(|p| head.strip_prefix(p))
        .unwrap_or(head);
    let (names, tracking) = match head.split_once(" [") {
        Some((names, rest)) => (names, rest.trim_end_matches(']')),
        None => (head, ""),
    };
    match names.split_once("...") {
        Some((branch, upstream)) => {
            state.branch = Some(branch.to_string());
            state.upstream = Some(upstream.to_string());
        }
        None => state.branch = Some(names.to_string()),
    }
    for part in tracking.split(", ") {
        if let Some(n) = part.strip_prefix("ahead ") {
            state.ahead = n.parse().unwrap_or(0);
        } else if let Some(n) = part.strip_prefix("behind ") {
            state.behind = n.parse().unwrap_or(0);
        }
    }
}

/// The block for `today` (e.g. `Wednesday, 02/12/2026 (GMT+7)`) and the git state;
/// `None`: not a git repo, git failed or ran out of time, so the date alone.
pub fn block(today: &str, git: Option<&GitState>) -> String {
    let mut out = format!("{OPEN}\nToday: {today}\n");
    if let Some(git) = git {
        out.push_str(&git_lines(git));
        out.push_str("This is a snapshot taken when the message was sent; re-run git before acting on exact state.\n");
    }
    out.push_str(CLOSE);
    out
}

fn git_lines(git: &GitState) -> String {
    let mut out = match &git.branch {
        Some(branch) => format!("Branch: {branch}"),
        None => match git.commits.first().and_then(|c| c.split(' ').next()) {
            Some(sha) => format!("HEAD detached at {sha} (no branch)"),
            None => "HEAD detached (no branch)".to_string(),
        },
    };
    match &git.upstream {
        Some(upstream) if git.ahead == 0 && git.behind == 0 => out.push_str(&format!(", up to date with {upstream}")),
        Some(upstream) => out.push_str(&format!(", ahead {} and behind {} of {upstream}", git.ahead, git.behind)),
        None if git.branch.is_some() => out.push_str(", no upstream"),
        None => {}
    }
    out.push('\n');
    let groups = [("Staged", &git.staged), ("Modified", &git.modified), ("Untracked", &git.untracked)];
    if groups.iter().all(|(_, paths)| paths.is_empty()) {
        out.push_str("Working tree: clean\n");
    }
    let mut room = MAX_PATHS;
    let mut more = 0;
    for (label, paths) in groups.into_iter().filter(|(_, paths)| !paths.is_empty()) {
        out.push_str(&format!("{label} ({}):\n", paths.len()));
        for path in paths.iter().take(room) {
            out.push_str(&format!("  {path}\n"));
        }
        more += paths.len().saturating_sub(room);
        room = room.saturating_sub(paths.len());
    }
    if more > 0 {
        out.push_str(&format!("  +{more} more\n"));
    }
    if !git.commits.is_empty() {
        out.push_str("Recent commits:\n");
        for commit in &git.commits {
            out.push_str(&format!("  {commit}\n"));
        }
    }
    out
}

/// [`crate::gitx::safe_config_args`] without blocking the runtime: the `-c`
/// arguments that keep the repo's own config (`core.fsmonitor`, its filter
/// drivers) from running a program before every turn. `None` when git could
/// not read the config or refused the repo (a filter it cannot turn off).
async fn safe_args(cwd: &Path) -> Option<Vec<String>> {
    let out = Command::new("git").hide_console()
        .arg("-C")
        .arg(cwd)
        .args(crate::gitx::FILTER_QUERY)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .ok()?;
    if out.status.code() != Some(0) {
        return None;
    }
    crate::gitx::config_overrides(&out.stdout).ok()
}

/// One git call: no optional locks (the user's index is not held), no prompt,
/// no network (status and log only), `safe` from [`safe_args`]. Killed when the
/// budget drops it.
async fn git(cwd: &Path, safe: &[String], args: &[&str]) -> Option<String> {
    let out = Command::new("git").hide_console()
        .args(safe)
        .arg("-C")
        .arg(cwd)
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The git state of `cwd`, or `None` when it is not a repo, its config cannot
/// be made safe, or git did not answer within `budget`. A repo with no commit
/// yet has an empty log.
pub async fn git_state(cwd: &Path, budget: Duration) -> Option<GitState> {
    let deadline = tokio::time::Instant::now() + budget;
    let both = async {
        let safe = safe_args(cwd).await?;
        Some(tokio::join!(git(cwd, &safe, &STATUS_ARGS), git(cwd, &safe, &LOG_ARGS)))
    };
    let (status, log) = tokio::time::timeout_at(deadline, both).await.ok()??;
    // `timeout_at` polls git before its deadline, so an answer landing on the timer's
    // tick past the deadline still comes back; drop it to keep to the budget.
    if tokio::time::Instant::now() >= deadline {
        return None;
    }
    let mut state = parse_status(&status?);
    state.commits = log.map(|l| l.lines().map(str::to_string).collect()).unwrap_or_default();
    Some(state)
}

/// `Wednesday, 02/12/2026 (GMT+7)`: the date as replies write it (UX-127)
/// and the machine's UTC offset, which the model needs to turn a UTC time
/// from a tool into the user's local time.
fn today_label(at: chrono::DateTime<chrono::FixedOffset>) -> String {
    let secs = at.offset().local_minus_utc();
    let sign = if secs < 0 { '-' } else { '+' };
    let (hours, minutes) = (secs.abs() / 3600, secs.abs() % 3600 / 60);
    let offset = match minutes {
        0 => format!("GMT{sign}{hours}"),
        _ => format!("GMT{sign}{hours}:{minutes:02}"),
    };
    format!("{} ({offset})", at.format("%A, %d/%m/%Y"))
}

/// The block, taken now in `cwd`.
pub async fn now(cwd: impl AsRef<Path>) -> String {
    let today = today_label(chrono::Local::now().fixed_offset());
    let git = git_state(cwd.as_ref(), GIT_BUDGET).await;
    block(&today, git.as_ref())
}

/// Set this turn's block on the sidecar's env, taken now in `cwd`.
pub async fn apply(cmd: &mut Command, cwd: impl AsRef<Path>) {
    cmd.env(ENV, now(cwd).await);
}

#[cfg(test)]
mod tests {
    use super::*;

    const TODAY: &str = "Wednesday, 02/12/2026 (GMT+7)";

    fn paths(prefix: &str, n: usize) -> Vec<String> {
        (0..n).map(|i| format!("{prefix}{i}.rs")).collect()
    }

    #[test]
    fn status_is_parsed_into_branch_upstream_and_paths() {
        let state = parse_status(
            "## main...origin/main [ahead 2, behind 1]\nM  staged.rs\n M edited.rs\nMM both.rs\n?? new.rs\nR  old.rs -> moved.rs\n",
        );
        assert_eq!(state.branch.as_deref(), Some("main"));
        assert_eq!(state.upstream.as_deref(), Some("origin/main"));
        assert_eq!((state.ahead, state.behind), (2, 1));
        assert_eq!(state.staged, ["staged.rs", "both.rs", "old.rs -> moved.rs"]);
        assert_eq!(state.modified, ["edited.rs", "both.rs"]);
        assert_eq!(state.untracked, ["new.rs"]);
        let plain = parse_status("## feature/x\n");
        assert_eq!((plain.branch.as_deref(), plain.upstream), (Some("feature/x"), None));
        assert_eq!(parse_status("## HEAD (no branch)\n").branch, None);
        assert_eq!(parse_status("## No commits yet on main\n").branch.as_deref(), Some("main"));
        assert_eq!(parse_status("## main...origin/main [gone]\n").upstream.as_deref(), Some("origin/main"));
    }

    #[test]
    fn a_clean_tree_with_an_upstream() {
        let git = GitState {
            branch: Some("main".into()),
            upstream: Some("origin/main".into()),
            commits: vec!["abc1234 Fix the login".into(), "def5678 Add tests".into()],
            ..Default::default()
        };
        assert_eq!(
            block(TODAY, Some(&git)),
            "<current_state>\nToday: Wednesday, 02/12/2026 (GMT+7)\nBranch: main, up to date with origin/main\n\
Working tree: clean\nRecent commits:\n  abc1234 Fix the login\n  def5678 Add tests\n\
This is a snapshot taken when the message was sent; re-run git before acting on exact state.\n</current_state>"
        );
    }

    #[test]
    fn a_dirty_tree_lists_thirty_paths_and_counts_the_rest() {
        let git = GitState {
            branch: Some("main".into()),
            upstream: Some("origin/main".into()),
            ahead: 3,
            staged: paths("s", 10),
            modified: paths("m", 15),
            untracked: paths("u", 12),
            ..Default::default()
        };
        let b = block(TODAY, Some(&git));
        assert!(b.contains("Branch: main, ahead 3 and behind 0 of origin/main\n"), "{b}");
        assert!(!b.contains("Working tree: clean"));
        assert!(b.contains("Staged (10):\n  s0.rs\n") && b.contains("Modified (15):\n") && b.contains("Untracked (12):\n"));
        assert!(b.contains("  u4.rs\n") && !b.contains("  u5.rs\n"), "{b}");
        assert_eq!(b.lines().filter(|l| l.starts_with("  ") && l.ends_with(".rs")).count(), 30);
        assert!(b.contains("  +7 more\n"), "{b}");
        assert!(!b.contains("Recent commits"));
    }

    #[test]
    fn a_detached_head_names_its_commit() {
        let git = GitState { commits: vec!["abc1234 Release 1.0".into()], ..Default::default() };
        assert!(block(TODAY, Some(&git)).contains("\nHEAD detached at abc1234 (no branch)\n"));
        assert!(block(TODAY, Some(&GitState::default())).contains("\nHEAD detached (no branch)\n"));
    }

    #[test]
    fn a_branch_without_upstream_says_so() {
        let git = GitState { branch: Some("spike".into()), ..Default::default() };
        let b = block(TODAY, Some(&git));
        assert!(b.contains("\nBranch: spike, no upstream\n") && b.contains("Working tree: clean"), "{b}");
    }

    fn at(offset_secs: i32) -> chrono::DateTime<chrono::FixedOffset> {
        use chrono::TimeZone;
        chrono::FixedOffset::east_opt(offset_secs).unwrap().with_ymd_and_hms(2026, 12, 2, 9, 5, 0).unwrap()
    }

    #[test]
    fn today_is_day_first_with_the_machine_offset() {
        assert_eq!(today_label(at(7 * 3600)), "Wednesday, 02/12/2026 (GMT+7)");
        assert_eq!(today_label(at(5 * 3600 + 1800)), "Wednesday, 02/12/2026 (GMT+5:30)");
        assert_eq!(today_label(at(-(3 * 3600 + 1800))), "Wednesday, 02/12/2026 (GMT-3:30)");
        assert_eq!(today_label(at(0)), "Wednesday, 02/12/2026 (GMT+0)");
    }

    #[test]
    fn no_repo_gives_the_date_alone() {
        assert_eq!(block(TODAY, None), "<current_state>\nToday: Wednesday, 02/12/2026 (GMT+7)\n</current_state>");
    }

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("puppeteer-state-{label}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn run_git(dir: &Path, args: &[&str]) {
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
            .args(args)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    }

    #[tokio::test]
    async fn a_real_repo_is_read_and_a_slow_git_gives_up() {
        let dir = temp_dir("repo");
        run_git(&dir, &["init", "-q", "-b", "main"]);
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        // No commit yet: a branch, no log.
        let fresh = git_state(&dir, GIT_BUDGET).await.unwrap();
        assert_eq!((fresh.branch.as_deref(), fresh.untracked.clone(), fresh.commits.len()), (Some("main"), vec!["a.txt".to_string()], 0));
        run_git(&dir, &["add", "a.txt"]);
        run_git(&dir, &["commit", "-q", "-m", "First commit"]);
        std::fs::write(dir.join("a.txt"), "b").unwrap();
        let state = git_state(&dir, GIT_BUDGET).await.unwrap();
        assert_eq!(state.modified, ["a.txt"]);
        assert_eq!(state.commits.len(), 1);
        assert!(state.commits[0].ends_with(" First commit"), "{:?}", state.commits);
        // Out of time: nothing, so the block falls back to the date.
        assert_eq!(git_state(&dir, Duration::ZERO).await, None);
        let not_repo = temp_dir("plain");
        assert_eq!(git_state(&not_repo, GIT_BUDGET).await, None);
        let mut cmd = Command::new("x");
        apply(&mut cmd, &not_repo).await;
        let value = cmd.as_std().get_envs().find(|(k, _)| *k == ENV).and_then(|(_, v)| v).unwrap();
        let value = value.to_string_lossy();
        assert!(value.starts_with("<current_state>\nToday: ") && value.lines().count() == 3, "{value}");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&not_repo);
    }

    fn section<'a>(src: &'a str, from: &str, to: &str) -> &'a str {
        let body = &src[src.find(from).unwrap()..];
        &body[..body.find(to).unwrap()]
    }

    /// As `runs::todo_tools`: start and resume each set it once, on the Claude
    /// path (between two lines only that path has).
    #[test]
    fn start_and_resume_set_it_on_the_claude_path() {
        let src = concat!(include_str!("../commands/runs/start.rs"), include_str!("../commands/runs/start_wiring.rs"), include_str!("../commands/runs/cancel.rs"), include_str!("../commands/runs/send.rs"), include_str!("../commands/runs/account.rs"), include_str!("../commands/runs/resume.rs"), include_str!("../commands/runs.rs")).replace("\r\n", "\n");
        let call = "crate::runs::current_state::apply(&mut cmd, &cwd).await;";
        for (from, to) in [
            ("pub(crate) async fn start_run_inner(", "#[tauri::command]"),
            ("pub(crate) async fn resume_run_with(", "\n}\n"),
        ] {
            let body = section(&src, from, to);
            assert_eq!(body.matches(call).count(), 1, "{from}");
            let claude = section(body, "apply_claude_fallback_model(&mut cmd,", "crate::runs::verify_on_stop::apply(");
            assert!(claude.contains(call), "{from}: not on the Claude path");
        }
    }
}
