//! What a Codex turn shares with a Claude turn, read at spawn: the
//! verify-on-stop flag (`runs::verify_on_stop`, the same rule: a worker's or an
//! unattended turn always, a watched one with the setting on) and the
//! auto-compact ceiling (`runs::compact_window`, in its Codex env). The Codex
//! sidecar turns them into its verify round and codex's compact limit. It also
//! gets the Codex fallback model (`runs::codex_fallback`). One call
//! per spawn keeps the start and resume paths of `commands::runs` short.

use tokio::process::Command;

use crate::db::Db;

/// Give a Codex turn's sidecar both (the fallback within `project_id`'s models);
/// returns the run-log line to add when the ceiling setting holds no size.
pub async fn apply(db: &Db, cmd: &mut Command, project_id: &str, worker: bool, unattended: bool) -> Option<String> {
    crate::runs::verify_on_stop::apply(db, cmd, worker, unattended, false).await;
    crate::runs::codex_fallback::apply(db, cmd, project_id).await;
    crate::runs::compact_window::apply_codex(db, cmd).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::settings::set_setting;
    use crate::runs::{codex_fallback, compact_window, verify_on_stop};

    async fn db() -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        db
    }

    /// `key` as the spawn would see it: `Some(None)` = removed, `None` = untouched.
    fn env(cmd: &Command, key: &str) -> Option<Option<String>> {
        cmd.as_std()
            .get_envs()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
    }

    /// A Codex spawn's (verify flag, ceiling, log line), from a command that
    /// already carries both, as one inherited from the app's own environment would.
    async fn spawn(db: &Db, worker: bool, unattended: bool) -> (Option<Option<String>>, Option<Option<String>>, Option<String>) {
        let mut cmd = Command::new("x");
        cmd.env(verify_on_stop::ENV, "inherited").env(compact_window::CODEX_ENV, "123k");
        let note = apply(db, &mut cmd, "p1", worker, unattended).await;
        (env(&cmd, verify_on_stop::ENV), env(&cmd, compact_window::CODEX_ENV), note)
    }

    fn set(v: &str) -> Option<Option<String>> {
        Some(Some(v.into()))
    }

    /// The verify flag follows the Claude table: a worker or an unattended turn
    /// always, a watched one only with the setting "true"; removed otherwise.
    #[tokio::test]
    async fn the_verify_flag_follows_the_claude_rule() {
        let db = db().await;
        assert_eq!(spawn(&db, false, false).await.0, Some(None), "no row: watched is off");
        for saved in [None, Some("false"), Some("true")] {
            if let Some(v) = saved {
                set_setting(&db, verify_on_stop::SETTING, v).await.unwrap();
            }
            for (worker, unattended) in [(true, false), (false, true), (true, true)] {
                assert_eq!(spawn(&db, worker, unattended).await.0, set("1"), "{saved:?} {worker} {unattended}");
            }
        }
        for off in ["false", "", "1", "yes"] {
            set_setting(&db, verify_on_stop::SETTING, off).await.unwrap();
            assert_eq!(spawn(&db, false, false).await.0, Some(None), "{off:?}");
        }
        for on in ["true", " true "] {
            set_setting(&db, verify_on_stop::SETTING, on).await.unwrap();
            assert_eq!(spawn(&db, false, false).await.0, set("1"), "{on:?}");
        }
    }

    /// The ceiling follows the Claude rule in the Codex env, raw (the sidecar
    /// converts it); Claude's own variable is left alone.
    #[tokio::test]
    async fn the_ceiling_reaches_the_codex_env() {
        let db = db().await;
        let (_, ceiling, note) = spawn(&db, false, false).await;
        assert_eq!((ceiling, note), (set("400k"), None), "no row: the default");
        set_setting(&db, compact_window::SETTING, "").await.unwrap();
        assert_eq!(spawn(&db, false, false).await.1, Some(None), "Off: removed");
        set_setting(&db, compact_window::SETTING, "300k").await.unwrap();
        assert_eq!(spawn(&db, false, false).await.1, set("300k"));
        set_setting(&db, compact_window::SETTING, "abc").await.unwrap();
        let (_, ceiling, note) = spawn(&db, false, false).await;
        assert_eq!(ceiling, Some(None), "not a size: removed");
        let note = note.expect("a log line");
        assert_eq!(
            note,
            "[log:info] Auto-compact window \"abc\" is not a size such as 400k, so Codex uses its own limit.\n"
        );
        let mut cmd = Command::new("x");
        apply(&db, &mut cmd, "p1", false, false).await;
        assert_eq!(env(&cmd, compact_window::ENV), None, "Claude's variable untouched");
    }

    /// Start and resume both spawn through here, so both get the fallback model.
    #[tokio::test]
    async fn the_fallback_model_reaches_the_codex_env() {
        let db = db().await;
        let mut cmd = Command::new("x");
        cmd.env(codex_fallback::ENV, "inherited");
        apply(&db, &mut cmd, "p1", false, false).await;
        assert_eq!(env(&cmd, codex_fallback::ENV), Some(None), "no row: removed");
        set_setting(&db, codex_fallback::SETTING, "gpt-5.1-codex-mini").await.unwrap();
        apply(&db, &mut cmd, "p1", false, false).await;
        assert_eq!(env(&cmd, codex_fallback::ENV), set("gpt-5.1-codex-mini"));
    }
}
