use super::super::notes::{NoteItem, NoteKind};
use super::*;
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::Notify;

/// Every async test is bounded: a broken lock or a lost wake-up fails, never hangs.
async fn bounded<T>(fut: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(10), fut).await.expect("test timed out")
}

#[derive(Default)]
struct Log {
    downloads: AtomicUsize,
    installs: Mutex<Vec<Vec<u8>>>,
}

impl Log {
    fn downloads(&self) -> usize {
        self.downloads.load(Ordering::SeqCst)
    }

    fn installs(&self) -> Vec<Vec<u8>> {
        self.installs.lock().unwrap().clone()
    }
}

/// A release whose download and install answer what the test says, and record each call.
#[derive(Clone)]
struct Fake {
    log: Arc<Log>,
    bytes: Vec<u8>,
    chunks: usize,
    download_error: Option<Failure>,
    install_error: Option<String>,
    /// Holds the download until notified.
    hold: Option<Arc<Notify>>,
}

impl Fake {
    fn new(log: &Arc<Log>) -> Self {
        Self { log: log.clone(), bytes: b"package".to_vec(), chunks: 1, download_error: None, install_error: None, hold: None }
    }
}

impl Release for Fake {
    fn fetch_package<'a>(
        &'a self,
        on_chunk: &'a mut (dyn FnMut(usize, Option<u64>) + Send),
    ) -> impl Future<Output = Result<Vec<u8>, Failure>> + Send + 'a {
        async move {
            self.log.downloads.fetch_add(1, Ordering::SeqCst);
            if let Some(hold) = &self.hold {
                hold.notified().await;
            }
            let total = (self.chunks * 1024) as u64;
            for _ in 0..self.chunks {
                on_chunk(1024, Some(total));
            }
            match &self.download_error {
                Some(failure) => Err(failure.clone()),
                None => Ok(self.bytes.clone()),
            }
        }
    }

    fn install_package(&self, bytes: &[u8]) -> Result<(), String> {
        self.log.installs.lock().unwrap().push(bytes.to_vec());
        self.install_error.clone().map_or(Ok(()), Err)
    }
}

fn offer(version: &str, release: Fake) -> Checked<Fake> {
    Checked::Available { version: version.into(), current_version: "2.3.0".into(), notes: None, skipped: false, release }
}

fn available(version: &str) -> UpdatePhase {
    UpdatePhase::Available { version: version.into(), current_version: "2.3.0".into(), notes: None, skipped: false }
}

/// Records every state sent to the windows.
#[derive(Default)]
struct Sent(Mutex<Vec<UpdateState>>);

impl Sent {
    fn emit(&self) -> impl Fn(&UpdateState) + Send + Sync + '_ {
        |state| self.0.lock().unwrap().push(state.clone())
    }

    fn phases(&self) -> Vec<UpdatePhase> {
        self.0.lock().unwrap().iter().map(|s| s.phase.clone()).collect()
    }
}

/// A recheck that answers `checked` and counts its calls.
fn recheck<'a>(
    calls: &'a AtomicUsize,
    checked: Checked<Fake>,
) -> impl FnOnce() -> std::pin::Pin<Box<dyn Future<Output = Result<Checked<Fake>, String>> + Send + 'a>> {
    move || {
        Box::pin(async move {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(checked)
        })
    }
}

fn state_json(seq: u64, phase: UpdatePhase) -> String {
    serde_json::to_string(&UpdateState { seq, phase }).unwrap()
}

/// The canonical wire shapes; the frontend tests (`src/lib/__tests__/updateStatus.test.mjs`,
/// `updatePopup.test.mjs`) copy the same strings.
#[test]
fn serialization_matches_the_canonical_json() {
    let notes = ReleaseNotes {
        date: "2026-12-20".into(),
        items: vec![NoteItem { kind: NoteKind::Fixed, en: "A".into(), vi: "B".into() }],
    };
    let v = || "2.4.0".to_string();
    assert_eq!(state_json(0, UpdatePhase::Idle), r#"{"seq":0,"phase":"idle"}"#);
    assert_eq!(
        state_json(3, UpdatePhase::Available { version: v(), current_version: "2.3.0".into(), notes: Some(notes), skipped: false }),
        r#"{"seq":3,"phase":"available","version":"2.4.0","current_version":"2.3.0","notes":{"date":"2026-12-20","items":[{"kind":"fixed","en":"A","vi":"B"}]},"skipped":false}"#
    );
    assert_eq!(
        state_json(4, UpdatePhase::Downloading { version: v(), received: 1_048_576, total: Some(52_428_800) }),
        r#"{"seq":4,"phase":"downloading","version":"2.4.0","received":1048576,"total":52428800}"#
    );
    assert_eq!(state_json(5, UpdatePhase::Downloaded { version: v() }), r#"{"seq":5,"phase":"downloaded","version":"2.4.0"}"#);
    assert_eq!(
        state_json(6, UpdatePhase::InstalledPendingRestart { version: v() }),
        r#"{"seq":6,"phase":"installed_pending_restart","version":"2.4.0"}"#
    );
    assert_eq!(
        state_json(
            7,
            UpdatePhase::Error { version: Some(v()), stage: ErrorStage::InstallerLaunch, message: "…".into(), staged: true }
        ),
        r#"{"seq":7,"phase":"error","version":"2.4.0","stage":"installer_launch","message":"…","staged":true}"#
    );
    // The other names the frontend switches on.
    assert_eq!(state_json(1, UpdatePhase::Unsupported), r#"{"seq":1,"phase":"unsupported"}"#);
    assert_eq!(state_json(1, UpdatePhase::UpToDate), r#"{"seq":1,"phase":"up_to_date"}"#);
    assert_eq!(state_json(1, UpdatePhase::Installing { version: v() }), r#"{"seq":1,"phase":"installing","version":"2.4.0"}"#);
    for (stage, name) in [
        (ErrorStage::Download, "download"),
        (ErrorStage::Signature, "signature"),
        (ErrorStage::Install, "install"),
    ] {
        assert_eq!(serde_json::to_value(stage).unwrap(), serde_json::json!(name));
    }
}

#[tokio::test]
async fn seq_grows_with_each_change_and_only_then() {
    let log = Arc::new(Log::default());
    let flow = UpdateFlow::new(false);
    let sent = Sent::default();
    assert_eq!(flow.state(), UpdateState { seq: 0, phase: UpdatePhase::Idle });
    let first = flow.apply_check(offer("2.4.0", Fake::new(&log)), &sent.emit());
    assert_eq!(first.seq, 1);
    let same = flow.apply_check(offer("2.4.0", Fake::new(&log)), &sent.emit());
    assert_eq!(same, first, "an identical check changes nothing");
    assert_eq!(flow.apply_check(Checked::UpToDate, &sent.emit()).seq, 2);
    assert_eq!(sent.phases(), [available("2.4.0"), UpdatePhase::UpToDate]);
}

/// A check offers; only a start downloads, and only once.
#[tokio::test]
async fn nothing_downloads_before_the_start() {
    bounded(async {
        let log = Arc::new(Log::default());
        let flow = UpdateFlow::new(false);
        let sent = Sent::default();
        let checks = AtomicUsize::new(0);
        let state = flow.check(recheck(&checks, offer("2.4.0", Fake::new(&log))), &sent.emit()).await.unwrap();
        assert_eq!(state.phase, available("2.4.0"));
        assert_eq!(log.downloads(), 0);

        let state = flow.start("2.4.0", recheck(&checks, offer("2.4.0", Fake::new(&log))), &sent.emit()).await.unwrap();
        assert_eq!(state.phase, UpdatePhase::InstalledPendingRestart { version: "2.4.0".into() });
        assert_eq!(log.downloads(), 1);
        assert_eq!(log.installs(), [b"package".to_vec()]);
        assert_eq!(checks.load(Ordering::SeqCst), 2, "the start checked again");
        assert!(!flow.is_busy());
    })
    .await;
}

/// Two starts at once (popup and Settings): one download, the other is told it runs.
#[tokio::test]
async fn a_second_start_is_refused_while_one_runs() {
    bounded(async {
        let log = Arc::new(Log::default());
        let flow = UpdateFlow::new(false);
        let sent = Sent::default();
        let hold = Arc::new(Notify::new());
        let checks = AtomicUsize::new(0);
        let held = Fake { hold: Some(hold.clone()), ..Fake::new(&log) };
        let emit = sent.emit();
        let fetched = AtomicUsize::new(0);

        let first = flow.start("2.4.0", recheck(&checks, offer("2.4.0", held)), &emit);
        let second = async {
            while !flow.is_busy() || log.downloads() == 0 {
                tokio::task::yield_now().await;
            }
            let again = flow.start("2.4.0", recheck(&checks, offer("2.4.0", Fake::new(&log))), &emit).await;
            assert_eq!(flow.hold_for_handover().map(drop), Err(IN_PROGRESS.to_string()), "no install during a start");
            // A check meanwhile neither fetches nor changes anything.
            let checked = flow.check(recheck(&fetched, Checked::UpToDate), &emit).await.unwrap();
            hold.notify_one();
            (again, checked)
        };
        let (first, (again, checked)) = tokio::join!(first, second);
        assert_eq!(again, Err(IN_PROGRESS.to_string()));
        assert!(matches!(checked.phase, UpdatePhase::Downloading { .. }));
        assert_eq!(fetched.load(Ordering::SeqCst), 0, "no network while a start runs");
        assert_eq!(first.unwrap().phase, UpdatePhase::InstalledPendingRestart { version: "2.4.0".into() });
        assert_eq!(log.downloads(), 1);
        assert_eq!(checks.load(Ordering::SeqCst), 1, "the refused start did not check");
    })
    .await;
}

/// The user saw 2.4.0; the endpoint now serves 2.5.0: offer it, download nothing.
#[tokio::test]
async fn another_version_at_start_is_offered_not_downloaded() {
    bounded(async {
        let log = Arc::new(Log::default());
        let flow = UpdateFlow::new(false);
        let sent = Sent::default();
        let checks = AtomicUsize::new(0);
        flow.apply_check(offer("2.4.0", Fake::new(&log)), &sent.emit());
        let notes = ReleaseNotes {
            date: "2026-12-21".into(),
            items: vec![NoteItem { kind: NoteKind::Added, en: "New".into(), vi: "Mới".into() }],
        };
        let newer = Checked::Available {
            version: "2.5.0".into(),
            current_version: "2.3.0".into(),
            notes: Some(notes.clone()),
            skipped: false,
            release: Fake::new(&log),
        };
        let state = flow.start("2.4.0", recheck(&checks, newer), &sent.emit()).await.unwrap();
        assert_eq!(
            state.phase,
            UpdatePhase::Available { version: "2.5.0".into(), current_version: "2.3.0".into(), notes: Some(notes), skipped: false }
        );
        assert_eq!(log.downloads(), 0);
        assert!(log.installs().is_empty());
        assert!(!flow.is_busy());

        // Up to date by now: nothing downloads either.
        let state = flow.start("2.5.0", recheck(&checks, Checked::UpToDate), &sent.emit()).await.unwrap();
        assert_eq!(state.phase, UpdatePhase::UpToDate);
        assert_eq!(log.downloads(), 0);
    })
    .await;
}

#[tokio::test]
async fn a_bad_version_is_refused_before_anything() {
    let flow = UpdateFlow::<Fake>::new(false);
    let sent = Sent::default();
    let checks = AtomicUsize::new(0);
    let log = Arc::new(Log::default());
    for bad in ["", "latest", "v2.4.0", "2.4"] {
        let result = bounded(flow.start(bad, recheck(&checks, offer("2.4.0", Fake::new(&log))), &sent.emit())).await;
        assert_eq!(result, Err(BAD_VERSION.to_string()), "{bad}");
    }
    assert_eq!(checks.load(Ordering::SeqCst), 0);
    assert!(sent.phases().is_empty());
}

/// POSIX: installed and waiting for a restart. Neither a check nor a start downloads or
/// installs again, whatever the endpoint says.
#[tokio::test]
async fn a_pending_restart_never_downloads_again() {
    bounded(async {
        let log = Arc::new(Log::default());
        let flow = UpdateFlow::new(false);
        let sent = Sent::default();
        let checks = AtomicUsize::new(0);
        flow.start("2.4.0", recheck(&checks, offer("2.4.0", Fake::new(&log))), &sent.emit()).await.unwrap();
        let pending = flow.state();
        assert!(flow.is_pending_restart());

        for checked in [offer("2.4.0", Fake::new(&log)), offer("2.5.0", Fake::new(&log)), Checked::UpToDate] {
            assert_eq!(flow.apply_check(checked, &sent.emit()), pending);
        }
        for version in ["2.4.0", "2.5.0"] {
            let state = flow.start(version, recheck(&checks, offer(version, Fake::new(&log))), &sent.emit()).await.unwrap();
            assert_eq!(state, pending, "{version}");
        }
        assert_eq!(log.downloads(), 1);
        assert_eq!(log.installs().len(), 1);
        assert_eq!(checks.load(Ordering::SeqCst), 1, "a held update needs no re-check");
    })
    .await;
}

/// Windows: the verified bytes are staged and no installer runs. Install and reopen later
/// uses those bytes, with no second download.
#[tokio::test]
async fn stage_only_stages_and_never_installs() {
    bounded(async {
        let log = Arc::new(Log::default());
        let flow = UpdateFlow::new(true);
        let sent = Sent::default();
        let checks = AtomicUsize::new(0);
        let state = flow.start("2.4.0", recheck(&checks, offer("2.4.0", Fake::new(&log))), &sent.emit()).await.unwrap();
        assert_eq!(state.phase, UpdatePhase::Downloaded { version: "2.4.0".into() });
        assert!(flow.has_staged());
        assert!(log.installs().is_empty(), "no installer before the user asks");
        assert!(!sent.phases().iter().any(|p| matches!(
            p,
            UpdatePhase::Installing { .. } | UpdatePhase::InstalledPendingRestart { .. }
        )));

        // Settings in the same run: same state, a start downloads nothing.
        let again = flow.start("2.4.0", recheck(&checks, offer("2.4.0", Fake::new(&log))), &sent.emit()).await.unwrap();
        assert_eq!(again, state);
        assert_eq!(flow.apply_check(offer("2.4.0", Fake::new(&log)), &sent.emit()), state);
        assert_eq!(log.downloads(), 1);

        flow.install_staged(&sent.emit()).unwrap();
        assert_eq!(log.installs(), [b"package".to_vec()]);
        assert_eq!(log.downloads(), 1);
        assert!(!flow.has_staged(), "used once");
        assert_eq!(flow.install_staged(&sent.emit()), Err(NOT_STAGED.to_string()));
        assert_eq!(log.installs().len(), 1);
    })
    .await;
}

/// The app closed before the install: a new run holds nothing and offers the version again.
#[tokio::test]
async fn a_new_run_holds_no_package() {
    let log = Arc::new(Log::default());
    let flow = UpdateFlow::new(true);
    let sent = Sent::default();
    let checks = AtomicUsize::new(0);
    bounded(flow.start("2.4.0", recheck(&checks, offer("2.4.0", Fake::new(&log))), &sent.emit())).await.unwrap();
    assert!(flow.has_staged());
    drop(flow);

    let next_run = UpdateFlow::new(true);
    assert!(!next_run.has_staged());
    assert_eq!(next_run.state().phase, UpdatePhase::Idle);
    assert_eq!(next_run.apply_check(offer("2.4.0", Fake::new(&log)), &sent.emit()).phase, available("2.4.0"));
    assert_eq!(next_run.install_staged(&sent.emit()), Err(NOT_STAGED.to_string()));
}

/// A staged 2.4.0 is dropped when the endpoint serves another version or nothing newer.
#[tokio::test]
async fn a_staged_package_is_dropped_for_another_version() {
    bounded(async {
        let log = Arc::new(Log::default());
        let sent = Sent::default();
        let checks = AtomicUsize::new(0);
        for (next, phase) in [(offer("2.5.0", Fake::new(&log)), available("2.5.0")), (Checked::UpToDate, UpdatePhase::UpToDate)] {
            let flow = UpdateFlow::new(true);
            flow.start("2.4.0", recheck(&checks, offer("2.4.0", Fake::new(&log))), &sent.emit()).await.unwrap();
            assert!(flow.has_staged());
            assert_eq!(flow.apply_check(next, &sent.emit()).phase, phase);
            assert!(!flow.has_staged());
            assert_eq!(flow.install_staged(&sent.emit()), Err(NOT_STAGED.to_string()));
        }
        assert!(log.installs().is_empty());

        // Starting the other version drops the old package before its own download.
        let flow = UpdateFlow::new(true);
        flow.start("2.4.0", recheck(&checks, offer("2.4.0", Fake::new(&log))), &sent.emit()).await.unwrap();
        let other = Fake { bytes: b"other".to_vec(), ..Fake::new(&log) };
        let state = flow.start("2.5.0", recheck(&checks, offer("2.5.0", other)), &sent.emit()).await.unwrap();
        assert_eq!(state.phase, UpdatePhase::Downloaded { version: "2.5.0".into() });
        flow.install_staged(&sent.emit()).unwrap();
        assert_eq!(log.installs(), [b"other".to_vec()]);
    })
    .await;
}

/// POSIX install failure: an install-stage error, never "installed", and a retry works.
#[tokio::test]
async fn an_install_failure_never_reports_installed() {
    bounded(async {
        let log = Arc::new(Log::default());
        let flow = UpdateFlow::new(false);
        let sent = Sent::default();
        let checks = AtomicUsize::new(0);
        let failing = Fake { install_error: Some("Permission denied".into()), ..Fake::new(&log) };
        let state = flow.start("2.4.0", recheck(&checks, offer("2.4.0", failing)), &sent.emit()).await.unwrap();
        assert_eq!(
            state.phase,
            UpdatePhase::Error {
                version: Some("2.4.0".into()),
                stage: ErrorStage::Install,
                message: "Permission denied".into(),
                staged: false
            }
        );
        assert!(!sent.phases().iter().any(|p| matches!(p, UpdatePhase::InstalledPendingRestart { .. })));
        assert!(!flow.has_staged() && !flow.is_busy());

        let state = flow.start("2.4.0", recheck(&checks, offer("2.4.0", Fake::new(&log))), &sent.emit()).await.unwrap();
        assert_eq!(state.phase, UpdatePhase::InstalledPendingRestart { version: "2.4.0".into() });
    })
    .await;
}

/// A failed download (network or signature) names its stage, stages and installs nothing,
/// and leaves a retry open — on both OS branches.
#[tokio::test]
async fn download_and_signature_failures_name_their_stage() {
    bounded(async {
        for stage_only in [false, true] {
            for stage in [ErrorStage::Download, ErrorStage::Signature] {
                let log = Arc::new(Log::default());
                let flow = UpdateFlow::new(stage_only);
                let sent = Sent::default();
                let checks = AtomicUsize::new(0);
                let failing =
                    Fake { download_error: Some(Failure { stage, message: "boom".into() }), ..Fake::new(&log) };
                let state = flow.start("2.4.0", recheck(&checks, offer("2.4.0", failing)), &sent.emit()).await.unwrap();
                assert_eq!(
                    state.phase,
                    UpdatePhase::Error { version: Some("2.4.0".into()), stage, message: "boom".into(), staged: false }
                );
                assert!(!flow.has_staged(), "{stage:?}");
                assert!(log.installs().is_empty(), "{stage:?}");
                assert!(!flow.is_busy());
                let retry = flow.start("2.4.0", recheck(&checks, offer("2.4.0", Fake::new(&log))), &sent.emit()).await;
                assert!(retry.is_ok());
                assert_eq!(log.downloads(), 2);
            }
        }
    })
    .await;
}

/// The lock is released on every way out, a failed re-check included.
#[tokio::test]
async fn the_busy_lock_is_released_on_every_path() {
    let flow = UpdateFlow::<Fake>::new(false);
    let sent = Sent::default();
    let failed = bounded(flow.start("2.4.0", || async { Err("offline".to_string()) }, &sent.emit())).await;
    assert!(matches!(failed.unwrap().phase, UpdatePhase::Error { stage: ErrorStage::Download, .. }));
    assert!(!flow.is_busy());
    let unsupported = bounded(flow.start("2.4.0", || async { Ok(Checked::Unsupported) }, &sent.emit())).await;
    assert_eq!(unsupported.unwrap().phase, UpdatePhase::Unsupported);
    assert!(!flow.is_busy());
}

/// Windows: the installer could not start. The bytes stay for a retry without a download,
/// and the error says so.
#[tokio::test]
async fn an_installer_launch_failure_keeps_the_bytes() {
    bounded(async {
        let log = Arc::new(Log::default());
        let flow = UpdateFlow::new(true);
        let sent = Sent::default();
        let checks = AtomicUsize::new(0);
        let blocked = Fake { install_error: Some("ShellExecuteW: access denied".into()), ..Fake::new(&log) };
        flow.start("2.4.0", recheck(&checks, offer("2.4.0", blocked)), &sent.emit()).await.unwrap();

        assert_eq!(flow.install_staged(&sent.emit()), Err("ShellExecuteW: access denied".to_string()));
        let error = UpdatePhase::Error {
            version: Some("2.4.0".into()),
            stage: ErrorStage::InstallerLaunch,
            message: "ShellExecuteW: access denied".into(),
            staged: true,
        };
        assert_eq!(flow.state().phase, error);
        assert!(flow.has_staged());
        // Neither a check of the same version nor a start drops or re-downloads it.
        assert_eq!(flow.apply_check(offer("2.4.0", Fake::new(&log)), &sent.emit()).phase, error);
        flow.start("2.4.0", recheck(&checks, offer("2.4.0", Fake::new(&log))), &sent.emit()).await.unwrap();
        assert_eq!(flow.install_staged(&sent.emit()).unwrap_err(), "ShellExecuteW: access denied");
        assert_eq!(log.installs(), [b"package".to_vec(), b"package".to_vec()]);
        assert_eq!(log.downloads(), 1);
    })
    .await;
}

/// The network failed between the offer and the click: a download error for the agreed
/// version, sent to every window, so the dialog offers a retry.
#[tokio::test]
async fn a_failed_recheck_is_a_download_error() {
    bounded(async {
        let log = Arc::new(Log::default());
        let flow = UpdateFlow::new(true);
        let sent = Sent::default();
        let checks = AtomicUsize::new(0);
        flow.apply_check(offer("2.4.0", Fake::new(&log)), &sent.emit());
        let state = flow.start("2.4.0", || async { Err("error sending request".to_string()) }, &sent.emit()).await.unwrap();
        let error = UpdatePhase::Error {
            version: Some("2.4.0".into()),
            stage: ErrorStage::Download,
            message: "error sending request".into(),
            staged: false,
        };
        assert_eq!(state.phase, error);
        assert_eq!(sent.phases().last(), Some(&error));
        assert_eq!(log.downloads(), 0);
        assert!(!flow.is_busy());

        let retry = flow.start("2.4.0", recheck(&checks, offer("2.4.0", Fake::new(&log))), &sent.emit()).await.unwrap();
        assert_eq!(retry.phase, UpdatePhase::Downloaded { version: "2.4.0".into() });
    })
    .await;
}

/// Install and reopen waits on the quit question. Meanwhile a check neither fetches nor
/// drops the staged package, whatever the endpoint says, and a second install or a start is
/// told one runs; the handover then installs that package, once.
#[tokio::test]
async fn a_pending_handover_holds_the_staged_package() {
    bounded(async {
        let log = Arc::new(Log::default());
        let flow = UpdateFlow::new(true);
        let sent = Sent::default();
        let checks = AtomicUsize::new(0);
        let fetched = AtomicUsize::new(0);
        let staged = flow.start("2.4.0", recheck(&checks, offer("2.4.0", Fake::new(&log))), &sent.emit()).await.unwrap();
        let hold = flow.hold_for_handover().unwrap();

        let checked = flow.check(recheck(&fetched, offer("2.5.0", Fake::new(&log))), &sent.emit()).await.unwrap();
        assert_eq!(checked, staged);
        assert_eq!(fetched.load(Ordering::SeqCst), 0, "no network while an install waits");
        assert_eq!(flow.apply_check(Checked::UpToDate, &sent.emit()), staged);
        assert!(flow.has_staged());

        assert_eq!(flow.hold_for_handover().map(drop), Err(IN_PROGRESS.to_string()));
        let start = flow.start("2.5.0", recheck(&checks, offer("2.5.0", Fake::new(&log))), &sent.emit()).await;
        assert_eq!(start, Err(IN_PROGRESS.to_string()));
        assert_eq!(log.downloads(), 1);

        flow.install_staged(&sent.emit()).unwrap();
        drop(hold);
        assert_eq!(log.installs(), [b"package".to_vec()]);
    })
    .await;
}

/// The hold lives in the handover: a failed installer launch after it ran, or a Cancel or
/// plain quit that drops it unrun, releases the package for a retry or a check.
#[tokio::test]
async fn the_handover_releases_its_hold_when_dropped() {
    bounded(async {
        let log = Arc::new(Log::default());
        let flow = UpdateFlow::new(true);
        let sent = Sent::default();
        let checks = AtomicUsize::new(0);
        assert_eq!(flow.hold_for_handover().map(drop), Err(NOT_STAGED.to_string()));
        let blocked = Fake { install_error: Some("ShellExecuteW: access denied".into()), ..Fake::new(&log) };
        flow.start("2.4.0", recheck(&checks, offer("2.4.0", blocked)), &sent.emit()).await.unwrap();

        // It ran and the installer did not start: the bytes are back, a retry may hold them.
        let hold = flow.hold_for_handover().unwrap();
        let emit = sent.emit();
        let handover: Box<dyn FnOnce() + Send + '_> = Box::new(|| {
            assert!(flow.install_staged(&emit).is_err());
            drop(hold);
        });
        handover();
        assert!(flow.has_staged());

        // Cancel or a plain quit: dropped, never run.
        let hold = flow.hold_for_handover().unwrap();
        let handover: Box<dyn FnOnce() + Send> = Box::new(move || drop(hold));
        drop(handover);

        let fetched = AtomicUsize::new(0);
        let checked = flow.check(recheck(&fetched, offer("2.5.0", Fake::new(&log))), &sent.emit()).await.unwrap();
        assert_eq!(checked.phase, available("2.5.0"));
        assert_eq!(fetched.load(Ordering::SeqCst), 1);
        assert!(!flow.has_staged());
        assert_eq!(log.installs().len(), 1);
    })
    .await;
}

/// A check that began before a start, or before Install and reopen, and answers after it
/// changes nothing: the endpoint may have moved on in between, and the fresh package stays.
#[tokio::test]
async fn a_check_older_than_a_start_or_a_handover_is_stale() {
    bounded(async {
        let log = Arc::new(Log::default());
        let flow = UpdateFlow::new(true);
        let sent = Sent::default();
        let emit = sent.emit();
        let checks = AtomicUsize::new(0);
        let asked = AtomicUsize::new(0);
        let answer = Notify::new();
        let (log_ref, asked_ref, answer_ref) = (&log, &asked, &answer);
        let slow_check = |checked: fn(&Arc<Log>) -> Checked<Fake>| {
            flow.check(
                move || async move {
                    asked_ref.fetch_add(1, Ordering::SeqCst);
                    answer_ref.notified().await;
                    Ok(checked(log_ref))
                },
                &emit,
            )
        };
        let asked_once = |n: usize| async move {
            while asked_ref.load(Ordering::SeqCst) < n {
                tokio::task::yield_now().await;
            }
        };

        // A start stages 2.4.0 while a check waits; the check then answers 2.5.0.
        let start = async {
            asked_once(1).await;
            let state = flow.start("2.4.0", recheck(&checks, offer("2.4.0", Fake::new(&log))), &emit).await;
            answer.notify_one();
            state
        };
        let (checked, started) = tokio::join!(slow_check(|log| offer("2.5.0", Fake::new(log))), start);
        let staged = started.unwrap();
        assert_eq!(staged.phase, UpdatePhase::Downloaded { version: "2.4.0".into() });
        assert_eq!(checked.unwrap(), staged);

        // Install and reopen, then Cancel, while a check waits; the check then answers up to date.
        let cancel = async {
            asked_once(2).await;
            drop(flow.hold_for_handover().unwrap());
            answer.notify_one();
        };
        let (checked, ()) = tokio::join!(slow_check(|_| Checked::UpToDate), cancel);
        assert_eq!(checked.unwrap(), staged);
        assert!(flow.has_staged());
    })
    .await;
}

#[test]
fn progress_is_throttled() {
    let t0 = Instant::now();
    let at = |ms: u64| t0 + Duration::from_millis(ms);
    let mut progress = Progress::new("2.4.0".into(), t0);
    assert_eq!(progress.chunk(100, Some(1000), at(100)), None);
    let due = progress.chunk(100, Some(1000), at(250)).unwrap();
    assert_eq!(due, UpdatePhase::Downloading { version: "2.4.0".into(), received: 200, total: Some(1000) });
    assert_eq!(progress.chunk(100, Some(1000), at(400)), None);
    assert!(progress.chunk(100, Some(1000), at(500)).is_some());
    assert_eq!(progress.phase(), UpdatePhase::Downloading { version: "2.4.0".into(), received: 400, total: Some(1000) });
}

/// A thousand fast chunks send a handful of progress states; the last one is complete.
#[tokio::test]
async fn a_fast_download_sends_few_progress_states() {
    let log = Arc::new(Log::default());
    let flow = UpdateFlow::new(true);
    let sent = Sent::default();
    let checks = AtomicUsize::new(0);
    let many = Fake { chunks: 1000, ..Fake::new(&log) };
    bounded(flow.start("2.4.0", recheck(&checks, offer("2.4.0", many)), &sent.emit())).await.unwrap();
    let progress: Vec<_> = sent.phases().into_iter().filter(|p| matches!(p, UpdatePhase::Downloading { .. })).collect();
    assert!(progress.len() >= 2 && progress.len() < 10, "{}", progress.len());
    assert_eq!(progress[0], UpdatePhase::Downloading { version: "2.4.0".into(), received: 0, total: None });
    assert_eq!(
        progress.last().unwrap(),
        &UpdatePhase::Downloading { version: "2.4.0".into(), received: 1_024_000, total: Some(1_024_000) }
    );
}

#[test]
fn skipped_means_the_same_release() {
    assert!(is_skipped("2.4.0", Some("2.4.0")));
    assert!(is_skipped("2.4.0", Some(" 2.4.0 ")));
    assert!(is_skipped("2.4.0+build.7", Some("2.4.0")), "build metadata is the same release");
    assert!(!is_skipped("2.5.0", Some("2.4.0")), "a newer release shows");
    assert!(!is_skipped("2.4.0", Some("2.4.0-rc.1")));
    assert!(!is_skipped("2.4.0", None));
    for stored in ["", "latest", "2.4", "v2.4.0"] {
        assert!(!is_skipped("2.4.0", Some(stored)), "{stored}");
    }
}

#[test]
fn skipping_marks_only_that_offer() {
    let log = Arc::new(Log::default());
    let flow = UpdateFlow::new(false);
    let sent = Sent::default();
    flow.apply_check(offer("2.4.0", Fake::new(&log)), &sent.emit());
    assert_eq!(flow.mark_skipped("2.5.0", &sent.emit()).phase, available("2.4.0"));
    let state = flow.mark_skipped("2.4.0", &sent.emit());
    assert_eq!(
        state.phase,
        UpdatePhase::Available { version: "2.4.0".into(), current_version: "2.3.0".into(), notes: None, skipped: true }
    );
    assert_eq!(state.seq, 2);
    assert_eq!(flow.mark_skipped("2.4.0", &sent.emit()), state, "once");
    assert_eq!(sent.phases().len(), 2);
}
