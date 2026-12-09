//! Pinning the home root at startup, so a fresh install stays on it.
//!
//! [`super::resolve`] picks Home on a fresh install only because the legacy `data.db` is absent:
//! an old build run once later would create it, and the next start would silently switch back to
//! Legacy. [`pin`] writes the [`MARKER`] into every Home root that lacks it, so the layout no
//! longer depends on that absence. It also notes when a legacy `data.db` still sits beside the
//! home root: logged on every start, shown to the user once (the [`NOTICE_SEEN`] flag).
//!
//! Only the marker and the flag are ever written, both in the home root. The legacy folder is
//! only checked for `data.db`; nothing is copied, moved or deleted.
//!
//! [`init`](super::init) runs before the log subscriber exists, so the outcome is kept and
//! logged by [`log_start`] once it does.

use super::{DataRoot, Layout, MARKER, NOTICE_SEEN};
use serde::Serialize;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// The older data folder beside the home root, as the one-time notice names it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DataRootNotice {
    pub legacy_dir: String,
    pub home_root: String,
}

/// What [`pin`] did and found. Default: nothing (Legacy, or no HOME).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PinOutcome {
    /// The marker could not be written (the run goes on on Home regardless).
    pub pin_error: Option<String>,
    /// The legacy app data dir, when it holds a `data.db` while Home is active.
    pub legacy_beside: Option<PathBuf>,
    /// Set when `legacy_beside` is and the user has not seen the notice yet.
    pub notice: Option<DataRootNotice>,
}

/// Home: write the marker when missing, and look for a legacy `data.db` beside. Legacy: nothing.
pub(crate) fn pin(root: &DataRoot) -> PinOutcome {
    if root.layout() != Layout::Home {
        return PinOutcome::default();
    }
    let marker = root.root().join(MARKER);
    let pin_error = create_if_missing(&marker).err().map(|e| format!("{}: {e}", marker.display()));
    let legacy = root.legacy_app_data();
    let legacy_beside = matches!(legacy.join("data.db").try_exists(), Ok(true)).then(|| legacy.to_path_buf());
    // A flag that cannot be checked counts as seen: no notice rather than one on every start.
    let unseen = matches!(root.root().join(NOTICE_SEEN).try_exists(), Ok(false));
    let notice = legacy_beside.as_ref().filter(|_| unseen).map(|legacy| DataRootNotice {
        legacy_dir: legacy.display().to_string(),
        home_root: root.root().display().to_string(),
    });
    PinOutcome { pin_error, legacy_beside, notice }
}

/// Write the notice-seen flag in the home root. Already there is fine.
pub(crate) fn mark_notice_seen(home_root: &Path) -> io::Result<()> {
    create_if_missing(&home_root.join(NOTICE_SEEN))
}

/// Create an empty file; a second instance racing to it is not an error.
fn create_if_missing(path: &Path) -> io::Result<()> {
    match std::fs::OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e),
    }
}

static OUTCOME: OnceLock<PinOutcome> = OnceLock::new();
static NOTICE: Mutex<Option<DataRootNotice>> = Mutex::new(None);

/// Keep this start's outcome for [`log_start`] and [`take_notice`]. Once per process.
pub(crate) fn remember(outcome: PinOutcome) {
    *NOTICE.lock().unwrap_or_else(|e| e.into_inner()) = outcome.notice.clone();
    let _ = OUTCOME.set(outcome);
}

/// Log what the pin step did, once the log subscriber is installed.
pub fn log_start() {
    let Some(outcome) = OUTCOME.get() else { return };
    let root = super::get().root().to_path_buf();
    if let Some(error) = &outcome.pin_error {
        tracing::warn!(event = "data_root_pin_failed", root = %root.display(), error = %error, "home root not pinned; this run stays on it");
    }
    if let Some(legacy) = &outcome.legacy_beside {
        tracing::warn!(
            event = "data_root_legacy_beside",
            home_root = %root.display(),
            legacy_dir = %legacy.display(),
            "an older data folder still exists beside the home root; it is not used"
        );
    }
}

/// The notice, once per process, and marked seen on disk so later starts do not show it again.
pub fn take_notice() -> Option<DataRootNotice> {
    let notice = NOTICE.lock().unwrap_or_else(|e| e.into_inner()).take()?;
    let root = super::get().root().to_path_buf();
    if let Err(e) = mark_notice_seen(&root) {
        tracing::warn!(event = "data_root_notice_seen_failed", root = %root.display(), error = %e, "the notice may show again next start");
    }
    Some(notice)
}
