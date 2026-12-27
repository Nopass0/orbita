//! Personal portable programs. Policy and receipts remain on the foreground
//! thread. A guest can neither request an installation nor choose its name.
use crate::{Destination, Error, MAX_FILE, Platform, Portable, Result, Review};
use alloc::{format, string::String, sync::Arc, vec::Vec};
use orbita_fs::{FsError, MemoryVolume};

pub use crate::MAX_PORTABLE as MAX_INSTALLED;
pub use crate::PORTABLE_DIR as DIRECTORY;
/// Maximum total size of installed files, counting copies at full size.
pub const MAX_TOTAL: usize = 8 * 1024 * 1024;

fn destination(name: &str, info: &crate::Info, installed: bool) -> Option<String> {
    if !crate::input_name(name) {
        return None;
    }
    let linux_source = !info.orbimg && info.platform == Platform::Linux;
    let suffix = if info.orbimg || linux_source { "orbimg" } else { "exe" };
    let file = match name.rsplit_once('.') {
        // Retain a removal action for copies installed by older systems.
        Some((_, ext)) if linux_source && installed && ext.eq_ignore_ascii_case("elf") => {
            String::from(name)
        }
        Some((stem, ext)) if linux_source && ext.eq_ignore_ascii_case("elf") => {
            format!("{stem}.{suffix}")
        }
        Some((_, ext)) if !linux_source && ext.eq_ignore_ascii_case(suffix) => String::from(name),
        None => format!("{name}.{suffix}"),
        _ => return None,
    };
    if file.len() > 128 || !crate::input_name(&file) {
        return None;
    }
    Some(format!("{DIRECTORY}/{file}"))
}

/// Validate the executable first. Only an exact, single-name file can be
/// installed or removed. Other files retain isolated, one-shot execution.
pub fn review(fs: &MemoryVolume, path: &str) -> Result<Review> {
    let mut review = Review::inspect(super::snapshot(fs, path, &[])?)?;
    let installed = path.strip_prefix(DIRECTORY).is_some_and(|rest| rest.starts_with('/'));
    if let Some(target) = destination(review.task.name(), &review.info, installed)
        && fs.metadata_literal_file(path).is_ok()
        && (path == target || !installed)
    {
        review.portable = Some(Arc::new(Portable {
            remove: target == path,
            target,
            selected: Destination::capture(fs, String::from(path))?,
            bytes: Arc::clone(&review.task.source),
        }));
    }
    Ok(review)
}

fn entries(fs: &MemoryVolume) -> Result<(Vec<String>, u64)> {
    for dir in ["/home", "/home/user", DIRECTORY] {
        match fs.stat_path_nofollow(dir) {
            Ok(meta) if meta.is_directory() => (),
            Err(FsError::NotFound) => return Ok((Vec::new(), 0)),
            _ => return Err(Error::Storage),
        }
    }
    let mut names = Vec::new();
    let mut size = 0u64;
    for item in fs.list_path(DIRECTORY).map_err(|_| Error::Storage)?.entries {
        if !item.metadata.is_file() {
            continue;
        }
        size = size.saturating_add(item.metadata.size_bytes);
        if !crate::candidate(&item.name) || !crate::input_name(&item.name) {
            continue;
        }
        if names.len() == MAX_INSTALLED {
            return Err(Error::Limit);
        }
        names.push(item.name);
    }
    Ok((names, size))
}

/// Return installed basenames matching both suffix and header. This is
/// not an execution whitelist. Every launch performs a fresh full review.
pub fn catalog(fs: &MemoryVolume) -> Result<Vec<String>> {
    let (mut names, _) = entries(fs)?;
    names.retain(|name| {
        let path = format!("{DIRECTORY}/{name}");
        let Ok(meta) = fs.metadata_literal_file(&path) else {
            return false;
        };
        if meta.size_bytes > MAX_FILE as u64 {
            return false;
        }
        let Ok(bytes) = fs.regular_file_range(meta.inode, 0, 8) else {
            return false;
        };
        match name.rsplit_once('.') {
            Some((_, ext)) if ext.eq_ignore_ascii_case("exe") => bytes.starts_with(b"MZ"),
            Some((_, ext)) if ext.eq_ignore_ascii_case("elf") => bytes.starts_with(b"\x7fELF"),
            Some((_, ext)) if ext.eq_ignore_ascii_case("orbimg") => {
                bytes == crate::native::image::MAGIC
            }
            _ => false,
        }
    });
    names.sort_unstable();
    Ok(names)
}

/// Apply the exact reviewed action on the current user's volume. Both
/// identity and the pinned version must still match. No implicit update
/// or recursive removal is allowed. An install never runs a program.
pub fn apply(fs: &mut MemoryVolume, change: &Portable) -> Result<()> {
    let source = &change.selected;
    if source.session != fs.desktop_epoch()
        || Destination::capture(fs, source.path.clone()).as_ref() != Ok(source)
        || fs.metadata_literal_file(&source.path).is_err()
        || !fs
            .file_version(&source.path)
            .is_ok_and(|data| Arc::ptr_eq(&data, &change.bytes))
    {
        return Err(Error::Changed);
    }
    if change.remove {
        return fs.remove_path(&change.target).map_err(|_| Error::Storage);
    }

    let (names, total) = entries(fs)?;
    let name = change.target.rsplit('/').next().ok_or(Error::Storage)?;
    if names.iter().any(|entry| entry.eq_ignore_ascii_case(name)) {
        return Err(Error::Installed);
    }
    // Pin the original for approval, but only install the checked private
    // mapping plan. Failed conversion must not create even the directory.
    let bytes = if change.bytes.starts_with(b"\x7fELF") {
        let image = crate::native::image::import(&change.bytes)?;
        crate::native::inspect_image(&image)?;
        Arc::new(image)
    } else {
        Arc::clone(&change.bytes)
    };
    if bytes.len() > MAX_FILE || names.len() >= MAX_INSTALLED
        || total.saturating_add(bytes.len() as u64) > MAX_TOTAL as u64
    {
        return Err(Error::Limit);
    }
    fs.create_dir_all(DIRECTORY).map_err(|_| Error::Storage)?;
    // Reject any occupied name, including folders and dangling symlinks.
    if fs.stat_path_nofollow(&change.target) != Err(FsError::NotFound) {
        return Err(Error::Installed);
    }
    fs.install_version(&change.target, bytes)
        .map_err(|e| {
            if e == FsError::NoSpace {
                Error::Limit
            } else {
                Error::Storage
            }
        })
}

#[cfg(test)]
mod tests;
