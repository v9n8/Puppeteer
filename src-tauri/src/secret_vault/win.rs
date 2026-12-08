//! Windows: copy a secret note to the clipboard, kept out of clipboard history
//! and cloud sync, clear it later if unchanged, and read the screen-lock state.
//!
//! Declared here instead of pulling in a Windows crate (as `runs/keep_awake/win.rs`);
//! signatures and constants as in `windows-sys` 0.61 (`Win32/System/DataExchange`,
//! `Memory`, `RemoteDesktop`). Only `std`, `zeroize` and `super::os_core`: the
//! Windows check crate includes this file.

use std::ffi::c_void;
use std::ptr;
use std::thread;

use zeroize::Zeroizing;

use super::os_core::{self, LockState};

type Handle = *mut c_void;

const CF_UNICODETEXT: u32 = 13;
const GMEM_MOVEABLE: u32 = 0x0002;
/// `WTS_INFO_CLASS::WTSSessionInfoEx`.
const WTS_SESSION_INFO_EX: i32 = 25;
const WTS_CURRENT_SESSION: u32 = u32::MAX;

#[link(name = "user32")]
extern "system" {
    fn OpenClipboard(owner: Handle) -> i32;
    fn CloseClipboard() -> i32;
    fn EmptyClipboard() -> i32;
    /// Null on failure; on success the system owns `mem`.
    fn SetClipboardData(format: u32, mem: Handle) -> Handle;
    fn GetClipboardSequenceNumber() -> u32;
    /// 0 on failure.
    fn RegisterClipboardFormatW(name: *const u16) -> u32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GlobalAlloc(flags: u32, bytes: usize) -> Handle;
    fn GlobalLock(mem: Handle) -> *mut c_void;
    fn GlobalUnlock(mem: Handle) -> i32;
    fn GlobalFree(mem: Handle) -> Handle;
}

#[link(name = "wtsapi32")]
extern "system" {
    fn WTSQuerySessionInformationW(
        server: Handle,
        session: u32,
        class: i32,
        buffer: *mut *mut u16,
        bytes: *mut u32,
    ) -> i32;
    fn WTSFreeMemory(mem: *mut c_void);
}

/// The clipboard opened by this thread (no owner window), closed on drop.
struct Open;

impl Open {
    /// Another app may hold the clipboard for a moment: retry briefly.
    fn new() -> Option<Open> {
        os_core::retry(
            os_core::OPEN_TRIES,
            // SAFETY: plain call; a null owner is allowed.
            || (unsafe { OpenClipboard(ptr::null_mut()) } != 0).then_some(Open),
            || thread::sleep(os_core::OPEN_WAIT),
        )
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: this thread opened the clipboard.
        unsafe { CloseClipboard() };
    }
}

/// Hand `bytes` to the open clipboard as `format`. On success the block belongs
/// to the system; when it is refused, the copy is wiped before it is freed.
fn set(format: u32, bytes: &[u8]) -> bool {
    // SAFETY: a fresh block of `bytes.len()` bytes, written only while locked;
    // freed here only when `SetClipboardData` did not take it.
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
        if mem.is_null() {
            return false;
        }
        let at = GlobalLock(mem);
        if at.is_null() {
            GlobalFree(mem);
            return false;
        }
        ptr::copy_nonoverlapping(bytes.as_ptr(), at.cast::<u8>(), bytes.len());
        GlobalUnlock(mem);
        if !SetClipboardData(format, mem).is_null() {
            return true;
        }
        let at = GlobalLock(mem);
        if !at.is_null() {
            ptr::write_bytes(at.cast::<u8>(), 0, bytes.len());
            GlobalUnlock(mem);
        }
        GlobalFree(mem);
        false
    }
}

/// Put `text` on the clipboard as Unicode text plus the formats that keep it out
/// of history, cloud sync and monitors, in one transaction. Returns the clipboard
/// sequence number, to clear it later only if nothing replaced it.
pub fn clipboard_put(text: &str) -> Result<isize, String> {
    let wide = Zeroizing::new(os_core::utf16_nul(text));
    let open = Open::new().ok_or("clipboard_failed")?;
    // SAFETY: the clipboard is open by this thread.
    if unsafe { EmptyClipboard() } == 0 {
        return Err("clipboard_failed".into());
    }
    // SAFETY: the u16 buffer seen as its bytes, alive for the call.
    let bytes = unsafe { std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2) };
    let mut ok = set(CF_UNICODETEXT, bytes);
    for name in os_core::WIN_MARKER_FORMATS {
        if !ok {
            break;
        }
        let name = os_core::utf16_nul(name);
        // SAFETY: a NUL-terminated UTF-16 name.
        let format = unsafe { RegisterClipboardFormatW(name.as_ptr()) };
        ok = format != 0 && set(format, &os_core::DWORD_ZERO);
    }
    if !ok {
        // Never leave the text on the clipboard without its markers.
        // SAFETY: still open by this thread.
        unsafe { EmptyClipboard() };
        return Err("clipboard_failed".into());
    }
    drop(open);
    // SAFETY: plain call.
    Ok(unsafe { GetClipboardSequenceNumber() } as isize)
}

/// Empty the clipboard if its sequence number is still `seq`. The check and
/// the empty happen while it is open, so no other app can write in between.
/// Busy for too long: leave it (nothing to tell the user).
pub fn clipboard_clear_if(seq: isize) {
    let Some(_open) = Open::new() else { return };
    // SAFETY: plain calls, the clipboard is open by this thread.
    if os_core::should_clear(Some(unsafe { GetClipboardSequenceNumber() } as isize), Some(seq)) {
        unsafe { EmptyClipboard() };
    }
}

/// Whether this session is locked (`WTSSessionInfoEx` flags). Any error: no.
pub fn screen_locked() -> bool {
    let mut buffer: *mut u16 = ptr::null_mut();
    let mut bytes = 0u32;
    // SAFETY: out-pointers to locals; a null server is WTS_CURRENT_SERVER_HANDLE.
    let ok = unsafe {
        WTSQuerySessionInformationW(ptr::null_mut(), WTS_CURRENT_SESSION, WTS_SESSION_INFO_EX, &mut buffer, &mut bytes)
    };
    if ok == 0 || buffer.is_null() {
        return false;
    }
    // SAFETY: the API returned `bytes` readable bytes at `buffer`, freed right after.
    let state = os_core::wts_lock_state(unsafe { std::slice::from_raw_parts(buffer.cast::<u8>(), bytes as usize) });
    unsafe { WTSFreeMemory(buffer.cast()) };
    state == LockState::Locked
}
