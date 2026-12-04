//! Read-only regular-file descriptors on ring-3 Orbita (version 1).

use crate::abi::{self, AbiStatus, nr};

/// A failure from the versioned read-descriptor interface.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileError {
    /// The file (or previously open inode) does not exist.
    NotFound,
    /// The path is invalid or does not refer to a regular file.
    InvalidArgument,
    /// The token was already closed or is not in this execution session.
    BadDescriptor,
    /// The session has no free descriptor slots.
    Limit,
    /// The running kernel does not implement this ABI in the current privilege level.
    Unsupported,
    /// Any other filesystem failure or unexpected reply.
    Io,
}

fn error(raw: u64) -> FileError {
    let status = raw as i64;
    if status == -(AbiStatus::NotFound as i64) { FileError::NotFound }
    else if status == -(AbiStatus::InvalidArgument as i64) { FileError::InvalidArgument }
    else if status == -(AbiStatus::BadDescriptor as i64) { FileError::BadDescriptor }
    else if status == -(AbiStatus::DescriptorLimit as i64) { FileError::Limit }
    else if status == -(AbiStatus::Unsupported as i64) { FileError::Unsupported }
    else { FileError::Io }
}

/// An owned descriptor with a cursor private to the current process.
///
/// It is closed on drop where possible. Use [`ReadFile::close`] to
/// retrieve the close result. There is no write, seek, or POSIX behavior.
pub struct ReadFile {
    token: Option<u64>,
}

impl ReadFile {
    /// Open an existing UTF-8 regular-file path at offset zero.
    ///
    /// Returns [`FileError::Unsupported`] if the kernel has no usable descriptor
    /// ABI. Paths must be nonempty and at most 4096 bytes.
    pub fn open(path: &str) -> Result<Self, FileError> {
        if path.is_empty() || path.len() > 4096 {
            return Err(FileError::InvalidArgument);
        }
        if abi::call(nr::FS_FD_CAPS, 0, 0, 0, 0) != nr::FS_FD_V1 {
            return Err(FileError::Unsupported);
        }
        let raw = abi::call(nr::FS_FD_OPEN, path.as_ptr() as u64, path.len() as u64, 0, 0);
        if (raw as i64) <= 0 {
            Err(error(raw))
        } else {
            Ok(Self { token: Some(raw) })
        }
    }

    /// Read at most one chunk into `out`, advancing by the returned count.
    ///
    /// Chunks are limited to 64 KiB; zero means EOF for a nonempty buffer.
    /// An empty buffer also returns zero without changing the cursor.
    ///
    /// ```ignore
    /// use orbita_sdk::sys::file::{FileError, ReadFile};
    /// let mut file = ReadFile::open("/home/data.bin")?;
    /// let mut chunk = [0; 512];
    /// let n = file.read(&mut chunk)?;
    /// assert!(n <= chunk.len());
    /// file.close()?;
    /// # Ok::<(), FileError>(())
    /// ```
    pub fn read(&mut self, out: &mut [u8]) -> Result<usize, FileError> {
        let token = self.token.ok_or(FileError::BadDescriptor)?;
        let limit = out.len().min(nr::FS_FD_READ_MAX as usize);
        let raw = abi::call(nr::FS_FD_READ, token, out.as_mut_ptr() as u64, limit as u64, 0);
        if (raw as i64) < 0 {
            return Err(error(raw));
        }
        usize::try_from(raw).ok().filter(|count| *count <= limit).ok_or(FileError::Io)
    }

    /// Consume the descriptor, release its slot, and report close errors.
    pub fn close(mut self) -> Result<(), FileError> {
        let token = self.token.take().ok_or(FileError::BadDescriptor)?;
        let raw = abi::call(nr::FS_FD_CLOSE, token, 0, 0, 0);
        if raw == 0 { Ok(()) } else { Err(error(raw)) }
    }
}

impl Drop for ReadFile {
    fn drop(&mut self) {
        if let Some(token) = self.token.take() {
            let _ = abi::call(nr::FS_FD_CLOSE, token, 0, 0, 0);
        }
    }
}
