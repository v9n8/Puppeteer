//! Linux: the clipboard's `image/png` bytes through the GTK 3 clipboard (X11, and
//! Wayland through GDK). GTK only works on its main thread, which tao owns, so the
//! request is queued there with `MainContext::invoke` (as `secret_vault/linux.rs`
//! does) and answered by `request_contents`'s callback: no nested main loop.

use std::sync::mpsc;
use std::time::Duration;

use gtk::{gdk, glib};

/// How long a read waits for the clipboard owner's answer.
const READ_WAIT: Duration = Duration::from_secs(3);

/// The `image/png` bytes, empty when the clipboard holds no PNG; `None` when GTK
/// has no display here. Must not run on the GTK thread (it waits for it).
pub fn read_png() -> Result<Option<Vec<u8>>, String> {
    let (tx, rx) = mpsc::sync_channel::<Option<Vec<u8>>>(1);
    glib::MainContext::default().invoke(move || {
        // `invoke` runs inline when nobody owns the context yet, on the caller's thread.
        if !gtk::is_initialized_main_thread() || gdk::Display::default().is_none() {
            let _ = tx.try_send(None);
            return;
        }
        let target = gdk::Atom::intern("image/png");
        gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD).request_contents(&target, move |_, data| {
            let _ = tx.try_send(Some(data.data()));
        });
    });
    rx.recv_timeout(READ_WAIT).map_err(|_| "clipboard_timeout".to_string())
}
