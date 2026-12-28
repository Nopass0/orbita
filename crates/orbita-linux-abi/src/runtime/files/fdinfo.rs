//! Read-only metadata for the current descriptor table. Each open takes a
//! snapshot of the file description and the descriptor's own close-on-exec
//! bit. A subsequent close or a reuse of the number cannot retarget a read.
use super::{Bytes, CLOEXEC, Descriptor, Machine, ProcFile, Result};
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use alloc::rc::Rc;

pub(super) const DIRECTORY: &str = "/proc/self/fdinfo";
pub(super) const PREFIX: &str = "/proc/self/fdinfo/";

pub(super) fn index(name: &str) -> Option<i32> {
    number(name.strip_prefix(PREFIX)?)
}

pub(super) fn number(raw: &str) -> Option<i32> {
    if (raw.starts_with('0') && raw.len() != 1) || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse().ok()
}

impl Machine<'_> {
    pub(super) fn info_fd(&self, name: &str) -> Option<i32> {
        index(name).filter(|n| self.fds.contains_key(n))
    }

    // The path /proc/self always selects the caller. A previously opened
    // fdinfo directory, unlike the path, belongs to a specific process.
    pub(super) fn check_fd_directory(&self, desc: &Descriptor) -> Result<()> {
        // Never turn a thread-count query into a directory, including
        // when an unrestricted process receives it over a socket.
        if matches!(desc.proc_data, Some(ProcFile::TaskCount(_))) {
            return Err(13);
        }
        if let Some(root) = self.family.root_owner() {
            return match &desc.proc_data {
                Some(ProcFile::FdDirectory(owner)) if *owner == root => Ok(()),
                _ => Err(13),
            };
        }
        // A confined listing can never be used as an ordinary directory,
        // including after a descriptor transfer to a different process.
        self.fd_list(desc)?;
        if let Some(file) = desc.desktop_file() {
            if !file.is_directory() {
                return Err(20);
            }
            let home = self.desktop_files.as_ref().ok_or(9)?;
            let m = home.stat(file).map_err(super::desktop::errno)?;
            if self.desktop_lookup(&desc.current_path(), 0)?.inode != m.inode {
                return Err(2);
            }
        }
        if let Some(ProcFile::FdDirectory(owner)) = &desc.proc_data
            && *owner != self.family.pid()
        {
            return Err(2);
        }
        Ok(())
    }

    pub(super) fn fd_snapshot(&mut self, source: i32) -> Result<Bytes> {
        let desc = self.fds.get(&source).ok_or(2)?;
        let pos = desc.offset.get();
        let flags = desc.status() | if desc.cloexec { CLOEXEC } else { 0 };
        // Use the actual namespace inode or the same registry as stat.
        // This private tree does not advertise a mount ID in statx.
        let ino = match desc.namespace() {
            Some(ns) => ns.inode(),
            None => match desc.desktop_file() {
                Some(file) => self.desktop_files.as_ref().ok_or(9)?
                    .stat(file).map_err(super::desktop::errno)?.inode.0,
                None => self.locks.inode(self.fs.primary(&desc.current_path())),
            },
        };
        let data = format!("pos:\t{pos}\nflags:\t0{flags:o}\nino:\t{ino}\n");
        Ok(Rc::new(data.into_bytes().into()))
    }
}

#[cfg(test)]
mod tests;
