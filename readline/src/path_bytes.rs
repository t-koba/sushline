//! Filesystem names retain raw Unix bytes; other targets require UTF-8.
use std::ffi::OsStr;
use std::path::PathBuf;

#[cfg(unix)]
pub(crate) fn os_bytes(value: &OsStr) -> Option<&[u8]> {
    use std::os::unix::ffi::OsStrExt;
    Some(value.as_bytes())
}

#[cfg(not(unix))]
pub(crate) fn os_bytes(value: &OsStr) -> Option<&[u8]> {
    value.to_str().map(str::as_bytes)
}

pub(crate) fn os_bytes_owned(value: &OsStr) -> Option<Vec<u8>> {
    os_bytes(value).map(<[u8]>::to_vec)
}

#[cfg(unix)]
pub(crate) fn path_from_bytes(bytes: &[u8]) -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    Some(PathBuf::from(OsString::from_vec(bytes.to_vec())))
}

#[cfg(not(unix))]
pub(crate) fn path_from_bytes(bytes: &[u8]) -> Option<PathBuf> {
    std::str::from_utf8(bytes).ok().map(PathBuf::from)
}
