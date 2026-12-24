//! Copy a literal profile-local ELF or PE without handing the interpreter
//! any filesystem, process, output-redirection or privilege capability.
use super::{Error, MAX_FILE, MAX_INPUT, Result, Task};
use alloc::{string::String, vec::Vec};
use orbita_fs::MemoryVolume;

/// Build one immutable invocation. No directory component or final path
/// may be a symlink. The source belongs to the selected user profile.
pub fn snapshot(fs: &MemoryVolume, path: &str, args: &[String]) -> Result<Task> {
    let data = read(fs, path, MAX_FILE)?;
    Task::new(path.rsplit('/').next().ok_or(Error::Storage)?, data, args)
}

/// Feed a copied regular file into stdin. The name of this file is never
/// appended to argv or made available to the program.
pub fn with_stdin(fs: &MemoryVolume, task: Task, path: &str) -> Result<Task> {
    task.with_stdin(read(fs, path, MAX_INPUT)?)
}

fn read(fs: &MemoryVolume, path: &str, limit: usize) -> Result<Vec<u8>> {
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
    let mut data = Vec::new();
    data.try_reserve_exact(bytes.len())
        .map_err(|_| Error::Limit)?;
    data.extend_from_slice(bytes);
    Ok(data)
}
