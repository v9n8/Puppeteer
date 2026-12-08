//! The Windows half of `available`: the free space of a folder's volume, and
//! the volume serial number as the disk key (what `st_dev` is on unix).
//!
//! The serial is read from an open handle, so it follows links and junctions
//! to the volume the folder really lives on, and a missing path gives `None`
//! as on unix. Two volumes with the same serial (a cloned disk) share one
//! warning: grouping only.
//!
//! Declared here instead of pulling in a Windows crate (as `process_tree/win.rs`
//! does); signatures, constant and struct as in `windows-sys` 0.61
//! (`Win32/Storage/FileSystem`, `Win32/Foundation`). Only `std`: the Windows
//! check crate includes this file.

use std::ffi::c_void;
use std::fs::OpenOptions;
use std::mem::{align_of, size_of};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::ptr::null_mut;

/// Lets `CreateFileW` open a folder.
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;

/// `FILETIME`.
#[repr(C)]
#[derive(Default)]
struct FileTime {
    low: u32,
    high: u32,
}

/// `BY_HANDLE_FILE_INFORMATION`.
#[repr(C)]
#[derive(Default)]
struct ByHandleFileInformation {
    file_attributes: u32,
    creation_time: FileTime,
    last_access_time: FileTime,
    last_write_time: FileTime,
    volume_serial_number: u32,
    file_size_high: u32,
    file_size_low: u32,
    number_of_links: u32,
    file_index_high: u32,
    file_index_low: u32,
}

// No pointer field: the same on 32- and 64-bit. A slip would make the call
// write past the struct; catch it at build time.
const _: () = assert!(size_of::<ByHandleFileInformation>() == 52);
const _: () = assert!(align_of::<ByHandleFileInformation>() == 4);

#[link(name = "kernel32")]
extern "system" {
    fn GetFileInformationByHandle(file: *mut c_void, info: *mut ByHandleFileInformation) -> i32;
    fn GetDiskFreeSpaceExW(dir: *const u16, free_to_caller: *mut u64, total: *mut u64, total_free: *mut u64) -> i32;
}

/// The volume holding `path` (its serial number) and the bytes left on it for
/// this user (quota applied, as `f_bavail` on unix). `None` when it cannot be read.
pub fn available(path: &Path) -> Option<(u64, u64)> {
    // Opened as std's `fs::metadata` does: no access rights, backup semantics
    // so that a folder opens.
    let file = OpenOptions::new().access_mode(0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(path).ok()?;
    let mut info = ByHandleFileInformation::default();
    // SAFETY: a valid open handle and a writable struct of the documented layout.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return None;
    }
    let wide = dir_arg(path);
    let mut free = 0u64;
    // SAFETY: a NUL-terminated UTF-16 path and a writable u64; both totals may be null.
    if unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, null_mut(), null_mut()) } == 0 {
        return None;
    }
    Some((u64::from(info.volume_serial_number), free))
}

/// `path` as `GetDiskFreeSpaceExW` takes it: NUL-terminated UTF-16 ending in a
/// separator. A UNC share must be given as `\\server\share\`; a trailing
/// backslash is fine on any folder, so it is added when missing.
fn dir_arg(path: &Path) -> Vec<u16> {
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if !matches!(wide.last(), Some(&c) if c == u16::from(b'\\') || c == u16::from(b'/')) {
        wide.push(u16::from(b'\\'));
    }
    // `open` in `available` already refused an interior NUL, so this is the only one.
    wide.push(0);
    wide
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_free_space_of_a_real_volume_is_read() {
        let dir = std::env::temp_dir();
        let (key, avail) = available(&dir).unwrap();
        assert!(avail > 0);
        let sub = dir.join(format!("puppeteer_disk_space_{}", std::process::id()));
        std::fs::create_dir_all(&sub).unwrap();
        let in_sub = available(&sub);
        let _ = std::fs::remove_dir(&sub);
        assert_eq!(in_sub.unwrap().0, key);
        assert!(available(Path::new("C:\\no\\such\\dir\\here")).is_none());
    }

    #[test]
    fn the_folder_is_passed_with_one_trailing_backslash() {
        let arg = |p: &str| String::from_utf16(&dir_arg(Path::new(p))).unwrap();
        assert_eq!(arg("\\\\server\\share"), "\\\\server\\share\\\0");
        assert_eq!(arg("C:\\proj"), "C:\\proj\\\0");
        assert_eq!(arg("C:\\"), "C:\\\0");
        assert_eq!(arg("C:/proj/"), "C:/proj/\0");
    }
}
