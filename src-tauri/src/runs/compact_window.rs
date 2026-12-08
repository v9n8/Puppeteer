//! The auto-compact ceiling of a Claude or a Codex turn: Claude Code compacts
//! the conversation once its context nears [`ENV`], so a lower ceiling stops a
//! long session from sending a very large context on every call. Calls above
//! 250k tokens were about 40% of the measured token use, and every compaction
//! was a manual one. A Codex turn gets the same value in [`CODEX_ENV`]
//! ([`apply_codex`]); its sidecar passes it as codex's
//! `model_auto_compact_token_limit`, which codex caps at 90% of the model's
//! window itself.
//!
//! Settings › New sessions picks the value. A machine that never picked one
//! (no `settings` row) gets [`DEFAULT`]: a 1M session then compacts near 370k
//! instead of near 1M. A saved "" is the "Off" choice (the CLI's own window)
//! and stays off. Like `runs::subagent_env`, every turn with tools, Claude or
//! Codex, started or resumed, gets the variable set or removed here, read at spawn
//! time: a change applies from the session's next turn. Removing it also keeps
//! a value in the app's own environment from reaching the CLI while off.
//!
//! The CLI takes a size such as `400k` or `400000` and clamps one outside its
//! range to the nearest bound, with its own warning. A value that is no size at
//! all is left out here and the run log says why ([`apply`]).
//!
//! Not for side tasks (`commands::translate`), the model check
//! (`commands::models`) or the `/usage` probe (`commands::stats`). The key is
//! portable and a Remote Control controller may set it: it lowers cost, it is
//! no safety limit.

use tokio::process::Command;

use crate::db::Db;

/// Setting: the ceiling, e.g. `400k`; "" = off (the env is removed).
pub const SETTING: &str = "claude_auto_compact_window";
pub const ENV: &str = "CLAUDE_CODE_AUTO_COMPACT_WINDOW";
/// The same ceiling for the Codex sidecar, as the raw size (`400k`).
pub const CODEX_ENV: &str = "PUPPETEER_CODEX_COMPACT_LIMIT";
/// The ceiling while [`SETTING`] has no row.
pub const DEFAULT: &str = "400k";

/// What a turn's sidecar gets.
#[derive(Debug, PartialEq, Eq)]
enum Decision {
    /// Off: the env is removed.
    Off,
    Set(String),
    /// Not a size: the env is removed and the run log says so.
    Ignored(String),
}

/// A whole number without a leading zero, with an optional `k` / `M` suffix.
fn is_size(value: &str) -> bool {
    let digits = value.strip_suffix(['k', 'K', 'm', 'M']).unwrap_or(value);
    !digits.is_empty() && !digits.starts_with('0') && digits.bytes().all(|b| b.is_ascii_digit())
}

/// `value` is the raw row: `None` = no row, `Some("")` = "Off" was picked.
fn decide(value: Option<&str>) -> Decision {
    match value.map(str::trim) {
        None => Decision::Set(DEFAULT.to_string()),
        Some("") => Decision::Off,
        Some(v) if is_size(v) => Decision::Set(v.to_string()),
        Some(v) => Decision::Ignored(v.to_string()),
    }
}

/// The raw row: `remote::get_setting` turns "" into `None`, which would read a
/// saved "Off" as "never picked". A failed read keeps the CLI's own window, so
/// it never switches a saved "Off" to the default.
async fn stored(db: &Db) -> Option<String> {
    sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = ?")
        .bind(SETTING)
        .fetch_optional(db)
        .await
        .unwrap_or_else(|e| {
            tracing::warn!(event = "compact_window_read_failed", error = %e);
            Some(String::new())
        })
}

/// Give a Claude turn's sidecar the ceiling; returns the run-log line to add
/// when the setting holds no size.
pub async fn apply(db: &Db, cmd: &mut Command) -> Option<String> {
    apply_as(db, cmd, ENV, "Claude Code uses its own window").await
}

/// [`apply`] for a Codex turn's sidecar: same rule, [`CODEX_ENV`], Codex wording.
pub async fn apply_codex(db: &Db, cmd: &mut Command) -> Option<String> {
    apply_as(db, cmd, CODEX_ENV, "Codex uses its own limit").await
}

/// `own`: what the engine does without a ceiling, for the run-log line.
async fn apply_as(db: &Db, cmd: &mut Command, env: &str, own: &str) -> Option<String> {
    match decide(stored(db).await.as_deref()) {
        Decision::Set(v) => {
            cmd.env(env, v);
            None
        }
        Decision::Off => {
            cmd.env_remove(env);
            None
        }
        Decision::Ignored(v) => {
            cmd.env_remove(env);
            // Debug quoting escapes a newline, so the value cannot fake a log line.
            let shown: String = v.chars().take(32).collect();
            Some(format!("[log:info] Auto-compact window {shown:?} is not a size such as 400k, so {own}.\n"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::settings::set_setting;

    async fn db() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        db
    }

    /// The variable as the spawn would see it: `Some(None)` = removed.
    fn env(cmd: &Command) -> Option<Option<String>> {
        cmd.as_std()
            .get_envs()
            .find(|(k, _)| *k == ENV)
            .map(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
    }

    /// A command that already carries a value, as one inherited from the app's
    /// own environment would.
    async fn spawn_env(db: &Db) -> (Command, Option<String>) {
        let mut cmd = Command::new("x");
        cmd.env(ENV, "123k");
        let note = apply(db, &mut cmd).await;
        (cmd, note)
    }

    /// No row = this machine never picked a ceiling: the default. A saved ""
    /// is the "Off" choice and stays off; the env is removed, so an inherited
    /// value never leaks.
    #[tokio::test]
    async fn no_row_gets_400k_and_a_saved_off_stays_off() {
        let db = db().await;
        let (cmd, note) = spawn_env(&db).await;
        assert_eq!(env(&cmd), Some(Some("400k".into())));
        assert_eq!(note, None);
        for off in ["", "  "] {
            set_setting(&db, SETTING, off).await.unwrap();
            let (cmd, note) = spawn_env(&db).await;
            assert_eq!(env(&cmd), Some(None), "{off:?}");
            assert_eq!(note, None);
        }
    }

    /// Settings shows what a turn gets: the default until a choice is saved,
    /// and a saved "Off" as "".
    #[tokio::test]
    async fn settings_show_the_default_until_a_choice_is_saved() {
        use crate::commands::settings::read_settings;
        let db = db().await;
        assert_eq!(read_settings(&db).await.unwrap().claude_auto_compact_window, "400k");
        for saved in ["", "350k"] {
            set_setting(&db, SETTING, saved).await.unwrap();
            assert_eq!(read_settings(&db).await.unwrap().claude_auto_compact_window, saved);
        }
    }

    #[tokio::test]
    async fn a_size_reaches_the_env_and_is_read_on_every_turn() {
        let db = db().await;
        set_setting(&db, SETTING, "400k").await.unwrap();
        let (cmd, note) = spawn_env(&db).await;
        assert_eq!(env(&cmd), Some(Some("400k".into())));
        assert_eq!(note, None);
        // Changed while the session runs: its next turn (a new sidecar) gets it.
        set_setting(&db, SETTING, "300000").await.unwrap();
        assert_eq!(env(&spawn_env(&db).await.0), Some(Some("300000".into())));
        set_setting(&db, SETTING, "").await.unwrap();
        assert_eq!(env(&spawn_env(&db).await.0), Some(None));
    }

    #[tokio::test]
    async fn a_value_that_is_no_size_is_left_out_with_a_log_line() {
        let db = db().await;
        for bad in ["abc", "0", "-5", "400kk", "04k", "k", "1.5M", "400 k"] {
            set_setting(&db, SETTING, bad).await.unwrap();
            let (cmd, note) = spawn_env(&db).await;
            assert_eq!(env(&cmd), Some(None), "{bad}");
            let note = note.unwrap_or_else(|| panic!("{bad}: no log line"));
            assert!(note.starts_with("[log:info] ") && note.ends_with('\n'), "{note}");
            assert!(note.contains(&format!("{bad:?}")), "{note}");
        }
        set_setting(&db, SETTING, "x\n[log:error] fake").await.unwrap();
        let note = spawn_env(&db).await.1.unwrap();
        assert_eq!(note.matches('\n').count(), 1, "one line: {note}");
    }

    #[test]
    fn sizes_take_a_k_or_m_suffix_and_surrounding_space() {
        for (value, want) in [("400k", "400k"), ("1M", "1M"), (" 300K ", "300K"), ("250000", "250000"), ("2m", "2m")] {
            assert_eq!(decide(Some(value)), Decision::Set(want.into()), "{value}");
        }
        assert_eq!(decide(None), Decision::Set("400k".into()));
        assert_eq!(decide(Some("")), Decision::Off);
        assert_eq!(decide(Some("   ")), Decision::Off);
    }

    #[test]
    fn the_key_is_portable_and_remote_may_set_it() {
        assert!(crate::commands::settings::is_portable_setting(SETTING));
        assert!(crate::remote::guard::remote_may_set_setting(SETTING));
    }

    fn section<'a>(src: &'a str, from: &str, to: &str) -> &'a str {
        let body = &src[src.find(from).unwrap()..];
        &body[..body.find(to).unwrap()]
    }

    /// The spawns need an AppHandle, so the source is checked: start and resume
    /// each apply the env once on the Claude path (between two lines only that
    /// path has) and once on the Codex path (through `runs::codex_turn_env`,
    /// between the Codex branch's first and last lines), and the start / resume
    /// log gets the note of either.
    #[test]
    fn start_and_resume_apply_it_on_both_paths() {
        let src = concat!(include_str!("../commands/runs/start.rs"), include_str!("../commands/runs/start_wiring.rs"), include_str!("../commands/runs/cancel.rs"), include_str!("../commands/runs/send.rs"), include_str!("../commands/runs/account.rs"), include_str!("../commands/runs/resume.rs"), include_str!("../commands/runs.rs")).replace("\r\n", "\n");
        let call = "crate::runs::compact_window::apply(";
        let codex_call = "crate::runs::codex_turn_env::apply(";
        for (from, to, logged, codex_from, codex_to, codex_logged) in [
            (
                "pub(crate) async fn start_run_inner(",
                "#[tauri::command]",
                "log_buf.lock().await.push_str(&note);",
                "// ---- Codex: drive the `codex app-server` sidecar",
                "let mut child = cmd",
                "log_buf.lock().await.push_str(&note);",
            ),
            // Its log buffer is made after the spawn: the note waits for it.
            (
                "pub(crate) async fn resume_run_with(",
                "\n}\n",
                "buf.push_str(compact_note.as_deref().unwrap_or_default());",
                "if let Some(codex) = &codex {",
                "} else {",
                "compact_note = crate::runs::codex_turn_env::apply(",
            ),
        ] {
            let body = section(&src, from, to);
            assert_eq!(body.matches(call).count(), 1, "{from}");
            let claude = section(body, "apply_claude_fallback_model(&mut cmd,", "crate::runs::verify_on_stop::apply(");
            assert!(claude.contains(call), "{from}: not on the Claude path");
            assert!(body.contains(logged), "{from}");
            assert_eq!(body.matches(codex_call).count(), 1, "{from}");
            let codex = section(body, codex_from, codex_to);
            assert!(codex.contains(codex_call) && codex.contains(codex_logged), "{from}: not on the Codex path");
        }
        let helper = include_str!("codex_turn_env.rs");
        assert!(helper.contains("crate::runs::compact_window::apply_codex(db, cmd).await"));
    }

    /// Side tasks, the model check and the `/usage` probe spawn on their own and
    /// never get the env.
    #[test]
    fn side_spawns_do_not_get_it() {
        for src in [
            include_str!("../commands/translate.rs"),
            include_str!("../commands/models.rs"),
            include_str!("../commands/stats.rs"),
        ] {
            assert!(!src.contains("compact_window") && !src.contains(ENV));
        }
    }
}
