//! The extended attributes of an open file
//! ([xattr(7)](https://man7.org/linux/man-pages/man7/xattr.7.html)).

use std::ffi::{CStr, CString};
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd as _;

/// The most one value, or a file's list of names, takes: `XATTR_SIZE_MAX` and `XATTR_LIST_MAX` of
/// `linux/limits.h`. Read at once, so an attribute that grows between two calls fails neither.
const BYTES_MAX: usize = 1 << 16;

/// The names of `file`'s attributes.
pub(super) fn names(file: &File) -> io::Result<Vec<CString>> {
    let list = filled(|buffer| {
        // SAFETY: the descriptor is `file`'s, open while it is borrowed, and `buffer` holds the
        // length stated.
        unsafe { libc::flistxattr(file.as_raw_fd(), buffer.as_mut_ptr().cast(), buffer.len()) }
    })?;
    Ok(list
        .split_inclusive(|&byte| byte == 0)
        .filter_map(|name| CStr::from_bytes_with_nul(name).ok())
        .map(CStr::to_owned)
        .collect())
}

pub(super) fn get(file: &File, name: &CStr) -> io::Result<Vec<u8>> {
    filled(|buffer| {
        // SAFETY: as in `names`, and the name is nul-terminated.
        unsafe {
            libc::fgetxattr(
                file.as_raw_fd(),
                name.as_ptr(),
                buffer.as_mut_ptr().cast(),
                buffer.len(),
            )
        }
    })
}

pub(super) fn set(file: &File, name: &CStr, value: &[u8]) -> io::Result<()> {
    // SAFETY: the descriptor is `file`'s, open while it is borrowed, the name is nul-terminated,
    // and `value` holds the length stated.
    let answer = unsafe {
        libc::fsetxattr(
            file.as_raw_fd(),
            name.as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
        )
    };
    if answer == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// What `call` fills of a buffer of [`BYTES_MAX`]; it answers a length, or a negative for an error.
fn filled(call: impl FnOnce(&mut [u8]) -> libc::ssize_t) -> io::Result<Vec<u8>> {
    let mut buffer = vec![0; BYTES_MAX];
    let len = usize::try_from(call(&mut buffer)).map_err(|_| io::Error::last_os_error())?;
    buffer.truncate(len);
    Ok(buffer)
}
