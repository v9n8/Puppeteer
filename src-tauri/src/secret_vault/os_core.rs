//! The platform-free part of the secret-notes clipboard and screen-lock code
//! for Windows and Linux: when to clear, which formats / targets to offer and
//! with what, how the WTS lock flag reads, how lock sources combine. The OS
//! shims (`win.rs`, `linux.rs`) only call the API; everything here is tested
//! on any OS.
//!
//! Only `std`: the Windows check crate includes this file. Each item is used by
//! one shim only, so the other OSes allow it unused.

use std::ffi::OsStr;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

/// Clear only what this process put there and nothing replaced since: Windows
/// compares clipboard sequence numbers, Linux the generation it still owns.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
pub(super) fn should_clear(current: Option<isize>, pending: Option<isize>) -> bool {
    matches!((current, pending), (Some(c), Some(p)) if c == p)
}

// ---- Windows ------------------------------------------------------------------

/// Registered formats that keep the text out of clipboard history, cloud sync
/// and clipboard monitors; each is set to a DWORD 0.
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) const WIN_MARKER_FORMATS: [&str; 3] =
    ["ExcludeClipboardContentFromMonitorProcessing", "CanIncludeInClipboardHistory", "CanUploadToCloudClipboard"];

#[cfg_attr(not(windows), allow(dead_code))]
pub(super) const DWORD_ZERO: [u8; 4] = [0; 4];

/// `OpenClipboard` fails while another app holds the clipboard: try this often, this far apart.
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) const OPEN_TRIES: u32 = 5;
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) const OPEN_WAIT: Duration = Duration::from_millis(20);

/// `CF_UNICODETEXT` payload: UTF-16 with a trailing NUL. The caller wipes it.
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn utf16_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Run `attempt` up to `tries` times, calling `wait` between two tries.
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn retry<T>(tries: u32, mut attempt: impl FnMut() -> Option<T>, mut wait: impl FnMut()) -> Option<T> {
    for i in 0..tries {
        if i > 0 {
            wait();
        }
        if let Some(v) = attempt() {
            return Some(v);
        }
    }
    None
}

#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, PartialEq, Eq)]
pub(super) enum LockState {
    Locked,
    Unlocked,
    Unknown,
}

/// Lock state from the bytes of a `WTSINFOEXW` (`WTSSessionInfoEx`): `Level`
/// (u32) at 0 must be 1; `WTSINFOEX_LEVEL1_W` starts at 8 (it holds
/// LARGE_INTEGERs, so it is 8-aligned) and its `SessionFlags` (i32) is at
/// 8 + 8. `WTS_SESSIONSTATE_LOCK` = 0, `UNLOCK` = 1, anything else (e.g.
/// `UNKNOWN` = -1) is unknown and counts as not locked. Windows 7 / 2008 R2
/// report the two flags the other way round; they are not supported targets.
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn wts_lock_state(info: &[u8]) -> LockState {
    let read = |at: usize| info.get(at..at + 4).and_then(|b| <[u8; 4]>::try_from(b).ok()).map(i32::from_le_bytes);
    match (read(0), read(16)) {
        (Some(1), Some(0)) => LockState::Locked,
        (Some(1), Some(1)) => LockState::Unlocked,
        _ => LockState::Unknown,
    }
}

// ---- Linux --------------------------------------------------------------------

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(super) const LINUX_TEXT_TARGETS: [&str; 4] = ["UTF8_STRING", "text/plain;charset=utf-8", "STRING", "TEXT"];

/// KDE convention clipboard managers honour to keep a copy out of their history.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(super) const LINUX_HINT_TARGET: &str = "x-kde-passwordManagerHint";
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(super) const LINUX_HINT_VALUE: &[u8] = b"secret";

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug, PartialEq, Eq)]
pub(super) enum LinuxPayload {
    Text,
    Hint,
}

/// Targets offered, each with its `info` number (its index).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(super) fn linux_targets() -> impl Iterator<Item = (&'static str, u32)> {
    LINUX_TEXT_TARGETS.into_iter().chain([LINUX_HINT_TARGET]).zip(0u32..)
}

/// What a paste of target `info` gets.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(super) fn linux_payload(info: u32) -> Option<LinuxPayload> {
    let text = LINUX_TEXT_TARGETS.len() as u32;
    match info {
        i if i < text => Some(LinuxPayload::Text),
        i if i == text => Some(LinuxPayload::Hint),
        _ => None,
    }
}

/// Whether an X11 or Wayland display is named; without one GTK has no clipboard.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(super) fn display_available(display: Option<&OsStr>, wayland: Option<&OsStr>) -> bool {
    [display, wayland].into_iter().flatten().any(|v| !v.is_empty())
}

/// Locked if any source says so. Sources are asked in order and only until one
/// says locked; an absent source or an error (`None`) counts as not locked.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(super) fn any_locked(sources: impl IntoIterator<Item = Option<bool>>) -> bool {
    sources.into_iter().any(|s| s == Some(true))
}

/// Handshake between a caller waiting for work queued on the GTK thread and
/// that work: whichever of `start` / `abandon` comes first wins, so a copy the
/// caller gave up on is never put on the clipboard late.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(super) struct HopGate(AtomicU8);

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
impl HopGate {
    const PENDING: u8 = 0;
    const STARTED: u8 = 1;
    const ABANDONED: u8 = 2;

    pub(super) const fn new() -> Self {
        Self(AtomicU8::new(Self::PENDING))
    }

    /// The queued work: true if it may run (the caller still waits).
    pub(super) fn start(&self) -> bool {
        self.0.compare_exchange(Self::PENDING, Self::STARTED, Ordering::SeqCst, Ordering::SeqCst).is_ok()
    }

    /// The caller on timeout: true if the work will never run.
    pub(super) fn abandon(&self) -> bool {
        self.0.compare_exchange(Self::PENDING, Self::ABANDONED, Ordering::SeqCst, Ordering::SeqCst).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn clears_only_the_copy_still_there() {
        assert!(should_clear(Some(7), Some(7)));
        assert!(!should_clear(Some(8), Some(7)));
        assert!(!should_clear(None, Some(7)));
    }

    #[test]
    fn nothing_pending_clears_nothing() {
        assert!(!should_clear(Some(7), None));
        assert!(!should_clear(None, None));
    }

    #[test]
    fn windows_markers_are_the_three_formats_with_a_zero_dword() {
        assert_eq!(
            WIN_MARKER_FORMATS,
            ["ExcludeClipboardContentFromMonitorProcessing", "CanIncludeInClipboardHistory", "CanUploadToCloudClipboard"]
        );
        assert_eq!(DWORD_ZERO, [0, 0, 0, 0]);
    }

    #[test]
    fn windows_text_is_utf16_with_a_trailing_nul() {
        assert_eq!(utf16_nul("ab"), [0x61, 0x62, 0]);
        assert_eq!(utf16_nul(""), [0]);
    }

    #[test]
    fn windows_text_keeps_characters_outside_the_bmp() {
        let v = utf16_nul("pw🔑");
        assert_eq!(v.len(), 5); // p, w, surrogate pair, NUL
        assert!((0xD800..0xDC00).contains(&v[2]) && (0xDC00..0xE000).contains(&v[3]));
        assert_eq!(v.last(), Some(&0));
        assert_eq!(String::from_utf16(&v[..v.len() - 1]).ok().as_deref(), Some("pw🔑"));
    }

    #[test]
    fn linux_offers_the_text_targets_and_the_hint() {
        let targets: Vec<_> = linux_targets().collect();
        assert_eq!(
            targets,
            [
                ("UTF8_STRING", 0),
                ("text/plain;charset=utf-8", 1),
                ("STRING", 2),
                ("TEXT", 3),
                ("x-kde-passwordManagerHint", 4)
            ]
        );
        for (_, info) in &targets[..4] {
            assert_eq!(linux_payload(*info), Some(LinuxPayload::Text));
        }
        assert_eq!(linux_payload(4), Some(LinuxPayload::Hint));
        assert_eq!(linux_payload(5), None);
        assert_eq!(LINUX_HINT_VALUE, b"secret");
    }

    fn wts(level: i32, flags: i32) -> Vec<u8> {
        let mut b = vec![0u8; 24];
        b[0..4].copy_from_slice(&level.to_le_bytes());
        b[8..12].copy_from_slice(&3i32.to_le_bytes()); // SessionId
        b[12..16].copy_from_slice(&0i32.to_le_bytes()); // SessionState (WTSActive)
        b[16..20].copy_from_slice(&flags.to_le_bytes());
        b
    }

    #[test]
    fn wts_session_flags_read_as_lock_state() {
        assert_eq!(wts_lock_state(&wts(1, 0)), LockState::Locked);
        assert_eq!(wts_lock_state(&wts(1, 1)), LockState::Unlocked);
        assert_eq!(wts_lock_state(&wts(1, -1)), LockState::Unknown);
        assert_eq!(wts_lock_state(&wts(2, 0)), LockState::Unknown);
        assert_eq!(wts_lock_state(&wts(1, 0)[..19]), LockState::Unknown);
        assert_eq!(wts_lock_state(&[]), LockState::Unknown);
    }

    #[test]
    fn any_source_saying_locked_wins_and_stops_the_asking() {
        assert!(any_locked([None, Some(true)]));
        assert!(!any_locked([Some(false), None]));
        assert!(!any_locked([]));
        let asked = Cell::new(0);
        let source = |answer: Option<bool>| {
            asked.set(asked.get() + 1);
            answer
        };
        assert!(any_locked([Some(true), Some(false)].into_iter().map(source)));
        assert_eq!(asked.get(), 1);
    }

    #[test]
    fn a_display_is_needed_for_the_linux_clipboard() {
        let os = |s: &'static str| Some(OsStr::new(s));
        assert!(!display_available(None, None));
        assert!(!display_available(os(""), os("")));
        assert!(display_available(os(":0"), None));
        assert!(display_available(None, os("wayland-0")));
    }

    #[test]
    fn retry_waits_between_tries_only() {
        let (tries, waits) = (Cell::new(0), Cell::new(0));
        let got = retry(
            5,
            || {
                tries.set(tries.get() + 1);
                (tries.get() == 3).then_some("open")
            },
            || waits.set(waits.get() + 1),
        );
        assert_eq!((got, tries.get(), waits.get()), (Some("open"), 3, 2));

        let (tries, waits) = (Cell::new(0), Cell::new(0));
        let got: Option<()> = retry(
            OPEN_TRIES,
            || {
                tries.set(tries.get() + 1);
                None
            },
            || waits.set(waits.get() + 1),
        );
        assert_eq!((got, tries.get(), waits.get()), (None, OPEN_TRIES, OPEN_TRIES - 1));
    }

    #[test]
    fn hop_gate_lets_only_the_first_side_win() {
        let gate = HopGate::new();
        assert!(gate.start());
        assert!(!gate.abandon());

        let gate = HopGate::new();
        assert!(gate.abandon());
        assert!(!gate.start());
    }
}
