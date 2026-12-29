mod asset_scope;
mod aws_sandbox;
mod azure_sandbox;
mod clock;
mod commands;
mod conductor;
mod config_health;
mod data_root;
mod db;
mod db_slow;
mod db_snapshot;
mod features;
mod github;
mod github_mentions;
mod gitlab;
mod gitx;
mod handlers;
mod home;
mod impact;
mod import;
mod inbox_api;
mod item_links;
#[cfg(test)]
mod keychain_guard_tests;
mod lifecycle;
#[cfg(test)]
mod log_capture;
mod log_level;
mod mcp_discovery;
mod model_policy;
mod nav_guard;
mod note_work;
mod panic_log;
mod pr_inbox;
mod procs;
mod remote;
mod runs;
mod schedules;
mod secret_paths;
mod secret_vault;
mod secrets;
mod slack_threads;
mod startup_error;
mod startup_timing;
mod storage_cleanup;
#[cfg(test)]
mod test_sources;
mod trash_kinds;
mod webkit_env;

use commands::file_tree_watcher::FileTreeWatchers;
use commands::translate::TranslateState;
use remote::RemoteState;
use runs::broker::approver::ModalApproverResolver;
use runs::broker::{start_broker, ApproverResolver, BrokerConfig};
use runs::{new_broker_approvals, new_broker_runs, new_registry, RunRegistry};
use std::sync::Arc;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    webkit_env::apply();
    runs::sidecar_path::drop_inherited_env();
    let builder = tauri::Builder::default()
        // MUST be the first plugin: a second launch of the same build hands its
        // args to the running instance and exits, instead of starting a rival
        // process that would steal the broker's fixed Unix socket (start_broker
        // unlinks + rebinds the same path), stranding the live runs' shims. (On
        // Windows the rival would instead fail to create the broker's pipe.)
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            use tauri::Manager;
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                if let Err(error) = w.show() {
                    tracing::warn!(event = "single_instance_show_failed", %error);
                }
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(nav_guard::plugin())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        // Reached only through commands::updates (no window is granted its commands).
        .plugin(tauri_plugin_updater::Builder::new().build())
        // The menu itself is installed by the frontend (see `set_app_menu`), so
        // its labels follow the app language; this only routes clicks back.
        .on_menu_event(commands::app_menu::on_menu_event)
        .manage(commands::app_menu::AppMenuState::default())
        .manage(lifecycle::LifecycleState::default())
        .manage(runs::slash_title::SlashTitleState::default())
        .manage(commands::mcp_setup::McpSetupState::default())
        // Update state for every window; Windows stages the verified package instead of installing.
        .manage(commands::updates::AppUpdateFlow::new(cfg!(windows)))
        .setup(|app| {
            use tauri::Manager;
            let app_started = std::time::SystemTime::now();
            let setup_started = std::time::Instant::now();
            // Before the log exists (it is written into this folder): the dialog is the only report.
            // Not `Err`: `.build(..).expect(..)` would panic before the dialog shows.
            let app_data_dir = match data_root::init(app.handle()) {
                Ok(dir) => dir,
                Err(e) => {
                    let text = startup_error::data_folder_message(&e, None);
                    startup_error::show_and_exit(app.handle(), startup_error::DATA_FOLDER, text);
                    return Ok(());
                }
            };
            for dir in [app_data_dir.join("skills"), app_data_dir.join("rules")] {
                if let Err(e) = std::fs::create_dir_all(&dir) {
                    let text = startup_error::data_folder_message(&e.to_string(), Some(&dir));
                    startup_error::show_and_exit(app.handle(), startup_error::DATA_FOLDER, text);
                    return Ok(());
                }
            }
            commands::project_links::set_backup_root(app_data_dir.join("legacy-backups"));
            commands::mcp_packages::set_root(app_data_dir.join("mcp-packages"));
            commands::paste_as_file::set_root(app_data_dir.join("pastes"));
            if let Ok(dir) = app.path().resource_dir() {
                runs::claude_bin::set_resource_dir(dir);
            }

            // Persist logs so the credential broker's audit trail and its
            // "broker unreachable / accept error" warnings are actually recorded.
            // Before this, no `tracing` subscriber was installed, so every
            // `tracing::*` call (including `puppeteer::broker::audit`) was dropped and
            // broker failures could not be diagnosed after the fact. Rolls daily;
            // override verbosity with RUST_LOG or a `log-level` file in the data
            // root (`log_level`). The non-blocking worker guard is
            // parked in a process-lifetime static so the writer never shuts down
            // early. SECURITY: broker audit is token-free by construction, so no
            // secret reaches these files.
            {
                use std::sync::OnceLock;
                use tracing_appender::non_blocking::WorkerGuard;
                static LOG_GUARD: OnceLock<WorkerGuard> = OnceLock::new();
                let logs_dir = app_data_dir.join("logs");
                // No subscriber yet, so stderr: without the folder the file logger writes nowhere.
                if let Err(e) = std::fs::create_dir_all(&logs_dir) {
                    eprintln!("event=logs_dir_create_failed path={} error={e}", logs_dir.display());
                }
                let file_appender = tracing_appender::rolling::daily(&logs_dir, "puppeteer.log");
                let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);
                let (filter, filter_warning) = log_level::filter_for(&app_data_dir, std::env::var("RUST_LOG").ok());
                let _ = tracing_subscriber::fmt()
                    .with_env_filter(filter)
                    .with_ansi(false)
                    .with_writer(non_blocking)
                    .try_init();
                let _ = LOG_GUARD.set(guard);
                if let Some(reason) = filter_warning {
                    tracing::warn!(event = "log_level_ignored", %reason);
                }
            }
            panic_log::install();
            data_root::pin::log_start();
            // aws homes a crash left behind (older than this start).
            tauri::async_runtime::spawn_blocking(move || runs::broker::exec::aws_home::sweep_stale(app_started));
            // Probe the login shell now, so the first resume or spawn does not
            // wait for it (it can take seconds, up to its timeout).
            tauri::async_runtime::spawn_blocking(|| {
                runs::shell_env::probe_shell_env();
            });
            // Quick Look images earlier runs cached, trimmed to the cap.
            tauri::async_runtime::spawn_blocking(commands::files::quicklook::prune_at_startup);

            let db_path = app_data_dir.join("data.db");
            let logs_dir = app_data_dir.join("logs");
            let db = match startup_timing::phase("init_db", || tauri::async_runtime::block_on(db::init_db(&db_path))) {
                Ok(db) => db,
                Err(e) => {
                    // `{e:#}`: anyhow's cause chain (e.g. sqlx's missing-migration text).
                    let error = format!("{e:#}");
                    startup_error::fail(app.handle(), "startup_db_failed", "open its database", &error, &db_path, &logs_dir);
                    // Not `Err`: `.build(..).expect(..)` would panic before the dialog shows.
                    return Ok(());
                }
            };
            // Before any banner: a restart keeps a "Pause notifications" deadline.
            startup_timing::phase("notifications_pause", || {
                tauri::async_runtime::block_on(commands::notifications::pause::load(&db))
            });
            startup_timing::phase("asset_scope", || {
                tauri::async_runtime::block_on(asset_scope::refresh(app.handle(), &db))
            });
            runs::image_assets::serve_new_folders(app.handle());
            // Conductor workers' worktrees: drop those of deleted workers and
            // of cancelled ones with no unsaved work, but keep those init_db
            // has just marked interrupted (cancelled + interrupted_pending)
            // for the user to resume.
            // Before anything can start or resume a worker.
            conductor::worktree::set_root(app_data_dir.join("worktrees"));
            // Worktree setup / cleanup commands: their DB and events, before the sweep.
            conductor::worktree_scripts::init(app.handle().clone(), db.clone());
            let swept = startup_timing::phase("worktree_sweep", || {
                tauri::async_runtime::block_on(conductor::worktree::sweep(&db, &conductor::worktree::root()))
            });
            if swept > 0 {
                tracing::info!(event = "worker_worktrees_swept", count = swept);
            }
            // Rewind no longer keeps file snapshots: drop the old store once.
            runs::old_snapshot_store::remove_in_background(app_data_dir.clone());
            // One-time, off the startup path: re-derive the usage ledger from
            // run logs (reads every log, so it can take a while).
            {
                let db = db.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(db_slow::USAGE_REBUILD_DELAY).await;
                    if let Err(e) = runs::model_usage::rebuild_from_logs(&db).await {
                        tracing::warn!(event = "usage_ledger_rebuild_failed", error = %e);
                    }
                });
            }
            // Same, for the cross-session search index: backfills runs from
            // before it and picks up logs changed while the app was closed.
            {
                let db = db.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(db_slow::SEARCH_CATCH_UP_DELAY).await;
                    commands::session_search::catch_up(&db).await;
                });
            }
            // Codex sessions synced before the log carried the rollout's context reading.
            {
                let db = db.clone();
                let app_handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(db_slow::CODEX_READING_BACKFILL_DELAY).await;
                    let registry = app_handle.state::<RunRegistry>().inner().clone();
                    for (project_id, run_id) in commands::codex_rollout_reading::backfill(&db, &registry).await {
                        // A view open on the run reloads its log (the watcher's event).
                        let changed = serde_json::json!({ "project_id": project_id, "run_id": run_id });
                        runs::log_changed::announce(&app_handle, &run_id, &changed);
                    }
                });
            }
            // Claude accounts made before UX-32 get the global config linked in.
            {
                let db = db.clone();
                tauri::async_runtime::spawn(async move {
                    commands::claude_accounts::ensure_shared_config_all(&db).await;
                });
            }
            // Background-process tracker: sweeps what a previous session left
            // behind, then follows every process Puppeteer spawns from here on.
            startup_timing::phase("procs_install", || procs::commands::install(app, &app_data_dir));
            // Watch the shared Claude transcript store so sessions created or
            // continued outside Puppeteer (claude CLI / VS Code) mirror in live.
            runs::session_watcher::start(db.clone(), app.handle().clone());
            runs::routing::update::start(app.handle().clone());
            commands::run_archive::init(app.handle().clone());
            runs::unread::init(app.handle().clone());

            // Materialize per-project AWS sandboxes for already-linked projects
            // and sweep the legacy per-run `aws-runs` dirs. Runs only read these
            // files; they are written here and when AWS config changes, never by
            // a run.
            startup_timing::phase("aws_sandbox_sync", || {
                tauri::async_runtime::block_on(aws_sandbox::sync_all(&db, &app_data_dir))
            });
            // Azure: record the account-dir root for the broker and reset the
            // shared empty AZURE_CONFIG_DIR every run's sidecar points at.
            startup_timing::phase("azure_sandbox_sync", || azure_sandbox::sync_all(&app_data_dir));

            // App-wide singleton credential broker. One Unix socket (a
            // named pipe on Windows, see runs::broker::pipe) serves
            // every run for the whole app lifetime, so runs never race a per-run
            // socket that appears/disappears with them (fixes the sporadic
            // "broker unreachable" deny). Token isolation is unchanged: each
            // request is still resolved by its own `project_id`, and an `Ask` is
            // routed to the issuing run's modal (fail-closed if the run ended).
            let approvals = new_broker_approvals();
            let broker_runs = new_broker_runs();
            let resolver: Arc<dyn ApproverResolver> = Arc::new(ModalApproverResolver::new(
                app.handle().clone(),
                approvals.clone(),
                broker_runs.clone(),
            ));
            let broker_handle = match startup_timing::phase("start_broker", || {
                tauri::async_runtime::block_on(start_broker(
                    db.clone(),
                    BrokerConfig {
                        // Tách socket theo build để bản dev và bản đã cài không
                        // giành chung socket `<label>.sock` hay named pipe (start_broker xoá
                        // socket cũ khi khởi động; nếu trùng label sẽ kill broker
                        // của bản kia khi chạy song song).
                        socket_label: if cfg!(debug_assertions) { "app-dev" } else { "app" }.to_string(),
                        resolver: resolver.clone(),
                        app: Some(app.handle().clone()),
                        exec: runs::broker::exec::ExecConfig {
                            search_path: None,
                            shim_dir: commands::runs::resolve_shim_dir(app.handle()).ok(),
                            node_bin: None,
                            runs: Some(broker_runs.clone()),
                            tf_store: Some(db.clone()),
                        },
                    },
                ))
            }) {
                Ok(h) => h,
                Err(e) => {
                    startup_error::fail(app.handle(), "startup_broker_failed", "start its credential broker", &e, &db_path, &logs_dir);
                    return Ok(());
                }
            };
            // Conductor registry (managed below); the proxy reaches the conductor for its runs.
            let conductor_state = conductor::ConductorState::new();
            // git's loopback auth-injecting proxy (AU-08), MCP headers / Google (AU-09).
            let proxy = runs::broker::proxy::ProxyConfig {
                db: db.clone(), resolver, runs: broker_runs.clone(), upstream: Default::default(), conductor: Some(conductor_state.clone()),
            };
            match startup_timing::phase("start_proxy", || {
                tauri::async_runtime::block_on(runs::broker::proxy::start_proxy(proxy))
            }) {
                Ok(h) => { app.manage(h); }
                Err(e) => tracing::error!(target: "puppeteer::broker", "git proxy not started: {e}"),
            }

            app.manage(db);
            mcp_discovery::commands::start(app.handle());
            app.manage(FileTreeWatchers::default());
            app.manage(commands::file_viewer_watcher::FileViewerWatchers::default());
            app.manage(commands::files::range::LargeTextCache::default());
            // One warm translation sidecar, shared by the UI and the Inbox API.
            let translate_state = TranslateState::default();
            app.manage(translate_state.clone());
            // Slack Thread Translate: its own warm translation sidecar (so long
            // thread jobs never block the popover / `/v1/translate`) and the
            // fetch/translate job queue. Unfinished jobs resume after restart.
            let slack_translate = slack_threads::SlackTranslateState::default();
            app.manage(slack_translate.clone());
            let slack_state = slack_threads::SlackThreadsState::for_app(
                app.handle(),
                app.state::<db::Db>().inner().clone(),
                app_data_dir.clone(),
                slack_translate,
            );
            app.manage(slack_state.clone());
            // Telegram bots: one long-poll loop per bot while integrations.telegram is on.
            app.manage(slack_threads::telegram::bot_poll::TelegramBotsState::for_app());
            slack_threads::telegram::bot_poll::start(app.handle().clone());
            {
                let slack_state = slack_state.clone();
                tauri::async_runtime::spawn({
                    let slack_state = slack_state.clone();
                    async move { slack_state.start_worker() }
                });
                // Re-queue threads a previous session left unfinished.
                tauri::async_runtime::spawn(async move { slack_state.startup_recover().await });
            }
            // Storage cleanup: an hourly check, cleaning at most once a day.
            storage_cleanup::runner::start(app.handle().clone(), app.state::<db::Db>().inner().clone());
            // Automatic backup (Settings › Devices › Backup): a check 30 s after start, then hourly.
            commands::settings_backup::auto::start(app.handle().clone(), app.state::<db::Db>().inner().clone());
            // Keep the PC awake while a run is live (a 15 s look at the live runs).
            runs::keep_awake::start(app.handle().clone(), app.state::<db::Db>().inner().clone());
            // Warn when a live run's disk is nearly full (a 60 s look while runs are live).
            runs::disk_space::start(app.handle().clone(), app.state::<db::Db>().inner().clone());
            // Re-check the default accounts every minute (a reset or a cooldown end has no event).
            commands::account_balance::start_tick(app.handle().clone());
            commands::secret_vault::spawn_auto_lock(app.handle().clone());
            let library_db = app.state::<db::Db>().inner().clone();
            tauri::async_runtime::spawn(async move { commands::library_feature_sync::clean_on_start(&library_db).await });
            app.manage(new_registry());
            app.manage(approvals);
            app.manage(broker_runs);
            // Codex account homes a crashed delete or a lost row left behind.
            // After the registry is managed: the pass checks it for live runs.
            {
                let db = app.state::<db::Db>().inner().clone();
                let registry = app.state::<RunRegistry>().inner().clone();
                tauri::async_runtime::spawn(commands::codex_accounts::reconcile_on_start(db, registry));
            }
            // Side chats a purge of their session left behind before side chats went with it.
            {
                let db = app.state::<db::Db>().inner().clone();
                let registry = app.state::<RunRegistry>().inner().clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = commands::trash::purge_orphan_side_chats(&db, &registry).await {
                        tracing::warn!(event = "orphan_side_chat_sweep_failed", error = %e);
                    }
                });
            }
            // Scheduled prompts (schedules::runner): a 30 s tick while the app runs;
            // it fires nothing while `orchestration.schedules` is off.
            schedules::runner::start(app.handle().clone(), app.state::<db::Db>().inner().clone());
            config_health::triggers::start(app.handle().clone(), app.state::<db::Db>().inner().clone());
            // PR Inbox: the cache every window reads, and its poller (first round after 10 s).
            app.manage(pr_inbox::PrInboxState::default());
            pr_inbox::poller::start(app.handle().clone(), app.state::<db::Db>().inner().clone());
            // GitHub Mentions: its cache and poller (idle while its switch is off).
            app.manage(github_mentions::GithubMentionsState::default());
            github_mentions::poller::start(app.handle().clone(), app.state::<db::Db>().inner().clone());
            // TR-06: continue a session when its quota resets (armed runs only).
            runs::limit_resume::start(app.handle().clone(), app.state::<db::Db>().inner().clone());

            // Conductor: managed registry + loopback MCP server (session_* tools).
            // The server binds an ephemeral 127.0.0.1 port and records it in the
            // state so conductor runs can point their `conductor` MCP server at it.
            // Only started when `orchestration.conductor` is on (nothing runs
            // yet at startup); its `features::apply` hook follows the switch.
            app.manage(conductor_state.clone());
            {
                let app_handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    conductor::mcp_http::follow(&app_handle, &conductor_state).await;
                });
            }
            // Web page captures were removed: drop their leftover files (the
            // schema, `0001_init.sql`, has no tables for them).
            startup_timing::phase("legacy_web_pages", || inbox_api::remove_legacy_web_pages(&app_data_dir));
            // Inbox API: loopback HTTP API (127.0.0.1:47821..47830) the
            // Chrome extension sends Slack links to. The token is loaded
            // (or generated) synchronously so commands never see an empty one.
            // Only started when the `integrations.inbox_api` feature is on (a
            // fresh install is seeded off by `features::seed`); its
            // `features::apply` hook opens / closes the port afterwards.
            {
                let db_for_inbox = app.state::<db::Db>().inner().clone();
                let inbox_state = inbox_api::InboxApiState::default();
                match startup_timing::phase("inbox_token", || {
                    tauri::async_runtime::block_on(inbox_api::load_or_create_token(&db_for_inbox))
                }) {
                    Ok(token) => inbox_state.set_token(token),
                    Err(e) => tracing::error!(event = "inbox_api_token_load_failed", error = %e),
                }
                let enabled = startup_timing::phase("inbox_feature", || {
                    tauri::async_runtime::block_on(features::is_on(&db_for_inbox, inbox_api::server::FEATURE))
                });
                inbox_state.set_enabled(enabled);
                app.manage(inbox_state.clone());
                if enabled {
                    let app_handle = app.handle().clone();
                    tauri::async_runtime::spawn(async move {
                        inbox_api::server::start_server(
                            app_handle,
                            db_for_inbox,
                            inbox_state,
                            translate_state,
                            slack_state,
                        )
                        .await;
                    });
                }
            }
            // Keep the broker alive for the whole app lifetime (Drop removes the
            // socket on exit).
            app.manage(broker_handle);

            // Remote Control (C1): managed state + event bus. The `drain_sidecar`
            // task publishes run events onto this bus (no-op when no room is
            // ACTIVE). If Remote Control was left enabled and its feature
            // switch is on, auto-start the outbound relay agent.
            let remote_state = RemoteState::default();
            // Register the RemoteBus as its own managed state so the run event
            // tap in `sidecar.rs` (app.try_state::<RemoteBus>()) publishes onto
            // the SAME bus the forwarder subscribes to. Without this the tap
            // finds no bus and never forwards stream/permission events.
            app.manage(remote_state.bus.clone());
            app.manage(remote_state.clone());
            // Shared engine/model/permission-mode selection store: the desktop
            // composer + a remote controller both read/write it so their selectors
            // stay in lock-step (realtime, both ways).
            app.manage(remote::RunMetaStore::default());
            {
                let app_handle = app.handle().clone();
                let db_for_remote = app_handle.state::<db::Db>().inner().clone();
                let registry = app_handle.state::<RunRegistry>().inner().clone();
                let approvals = app_handle
                    .state::<runs::BrokerApprovals>()
                    .inner()
                    .clone();
                tauri::async_runtime::spawn(async move {
                    remote_state
                        .follow(&app_handle, &db_for_remote, &registry, &approvals)
                        .await;
                });
            }

            // System tray icon (macOS menu bar, Windows notification area, Linux
            // AppIndicator): a quick switcher for open windows. The menu
            // contents are pushed by the frontend (set_tray_menu); this only
            // installs the icon so it appears immediately at launch.
            if let Err(e) = startup_timing::phase("tray_init", || commands::tray::init(app.handle())) {
                tracing::warn!(event = "tray_init_failed", error = %e);
            }

            // Launch at login: keep the login item pointing at this executable,
            // and honour its "start minimized" flag.
            startup_timing::phase("autostart_refresh", || commands::autostart::refresh(app.handle()));
            if commands::autostart::launched_minimized() {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.minimize();
                }
            }
            startup_timing::done(setup_started);
            Ok(())
        });
    handlers::register_commands!(builder)
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app_handle, event| {
            match event {
                // Any window: close one window (main is only hidden), or on
                // Windows / Linux a native × / Alt+F4 starts the app quit. See
                // `lifecycle`.
                tauri::RunEvent::WindowEvent {
                    label,
                    event: tauri::WindowEvent::CloseRequested { api, .. },
                    ..
                } => {
                    if lifecycle::on_close_requested(app_handle, &label) {
                        api.prevent_close();
                    }
                }
                // `app.exit()` and the last window closing: same question and
                // cleanup. (Quit itself goes through `lifecycle::request_app_quit`,
                // which exits only once the quit is confirmed.)
                tauri::RunEvent::ExitRequested { api, .. }
                    if !procs::quit::request_quit(app_handle) =>
                {
                    api.prevent_exit();
                }
                // Exits that bypass the question (macOS Dock Quit, logout) still
                // get the cleanup; a second run after a confirmed quit is cheap.
                // A permission window, however it closed: drop its focus capture.
                tauri::RunEvent::WindowEvent { label, event: tauri::WindowEvent::Destroyed, .. } => {
                    commands::permission_focus::forget(&label);
                    // A window closed with its file tree open: release its watches.
                    tauri::Manager::state::<FileTreeWatchers>(app_handle).forget_window(&label);
                    lifecycle::on_destroyed(app_handle, &label);
                }
                // Dock click: bring a hidden main window back.
                #[cfg(target_os = "macos")]
                tauri::RunEvent::Reopen { has_visible_windows, .. } => {
                    lifecycle::on_reopen(app_handle, has_visible_windows);
                }
                tauri::RunEvent::WindowEvent { label, event: tauri::WindowEvent::Focused(true), .. } => {
                    commands::permission_focus::on_window_focused(&label);
                    // Back in the app, where the same state is shown: withdraw the
                    // notifications still waiting for a click (each polls on this thread).
                    if label == "main" {
                        commands::notifications::withdraw_all(app_handle);
                    }
                }
                tauri::RunEvent::Exit => {
                    procs::quit::on_exit(app_handle);
                }
                _ => {}
            }
        });
}
