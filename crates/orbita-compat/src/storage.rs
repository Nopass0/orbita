//! Pin a literal profile-local ORBIMG or PE without handing the program
//! any filesystem, process, output-redirection or privilege capability.
mod portable;
pub use portable::{DIRECTORY, MAX_INSTALLED, MAX_TOTAL, apply, catalog, review};

use super::{Error, MAX_FILE, MAX_INPUT, Result, Task};
use alloc::{string::String, vec::Vec};
use orbita_fs::MemoryVolume;

/// Build one immutable invocation. No directory component or final path
/// may be a symlink. The source belongs to the selected user profile.
pub fn snapshot(fs: &MemoryVolume, path: &str, args: &[String]) -> Result<Task> {
    // The pinned version is immutable. Filesystem writes detach it so
    // reviewing and launching do not each copy up to one MiB on the UI thread.
    let size = literal(fs, path, MAX_FILE)?.len();
    let data = fs.file_version(path).map_err(|_| Error::Storage)?;
    if data.len() != size {
        return Err(Error::Changed);
    }
    // This is a guest-facing admission point, even when exercised by host
    // tests. File names never select a source importer.
    if !data.starts_with(b"ORBIMG") && !data.starts_with(b"MZ") {
        return Err(Error::Format);
    }
    Task::from_snapshot(
        path.rsplit('/').next().ok_or(Error::Storage)?,
        data,
        None,
        args,
    )
}

/// Feed a copied regular file into stdin. The name of this file is never
/// appended to argv or made available to the program.
pub fn with_stdin(fs: &MemoryVolume, task: Task, path: &str) -> Result<Task> {
    task.with_stdin(read(fs, path, MAX_INPUT)?)
}

/// Bind a single regular file under the user's profile as a read-only
/// Windows input. The interpreter sees only its basename and copied bytes.
pub fn with_input(fs: &MemoryVolume, task: Task, path: &str) -> Result<Task> {
    let name = path.rsplit('/').next().ok_or(Error::Storage)?;
    task.with_input(name, read(fs, path, MAX_INPUT)?)
}

fn literal<'a>(fs: &'a MemoryVolume, path: &str, limit: usize) -> Result<&'a [u8]> {
    if !super::user_path(path) {
        return Err(Error::Storage);
    }
    for (index, _) in path.match_indices('/').skip(1) {
        if !fs
            .stat_path_nofollow(&path[..index])
            .is_ok_and(|meta| meta.is_directory())
        {
            return Err(Error::Storage);
        }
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
        return Err(Error::Storage);
    }
    Ok(bytes)
}

fn read(fs: &MemoryVolume, path: &str, limit: usize) -> Result<Vec<u8>> {
    let bytes = literal(fs, path, limit)?;
    let mut data = Vec::new();
    data.try_reserve_exact(bytes.len())
        .map_err(|_| Error::Limit)?;
    data.extend_from_slice(bytes);
    Ok(data)
}

impl super::Destination {
    /// Resolve the intended file and all its ancestors without following
    /// links. Changing user, volume, parent directory or file invalidates it.
    pub fn capture(fs: &MemoryVolume, path: String) -> Result<Self> {
        if !super::user_path(&path) {
            return Err(Error::Storage);
        }
        let mut ancestors = Vec::new();
        for (i, _) in path.match_indices('/').skip(1) {
            let dir = fs
                .stat_path_nofollow(&path[..i])
                .map_err(|_| Error::Storage)?;
            if !dir.is_directory() {
                return Err(Error::Storage);
            }
            ancestors.push((dir.inode.0, dir.uid));
        }
        let file = match fs.stat_path_nofollow(&path) {
            Ok(meta) if meta.is_file() => Some((meta.inode.0, meta.generation, meta.uid)),
            Err(orbita_fs::FsError::NotFound) => None,
            _ => return Err(Error::Storage),
        };
        Ok(Self {
            path,
            session: fs.desktop_epoch(),
            ancestors,
            file,
        })
    }

    /// Called by the foreground owner only, after a complete run. Path
    /// revalidation and write hold one exclusive borrow with no yield.
    pub fn commit(self, fs: &mut MemoryVolume, data: &str) -> Result<()> {
        if data.len() > super::MAX_OUTPUT {
            return Err(Error::Limit);
        }
        if self.session != fs.desktop_epoch() || Self::capture(fs, self.path.clone())? != self {
            return Err(Error::Storage);
        }
        fs.replace_file_path(&self.path, data.as_bytes())
            .map_err(|_| Error::Storage)
    }
}
