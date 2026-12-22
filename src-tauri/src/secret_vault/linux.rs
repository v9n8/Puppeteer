//! Linux: copy a secret note through the GTK 3 clipboard (X11, and Wayland
//! through GDK) with the KDE password-manager hint, clear it later while
//! Puppeteer still owns it, and read the screen-lock state over D-Bus.
//!
//! GTK only works on its main thread, which tao owns for the whole event loop:
//! clipboard calls are queued there with `MainContext::invoke`. The returned
//! `isize` is a generation of Puppeteer's own copies, not a clipboard counter.

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use gtk::{gdk, glib};
use zbus::blocking::{connection, Connection};
use zbus::zvariant::{DynamicType, OwnedValue};
use zeroize::Zeroizing;

use super::os_core::{self, HopGate, LinuxPayload};

/// How long a copy waits for the GTK thread.
const HOP_WAIT: Duration = Duration::from_secs(2);
const DBUS_TIMEOUT: Duration = Duration::from_secs(2);

static NEXT_GEN: AtomicIsize = AtomicIsize::new(1);
/// Generation of the copy Puppeteer still owns on the clipboard; 0 = none.
static OWNED: AtomicIsize = AtomicIsize::new(0);

/// Lives in the data closure GTK keeps while Puppeteer owns the clipboard. GTK
/// drops the closure when another app takes the clipboard, on a new copy or on
/// `clear`, which marks the copy as gone (and wipes the text next to it).
struct OwnerGuard(isize);

impl Drop for OwnerGuard {
    fn drop(&mut self) {
        let _ = OWNED.compare_exchange(self.0, 0, Ordering::SeqCst, Ordering::SeqCst);
    }
}

pub fn clipboard_put(text: &str) -> Result<isize, String> {
    let (display, wayland) = (std::env::var_os("DISPLAY"), std::env::var_os("WAYLAND_DISPLAY"));
    if !os_core::display_available(display.as_deref(), wayland.as_deref()) {
        return Err("clipboard_unsupported".into());
    }
    let secret = Zeroizing::new(text.to_owned());
    let generation = NEXT_GEN.fetch_add(1, Ordering::SeqCst);
    let gate = Arc::new(HopGate::new());
    let (tx, rx) = mpsc::sync_channel(1);
    let queued = Arc::clone(&gate);
    // Runs inline when called on the GTK thread, else queued there.
    glib::MainContext::default().invoke(move || {
        if queued.start() {
            let _ = tx.send(put_on_main(secret, generation));
        }
    });
    match rx.recv_timeout(HOP_WAIT) {
        Ok(result) => result,
        // Too late to give up: the copy is being made, its answer comes soon.
        Err(mpsc::RecvTimeoutError::Timeout) if !gate.abandon() => {
            rx.recv().unwrap_or_else(|_| Err("clipboard_failed".into()))
        }
        Err(_) => Err("clipboard_failed".into()),
    }
}

/// On the GTK thread: offer the text and the hint until GTK drops the closure.
/// Never `set_can_store`: a clipboard manager must not be handed the secret on exit.
fn put_on_main(secret: Zeroizing<String>, generation: isize) -> Result<isize, String> {
    // `invoke` also runs inline when nobody owns the context yet (before the
    // event loop), on whatever thread called it.
    if !gtk::is_initialized_main_thread() || gdk::Display::default().is_none() {
        return Err("clipboard_unsupported".into());
    }
    let targets: Vec<_> = os_core::linux_targets()
        .map(|(target, info)| gtk::TargetEntry::new(target, gtk::TargetFlags::empty(), info))
        .collect();
    let owner = OwnerGuard(generation);
    let offered = gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD).set_with_data(&targets, move |_, data, info| {
        let _owner = &owner;
        match os_core::linux_payload(info) {
            Some(LinuxPayload::Text) => {
                data.set_text(&secret);
            }
            Some(LinuxPayload::Hint) => data.set(&data.target(), 8, os_core::LINUX_HINT_VALUE),
            None => {}
        }
    });
    if !offered {
        return Err("clipboard_failed".into());
    }
    OWNED.store(generation, Ordering::SeqCst);
    Ok(generation)
}

/// Clear the clipboard if Puppeteer still owns copy `generation`. Queued on the
/// GTK thread; nobody waits for it.
pub fn clipboard_clear_if(generation: isize) {
    if !os_core::should_clear(Some(OWNED.load(Ordering::SeqCst)), Some(generation)) {
        return;
    }
    glib::MainContext::default().invoke(move || {
        if gtk::is_initialized_main_thread()
            && os_core::should_clear(Some(OWNED.load(Ordering::SeqCst)), Some(generation))
        {
            gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD).clear();
        }
    });
}

static SYSTEM_BUS: Mutex<Option<Connection>> = Mutex::new(None);
static SESSION_BUS: Mutex<Option<Connection>> = Mutex::new(None);

/// Whether logind, the freedesktop or the GNOME screensaver says the screen is
/// locked. A missing bus or service counts as not locked, silently (polled).
pub fn screen_locked() -> bool {
    let sources: [fn() -> Option<bool>; 3] = [logind_locked, freedesktop_screensaver_active, gnome_screensaver_active];
    os_core::any_locked(sources.iter().map(|source| source()))
}

fn logind_locked() -> Option<bool> {
    let reply = call(
        &SYSTEM_BUS,
        connection::Builder::system,
        "org.freedesktop.login1",
        // systemd ≥ 243: this process's session, else the user's display session.
        "/org/freedesktop/login1/session/auto",
        "org.freedesktop.DBus.Properties",
        "Get",
        &("org.freedesktop.login1.Session", "LockedHint"),
    )?;
    let value: OwnedValue = reply.body().deserialize().ok()?;
    bool::try_from(value).ok()
}

/// The session's logind `IdleHint` and `IdleSinceHintMonotonic` (µs; 0 until
/// the desktop first sets the hint), each `None` when unreadable. Read-only;
/// used by the phone push (`remote::push::presence`), not by the vault.
pub fn idle_hint() -> (Option<bool>, Option<u64>) {
    let hint = logind_session_property("IdleHint").and_then(|v| bool::try_from(v).ok());
    let since = logind_session_property("IdleSinceHintMonotonic").and_then(|v| u64::try_from(v).ok());
    (hint, since)
}

fn logind_session_property(name: &str) -> Option<OwnedValue> {
    let reply = call(
        &SYSTEM_BUS,
        connection::Builder::system,
        "org.freedesktop.login1",
        "/org/freedesktop/login1/session/auto",
        "org.freedesktop.DBus.Properties",
        "Get",
        &("org.freedesktop.login1.Session", name),
    )?;
    reply.body().deserialize().ok()
}

fn freedesktop_screensaver_active() -> Option<bool> {
    screensaver_active("org.freedesktop.ScreenSaver", "/org/freedesktop/ScreenSaver")
}

fn gnome_screensaver_active() -> Option<bool> {
    screensaver_active("org.gnome.ScreenSaver", "/org/gnome/ScreenSaver")
}

fn screensaver_active(name: &str, path: &str) -> Option<bool> {
    let reply = call(&SESSION_BUS, connection::Builder::session, name, path, name, "GetActive", &())?;
    reply.body().deserialize().ok()
}

/// One method call on a cached bus connection, opened on first use. A broken
/// connection is dropped and reopened next time; an error reply from the
/// service (absent, no such method) leaves the connection as it is.
fn call<B: serde::Serialize + DynamicType>(
    bus: &Mutex<Option<Connection>>,
    open: fn() -> zbus::Result<connection::Builder<'static>>,
    destination: &str,
    path: &str,
    interface: &str,
    method: &str,
    body: &B,
) -> Option<zbus::Message> {
    let mut slot = bus.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        *slot = open().and_then(|b| b.method_timeout(DBUS_TIMEOUT).build()).ok();
    }
    match slot.as_ref()?.call_method(Some(destination), path, Some(interface), method, body) {
        Ok(reply) => Some(reply),
        Err(zbus::Error::MethodError(..)) => None,
        Err(_) => {
            *slot = None;
            None
        }
    }
}
