//! Per-profile APK storage. Only the desktop and shell have access to this
//! module. A running Activity never receives a filesystem handle.
use super::*;
mod state;
use orbita_fs::{FsError, MemoryVolume};
pub(crate) use state::Binding;
pub use state::{preferences, save_preferences};

/// Sum of reviewed APK files admitted by the installer in one profile.
pub const MAX_TOTAL: usize = 24 * 1024 * 1024;

fn require_directory(fs: &MemoryVolume, path: &str) -> Result<()> {
    if fs.stat_path_nofollow(path).is_ok_and(|m| m.is_directory()) {
        Ok(())
    } else {
        Err(Error::Storage)
    }
}

fn literal<'a>(fs: &'a MemoryVolume, path: &str) -> Result<&'a [u8]> {
    literal_limit(fs, path, MAX_APK)
}

fn literal_limit<'a>(fs: &'a MemoryVolume, path: &str, limit: usize) -> Result<&'a [u8]> {
    if !user_apk(path) {
        return Err(Error::Storage);
    }
    for (end, _) in path.match_indices('/').skip(1) {
        require_directory(fs, &path[..end])?
    }
    let meta = fs.stat_path_nofollow(path).map_err(|_| Error::Storage)?;
    if !meta.is_file() {
        return Err(Error::Storage);
    }
    if meta.size_bytes > limit as u64 {
        return Err(Error::Limit);
    }
    let bytes = fs
        .regular_file_range(meta.inode, 0, limit)
        .map_err(|_| Error::Storage)?;
    if bytes.len() as u64 != meta.size_bytes {
        return Err(Error::Changed);
    }
    Ok(bytes)
}

/// Read an immutable file snapshot after checking the entire directory
/// chain and rejecting symbolic links.
pub fn snapshot(fs: &MemoryVolume, path: &str) -> Result<Arc<Vec<u8>>> {
    let bytes = literal(fs, path)?;
    let mut data = Vec::new();
    data.try_reserve_exact(bytes.len())
        .map_err(|_| Error::Limit)?;
    data.extend_from_slice(bytes);
    Ok(Arc::new(data))
}

/// Fallback for a file that exceeds the ordinary review limits. The
/// borrowed bytes stay in this profile. Only manifest facts cross into UI.
pub fn metadata(fs: &MemoryVolume, path: &str) -> Result<(Info, usize)> {
    let bytes = literal_limit(fs, path, orbita_zip::MAX_INDEX)?;
    Ok((Info::metadata(bytes)?, bytes.len()))
}

/// Inspect a local manifest without copying the full file or executing DEX.
pub fn inspect(fs: &MemoryVolume, path: &str) -> Result<Info> {
    Info::inspect(literal(fs, path)?)
}

/// Inspect the same local manifest, resolving its label in one language.
pub fn inspect_language(fs: &MemoryVolume, path: &str, tag: &str) -> Result<Info> {
    Info::inspect_language(literal(fs, path)?, tag)
}

fn entries(fs: &MemoryVolume) -> Result<(Vec<String>, u64)> {
    for path in ["/home", "/home/user", DIRECTORY] {
        match fs.stat_path_nofollow(path) {
            Err(FsError::NotFound) => return Ok((Vec::new(), 0)),
            Ok(meta) if meta.is_directory() => {}
            _ => return Err(Error::Storage),
        }
    }
    let mut names = Vec::new();
    let mut total = 0u64;
    for item in fs.list_path(DIRECTORY).map_err(|_| Error::Storage)?.entries {
        if !item.metadata.is_file() {
            continue;
        }
        let Some(id) = item.name.strip_suffix(".apk").filter(|id| valid_id(id)) else {
            continue;
        };
        if names.len() == MAX_INSTALLED {
            return Err(Error::Limit);
        }
        total = total.saturating_add(item.metadata.size_bytes);
        names.push(String::from(id));
    }
    Ok((names, total))
}

/// Read launcher metadata from the current profile only. Names are
/// validated package IDs, never arbitrary file paths from a menu skin.
pub fn shortcut(fs: &MemoryVolume, id: &str, language: &str) -> Result<Shortcut> {
    let path = installed_path(id).ok_or(Error::Storage)?;
    Shortcut::inspect(literal(fs, &path)?, id, language)
}

/// Names of files eligible for review. A launch always checks the current
/// snapshot, manifest, DEX and selected package identity again.
pub fn catalog(fs: &MemoryVolume) -> Result<Vec<String>> {
    entries(fs).map(|(names, _)| names)
}

/// Install only a compatible, explicitly confirmed snapshot. Never replace
/// a user file, a symbolic link, an old version or an unreviewed package.
pub fn install(fs: &mut MemoryVolume, package: &Package) -> Result<()> {
    package.compatible()?;
    let id = &package.info().id;
    let dest = installed_path(id).ok_or(Error::Storage)?;
    let (names, total) = entries(fs)?;
    if names.iter().any(|name| name == id) {
        return Err(Error::Changed);
    }
    if names.len() >= MAX_INSTALLED
        || total.saturating_add(package.size() as u64) > MAX_TOTAL as u64
    {
        return Err(Error::Limit);
    }
    fs.create_dir_all(DIRECTORY).map_err(|_| Error::Storage)?;
    if fs.stat_path_nofollow(&dest) != Err(FsError::NotFound) {
        return Err(Error::Changed);
    }
    let prior = state::prior(fs, id)?;
    fs.replace_file_path(&dest, &package.bytes)
        .map_err(|_| Error::Storage)?;
    // A manual file removal may have left an old preferences record.
    // Explicit reinstallation, even of identical bytes, must start fresh.
    if let Some(path) = prior
        && fs.remove_path(&path).is_err()
    {
        let _ = fs.remove_path(&dest);
        return Err(Error::Storage);
    }
    Ok(())
}

/// Confirm the visible installation still matches the immutable review.
/// This prevents deleting or opening a subsequently replaced file.
pub fn current(fs: &MemoryVolume, package: &Package) -> Result<()> {
    let dest = installed_path(&package.info().id).ok_or(Error::Storage)?;
    if literal(fs, &dest)? != package.bytes.as_slice() {
        return Err(Error::Changed);
    }
    Ok(())
}

/// Remove only the confirmed installation. No archive contents or other
/// user files are ever selected using paths originating inside an APK.
pub fn remove(fs: &mut MemoryVolume, package: &Package) -> Result<()> {
    current(fs, package)?;
    if let Some(path) = state::prior(fs, &package.info().id)? {
        fs.remove_path(&path).map_err(|_| Error::Storage)?;
    }
    let dest = installed_path(&package.info().id).ok_or(Error::Storage)?;
    fs.remove_path(&dest).map_err(|_| Error::Storage)
}

/// Dispatch a single confirmed foreground operation from the trusted host.
pub fn apply(fs: &mut MemoryVolume, op: Operation, package: &Package) -> Result<()> {
    match op {
        Operation::Install => install(fs, package),
        Operation::Check => current(fs, package),
        Operation::Remove => remove(fs, package),
    }
}
