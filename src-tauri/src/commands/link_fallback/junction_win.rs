//! Make an NTFS junction through the two Kernel32 calls it needs, declared
//! here as in `procs/win_ps/win.rs` instead of pulling in a Windows crate.
//! std reads junctions back (`read_link`, `is_symlink`) and removes them
//! without following (`remove_dir`), so only creation lives here.

use super::mount_point_buffer;
use std::ffi::c_void;
use std::fs;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, HandleOrInvalid, OwnedHandle};
use std::path::Path;

const GENERIC_WRITE: u32 = 0x4000_0000;
const OPEN_EXISTING: u32 = 3;
/// Open the folder itself, not what a reparse point leads to.
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
/// Needed to open a folder at all.
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const FSCTL_SET_REPARSE_POINT: u32 = 0x0009_00A4;

#[link(name = "kernel32")]
extern "system" {
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        security: *const c_void,
        disposition: u32,
        flags: u32,
        template: *mut c_void,
    ) -> *mut c_void;
    fn DeviceIoControl(
        device: *mut c_void,
        code: u32,
        in_buf: *const c_void,
        in_len: u32,
        out_buf: *mut c_void,
        out_len: u32,
        returned: *mut u32,
        overlapped: *mut c_void,
    ) -> i32;
}

/// Make `dest` (which must not exist) a junction to the absolute folder `target`.
/// A half-made `dest` is removed again on failure.
pub(super) fn create_junction(target: &Path, dest: &Path) -> io::Result<()> {
    let target = target.to_str().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "target is not valid UTF-8"))?;
    let buffer = mount_point_buffer(target).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    fs::create_dir(dest)?;
    set_reparse_point(dest, &buffer).inspect_err(|_| {
        let _ = fs::remove_dir(dest);
    })
}

fn set_reparse_point(dest: &Path, buffer: &[u8]) -> io::Result<()> {
    let name: Vec<u16> = dest.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: `name` is NUL-terminated and outlives the call; the other pointers are null as allowed.
    let raw = unsafe {
        CreateFileW(
            name.as_ptr(),
            GENERIC_WRITE,
            0,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        )
    };
    // SAFETY: `raw` is a new handle (or INVALID_HANDLE_VALUE, checked by `HandleOrInvalid`) nothing else owns.
    let handle = OwnedHandle::try_from(unsafe { HandleOrInvalid::from_raw_handle(raw) })
        .map_err(|_| io::Error::last_os_error())?;
    let mut returned = 0u32;
    // SAFETY: `buffer` is a complete REPARSE_DATA_BUFFER built by `mount_point_buffer` and outlives the
    // call; its length is at most 16 KiB; no output buffer and no overlapped I/O.
    let ok = unsafe {
        DeviceIoControl(
            handle.as_raw_handle(),
            FSCTL_SET_REPARSE_POINT,
            buffer.as_ptr().cast(),
            buffer.len() as u32,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
