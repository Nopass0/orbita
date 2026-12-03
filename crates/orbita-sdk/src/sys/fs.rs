//! File and directory access on the live OrbitaFS volume (ABI v2
//! syscall transport).

use alloc::string::String;
use alloc::vec::Vec;

use crate::abi::{self, AbiStatus, nr};

/// Why a filesystem call failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FsError {
    /// The path does not exist.
    NotFound,
    /// The provided buffer was too small; no partial bytes were returned.
    BufferTooSmall,
    /// The path or its type is invalid for this operation.
    InvalidArgument,
    /// An I/O error on the volume or insufficient app memory.
    Io,
    /// The call is unavailable in this kernel build.
    Unsupported,
}

fn map_status(status: i64) -> Result<(), FsError> {
    match status {
        0 => Ok(()),
        s if s == AbiStatus::NotFound as i32 as i64 => Err(FsError::NotFound),
        s if s == AbiStatus::BufferTooSmall as i32 as i64 => Err(FsError::BufferTooSmall),
        s if s == AbiStatus::Unsupported as i32 as i64 => Err(FsError::Unsupported),
        _ => Err(FsError::Io),
    }
}

/// Checks that the kernel implements unambiguous filesystem read/list counts.
fn require_signed_counts() -> Result<(), FsError> {
    if abi::call(nr::FS_SIGNED_CAPS, 0, 0, 0, 0) == nr::FS_SIGNED_V1 {
        Ok(())
    } else {
        Err(FsError::Unsupported)
    }
}

/// Decodes signed count/status results after the capability check.
fn decode_count(value: u64) -> Result<usize, FsError> {
    let result = value as i64;
    match result {
        n if n >= 0 => usize::try_from(n).map_err(|_| FsError::Io),
        s if s == -(AbiStatus::NotFound as i64) => Err(FsError::NotFound),
        s if s == -(AbiStatus::BufferTooSmall as i64) => Err(FsError::BufferTooSmall),
        s if s == -(AbiStatus::Unsupported as i64) => Err(FsError::Unsupported),
        s if s == -(AbiStatus::InvalidArgument as i64) => Err(FsError::InvalidArgument),
        _ => Err(FsError::Io),
    }
}

fn request_count(op: u64, path: &str, buffer: u64, cap: usize) -> Result<usize, FsError> {
    decode_count(abi::call(op, path.as_ptr() as u64, path.len() as u64, buffer, cap as u64))
}

/// Read bytes into a caller-provided buffer without allocating.
///
/// Returns the number of bytes written (zero for an empty file), or
/// [`FsError::BufferTooSmall`] without writing a partial file. Older
/// kernels return [`FsError::Unsupported`] instead of ambiguous results.
///
/// ```ignore
/// use orbita_sdk::sys::fs;
/// let mut bytes = [0; 128];
/// let used = fs::read_into("/home/example", &mut bytes)?;
/// assert!(used <= bytes.len());
/// # Ok::<(), fs::FsError>(())
/// ```
pub fn read_into(path: &str, bytes: &mut [u8]) -> Result<usize, FsError> {
    require_signed_counts()?;
    fill(nr::FS_READ_SIGNED, path, bytes)
}

fn fill(op: u64, path: &str, bytes: &mut [u8]) -> Result<usize, FsError> {
    // Empty slices may have a dangling pointer. A real local pointer distinguishes a
    // zero-capacity read from a probe, and lies inside the syscall's range.
    let mut empty = 0u8;
    let pointer = if bytes.is_empty() { &mut empty } else { bytes.as_mut_ptr() };
    let count = request_count(op, path, pointer as u64, bytes.len())?;
    if count > bytes.len() {
        return Err(FsError::Io);
    }
    Ok(count)
}

fn read_counted(op: u64, path: &str) -> Result<Vec<u8>, FsError> {
    require_signed_counts()?;
    let length = request_count(op, path, 0, 0)?;
    let mut buffer = Vec::new();
    if length == 0 {
        return Ok(buffer);
    }
    buffer.try_reserve_exact(length).map_err(|_| FsError::Io)?;
    buffer.resize(length, 0);
    let count = fill(op, path, &mut buffer)?;
    buffer.truncate(count);
    Ok(buffer)
}

/// Read a whole file as binary bytes; signed-count kernel support is required.
pub fn read(path: &str) -> Result<Vec<u8>, FsError> {
    read_counted(nr::FS_READ_SIGNED, path)
}

/// Read a whole file as UTF-8 text (lossy).
pub fn read_text(path: &str) -> Result<String, FsError> {
    read(path).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// Write (create or replace) a file.
pub fn write(path: &str, data: &[u8]) -> Result<(), FsError> {
    // An empty slice can have a dangling pointer, which fails the ring-3 range check.
    let empty = 0u8;
    let pointer = if data.is_empty() { &empty } else { data.as_ptr() };
    map_status(abi::call(
        nr::FS_WRITE,
        path.as_ptr() as u64,
        path.len() as u64,
        pointer as u64,
        data.len() as u64,
    ) as i64)
}

/// List directory entries, with a trailing `/` on directories.
/// Returns [`FsError::Unsupported`] if the kernel lacks signed-count support.
pub fn list_dir(path: &str) -> Result<Vec<String>, FsError> {
    let buffer = read_counted(nr::FS_LIST_SIGNED, path)?;
    let text = String::from_utf8_lossy(&buffer).into_owned();
    Ok(text.lines().filter(|l| !l.is_empty()).map(String::from).collect())
}

/// Delete a file or (empty) directory.
pub fn delete(path: &str) -> Result<(), FsError> {
    map_status(abi::call(
        nr::FS_DELETE,
        path.as_ptr() as u64,
        path.len() as u64,
        0,
        0,
    ) as i64)
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_lengths_and_negative_errors_are_distinct() {
        for length in 0..=5 {
            assert_eq!(decode_count(length), Ok(length as usize));
        }
        for (status, error) in [
            (AbiStatus::NotFound, FsError::NotFound),
            (AbiStatus::BufferTooSmall, FsError::BufferTooSmall),
            (AbiStatus::Unsupported, FsError::Unsupported),
            (AbiStatus::InvalidArgument, FsError::InvalidArgument),
            (AbiStatus::IoError, FsError::Io),
        ] {
            assert_eq!(decode_count((-(status as i64)) as u64), Err(error));
        }
    }
}
