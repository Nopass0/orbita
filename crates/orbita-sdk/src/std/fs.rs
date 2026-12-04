//! Whole-file OrbitaFS operations for UTF-8 paths.
//!
//! Calls use the active volume through the Orbita ABI. File handles, metadata
//! and access to the development host's filesystem are outside this API.

use alloc::{string::String, vec::Vec};

use super::io::{ErrorKind, Result};
use crate::sys::fs;

/// Reads a complete file into memory.
pub fn read(path: impl AsRef<str>) -> Result<Vec<u8>> {
    let path = path.as_ref();
    validate_path(path)?;
    fs::read(path).map_err(Into::into)
}

/// Reads a complete file as UTF-8, returning `InvalidData` for invalid text.
pub fn read_to_string(path: impl AsRef<str>) -> Result<String> {
    String::from_utf8(read(path)?).map_err(|_| ErrorKind::InvalidData.into())
}

/// Creates or replaces a file's complete contents in the active volume.
pub fn write(path: impl AsRef<str>, contents: impl AsRef<[u8]>) -> Result<()> {
    let path = path.as_ref();
    validate_path(path)?;
    fs::write(path, contents.as_ref()).map_err(Into::into)
}

fn validate_path(path: &str) -> Result<()> {
    if path.is_empty() {
        Err(ErrorKind::NotFound.into())
    } else if path.contains('\0') {
        Err(ErrorKind::InvalidInput.into())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{ErrorKind, read, read_to_string, write};
    use crate::std::io::Error;
    use crate::sys::fs::FsError;

    #[test]
    fn rejects_empty_and_embedded_nul_paths_before_io() {
        assert_eq!(read("").unwrap_err().kind(), ErrorKind::NotFound);
        assert_eq!(
            write("/tmp/a\0b", []).unwrap_err().kind(),
            ErrorKind::InvalidInput
        );
    }

    #[test]
    fn does_not_call_the_host_filesystem() {
        assert_eq!(
            read_to_string("/tmp/foo").unwrap_err().kind(),
            ErrorKind::Unsupported
        );
        assert_eq!(
            write("/tmp/foo", "text").unwrap_err().kind(),
            ErrorKind::Unsupported
        );
    }

    #[test]
    fn keeps_missing_file_distinct_from_generic_io_failure() {
        assert_eq!(Error::from(FsError::NotFound).kind(), ErrorKind::NotFound);
        assert_eq!(Error::from(FsError::Io).kind(), ErrorKind::Other);
        assert_eq!(
            Error::from(FsError::BufferTooSmall).kind(),
            ErrorKind::Other
        );
    }
}
