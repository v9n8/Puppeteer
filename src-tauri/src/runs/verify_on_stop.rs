//! Verify before done (AC-24): [`ENV`] turns on the Claude sidecar's `Stop`
//! hook, or the Codex sidecar's verify round (`runs::codex_turn_env`), which
//! asks the agent once per turn to run the checks for files it changed before
//! it finishes.
//!
//! A turn whose reply nobody reads as it comes always gets it: a Conductor
//! worker's (its conductor takes the reply as the result) or an unattended one
//! (AC-23). A run somebody watches gets it only while [`SETTING`] is "true"
//! (UX-105, Settings › New sessions); no row is off, so such a run stays as it
//! was. Like `runs::compact_window`, the row is read at spawn time: a change
//! applies from a session's next turn. Both engines follow the same rule.
//!
//! [`UNWATCHED_ENV`] tells the sidecar the turn is a worker's or an unattended
//! one, so it asks for no next-prompt suggestion (UX-104): once a watched run
//! can opt into the hook, [`ENV`] no longer says that. Each variable is removed
//! when it does not apply, so a value in the app's own environment (an app
//! started from a Puppeteer session) never reaches the sidecar.
//! [`SUGGESTIONS_OFF_ENV`] turns the suggestion off for a watched run too
//! ([`SUGGESTIONS_SETTING`], on by default); it is in `warm_idle::SPAWN_ENV`,
//! so a parked process spawned with the other value is not reused. A side
//! chat's turn (`runs.side_of_run_id` set at spawn) always gets it, as its panel
//! draws no chip; the warm probe of that resume passes the same value.
//! [`NO_BACKGROUND_ENV`] is set for a side chat's turn only and removed for
//! every other spawn (Codex too); it is in `warm_idle::SPAWN_ENV`, so a side
//! chat's parked process is never adopted after "Open as new session".
//!
//! The key is portable. It costs at most one more round per turn that changed files.

use tokio::process::Command;

use crate::db::Db;

/// Setting: "true" = a watched run gets the reminder too; anything else = off.
pub const SETTING: &str = "claude_verify_on_stop_watched";
pub const ENV: &str = "PUPPETEER_VERIFY_ON_STOP";
/// Set for a worker's or an unattended turn only.
pub const UNWATCHED_ENV: &str = "PUPPETEER_UNWATCHED";
/// Setting: "false" = a watched Claude run asks for no next-prompt suggestion (AF-06);
/// no row or anything else = on, the behaviour from before the setting existed.
pub const SUGGESTIONS_SETTING: &str = "claude_prompt_suggestions";
/// Set when that setting is off; the sidecar then leaves `promptSuggestions` out.
pub const SUGGESTIONS_OFF_ENV: &str = "PUPPETEER_PROMPT_SUGGESTIONS_OFF";
/// Claude Code's own switch: the CLI then rejects `run_in_background` on Bash.
/// Set for a side chat's turn only; the side chat guidance stays for the tools
/// it does not block. The Claude sidecar also reads it to deny the tools that
/// wake a session (`sidecar/run-options.mjs` `disallowedToolsFor`): renaming or
/// dropping it changes both.
pub const NO_BACKGROUND_ENV: &str = "CLAUDE_CODE_DISABLE_BACKGROUND_TASKS";

/// Whether the row `key` holds `want`. No row or a failed read = no, so each
/// setting keeps the behaviour from before it existed.
async fn row_is(db: &Db, key: &str, want: &str) -> bool {
    sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = ?")
        .bind(key)
        .fetch_optional(db)
        .await
        .unwrap_or_else(|e| {
            tracing::warn!(event = "verify_on_stop_read_failed", key = %key, error = %e);
            None
        })
        .is_some_and(|v| v.trim() == want)
}

fn set_flag(cmd: &mut Command, key: &str, on: bool) {
    if on {
        cmd.env(key, "1");
    } else {
        cmd.env_remove(key);
    }
}

/// Give a turn's sidecar its flags. The rows are only read for a watched turn
/// (the suggestion row only when it is not a side chat's).
pub async fn apply(db: &Db, cmd: &mut Command, worker: bool, unattended: bool, side_chat: bool) {
    let unwatched = worker || unattended;
    set_flag(cmd, UNWATCHED_ENV, unwatched);
    set_flag(cmd, ENV, unwatched || row_is(db, SETTING, "true").await);
    // An unwatched turn asks for no suggestion anyway (`UNWATCHED_ENV`); a side
    // chat's panel shows no chip, so it never asks for one.
    set_flag(cmd, SUGGESTIONS_OFF_ENV, !unwatched && (side_chat || row_is(db, SUGGESTIONS_SETTING, "false").await));
    // A backgrounded wait on a main-session job keeps a side chat's turn alive; the
    // CLI enforces this whatever is left in context after a compaction.
    set_flag(cmd, NO_BACKGROUND_ENV, side_chat);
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

    /// `key` as the spawn would see it: `Some("1")` = set, `None` = removed.
    fn flag(cmd: &Command, key: &str) -> Option<String> {
        let (_, v) = cmd.as_std().get_envs().find(|(k, _)| *k == key).expect("set or removed");
        v.map(|v| v.to_string_lossy().into_owned())
    }

    /// (verify-on-stop, unwatched) for a turn, from a command that already
    /// carries both, as one inherited from the app's own environment would.
    async fn flags(db: &Db, worker: bool, unattended: bool) -> (Option<String>, Option<String>) {
        let mut cmd = Command::new("x");
        cmd.env(ENV, "inherited").env(UNWATCHED_ENV, "inherited");
        apply(db, &mut cmd, worker, unattended, false).await;
        (flag(&cmd, ENV), flag(&cmd, UNWATCHED_ENV))
    }

    fn one() -> Option<String> {
        Some("1".into())
    }

    #[tokio::test]
    async fn a_worker_or_an_unattended_turn_always_gets_both() {
        let db = db().await;
        for saved in [None, Some("false"), Some("true")] {
            if let Some(v) = saved {
                set_setting(&db, SETTING, v).await.unwrap();
            }
            for (worker, unattended) in [(true, false), (false, true), (true, true)] {
                assert_eq!(flags(&db, worker, unattended).await, (one(), one()), "{saved:?} {worker} {unattended}");
            }
        }
    }

    /// No row = off: a watched turn gets neither, as before UX-105.
    #[tokio::test]
    async fn a_watched_turn_gets_the_hook_only_with_the_setting_on() {
        let db = db().await;
        assert_eq!(flags(&db, false, false).await, (None, None));
        for off in ["false", "", "1", "yes"] {
            set_setting(&db, SETTING, off).await.unwrap();
            assert_eq!(flags(&db, false, false).await, (None, None), "{off:?}");
        }
        // Turned on while the session runs: its next turn (a new sidecar) gets it,
        // still marked as watched so the sidecar keeps the next-prompt chip.
        set_setting(&db, SETTING, "true").await.unwrap();
        assert_eq!(flags(&db, false, false).await, (one(), None));
        set_setting(&db, SETTING, " true ").await.unwrap();
        assert_eq!(flags(&db, false, false).await, (one(), None));
    }

    #[tokio::test]
    async fn settings_show_off_until_it_is_turned_on() {
        use crate::commands::settings::read_settings;
        let db = db().await;
        assert_eq!(read_settings(&db).await.unwrap().claude_verify_on_stop_watched, "false");
        set_setting(&db, SETTING, "true").await.unwrap();
        assert_eq!(read_settings(&db).await.unwrap().claude_verify_on_stop_watched, "true");
    }

    #[test]
    fn the_key_is_portable() {
        assert!(crate::commands::settings::is_portable_setting(SETTING));
    }

    /// The suggestion flag for a turn, from a command that already carries it.
    async fn suggestions_off(db: &Db, worker: bool, unattended: bool, side_chat: bool) -> Option<String> {
        let mut cmd = Command::new("x");
        cmd.env(SUGGESTIONS_OFF_ENV, "inherited");
        apply(db, &mut cmd, worker, unattended, side_chat).await;
        flag(&cmd, SUGGESTIONS_OFF_ENV)
    }

    /// No row = on, as before the setting existed. An unwatched turn asks for
    /// none anyway (`UNWATCHED_ENV`), so it never gets the flag.
    #[tokio::test]
    async fn a_watched_turn_drops_the_suggestion_only_with_the_setting_off() {
        let db = db().await;
        assert_eq!(suggestions_off(&db, false, false, false).await, None);
        set_setting(&db, SUGGESTIONS_SETTING, "true").await.unwrap();
        assert_eq!(suggestions_off(&db, false, false, false).await, None);
        for off in ["false", " false "] {
            set_setting(&db, SUGGESTIONS_SETTING, off).await.unwrap();
            assert_eq!(suggestions_off(&db, false, false, false).await, one(), "{off:?}");
            for (worker, unattended) in [(true, false), (false, true)] {
                assert_eq!(suggestions_off(&db, worker, unattended, false).await, None, "{worker} {unattended}");
            }
        }
    }

    /// A side chat's panel draws no chip, so its turn never asks for a
    /// suggestion, whatever the setting; an unwatched turn still relies on
    /// `UNWATCHED_ENV`, and any other watched turn follows the setting.
    #[tokio::test]
    async fn a_side_chat_turn_drops_the_suggestion_whatever_the_setting() {
        let db = db().await;
        for saved in [None, Some("true"), Some("false")] {
            if let Some(v) = saved {
                set_setting(&db, SUGGESTIONS_SETTING, v).await.unwrap();
            }
            assert_eq!(suggestions_off(&db, false, false, true).await, one(), "{saved:?}");
            for (worker, unattended) in [(true, false), (false, true)] {
                assert_eq!(suggestions_off(&db, worker, unattended, true).await, None, "{saved:?} {worker} {unattended}");
            }
            let main = if saved == Some("false") { one() } else { None };
            assert_eq!(suggestions_off(&db, false, false, false).await, main, "{saved:?}");
        }
    }

    /// A side chat's turn is blocked from backgrounding Bash whatever its role and
    /// the rows; every other turn has the variable removed, inherited or not.
    #[tokio::test]
    async fn a_side_chat_turn_blocks_background_tasks() {
        let db = db().await;
        for saved in [None, Some("true"), Some("false")] {
            if let Some(v) = saved {
                set_setting(&db, SUGGESTIONS_SETTING, v).await.unwrap();
                set_setting(&db, SETTING, v).await.unwrap();
            }
            for (worker, unattended) in [(false, false), (true, false), (false, true)] {
                for side_chat in [true, false] {
                    let mut cmd = Command::new("x");
                    cmd.env(NO_BACKGROUND_ENV, "inherited");
                    apply(&db, &mut cmd, worker, unattended, side_chat).await;
                    let want = if side_chat { one() } else { None };
                    assert_eq!(flag(&cmd, NO_BACKGROUND_ENV), want, "{saved:?} {worker} {unattended} {side_chat}");
                }
            }
        }
    }

    /// With suggestions off a side chat and a main turn set the same suggestion
    /// flag, so only the background switch tells their parked processes apart.
    #[tokio::test]
    async fn a_kept_side_chat_never_adopts_its_parked_process() {
        let db = db().await;
        set_setting(&db, SUGGESTIONS_SETTING, "false").await.unwrap();
        let mut hashes = Vec::new();
        for side_chat in [true, false] {
            let mut cmd = Command::new("x");
            apply(&db, &mut cmd, false, false, side_chat).await;
            hashes.push(crate::runs::warm_idle::spawn_env_of(&cmd));
        }
        assert_ne!(hashes[0], hashes[1]);
    }

    #[tokio::test]
    async fn the_suggestion_key_is_portable_and_on_by_default() {
        use crate::commands::settings::{is_portable_setting, read_settings};
        assert!(is_portable_setting(SUGGESTIONS_SETTING));
        let db = db().await;
        assert_eq!(read_settings(&db).await.unwrap().claude_prompt_suggestions, "true");
        set_setting(&db, SUGGESTIONS_SETTING, "false").await.unwrap();
        assert_eq!(read_settings(&db).await.unwrap().claude_prompt_suggestions, "false");
    }

    fn section<'a>(src: &'a str, from: &str, to: &str) -> &'a str {
        let body = &src[src.find(from).unwrap()..];
        &body[..body.find(to).unwrap()]
    }

    /// The spawns need an AppHandle, so the source is checked for where the
    /// flags come from: start and resume each apply them once on the Claude path
    /// and once on the Codex path (through `runs::codex_turn_env`), with the
    /// run's worker role; only a fresh start can be unattended (AC-23).
    #[test]
    fn start_and_resume_pass_the_flags_on_both_paths() {
        let src = concat!(include_str!("../commands/runs/start.rs"), include_str!("../commands/runs/start_wiring.rs"), include_str!("../commands/runs/cancel.rs"), include_str!("../commands/runs/send.rs"), include_str!("../commands/runs/account.rs"), include_str!("../commands/runs/resume.rs"), include_str!("../commands/runs/log_page.rs"), include_str!("../commands/runs/log_records.rs"), include_str!("../commands/runs/trash_ops.rs"), include_str!("../commands/runs.rs")).replace("\r\n", "\n");
        let call = "crate::runs::verify_on_stop::apply(";
        let codex_call = "crate::runs::codex_turn_env::apply(";
        // Only a resume can be a side chat's turn (a side chat is a fork the UI resumes);
        // the Codex helper also takes the run's project (its fallback model is checked
        // against its list) and has no suggestion to drop.
        for (from, to, args, codex_from, codex_to, codex_args) in [
            (
                "pub(crate) async fn start_run_inner(",
                "#[tauri::command]",
                "db, &mut cmd, is_worker, unattended.is_some(), false",
                "// ---- Codex: drive the `codex app-server` sidecar",
                "let mut child = cmd",
                "db, &mut cmd, &project_id, is_worker, unattended.is_some()",
            ),
            (
                "pub(crate) async fn resume_run_with(",
                "\n}\n",
                "db.inner(), &mut cmd, is_worker, false, side_chat",
                "if let Some(codex) = &codex {",
                "} else {",
                "db.inner(), &mut cmd, &project_id, is_worker, false",
            ),
        ] {
            let body = section(&src, from, to);
            assert!(body.contains("let is_worker = ") && body.contains("r.role,"), "{from}");
            assert_eq!(body.matches(call).count(), 1, "{from}: once on the Claude path");
            assert!(body.contains(&format!("{call}{args}).await;")), "{from}");
            let claude = section(body, "apply_claude_fallback_model(&mut cmd,", "apply_claude_config_dir(&mut cmd,");
            assert!(claude.contains(call), "{from}: not on the Claude path");
            assert_eq!(body.matches(codex_call).count(), 1, "{from}: once on the Codex path");
            let codex = section(body, codex_from, codex_to);
            assert!(codex.contains(&format!("{codex_call}{codex_args}).await")), "{from}: not on the Codex path");
        }
        // The side chat mark is read with the run and goes to the warm probe too, so
        // a side chat's parked process is still adopted (`warm_idle::SPAWN_ENV`).
        let resume = section(&src, "pub(crate) async fn resume_run_with(", "\n}\n");
        assert!(resume.contains("r.side_of_run_id") && resume.contains("let side_chat = row.get::<Option<String>, _>(\"side_of_run_id\").is_some();"));
        assert!(resume.contains("trust, side_chat).await"), "the probe gets the same value");
        let probe = section(&src, "async fn warm_spawn_env(", "\n}\n");
        assert!(probe.contains("side_chat: bool") && probe.contains("crate::runs::verify_on_stop::apply(db, &mut probe, false, false, side_chat).await;"));
        let helper = include_str!("codex_turn_env.rs");
        assert!(helper.contains("crate::runs::verify_on_stop::apply(db, cmd, worker, unattended, false).await;"));
        assert!(!src.contains(ENV) && !src.contains(UNWATCHED_ENV) && !src.contains(SUGGESTIONS_OFF_ENV) && !src.contains(NO_BACKGROUND_ENV), "set here only");
    }
}
