//! Whether the user is at the computer right now. While they are, the desktop
//! already shows its own notifications, so finished / failed runs are not
//! pushed to the phone (the `away_only` switch, on by default).
//!
//! Only the OS calls in [`desktop_idle`] are per OS; the rules are pure so
//! every branch is tested on every OS. Whatever cannot be measured counts as
//! away: the phone is then notified as before, never silenced by a guess.

use std::time::Duration;

/// No keyboard / mouse / trackpad input for this long counts as away.
pub const AWAY_AFTER: Duration = Duration::from_secs(120);

/// At the desk: the screen is not locked and the idle time is known to be
/// under `threshold`. Unknown idle counts as away.
pub fn in_use(locked: bool, idle: Option<Duration>, threshold: Duration) -> bool {
    !locked && idle.is_some_and(|d| d < threshold)
}

/// Windows: `GetTickCount()` and `LASTINPUTINFO.dwTime` are the same 32-bit
/// millisecond counter, which wraps after ~49.7 days.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn idle_from_ticks(now: u32, last_input: u32) -> Duration {
    Duration::from_millis(u64::from(now.wrapping_sub(last_input)))
}

/// Linux logind: `IdleHint` true = idle past the desktop's own threshold.
/// False only counts once the desktop has ever set the hint
/// (`IdleSinceHintMonotonic` ≠ 0): logind reports false forever for a session
/// whose desktop never sets it.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn idle_from_hint(hint: Option<bool>, since_usec: Option<u64>) -> Option<Duration> {
    match (hint, since_usec) {
        (Some(true), _) => Some(AWAY_AFTER),
        (Some(false), Some(t)) if t > 0 => Some(Duration::ZERO),
        _ => None,
    }
}

/// Blocking (window server / D-Bus): call through `spawn_blocking`.
pub fn desktop_in_use() -> bool {
    in_use(crate::secret_vault::screen_locked(), desktop_idle(), AWAY_AFTER)
}

/// Time since the last user input of any kind.
#[cfg(target_os = "macos")]
fn desktop_idle() -> Option<Duration> {
    use objc2_core_graphics::{CGEventSource, CGEventSourceStateID, CGEventType};
    // `kCGAnyInputEventType` is the C macro `(CGEventType)~0`: the crate has no constant for it.
    let any = CGEventType(u32::MAX);
    let secs = CGEventSource::seconds_since_last_event_type(CGEventSourceStateID::HIDSystemState, any);
    // NaN or negative: not a measurement.
    Duration::try_from_secs_f64(secs).ok()
}

#[cfg(windows)]
#[repr(C)]
struct LastInputInfo {
    cb_size: u32,
    dw_time: u32,
}

#[cfg(windows)]
#[link(name = "user32")]
extern "system" {
    /// 0 on failure.
    fn GetLastInputInfo(info: *mut LastInputInfo) -> i32;
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetTickCount() -> u32;
}

/// Time since the last input in this session.
#[cfg(windows)]
fn desktop_idle() -> Option<Duration> {
    let mut info = LastInputInfo { cb_size: std::mem::size_of::<LastInputInfo>() as u32, dw_time: 0 };
    // SAFETY: `info` is a live, correctly sized LASTINPUTINFO; both calls take no other state.
    let (ok, now) = unsafe { (GetLastInputInfo(&mut info), GetTickCount()) };
    (ok != 0).then(|| idle_from_ticks(now, info.dw_time))
}

/// The login session's idle hint (the desktop's own threshold, not 120 s).
#[cfg(target_os = "linux")]
fn desktop_idle() -> Option<Duration> {
    let (hint, since) = crate::secret_vault::idle_hint();
    idle_from_hint(hint, since)
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
fn desktop_idle() -> Option<Duration> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: fn(u64) -> Duration = Duration::from_secs;

    #[test]
    fn only_recent_input_on_an_unlocked_screen_is_at_the_desk() {
        assert!(in_use(false, Some(S(5)), AWAY_AFTER));
        assert!(in_use(false, Some(S(119)), AWAY_AFTER));
        assert!(!in_use(false, Some(AWAY_AFTER), AWAY_AFTER), "idle long enough");
        assert!(!in_use(true, Some(Duration::ZERO), AWAY_AFTER), "a locked screen is away");
        assert!(!in_use(false, None, AWAY_AFTER), "unknown idle is away");
        assert!(!in_use(true, None, AWAY_AFTER));
    }

    #[test]
    fn windows_ticks_give_the_idle_time_even_across_a_wrap() {
        assert_eq!(idle_from_ticks(5_000, 2_000), S(3));
        assert_eq!(idle_from_ticks(7, 7), Duration::ZERO);
        // The counter wrapped 1 s after the last input and 1 s ago.
        assert_eq!(idle_from_ticks(1_000, u32::MAX - 999), S(2));
    }

    #[test]
    fn a_linux_idle_hint_counts_only_once_the_desktop_has_set_it() {
        assert_eq!(idle_from_hint(Some(true), Some(42)), Some(AWAY_AFTER));
        assert_eq!(idle_from_hint(Some(true), None), Some(AWAY_AFTER));
        assert_eq!(idle_from_hint(Some(false), Some(42)), Some(Duration::ZERO));
        assert_eq!(idle_from_hint(Some(false), Some(0)), None, "never set by the desktop");
        assert_eq!(idle_from_hint(Some(false), None), None);
        assert_eq!(idle_from_hint(None, Some(42)), None, "no logind");
        assert_eq!(idle_from_hint(None, None), None);
        // A true hint is away; a trusted false hint is at the desk.
        assert!(!in_use(false, idle_from_hint(Some(true), Some(42)), AWAY_AFTER));
        assert!(in_use(false, idle_from_hint(Some(false), Some(42)), AWAY_AFTER));
        assert!(!in_use(false, idle_from_hint(Some(false), Some(0)), AWAY_AFTER));
    }
}
