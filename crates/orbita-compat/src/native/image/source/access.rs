//! Only the active, unprivileged desktop owner can request a mounted program.
//! Discovering a name or presenting a directory entry never loads the payload.
use super::{Arc, MAX_DESKTOP_FILE, Vec};
use orbita_fs::{AccessRequest, DesktopFiles, FsError, MemoryVolume};

/// Recognize a literal application on the optional read-only volume.
/// Its name does not grant the rights of a registered application.
pub fn mounted_program(path: &str) -> bool {
    path.strip_prefix("/programs/").is_some_and(|name| {
        orbita_abi::image::command::delivery_name(name)
            && !name.to_ascii_lowercase().ends_with(".orbimg")
    })
}

#[cfg(feature = "source-desktop-disk")]
mod compact;
#[cfg(feature = "source-desktop-disk")]
pub use compact::{CompactFile, MIN_COMPACT_FILE};

/// Large applications must still meet the range reader's one MiB floor.
#[cfg(feature = "source-desktop-disk")]
pub fn desktop_source(
    fs: &mut MemoryVolume, uid: u32, path: &str,
) -> Result<Arc<dyn orbita_fs::FileSource>, FsError> {
    let source = selected_source(fs, uid, path)?;
    if source.range_len().is_none_or(|n| n < crate::MAX_FILE) {
        return Err(FsError::Corrupted);
    }
    Ok(source)
}

/// Resolve the exact, executable boot inode without reading any of its data.
/// A mutable replacement, different login or revoked permission fails.
#[cfg(feature = "source-desktop-disk")]
pub fn selected_source(
    fs: &mut MemoryVolume, uid: u32, path: &str,
) -> Result<Arc<dyn orbita_fs::FileSource>, FsError> {
    if !mounted_program(path) {
        return Err(FsError::PermissionDenied);
    }
    DesktopFiles::bind(fs, uid)?;
    let source = mounted(fs, uid, path)?;
    if source.range_failed() {
        return Err(FsError::Corrupted);
    }
    let length = source.range_len().ok_or(FsError::Unsupported)?;
    if !(MIN_COMPACT_FILE..=MAX_DESKTOP_FILE).contains(&length)
        || length as u64 != fs.metadata_literal_file(path)?.size_bytes
    {
        return Err(FsError::Corrupted);
    }
    Ok(source)
}

fn mounted(
    fs: &MemoryVolume, uid: u32, path: &str,
) -> Result<Arc<dyn orbita_fs::FileSource>, FsError> {
    let meta = fs.metadata_literal_file(path)?;
    if meta.uid != 0 || meta.gid != 0 || meta.permissions.0 != 0o555 {
        return Err(FsError::PermissionDenied);
    }
    fs.check_access_path(path, uid, uid, AccessRequest { execute: true, ..AccessRequest::READ })?;
    fs.file_source(path)
}

/// Open precisely one executable. The user must be the current desktop
/// owner, including for a file on the optional read-only boot volume.
pub fn desktop_file(
    fs: &mut MemoryVolume, uid: u32, path: &str,
) -> Result<Arc<Vec<u8>>, FsError> {
    let deny = FsError::PermissionDenied;
    let meta = fs.metadata_literal_file(path)?;
    if !(1 << 20..=MAX_DESKTOP_FILE as u64).contains(&meta.size_bytes) {
        return Err(deny);
    }
    let access = AccessRequest { execute: true, ..AccessRequest::READ };
    let mut home = DesktopFiles::bind(fs, uid)?;
    let version = if mounted_program(path) {
        // Boot devices publish only deferred, root-owned inodes. A file
        // copied over the entry in the mutable volume loses this property.
        mounted(fs, uid, path)?.load()?
    } else {
        let name = path.strip_prefix("/home/user/").and_then(|s| s.rsplit('/').next());
        if !name.is_some_and(orbita_abi::image::command::delivery_name)
            || path.to_ascii_lowercase().ends_with(".orbimg")
        {
            return Err(deny);
        }
        let file = home.lookup(path, access)?;
        if file.inode != meta.inode || file.uid != uid || file.is_directory() {
            return Err(deny);
        }
        let handle = home.open(path, AccessRequest::READ, None, false, false, false)?;
        home.version(handle)?
    };
    if version.len() as u64 != meta.size_bytes {
        return Err(FsError::Corrupted);
    }
    Ok(version)
}

/// Recheck current identity, permissions and version before user entry.
pub fn authorize_desktop(
    fs: &mut MemoryVolume, uid: u32, path: &str, version: &Arc<Vec<u8>>,
) -> Result<(), FsError> {
    if Arc::ptr_eq(version, &desktop_file(fs, uid, path)?) {
        Ok(())
    } else {
        Err(FsError::PermissionDenied)
    }
}

#[cfg(test)]
mod tests;
