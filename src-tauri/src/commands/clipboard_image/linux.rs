//! Linux: the clipboard's `image/png` bytes through the GTK 3 clipboard (X11, and
//! Wayland through GDK). GTK only works on its main thread, which tao owns, so the
//! request is queued there with `MainContext::invoke` (as `secret_vault/linux.rs`
//! does) and answered by `request_contents`'s callback: no nested main loop.

use std::sync::mpsc;
use std::time::Duration;

use gtk::{gdk, glib};

use super::{IMAGE_TOO_LARGE, MAX_IMAGE_BYTES};

/// How long a read waits for the clipboard owner's answer.
const READ_WAIT: Duration = Duration::from_secs(3);

/// The `image/png` bytes, empty when the clipboard holds no PNG; `None` when GTK
/// has no display here. Must not run on the GTK thread (it waits for it).
pub fn read_png() -> Result<Option<Vec<u8>>, String> {
    let (tx, rx) = mpsc::sync_channel::<Result<Option<Vec<u8>>, String>>(1);
    glib::MainContext::default().invoke(move || {
        // `invoke` runs inline when nobody owns the context yet, on the caller's thread.
        if !gtk::is_initialized_main_thread() || gdk::Display::default().is_none() {
            let _ = tx.try_send(Ok(None));
            return;
        }
        let target = gdk::Atom::intern("image/png");
        gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD).request_contents(&target, move |_, data| {
            let _ = tx.try_send(answer(data.length(), || data.data()));
        });
    });
    rx.recv_timeout(READ_WAIT).map_err(|_| "clipboard_timeout".to_string())?
}

/// The callback's answer from the selection's length (`-1` when it has none):
/// past the cap the error, before `copy` duplicates the bytes (AU-33 F-2).
fn answer(len: i32, copy: impl FnOnce() -> Vec<u8>) -> Result<Option<Vec<u8>>, String> {
    if usize::try_from(len).is_ok_and(|n| n > MAX_IMAGE_BYTES) {
        return Err(IMAGE_TOO_LARGE.into());
    }
    Ok(Some(copy()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_image_over_the_cap_is_not_copied() {
        let over = i32::try_from(MAX_IMAGE_BYTES + 1).unwrap();
        assert_eq!(answer(over, || panic!("copied past the cap")), Err(IMAGE_TOO_LARGE.into()));
    }

    #[test]
    fn clipboard_image_within_the_cap_or_empty_is_copied() {
        let cap = i32::try_from(MAX_IMAGE_BYTES).unwrap();
        assert_eq!(answer(cap, || vec![1]), Ok(Some(vec![1])));
        assert_eq!(answer(-1, Vec::new), Ok(Some(Vec::new())));
    }
}
