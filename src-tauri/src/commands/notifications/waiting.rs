//! Cap on notifications waiting for a click. On macOS every waiter makes
//! `mac-notification-sys` install a 0.5 s timer on the MAIN run loop that does a
//! synchronous XPC round-trip (`deliveredNotifications`) until the notification
//! leaves Notification Center, and banners stay there until the user clears them.
//! With many runs these piled up and starved the UI thread, so past the cap the
//! oldest are withdrawn, which ends their wait as a plain dismissal.
//!
//! The queue and the cap run on every OS; only withdrawing is macOS-only. Windows
//! toasts expire on their own (their waiter ends then); a freedesktop
//! notification could only be closed through the handle the waiter holds.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use tauri::AppHandle;

/// Most notifications kept waiting for a click at once.
const MAX_WAITING: usize = 5;

/// A notification still waiting for its click, identified by what it shows:
/// the crate does not expose the identifier it gives the notification.
#[derive(Clone, Debug, PartialEq)]
struct Waiting {
    id: u64,
    // Only macOS reads them, to find the notification to withdraw.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    title: String,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    body: String,
}

static WAITING: Mutex<VecDeque<Waiting>> = Mutex::new(VecDeque::new());
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

/// Queue `entry` and return copies of the entries past `cap`, oldest first.
/// They stay queued until their waiter actually ends (`unregister`), so one that
/// a withdrawal missed is returned, and withdrawn, again on the next call.
fn push_capped(queue: &mut VecDeque<Waiting>, entry: Waiting, cap: usize) -> Vec<Waiting> {
    queue.push_back(entry);
    let excess = queue.len().saturating_sub(cap);
    queue.iter().take(excess).cloned().collect()
}

fn unregister_from(queue: &mut VecDeque<Waiting>, id: u64) {
    queue.retain(|w| w.id != id);
}

/// Track a notification that is now waiting for its click, withdrawing the
/// oldest ones past `MAX_WAITING`. Returns the id to `unregister` with.
pub(super) fn register(app: &AppHandle, title: &str, body: &str) -> u64 {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let entry = Waiting {
        id,
        title: title.to_string(),
        body: body.to_string(),
    };
    let evicted = {
        let mut queue = WAITING.lock().unwrap_or_else(|e| e.into_inner());
        push_capped(&mut queue, entry, MAX_WAITING)
    };
    withdraw(app, evicted);
    id
}

/// The wait of notification `id` ended (click, dismissal, expiry or withdrawal).
pub(super) fn unregister(id: u64) {
    let mut queue = WAITING.lock().unwrap_or_else(|e| e.into_inner());
    unregister_from(&mut queue, id);
    tracing::debug!("notifications waiting for a click: {}", queue.len());
}

/// Withdraw every notification still waiting for a click. Called when the main
/// window gains focus: the user is back in the app, where the same state
/// (pending permission, finished run...) is already shown.
pub(crate) fn withdraw_all(app: &AppHandle) {
    let all: Vec<Waiting> = {
        let queue = WAITING.lock().unwrap_or_else(|e| e.into_inner());
        queue.iter().cloned().collect()
    };
    withdraw(app, all);
}

/// Remove `entries` from Notification Center on the main thread, where the
/// crate's poll timers also run; each waiter then returns as closed.
fn withdraw(app: &AppHandle, entries: Vec<Waiting>) {
    if entries.is_empty() {
        return;
    }
    #[cfg(target_os = "macos")]
    {
        if let Err(err) = app.run_on_main_thread(move || remove_delivered(entries)) {
            tracing::warn!("failed to withdraw notifications: {err}");
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, entries);
    }
}

// NSUserNotificationCenter is deprecated, but it is the center notify-rust
// (mac-notification-sys) delivers to, so only it can remove those notifications.
#[cfg(target_os = "macos")]
#[allow(deprecated)]
fn remove_delivered(mut entries: Vec<Waiting>) {
    use objc2_foundation::NSUserNotificationCenter;

    let center = NSUserNotificationCenter::defaultUserNotificationCenter();
    for delivered in center.deliveredNotifications().iter() {
        let title = delivered.title().map(|s| s.to_string()).unwrap_or_default();
        let body = delivered
            .informativeText()
            .map(|s| s.to_string())
            .unwrap_or_default();
        if let Some(i) = entries
            .iter()
            .position(|w| w.title == title && w.body == body)
        {
            entries.swap_remove(i);
            center.removeDeliveredNotification(&delivered);
            if entries.is_empty() {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{push_capped, unregister_from, Waiting};
    use std::collections::VecDeque;

    fn entry(id: u64) -> Waiting {
        Waiting {
            id,
            title: format!("t{id}"),
            body: format!("b{id}"),
        }
    }

    fn ids(entries: &[Waiting]) -> Vec<u64> {
        entries.iter().map(|w| w.id).collect()
    }

    #[test]
    fn push_capped_returns_the_oldest_past_the_cap() {
        let mut queue = VecDeque::new();
        for id in 0..3 {
            assert!(push_capped(&mut queue, entry(id), 3).is_empty());
        }
        assert_eq!(ids(&push_capped(&mut queue, entry(3), 3)), vec![0]);
        // Entry 0 was not unregistered (its wait has not ended): retried.
        assert_eq!(ids(&push_capped(&mut queue, entry(4), 3)), vec![0, 1]);
        assert_eq!(queue.len(), 5);
    }

    #[test]
    fn unregister_from_keeps_the_rest_in_order() {
        let mut queue: VecDeque<Waiting> = (0..5).map(entry).collect();
        unregister_from(&mut queue, 0);
        assert_eq!(ids(queue.make_contiguous()), vec![1, 2, 3, 4]);
    }

    #[test]
    fn unregister_from_an_unknown_id_changes_nothing() {
        let mut queue: VecDeque<Waiting> = (0..3).map(entry).collect();
        unregister_from(&mut queue, 42);
        assert_eq!(ids(queue.make_contiguous()), vec![0, 1, 2]);
    }
}
