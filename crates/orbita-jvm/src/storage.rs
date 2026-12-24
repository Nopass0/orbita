//! Copy a literal profile-local class or JAR without handing the interpreter
//! any filesystem, process, output-redirection or privilege capability.
use super::{Error, Format, Result, Task};
use alloc::{string::String, vec::Vec};
use orbita_fs::MemoryVolume;

/// Build one immutable invocation. No directory component or final path
/// may be a symlink. The source belongs to the selected user profile.
pub fn snapshot(fs: &MemoryVolume, format: Format, path: &str, args: &[String]) -> Result<Task> {
    if path.len() > 1024
        || !path.starts_with("/home/user/")
        || !format.accepts(path)
        || path.contains('\\')
        || path.chars().any(|ch| {
            ch.is_control() || matches!(ch,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        || path.split('/').count() > 22
        || path[1..].split('/').any(|s| matches!(s, "" | "." | ".."))
    {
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
    if meta.size_bytes > format.limit() as u64 {
        return Err(Error::Limit);
    }
    let bytes = fs
        .regular_file_range(meta.inode, 0, format.limit())
        .map_err(|_| Error::Storage)?;
    if bytes.len() as u64 != meta.size_bytes {
        return Err(Error::Storage);
    }
    let mut data = Vec::new();
    data.try_reserve_exact(bytes.len())
        .map_err(|_| Error::Limit)?;
    data.extend_from_slice(bytes);
    Task::new(format, data, args)
}
