//! Auto-update (`app.auto_update`) through Tauri's updater plugin.
//!
//! The release workflow publishes `latest.json` (version, package URL and its minisign
//! signature per platform, and the release notes under `puppeteer_notes`) next to the
//! packages; the endpoint is in `tauri.conf.json` (`plugins.updater`). The plugin's own JS
//! commands are not granted to any window (`capabilities/`), so these commands are the only
//! way in. All of them are local-only (`remote::guard`).
//!
//! The state lives in [`flow`], one for every window, sent on each change as [`STATE_EVENT`]:
//!
//! - `check_update`: asks the endpoint whether a newer release exists, with its notes
//!   ([`notes`]) and whether the user skipped it ([`SKIPPED_SETTING`]).
//! - `get_update_state`: the current state, nothing fetched.
//! - `start_update(version)`: the user agreed to `version`; checked again, then downloaded
//!   (the plugin checks the signature against `plugins.updater.pubkey`). macOS and Linux
//!   install it at once, then wait for a restart; Windows keeps the verified bytes, because
//!   its installer ends the process.
//! - `install_staged_update` (Windows) and `restart_after_update` (macOS, Linux): quit with
//!   the usual question and cleanup, then run the installer or restart into the new version
//!   (`procs::quit::handover`).
//! - `skip_update_version(version)`: the launch popup never offers that version again.
//!
//! None touches the network while the prop is off, nor while the build cannot update itself
//! ([`can_update`]).

pub mod flow;
pub mod notes;
pub mod relaunch;

use crate::db::Db;
use crate::features;
use crate::procs::quit::handover::{self, Handover};
use flow::{Checked, ErrorStage, Failure, HandoverHold, Release, UpdateFlow, UpdateState};
use semver::Version;
use std::future::Future;
use std::path::Path;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_updater::{Update, Updater, UpdaterExt};

/// Prop gating every check, download and install.
pub const FEATURE: &str = "app.auto_update";
/// The version the user skipped. Machine-local: not remote-settable, not in backups.
pub const SKIPPED_SETTING: &str = "update_skipped_version";
/// Sent to every window with the new [`UpdateState`].
pub const STATE_EVENT: &str = "update:state";

const CHECK_TIMEOUT: Duration = Duration::from_secs(20);

/// The managed flow, over the plugin's `Update`.
pub type AppUpdateFlow = UpdateFlow<Update>;

/// Whether `remote` is a newer release than `current`, by semver precedence:
/// build metadata (`+…`) never makes a release newer, and a pre-release ranks
/// below its release.
pub fn is_newer(current: &Version, remote: &Version) -> bool {
    remote.cmp_precedence(current).is_gt()
}

/// Whether this build can update itself: it has the key update signatures are
/// checked against (empty until the release signing key is set up), and on
/// macOS it runs from an app bundle. The plugin replaces the folder above the
/// executable's `Contents/MacOS`, or else the executable's own folder, which in
/// a dev build is `target/debug`.
pub fn can_update(pubkey: &str, exe: &Path) -> bool {
    !pubkey.trim().is_empty() && (!cfg!(target_os = "macos") || in_app_bundle(exe))
}

/// `…/<name>.app/Contents/MacOS/<binary>`.
fn in_app_bundle(exe: &Path) -> bool {
    let mut dirs = exe.ancestors().skip(1).filter_map(|p| p.file_name()).map(|n| n.to_string_lossy());
    dirs.next().as_deref() == Some("MacOS")
        && dirs.next().as_deref() == Some("Contents")
        && dirs.next().is_some_and(|n| n.ends_with(".app"))
}

/// `check_update` without the app. The prop first, then the build, then the flow's check
/// (none while a start runs): `fetch`, the only network access, runs last.
async fn check_with<R, F, Fut>(
    db: &Db,
    can_update: bool,
    flow: &UpdateFlow<R>,
    fetch: F,
    emit: &flow::Emit<'_>,
) -> Result<UpdateState, String>
where
    R: Release,
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<Checked<R>, String>>,
{
    features::require(db, FEATURE).await?;
    if !can_update {
        return Ok(flow.apply_check(Checked::Unsupported, emit));
    }
    flow.check(fetch, emit).await
}

/// `start_update` without the app. The prop first, as for a check: refused, not an error
/// state. Then the flow's re-check: the build, then the endpoint.
async fn start_with<R, F, Fut>(
    db: &Db,
    can_update: bool,
    flow: &UpdateFlow<R>,
    version: &str,
    fetch: F,
    emit: &flow::Emit<'_>,
) -> Result<UpdateState, String>
where
    R: Release,
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<Checked<R>, String>>,
{
    features::require(db, FEATURE).await?;
    let recheck = || async move {
        if !can_update {
            return Ok(Checked::Unsupported);
        }
        fetch().await
    };
    flow.start(version, recheck, emit).await
}

/// Install and reopen needs the prop and a staged package, held until the handover ends.
async fn ensure_staged<R: Release>(db: &Db, can_update: bool, flow: &UpdateFlow<R>) -> Result<HandoverHold<R>, String> {
    features::require(db, FEATURE).await?;
    if !can_update {
        return Err(flow::NOT_STAGED.into());
    }
    flow.hold_for_handover()
}

/// [`ensure_staged`], after a lost quit question: its stored handover still holds the package
/// and its answer never comes. `clear_stale` drops that handover (and with it the hold), so
/// this click holds again and asks again. A question still open keeps refusing.
async fn hold_for_install<R: Release>(
    db: &Db,
    can_update: bool,
    flow: &UpdateFlow<R>,
    clear_stale: impl FnOnce() -> bool,
) -> Result<HandoverHold<R>, String> {
    match ensure_staged(db, can_update, flow).await {
        Err(e) if e == flow::IN_PROGRESS && clear_stale() => ensure_staged(db, can_update, flow).await,
        held => held,
    }
}

/// Restart needs the prop and an installed update waiting.
async fn ensure_installed<R: Release>(db: &Db, can_update: bool, flow: &UpdateFlow<R>) -> Result<(), String> {
    features::require(db, FEATURE).await?;
    if can_update && flow.is_pending_restart() {
        Ok(())
    } else {
        Err(flow::NOT_INSTALLED.into())
    }
}

async fn skip_with<R: Release>(db: &Db, flow: &UpdateFlow<R>, version: &str, emit: &flow::Emit<'_>) -> Result<(), String> {
    Version::parse(version).map_err(|_| flow::BAD_VERSION.to_string())?;
    crate::commands::settings::set_setting(db, SKIPPED_SETTING, version).await?;
    flow.mark_skipped(version, emit);
    Ok(())
}

/// A read error counts as not skipped: the offer shows again rather than never.
async fn skipped_version(db: &Db) -> Option<String> {
    match sqlx::query_scalar("SELECT value FROM settings WHERE key = ?").bind(SKIPPED_SETTING).fetch_optional(db).await {
        Ok(value) => value,
        Err(e) => {
            tracing::warn!(event = "update_skip_read_failed", error = %e);
            None
        }
    }
}

fn this_build_can_update(app: &AppHandle) -> bool {
    let pubkey = app
        .config()
        .plugins
        .0
        .get("updater")
        .and_then(|u| u.get("pubkey"))
        .and_then(|k| k.as_str())
        .unwrap_or_default();
    std::env::current_exe().is_ok_and(|exe| can_update(pubkey, &exe))
}

fn updater(app: &AppHandle) -> Result<Updater, String> {
    app.updater_builder()
        .version_comparator(|current, release| is_newer(&current, &release.version))
        .timeout(CHECK_TIMEOUT)
        // Windows: right before the installer takes over, whose `exit(0)` skips
        // `RunEvent::Exit`. The quit question and the process cleanup already ran in the
        // handover, before `install`.
        .on_before_exit(crate::remote::upload::abort_all_writes)
        .build()
        .map_err(|e| e.to_string())
}

/// The stage a plugin download error belongs to: the signature check, else the download.
fn error_stage(e: &tauri_plugin_updater::Error) -> ErrorStage {
    use tauri_plugin_updater::Error as E;
    match e {
        E::Minisign(_) | E::Base64(_) | E::SignatureUtf8(_) | E::SignedVersionMismatch { .. } | E::MissingSignedVersion => {
            ErrorStage::Signature
        }
        _ => ErrorStage::Download,
    }
}

impl Release for Update {
    fn fetch_package<'a>(
        &'a self,
        on_chunk: &'a mut (dyn FnMut(usize, Option<u64>) + Send),
    ) -> impl Future<Output = Result<Vec<u8>, Failure>> + Send + 'a {
        async move {
            self.download(|bytes, total| on_chunk(bytes, total), || {})
                .await
                .map_err(|e| Failure { stage: error_stage(&e), message: e.to_string() })
        }
    }

    fn install_package(&self, bytes: &[u8]) -> Result<(), String> {
        self.install(bytes).map_err(|e| e.to_string())
    }
}

/// One request to the endpoint, with the offer's notes and skip flag.
async fn fetch(app: &AppHandle, db: &Db) -> Result<Checked<Update>, String> {
    let Some(update) = updater(app)?.check().await.map_err(|e| e.to_string())? else {
        return Ok(Checked::UpToDate);
    };
    let skipped = flow::is_skipped(&update.version, skipped_version(db).await.as_deref());
    Ok(Checked::Available {
        version: update.version.clone(),
        current_version: update.current_version.clone(),
        notes: notes::notes_from_manifest(&update.raw_json),
        skipped,
        release: update,
    })
}

fn emitter(app: &AppHandle) -> impl Fn(&UpdateState) + Send + Sync + '_ {
    move |state| {
        if let Err(e) = app.emit(STATE_EVENT, state) {
            tracing::warn!(event = "update_state_emit_failed", error = %e);
        }
    }
}

/// Quit with the usual question, then run `h` (`procs::quit::handover`).
async fn hand_over(app: &AppHandle, h: Handover) -> Result<(), String> {
    let app = app.clone();
    tokio::task::spawn_blocking(move || {
        handover::request_handover(&app, h);
    })
    .await
    .map_err(|e| e.to_string())
}

/// The Windows handover, after the cleanup: run the staged installer. On success the
/// plugin exits the process; on failure the app keeps running with the bytes kept.
fn install_staged_now(app: &AppHandle) {
    if let Err(e) = app.state::<AppUpdateFlow>().install_staged(&emitter(app)) {
        tracing::warn!(event = "update_installer_launch_failed", error = %e);
        handover::reopen_after_failed_handover(app);
    }
}

#[tauri::command]
pub async fn check_update(app: AppHandle, db: State<'_, Db>, flow: State<'_, AppUpdateFlow>) -> Result<UpdateState, String> {
    let emit = emitter(&app);
    check_with(db.inner(), this_build_can_update(&app), flow.inner(), || fetch(&app, db.inner()), &emit).await
}

#[tauri::command]
pub fn get_update_state(flow: State<'_, AppUpdateFlow>) -> UpdateState {
    flow.state()
}

#[tauri::command]
pub async fn start_update(
    app: AppHandle,
    db: State<'_, Db>,
    flow: State<'_, AppUpdateFlow>,
    version: String,
) -> Result<UpdateState, String> {
    let emit = emitter(&app);
    start_with(db.inner(), this_build_can_update(&app), flow.inner(), &version, || fetch(&app, db.inner()), &emit).await
}

/// Windows: quit (question, cleanup), then run the staged installer. Returns when the
/// question is open or the launch failed; a launched installer ends the process.
#[tauri::command]
pub async fn install_staged_update(
    app: AppHandle,
    db: State<'_, Db>,
    flow: State<'_, AppUpdateFlow>,
) -> Result<UpdateState, String> {
    let hold = hold_for_install(db.inner(), this_build_can_update(&app), flow.inner(), || handover::clear_stale(&app)).await?;
    hand_over(
        &app,
        Box::new(move |app: &AppHandle| {
            install_staged_now(app);
            drop(hold);
        }),
    )
    .await?;
    Ok(flow.state())
}

/// macOS / Linux: quit (question, cleanup), then start the installed version
/// ([`relaunch::restart`]): macOS through LaunchServices once this process ended, so the new
/// window comes to the front; Linux through `request_restart`. Both exit through
/// `RunEvent::Exit`, so the plugins and `on_exit` clean up before the new process starts.
#[tauri::command]
pub async fn restart_after_update(
    app: AppHandle,
    db: State<'_, Db>,
    flow: State<'_, AppUpdateFlow>,
) -> Result<UpdateState, String> {
    ensure_installed(db.inner(), this_build_can_update(&app), flow.inner()).await?;
    hand_over(&app, Box::new(|app: &AppHandle| relaunch::restart(app))).await?;
    Ok(flow.state())
}

#[tauri::command]
pub async fn skip_update_version(
    app: AppHandle,
    db: State<'_, Db>,
    flow: State<'_, AppUpdateFlow>,
    version: String,
) -> Result<(), String> {
    skip_with(db.inner(), flow.inner(), &version, &emitter(&app)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::flow::UpdatePhase;
    use std::sync::atomic::{AtomicUsize, Ordering};

    async fn db_with(pairs: &[(&str, &str)]) -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        for (key, value) in pairs {
            crate::commands::settings::set_setting(&db, key, value).await.unwrap();
        }
        db
    }

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    /// A package that downloads and installs at once.
    #[derive(Clone)]
    struct Pkg;

    impl Release for Pkg {
        fn fetch_package<'a>(
            &'a self,
            on_chunk: &'a mut (dyn FnMut(usize, Option<u64>) + Send),
        ) -> impl Future<Output = Result<Vec<u8>, Failure>> + Send + 'a {
            async move {
                on_chunk(3, Some(3));
                Ok(b"pkg".to_vec())
            }
        }

        fn install_package(&self, _bytes: &[u8]) -> Result<(), String> {
            Ok(())
        }
    }

    fn offer(version: &str, skipped: bool) -> Checked<Pkg> {
        Checked::Available { version: version.into(), current_version: "2.3.0".into(), notes: None, skipped, release: Pkg }
    }

    fn quiet() -> impl Fn(&UpdateState) + Send + Sync {
        |_| {}
    }

    #[test]
    fn newer_follows_semver_precedence() {
        assert!(is_newer(&v("0.13.0"), &v("0.13.1")));
        assert!(is_newer(&v("0.13.9"), &v("0.14.0")));
        assert!(is_newer(&v("0.9.0"), &v("0.10.0")), "numeric, not text");
        assert!(is_newer(&v("0.99.99"), &v("1.0.0")));
        assert!(!is_newer(&v("0.13.0"), &v("0.13.0")));
        assert!(!is_newer(&v("0.14.0"), &v("0.13.9")), "no downgrade");
        assert!(!is_newer(&v("0.13.0"), &v("0.13.0+build.7")), "build metadata is not a release");
        assert!(is_newer(&v("0.13.0"), &v("0.14.0-rc.1")));
        assert!(!is_newer(&v("0.14.0"), &v("0.14.0-rc.1")), "a pre-release is older than its release");
        assert!(is_newer(&v("0.14.0-rc.1"), &v("0.14.0")));
    }

    #[test]
    fn only_a_keyed_build_from_an_app_bundle_can_update() {
        let bundled = Path::new("/Applications/Puppeteer.app/Contents/MacOS/puppeteer");
        let dev = Path::new("/repo/src-tauri/target/debug/puppeteer");
        assert!(!can_update("", bundled));
        assert!(!can_update("  \n", bundled));
        assert!(can_update("dW50cnVzdGVk", bundled));
        assert_eq!(can_update("dW50cnVzdGVk", dev), !cfg!(target_os = "macos"));

        assert!(in_app_bundle(bundled));
        assert!(in_app_bundle(Path::new("/Users/me/Apps/Puppeteer 2.app/Contents/MacOS/puppeteer")));
        for exe in [dev, Path::new("/x/Contents/MacOS/puppeteer"), Path::new("/x.app/MacOS/puppeteer"), Path::new("puppeteer")] {
            assert!(!in_app_bundle(exe), "{}", exe.display());
        }
    }

    /// Prop off: every check, download and install is refused before any network access.
    #[tokio::test]
    async fn the_prop_off_refuses_every_action_before_any_fetch() {
        let fetched = AtomicUsize::new(0);
        let fetch = || async {
            fetched.fetch_add(1, Ordering::SeqCst);
            Ok(offer("2.4.0", false))
        };
        let off = Err(format!("feature_disabled: {FEATURE}"));
        for prop in ["feature.app.auto_update", "feature.app"] {
            let db = db_with(&[(prop, "false")]).await;
            let flow = UpdateFlow::<Pkg>::new(false);
            assert_eq!(check_with(&db, true, &flow, fetch, &quiet()).await, off, "{prop}");
            assert_eq!(start_with(&db, true, &flow, "2.4.0", fetch, &quiet()).await, off, "{prop}");
            assert_eq!(ensure_staged(&db, true, &flow).await.map(drop), off.clone().map(|_| ()), "{prop}");
            assert_eq!(ensure_installed(&db, true, &flow).await, off.clone().map(|_| ()), "{prop}");
            assert_eq!(flow.state().phase, UpdatePhase::Idle, "{prop}: no state to show");
        }
        assert_eq!(fetched.load(Ordering::SeqCst), 0);

        // On by default.
        let db = db_with(&[]).await;
        let flow = UpdateFlow::<Pkg>::new(false);
        let state = check_with(&db, true, &flow, fetch, &quiet()).await.unwrap();
        assert!(matches!(state.phase, UpdatePhase::Available { .. }));
        assert_eq!(fetched.load(Ordering::SeqCst), 1);
    }

    /// A build that cannot update itself says `unsupported` and fetches nothing.
    #[tokio::test]
    async fn an_unsupported_build_fetches_nothing() {
        let fetched = AtomicUsize::new(0);
        let fetch = || async {
            fetched.fetch_add(1, Ordering::SeqCst);
            Ok(offer("2.4.0", false))
        };
        let db = db_with(&[]).await;
        let flow = UpdateFlow::<Pkg>::new(false);
        assert_eq!(check_with(&db, false, &flow, fetch, &quiet()).await.unwrap().phase, UpdatePhase::Unsupported);
        assert_eq!(start_with(&db, false, &flow, "2.4.0", fetch, &quiet()).await.unwrap().phase, UpdatePhase::Unsupported);
        assert_eq!(ensure_staged(&db, false, &flow).await.map(drop), Err(flow::NOT_STAGED.to_string()));
        assert_eq!(ensure_installed(&db, false, &flow).await, Err(flow::NOT_INSTALLED.to_string()));
        assert_eq!(fetched.load(Ordering::SeqCst), 0);
    }

    /// Install and reopen needs a staged package; restart needs an installed update.
    #[tokio::test]
    async fn install_and_restart_need_their_state() {
        let db = db_with(&[]).await;
        let fetch = || async { Ok(offer("2.4.0", false)) };

        let windows = UpdateFlow::<Pkg>::new(true);
        assert_eq!(ensure_staged(&db, true, &windows).await.map(drop), Err(flow::NOT_STAGED.to_string()));
        start_with(&db, true, &windows, "2.4.0", fetch, &quiet()).await.unwrap();
        let hold = ensure_staged(&db, true, &windows).await.unwrap();
        assert_eq!(ensure_staged(&db, true, &windows).await.map(drop), Err(flow::IN_PROGRESS.to_string()), "one at a time");
        drop(hold);
        assert_eq!(ensure_staged(&db, true, &windows).await.map(drop), Ok(()));
        assert_eq!(ensure_installed(&db, true, &windows).await, Err(flow::NOT_INSTALLED.to_string()));

        let posix = UpdateFlow::<Pkg>::new(false);
        assert_eq!(ensure_installed(&db, true, &posix).await, Err(flow::NOT_INSTALLED.to_string()));
        start_with(&db, true, &posix, "2.4.0", fetch, &quiet()).await.unwrap();
        assert_eq!(ensure_installed(&db, true, &posix).await, Ok(()));
        assert_eq!(ensure_staged(&db, true, &posix).await.map(drop), Err(flow::NOT_STAGED.to_string()));
    }

    /// A lost quit question leaves its handover, and the hold inside it, stored. While the
    /// question is open a new click is refused; once it is lost, the click drops the old
    /// handover and holds again, so the question is asked again.
    #[tokio::test]
    async fn a_lost_question_releases_the_hold_for_a_new_install() {
        let db = db_with(&[]).await;
        let flow = UpdateFlow::<Pkg>::new(true);
        start_with(&db, true, &flow, "2.4.0", || async { Ok(offer("2.4.0", false)) }, &quiet()).await.unwrap();
        let mut stored = Some(hold_for_install(&db, true, &flow, || unreachable!("nothing held yet")).await.unwrap());

        let open = hold_for_install(&db, true, &flow, || false).await;
        assert_eq!(open.map(drop), Err(flow::IN_PROGRESS.to_string()), "the question is still open");
        assert!(stored.is_some());

        let again = hold_for_install(&db, true, &flow, || stored.take().is_some()).await;
        assert!(again.is_ok(), "the stale handover is dropped and the package held again");
        assert!(stored.is_none());
        assert!(flow.has_staged());
        assert_eq!(hold_for_install(&db, true, &flow, || false).await.map(drop), Err(flow::IN_PROGRESS.to_string()), "one at a time");
    }

    /// Skip stores the version on this machine; the next run's check reads it back.
    #[tokio::test]
    async fn skip_stores_a_semver_version_only() {
        let db = db_with(&[]).await;
        let flow = UpdateFlow::<Pkg>::new(false);
        flow.apply_check(offer("2.4.0", false), &quiet());
        for bad in ["", "latest", "2.4", "<b>2.4.0</b>"] {
            assert_eq!(skip_with(&db, &flow, bad, &quiet()).await, Err(flow::BAD_VERSION.to_string()), "{bad}");
        }
        assert_eq!(skipped_version(&db).await, None);

        skip_with(&db, &flow, "2.4.0", &quiet()).await.unwrap();
        assert_eq!(skipped_version(&db).await.as_deref(), Some("2.4.0"));
        assert!(matches!(flow.state().phase, UpdatePhase::Available { skipped: true, .. }));

        // Next launch: the stored value marks the same offer skipped, not a newer one.
        let stored = skipped_version(&db).await;
        assert!(flow::is_skipped("2.4.0", stored.as_deref()));
        assert!(!flow::is_skipped("2.5.0", stored.as_deref()));
    }

    #[test]
    fn signature_errors_are_the_signature_stage() {
        use tauri_plugin_updater::Error as E;
        for e in [
            E::SignatureUtf8("x".into()),
            E::SignedVersionMismatch { signed: "2.4.0".into(), announced: "2.5.0".into() },
            E::MissingSignedVersion,
            E::Base64(base64::DecodeError::InvalidLength(3)),
        ] {
            assert_eq!(error_stage(&e), ErrorStage::Signature, "{e}");
        }
        for e in [E::Network("Download request failed with status: 404".into()), E::ReleaseNotFound, E::TempDirNotFound] {
            assert_eq!(error_stage(&e), ErrorStage::Download, "{e}");
        }
    }

    /// The plugin reads this block at startup and refuses to load without it;
    /// the release workflow reads the pubkey from it too.
    #[test]
    fn the_updater_config_parses() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
        let updater = &conf["plugins"]["updater"];
        assert!(updater["pubkey"].is_string());
        let config: tauri_plugin_updater::Config = serde_json::from_value(updater.clone()).unwrap();
        assert!(!config.endpoints.is_empty());
        assert!(config.endpoints.iter().all(|u| u.scheme() == "https" && u.path().ends_with("/latest.json")));
    }
}
