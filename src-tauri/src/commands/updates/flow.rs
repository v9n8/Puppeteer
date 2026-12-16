//! The update flow every window shows: one state, owned here, sent to each window on change
//! (`update:state`) with a growing `seq` so a window drops a stale copy.
//!
//! Check → offer → download (signature checked by the plugin) → then, per OS:
//!
//! - **POSIX** (macOS, AppImage, deb): install at once, then wait for the user's restart.
//! - **Windows** (`stage_only`): keep the verified bytes in memory; the installer runs only
//!   when the user asks, after the quit question, because the plugin's `install` exits the
//!   process. In memory, not a temp file: nothing can swap the bytes between the signature
//!   check and the install, and they are gone when the app exits.
//!
//! The OS branch is a runtime flag, not `#[cfg]`, so both run in the tests on every OS. The
//! plugin's `Update` is behind [`Release`], so the tests drive the flow with a fake.

use super::notes::ReleaseNotes;
use semver::Version;
use serde::Serialize;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// A second start while one runs (download or install), or an install while one waits.
pub const IN_PROGRESS: &str = "update_in_progress";
/// A version argument that is not semver.
pub const BAD_VERSION: &str = "update_bad_version";
/// Install and reopen without a staged package.
pub const NOT_STAGED: &str = "update_not_staged";
/// Restart without an installed update waiting.
pub const NOT_INSTALLED: &str = "update_not_installed";
/// At most one progress event per this, plus one when the download ends.
pub const PROGRESS_EVERY: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UpdateState {
    pub seq: u64,
    #[serde(flatten)]
    pub phase: UpdatePhase,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum UpdatePhase {
    Idle,
    /// This build cannot update itself; nothing was fetched.
    Unsupported,
    UpToDate,
    Available { version: String, current_version: String, notes: Option<ReleaseNotes>, skipped: bool },
    Downloading { version: String, received: u64, total: Option<u64> },
    /// Windows only: the verified bytes are staged, no installer has run.
    Downloaded { version: String },
    /// POSIX install step.
    Installing { version: String },
    /// POSIX only: the new version is on disk and runs after a restart.
    InstalledPendingRestart { version: String },
    Error { version: Option<String>, stage: ErrorStage, message: String, staged: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorStage {
    Download,
    Signature,
    Install,
    InstallerLaunch,
}

/// A failed download: where it failed, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub stage: ErrorStage,
    pub message: String,
}

/// What the flow needs from a checked release: the plugin's `Update` in the app.
pub trait Release: Clone + Send + Sync + 'static {
    /// Download the package and check its signature; `on_chunk(bytes, total)` per chunk.
    fn fetch_package<'a>(
        &'a self,
        on_chunk: &'a mut (dyn FnMut(usize, Option<u64>) + Send),
    ) -> impl Future<Output = Result<Vec<u8>, Failure>> + Send + 'a;

    /// Install verified bytes. On Windows a success never returns: the process exits.
    fn install_package(&self, bytes: &[u8]) -> Result<(), String>;
}

/// One answer of the update endpoint, with the notes and the skip flag already read.
pub enum Checked<R> {
    Unsupported,
    UpToDate,
    Available { version: String, current_version: String, notes: Option<ReleaseNotes>, skipped: bool, release: R },
}

impl<R> Checked<R> {
    fn into_phase(self) -> UpdatePhase {
        match self {
            Self::Unsupported => UpdatePhase::Unsupported,
            Self::UpToDate => UpdatePhase::UpToDate,
            Self::Available { version, current_version, notes, skipped, .. } => {
                UpdatePhase::Available { version, current_version, notes, skipped }
            }
        }
    }
}

/// Sends a new state to every window.
pub type Emit<'a> = dyn Fn(&UpdateState) + Send + Sync + 'a;

struct Staged<R> {
    version: String,
    release: R,
    bytes: Vec<u8>,
}

struct Inner<R> {
    seq: u64,
    phase: UpdatePhase,
    /// A start is downloading or installing; replaces a global flag so tests do not share it.
    busy: bool,
    /// Install and reopen waits for its handover ([`HandoverHold`]).
    handover: bool,
    /// Grows with each start and each handover: a check that began before one is stale.
    epoch: u64,
    staged: Option<Staged<R>>,
}

impl<R> Inner<R> {
    fn state(&self) -> UpdateState {
        UpdateState { seq: self.seq, phase: self.phase.clone() }
    }

    /// No start runs and no install waits: a check may change the state, a start or an
    /// install may begin.
    fn is_free(&self) -> bool {
        !self.busy && !self.handover
    }

    /// Whether the phase changed.
    fn set(&mut self, phase: UpdatePhase) -> bool {
        if self.phase == phase {
            return false;
        }
        self.seq += 1;
        self.phase = phase;
        true
    }

    /// A check result, ignoring the busy rule (a start holds the lock itself). A pending
    /// restart stays (a newer release is offered after it); a staged package stays for its
    /// own version and is dropped for anything else.
    fn take_check(&mut self, next: UpdatePhase) -> bool {
        if matches!(self.phase, UpdatePhase::InstalledPendingRestart { .. }) {
            return false;
        }
        if let Some(staged) = &self.staged {
            if matches!(&next, UpdatePhase::Available { version, .. } if same_version(version, &staged.version)) {
                return false;
            }
            self.staged = None;
        }
        self.set(next)
    }
}

pub struct UpdateFlow<R> {
    /// Shared with a [`HandoverHold`], which outlives the borrow of the flow.
    inner: Arc<Mutex<Inner<R>>>,
    /// Windows: stage the verified bytes instead of installing them.
    stage_only: bool,
}

/// Clears `busy` on every way out of a start.
struct Busy<'a, R>(&'a UpdateFlow<R>);

impl<R> Drop for Busy<'_, R> {
    fn drop(&mut self) {
        self.0.lock().busy = false;
    }
}

/// Held from Install and reopen until its handover has run or is dropped (Cancel, a plain
/// quit). Meanwhile a check neither fetches nor drops the staged package, and a second
/// install or a start is told one runs. It lives in the handover closure, so dropping the
/// closure, run or not, is the release.
pub struct HandoverHold<R>(Arc<Mutex<Inner<R>>>);

impl<R> Drop for HandoverHold<R> {
    fn drop(&mut self) {
        lock(&self.0).handover = false;
    }
}

fn lock<R>(inner: &Mutex<Inner<R>>) -> MutexGuard<'_, Inner<R>> {
    inner.lock().unwrap_or_else(|e| e.into_inner())
}

impl<R> UpdateFlow<R> {
    fn lock(&self) -> MutexGuard<'_, Inner<R>> {
        lock(&self.inner)
    }
}

impl<R: Release> UpdateFlow<R> {
    pub fn new(stage_only: bool) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                seq: 0,
                phase: UpdatePhase::Idle,
                busy: false,
                handover: false,
                epoch: 0,
                staged: None,
            })),
            stage_only,
        }
    }

    /// Apply `change` and send the state when it changed.
    fn update(&self, emit: &Emit<'_>, change: impl FnOnce(&mut Inner<R>) -> bool) -> UpdateState {
        let (state, changed) = {
            let mut inner = self.lock();
            let changed = change(&mut inner);
            (inner.state(), changed)
        };
        if changed {
            emit(&state);
        }
        state
    }

    pub fn state(&self) -> UpdateState {
        self.lock().state()
    }

    #[cfg(test)]
    pub fn is_busy(&self) -> bool {
        self.lock().busy
    }

    #[cfg(test)]
    pub fn has_staged(&self) -> bool {
        self.lock().staged.is_some()
    }

    pub fn is_pending_restart(&self) -> bool {
        matches!(self.lock().phase, UpdatePhase::InstalledPendingRestart { .. })
    }

    /// Take a check result, unless a start runs or an install waits.
    pub fn apply_check(&self, checked: Checked<R>, emit: &Emit<'_>) -> UpdateState {
        let next = checked.into_phase();
        self.update(emit, |inner| inner.is_free() && inner.take_check(next))
    }

    /// Check now, unless a start runs or an install waits: then the current state, and no
    /// network. An answer that arrives after a start or a handover began is stale (the
    /// endpoint may have changed in between) and changes nothing.
    pub async fn check<F, Fut>(&self, fetch: F, emit: &Emit<'_>) -> Result<UpdateState, String>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<Checked<R>, String>>,
    {
        let epoch = {
            let inner = self.lock();
            if !inner.is_free() {
                return Ok(inner.state());
            }
            inner.epoch
        };
        let next = fetch().await?.into_phase();
        Ok(self.update(emit, |inner| inner.epoch == epoch && inner.is_free() && inner.take_check(next)))
    }

    /// The user agreed to `version`. Nothing is downloaded when it is already staged, when a
    /// restart is pending, or when `recheck` (the endpoint) now offers another version: that
    /// one becomes the offer, for a fresh choice. A failed re-check is a download error, so
    /// the windows offer a retry.
    pub async fn start<F, Fut>(&self, version: &str, recheck: F, emit: &Emit<'_>) -> Result<UpdateState, String>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<Checked<R>, String>>,
    {
        Version::parse(version).map_err(|_| BAD_VERSION.to_string())?;
        let _busy = self.take_busy()?;
        {
            let inner = self.lock();
            let staged = inner.staged.as_ref().is_some_and(|s| same_version(&s.version, version));
            if staged || matches!(inner.phase, UpdatePhase::InstalledPendingRestart { .. }) {
                return Ok(inner.state());
            }
        }
        let (version, release) = match recheck().await {
            Ok(Checked::Available { version: offered, release, .. }) if same_version(&offered, version) => (offered, release),
            Err(message) => {
                let error = UpdatePhase::Error { version: Some(version.into()), stage: ErrorStage::Download, message, staged: false };
                return Ok(self.update(emit, |inner| inner.set(error)));
            }
            Ok(other) => {
                let next = other.into_phase();
                return Ok(self.update(emit, |inner| inner.take_check(next)));
            }
        };

        let mut progress = Progress::new(version.clone(), Instant::now());
        self.update(emit, |inner| {
            inner.staged = None;
            inner.set(progress.phase())
        });
        let fetched = {
            let mut on_chunk = |bytes: usize, total: Option<u64>| {
                if let Some(phase) = progress.chunk(bytes, total, Instant::now()) {
                    self.update(emit, |inner| inner.set(phase));
                }
            };
            release.fetch_package(&mut on_chunk).await
        };
        let bytes = match fetched {
            Ok(bytes) => bytes,
            Err(Failure { stage, message }) => {
                let error = UpdatePhase::Error { version: Some(version), stage, message, staged: false };
                return Ok(self.update(emit, |inner| inner.set(error)));
            }
        };
        self.update(emit, |inner| inner.set(progress.phase()));

        if self.stage_only {
            return Ok(self.update(emit, |inner| {
                inner.staged = Some(Staged { version: version.clone(), release, bytes });
                inner.set(UpdatePhase::Downloaded { version })
            }));
        }
        self.update(emit, |inner| inner.set(UpdatePhase::Installing { version: version.clone() }));
        let installed = tokio::task::spawn_blocking(move || release.install_package(&bytes))
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
        let next = match installed {
            Ok(()) => UpdatePhase::InstalledPendingRestart { version },
            Err(message) => UpdatePhase::Error { version: Some(version), stage: ErrorStage::Install, message, staged: false },
        };
        Ok(self.update(emit, |inner| inner.set(next)))
    }

    fn take_busy(&self) -> Result<Busy<'_, R>, String> {
        let mut inner = self.lock();
        if !inner.is_free() {
            return Err(IN_PROGRESS.into());
        }
        inner.busy = true;
        inner.epoch += 1;
        Ok(Busy(self))
    }

    /// Install and reopen (Windows): hold the staged package until the handover has run or
    /// is dropped. Refused while a start runs or another install waits.
    pub fn hold_for_handover(&self) -> Result<HandoverHold<R>, String> {
        let mut inner = self.lock();
        if !inner.is_free() {
            return Err(IN_PROGRESS.into());
        }
        if inner.staged.is_none() {
            return Err(NOT_STAGED.into());
        }
        inner.handover = true;
        inner.epoch += 1;
        Ok(HandoverHold(self.inner.clone()))
    }

    /// Run the staged installer (Windows, after the quit question and the cleanup), under a
    /// [`HandoverHold`]. The package leaves the flow first, so it is used once at a time. A
    /// launch failure puts it back: the error says `staged` and a retry needs no new download.
    pub fn install_staged(&self, emit: &Emit<'_>) -> Result<(), String> {
        let staged = self.lock().staged.take();
        let Some(Staged { version, release, bytes }) = staged else {
            let error = UpdatePhase::Error {
                version: None,
                stage: ErrorStage::InstallerLaunch,
                message: NOT_STAGED.into(),
                staged: false,
            };
            self.update(emit, |inner| inner.set(error));
            return Err(NOT_STAGED.into());
        };
        match release.install_package(&bytes) {
            // Only off Windows: the installer took over, nothing is left to show.
            Ok(()) => {
                self.update(emit, |inner| inner.set(UpdatePhase::Idle));
                Ok(())
            }
            Err(message) => {
                let error = UpdatePhase::Error {
                    version: Some(version.clone()),
                    stage: ErrorStage::InstallerLaunch,
                    message: message.clone(),
                    staged: true,
                };
                self.update(emit, |inner| {
                    inner.staged = Some(Staged { version, release, bytes });
                    inner.set(error)
                });
                Err(message)
            }
        }
    }

    /// The user skipped `version`: an open offer of it says so (no popup for it again).
    pub fn mark_skipped(&self, version: &str, emit: &Emit<'_>) -> UpdateState {
        self.update(emit, |inner| {
            let Inner { seq, phase, .. } = inner;
            match phase {
                UpdatePhase::Available { version: offered, skipped, .. } if !*skipped && same_version(offered, version) => {
                    *skipped = true;
                    *seq += 1;
                    true
                }
                _ => false,
            }
        })
    }
}

/// Download progress, throttled to one phase per [`PROGRESS_EVERY`].
struct Progress {
    version: String,
    received: u64,
    total: Option<u64>,
    last: Instant,
}

impl Progress {
    fn new(version: String, now: Instant) -> Self {
        Self { version, received: 0, total: None, last: now }
    }

    fn phase(&self) -> UpdatePhase {
        UpdatePhase::Downloading { version: self.version.clone(), received: self.received, total: self.total }
    }

    /// Count a chunk; the phase to send when one is due.
    fn chunk(&mut self, bytes: usize, total: Option<u64>, now: Instant) -> Option<UpdatePhase> {
        self.received += bytes as u64;
        self.total = total;
        if now.duration_since(self.last) < PROGRESS_EVERY {
            return None;
        }
        self.last = now;
        Some(self.phase())
    }
}

/// Same release by semver (`2.4.0` = `2.4.0`); text equality when one does not parse.
fn same_version(a: &str, b: &str) -> bool {
    match (Version::parse(a), Version::parse(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Whether the offer is the version the user skipped: same semver precedence. A stored value
/// that does not parse skips nothing.
pub fn is_skipped(offered: &str, stored: Option<&str>) -> bool {
    match (Version::parse(offered), stored.map(|s| Version::parse(s.trim()))) {
        (Ok(offered), Some(Ok(stored))) => offered.cmp_precedence(&stored).is_eq(),
        _ => false,
    }
}

#[cfg(test)]
#[path = "flow_tests.rs"]
mod tests;
