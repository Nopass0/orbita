//! Only the active, unprivileged desktop owner can request a large program.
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
        if meta.uid != 0 || meta.gid != 0 || meta.permissions.0 != 0o555 {
            return Err(deny);
        }
        fs.check_access_path(path, uid, uid, access)?;
        fs.file_source(path)?.load()?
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
