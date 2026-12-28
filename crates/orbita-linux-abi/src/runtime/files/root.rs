//! A one-way, read-only reduction of a private child filesystem context.
//! A process can select only its own live fdinfo directory. No new access
//! to mounts, programs, sockets or host paths is granted. This is not a
//! general privileged chroot and never changes Linux capability masks.
use super::{CWD, Machine, Result, fdinfo};
#[cfg(not(feature = "tools"))]
use crate::prelude::*;

impl Machine<'_> {
    // A rejected relative lookup never reached the resolved-path probe.
    // Classify the existing buffer without reading guest memory again,
    // resolving another path or retaining arguments in the failure record.
    #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
    pub(super) fn probe_rejected_lookup(
        &mut self,
        op: crate::runtime::tail::Operation,
        dir: i32,
        path: &str,
    ) {
        if self.family.root_owner().is_none() {
            return;
        }
        let name = path.trim_end_matches('/');
        let label = if name.starts_with('/') {
            name
        } else if self
            .fds
            .get(&dir)
            .is_some_and(|fd| fd.path == "/proc" && fd.directory.is_some())
        {
            match name {
                "self/fd" => "/proc/self/fd",
                "self/task" => "/proc/self/task",
                "self/status" => "/proc/self/status",
                _ => "/proc/other",
            }
        } else {
            ""
        };
        self.family.probe_file(op, label);
    }

    pub(super) fn enter_fd_root(&mut self, address: u64) -> Result<u64> {
        if self.family.root_owner().is_some() {
            return Err(1);
        }
        let path = self.vm.string(address)?;
        if path.trim_end_matches('/') != fdinfo::DIRECTORY {
            return Err(1);
        }
        if self.resolve_proc(fdinfo::DIRECTORY)? != fdinfo::DIRECTORY
            || !self.fs.dirs.contains(fdinfo::DIRECTORY)
        {
            return Err(2);
        }
        self.check_owner(fdinfo::DIRECTORY, 1)?;
        self.narrow_root()
    }

    // The root is a directory of regular numeric files with no links or
    // subdirectories. Check each component before continuing, even when
    // the next one is "..". Never normalize an absent directory away.
    pub(super) fn root_key(&self, owner: u64, dir: i32, path: &str) -> Result<String> {
        if path.is_empty() {
            return Err(2);
        }
        if !path.starts_with('/') && dir != CWD {
            self.check_fd_directory(self.fd(dir)?)?;
        }
        let mut key = fdinfo::DIRECTORY.to_owned();
        for part in path.split('/') {
            if key != fdinfo::DIRECTORY {
                return Err(20);
            }
            if matches!(part, "" | "." | "..") {
                continue;
            }
            // The final owner's table vanishes with it. Another process
            // can never retarget the root to its own /proc/self.
            if owner != self.family.pid() {
                return Err(2);
            }
            key.push('/');
            key.push_str(part);
            if self.info_fd(&key).is_none() || self.fs.resolve(&key)? != key {
                return Err(2);
            }
        }
        Ok(key)
    }

    // Descriptor I/O continues to use the existing open descriptions.
    // All admitted pathname calls go through key() or a checked directory
    // handle. Require a deliberate review for every new filesystem syscall.
    pub(super) fn root_operation(&self, n: u64, a: u64, b: u64, c: u64) -> Result<()> {
        match n {
            // open, openat. Reject all creation, truncation and write modes.
            2 | 257 => {
                let flags = if n == 2 { b } else { c };
                if flags & (3 | 64 | 512 | 0x40_0000) != 0 {
                    return Err(30);
                }
            }
            // stat, lstat, access, chdir, statfs, newfstatat, faccessat,
            // statx, faccessat2. Metadata never follows an outer name.
            4 | 6 | 21 | 80 | 137 | 262 | 269 | 332 | 439 => {}
            // readlink[at] cannot be used on an inherited path descriptor.
            89 | 267 => {
                let (fd, at) = if n == 89 { (CWD, a) } else { (a as i32, b) };
                let path = self.vm.string(at)?;
                self.root_key(self.family.root_owner().ok_or(1)?, fd, &path)?;
                return Err(22);
            }
            // Existing descriptors; fchdir and getdents64 additionally
            // require a handle to this root, even after descriptor passing.
            0
            | 1
            | 3
            | 5
            | 8
            | 16..=20
            | 32
            | 33
            | 72..=75
            | 77
            | 79
            | 81
            | 95
            | 138
            | 217
            | 221
            | 285
            | 292
            | 319
            | 436 => {}
            // Mutating a directory entry or changing old metadata is denied.
            76 | 82..=88 | 90 | 91 | 132 | 235 | 258 | 261 | 263..=266 | 268 | 280 | 316 => {
                return Err(30);
            }
            _ => return Err(38),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
