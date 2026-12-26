//! Explicit, one-file transfers between the two virtual machines.
//!
//! The remote never supplies a directory or a source path. Saving is
//! permitted only for a complete, locally approved receipt.
use super::SystemPort;
use alloc::{string::String, vec::Vec};
use orbita_mobile::nearby::{self, State};

/// Fixed receive folder shared with the browser and the Files application.
pub const DOWNLOADS: &str = "/home/user/Загрузки";

pub(crate) fn source(path: &str) -> Option<&str> {
    let tail = path.strip_prefix("/home/user/")?;
    if path.len() > 1024
        || tail.split('/').count() > 32
        || tail
            .split('/')
            .any(|name| !nearby::valid_filename(name) || name == "Android")
    {
        return None;
    }
    tail.rsplit('/').next()
}

/// A bounded, cancellable preparation. Permission is for this snapshot
/// and for the peer the user saw when tapping Send.
pub(crate) struct Outgoing {
    stamp: super::FileSnapshot,
    revision: u64,
    bytes: Vec<u8>,
}

impl Outgoing {
    pub(crate) fn new(stamp: super::FileSnapshot, revision: u64) -> Self {
        Self {
            stamp,
            revision,
            bytes: Vec::new(),
        }
    }

    pub(crate) fn progress(&self) -> (usize, usize) {
        (self.bytes.len(), self.stamp.size() as usize)
    }

    /// Read one chunk and dispatch the offer only after validating the whole file.
    pub(crate) fn poll(&mut self, sys: &mut dyn SystemPort, path: &str) -> Result<bool, String> {
        let name = source(path).ok_or("Select a visible file under /home/user")?;
        if self.stamp.size() > nearby::MAX_BYTES as u64 {
            return Err("File exceeds 4 MiB".into());
        }
        let link = sys.nearby().ok_or("No sharing device")?;
        if link.revision() != self.revision {
            return Err("Connection changed".into());
        }
        if self.bytes.is_empty() {
            let status = link.status();
            if status.peer.is_none() {
                return Err("No matching peer".into());
            }
            if status.state != State::Idle {
                return Err("Transfer already active".into());
            }
        }
        if sys.share_snapshot(path) != Some(self.stamp) {
            return Err("The selected file changed".into());
        }
        if !self
            .stamp
            .read_step(sys, path, &mut self.bytes)
            .map_err(|_| "The selected file could not be copied")?
        {
            return Ok(false);
        }
        if sys.share_snapshot(path) != Some(self.stamp) {
            return Err("The selected file changed".into());
        }
        sys.nearby()
            .ok_or("No sharing device")?
            .offer(name, core::mem::take(&mut self.bytes))?;
        Ok(true)
    }
}

/// Immediately offer a local regular file on a worker. The interactive
/// shell instead yields between chunks via the same preparation object.
pub fn send_file(sys: &mut dyn SystemPort, path: &str) -> Result<String, String> {
    let name = source(path).ok_or("Select a visible file under /home/user")?;
    let stamp = sys
        .share_snapshot(path)
        .ok_or("A single regular file is required")?;
    let revision = sys.nearby().ok_or("No sharing device")?.revision();
    let mut outgoing = Outgoing::new(stamp, revision);
    while !outgoing.poll(sys, path)? {}
    Ok(name.into())
}

/// Save an approved, complete transfer exactly once, then report actual
/// guest file creation to the sender. This does not promise physical sync.
pub fn save_received(sys: &mut dyn SystemPort) -> Result<String, String> {
    let (name, bytes) = sys
        .nearby()
        .and_then(|link| link.take_received())
        .ok_or("No approved file to save")?;
    let result = sys.store_nearby_copy(&name, &bytes);
    if let Some(link) = sys.nearby() {
        link.complete_receive(result.is_ok());
    }
    result
}

/// Save without replacing any existing file, directory or dangling alias.
/// One exclusive volume borrow covers parent checks, lookup and insertion.
#[cfg(feature = "system")]
pub fn store_copy(
    fs: &mut orbita_fs::MemoryVolume,
    name: &str,
    bytes: &[u8],
) -> Result<String, String> {
    use alloc::format;
    use orbita_fs::FsError;
    if !nearby::valid_filename(name) || bytes.len() > nearby::MAX_BYTES {
        return Err("Invalid file or size".into());
    }
    for parent in ["/home", "/home/user", DOWNLOADS] {
        match fs.stat_path_nofollow(parent) {
            Ok(info) if info.is_directory() => {}
            Err(FsError::NotFound) if parent == DOWNLOADS => {
                fs.create_dir_all(parent)
                    .map_err(|e| format!("Cannot create Downloads: {e:?}"))?;
            }
            _ => return Err("Downloads folder is inaccessible".into()),
        }
    }
    // A guest RAM file can have a longer name than the 56-byte OrbitaFS
    // directory entry. Preserve ordinary extensions and UTF-8 boundaries,
    // and reserve room for the suffix before probing for a free spelling.
    let (base, ext) = name
        .rfind('.')
        .filter(|&idx| name.len() - idx <= 24)
        .map_or((name, ""), |idx| name.split_at(idx));
    for i in 1..=999 {
        let suffix = if i == 1 {
            String::new()
        } else {
            format!(" ({i})")
        };
        let mut end = base.len().min(56 - ext.len() - suffix.len());
        while !base.is_char_boundary(end) {
            end -= 1;
        }
        let clipped = base[..end].trim_end_matches(|ch: char| ch == '.' || ch.is_whitespace());
        let path = format!("{DOWNLOADS}/{clipped}{suffix}{ext}");
        match fs.stat_path_nofollow(&path) {
            Ok(_) => continue,
            Err(FsError::NotFound) => {
                fs.replace_file_path(&path, bytes)
                    .map_err(|e| format!("File could not be saved: {e:?}"))?;
                return Ok(path);
            }
            Err(e) => return Err(format!("File name could not be checked: {e:?}")),
        }
    }
    Err("No unused filename available".into())
}

#[cfg(all(test, feature = "system"))]
mod tests;
