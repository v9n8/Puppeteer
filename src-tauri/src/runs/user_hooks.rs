//! The user's own Claude Code hooks: every Claude run turns settings-file hooks
//! off (`disableAllHooks`, sidecar/run-settings.mjs), as a hook of type
//! `mcp_tool` would call an MCP tool past Puppeteer's guard. [`SETTING`]
//! (Settings › New sessions) blocks them by default; set to "false", [`ENV`]
//! tells the Claude sidecar to run the `type: "command"` hooks of the user
//! settings file itself, as SDK-host callbacks (sidecar/user-hooks.mjs), while
//! `disableAllHooks` stays on.
//!
//! Like `runs::verify_on_stop`, the row is read at spawn time: a change applies
//! from a session's next turn. The variable is removed when it does not apply,
//! so a value in the app's own environment (an app started from a Puppeteer
//! session) never reaches the sidecar. A side task (noTools) never runs them:
//! the sidecar skips it.
//!
//! The key is not portable: an imported "false" would widen what runs may do.

use tokio::process::Command;

use crate::db::Db;

/// Setting: "false" = run the user's command hooks; anything else = block them.
pub const SETTING: &str = "claude_block_user_hooks";
pub const ENV: &str = "PUPPETEER_RUN_USER_HOOKS";

/// No row, any value but "false" or a failed read = blocked, the behaviour
/// from before the setting existed.
async fn run_user_hooks(db: &Db) -> bool {
    sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = ?")
        .bind(SETTING)
        .fetch_optional(db)
        .await
        .unwrap_or_else(|e| {
            tracing::warn!(event = "user_hooks_read_failed", error = %e);
            None
        })
        .is_some_and(|v| v.trim() == "false")
}

/// Give a Claude turn's sidecar the flag, or remove it.
pub async fn apply(db: &Db, cmd: &mut Command) {
    if run_user_hooks(db).await {
        cmd.env(ENV, "1");
    } else {
        cmd.env_remove(ENV);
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

    /// The flag as the spawn would see it, from a command that already carries
    /// it, as one inherited from the app's own environment would:
    /// `Some("1")` = set, `None` = removed.
    async fn flag(db: &Db) -> Option<String> {
        let mut cmd = Command::new("x");
        cmd.env(ENV, "inherited");
        apply(db, &mut cmd).await;
        let (_, v) = cmd.as_std().get_envs().find(|(k, _)| *k == ENV).expect("set or removed");
        v.map(|v| v.to_string_lossy().into_owned())
    }

    #[tokio::test]
    async fn no_row_or_any_other_value_removes_the_flag() {
        let db = db().await;
        assert_eq!(flag(&db).await, None, "no row");
        for blocked in ["true", "", "no", " true ", "0", "False"] {
            set_setting(&db, SETTING, blocked).await.unwrap();
            assert_eq!(flag(&db).await, None, "{blocked:?}");
        }
    }

    #[tokio::test]
    async fn false_sets_the_flag() {
        let db = db().await;
        for run in ["false", " false "] {
            set_setting(&db, SETTING, run).await.unwrap();
            assert_eq!(flag(&db).await, Some("1".into()), "{run:?}");
        }
    }

    #[tokio::test]
    async fn a_failed_read_removes_the_flag() {
        let db = db().await;
        set_setting(&db, SETTING, "false").await.unwrap();
        sqlx::query("DROP TABLE settings").execute(&db).await.unwrap();
        assert_eq!(flag(&db).await, None);
    }

    #[tokio::test]
    async fn settings_show_blocking_on_until_turned_off() {
        use crate::commands::settings::read_settings;
        let db = db().await;
        assert_eq!(read_settings(&db).await.unwrap().claude_block_user_hooks, "true");
        set_setting(&db, SETTING, "false").await.unwrap();
        assert_eq!(read_settings(&db).await.unwrap().claude_block_user_hooks, "false");
    }

    #[test]
    fn the_key_is_not_portable() {
        assert!(!crate::commands::settings::is_portable_setting(SETTING));
    }

    #[test]
    fn the_remote_allow_list_does_not_name_the_key() {
        assert!(!include_str!("../remote/commands.rs").contains(SETTING));
    }

    fn section<'a>(src: &'a str, from: &str, to: &str) -> &'a str {
        let body = &src[src.find(from).unwrap()..];
        &body[..body.find(to).unwrap()]
    }

    /// The spawns need an AppHandle, so the source is checked for where the flag
    /// comes from: start, resume and the warm probe each apply it once, right
    /// after verify-on-stop on the Claude path; never on the Codex path.
    #[test]
    fn start_resume_and_the_warm_probe_apply_it_on_the_claude_path_only() {
        let start = include_str!("../commands/runs/start.rs").replace("\r\n", "\n");
        let resume = include_str!("../commands/runs/resume.rs").replace("\r\n", "\n");
        let call = "crate::runs::user_hooks::apply(";
        for (src, from, to, args) in [
            (&start, "pub(crate) async fn start_run_inner(", "\n}\n", "db, &mut cmd"),
            (&resume, "pub(crate) async fn resume_run_with(", "\n}\n", "db.inner(), &mut cmd"),
        ] {
            let body = section(src, from, to);
            assert_eq!(body.matches(call).count(), 1, "{from}: once");
            let claude = section(body, "crate::runs::verify_on_stop::apply(", "apply_claude_config_dir(&mut cmd,");
            assert!(claude.contains(&format!("{call}{args}).await;")), "{from}: not on the Claude path");
        }
        let probe = section(&resume, "async fn warm_spawn_env(", "\n}\n");
        assert_eq!(probe.matches(call).count(), 1, "the probe sets what the spawn sets");
        assert!(section(probe, "verify_on_stop::apply(db, &mut probe", "spawn_env_of(").contains(&format!("{call}db, &mut probe).await;")));
        assert!(!include_str!("codex_turn_env.rs").contains(call), "never on the Codex path");
        assert!(!start.contains(ENV) && !resume.contains(ENV), "set here only");
    }
}
