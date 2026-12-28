//! A listing contains numbers, never target names. Restricted callers
//! can inspect their own open descriptions without regaining access to
//! path traversal, readlink, fchdir or open through an old directory.
use super::{CLOEXEC, Descriptor, MAX_IO, Machine, ProcFile, Result, directory, fdinfo, lookup};
#[cfg(not(feature = "tools"))]
use crate::prelude::*;

pub(super) const DIRECTORY: &str = "/proc/self/fd";
pub(super) const PREFIX: &str = "/proc/self/fd/";

impl Machine<'_> {
    // Direct task metadata still requires a readable handle from the
    // current process. A directory listing is always a fresh *self* view.
    pub(super) fn confined_proc(&self, dir: i32) -> bool {
        self.family.root_owner().is_some() && self.fds.get(&dir).is_some_and(|d| {
            d.status() & 0x20_0003 == 0
                && matches!(d.proc_data, Some(ProcFile::ProcRoot(owner)) if owner == self.family.pid())
        })
    }

    pub(super) fn own_task_count(&self, d: &Descriptor) -> bool {
        matches!(d.proc_data, Some(ProcFile::TaskCount(owner)) if owner == self.family.pid())
    }

    // Chromium reopens an inherited proc directory with openat(fd, ".")
    // before checking its own thread count. A restricted descriptor grants
    // only that query to this caller. It gives no access to the source
    // process, an outer directory, fd listings, task files or real paths.
    pub(super) fn reopen_task_count(&mut self, dir: i32, flags: u64) -> Result<u64> {
        const ALLOWED: u64 = lookup::DIRECTORY | CLOEXEC | 0x20000 | 0x8000 | 0x800;
        let source = self.fd(dir)?;
        if flags & lookup::DIRECTORY == 0 || flags & !ALLOWED != 0
            || source.status() & 0x20_0003 != 0 || source.directory.is_none()
        {
            return Err(13);
        }
        #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
        self.family.probe_file(crate::runtime::tail::Operation::Open, "/proc");
        let mut desc = Descriptor::new("/proc".into(), 0, flags);
        desc.proc_data = Some(ProcFile::TaskCount(self.family.pid()));
        desc.directory = Some(directory::Cursor::default());
        self.add(desc, 0)
    }

    // A received proc root cannot supply the sender's file table.
    // Always bind a new cursor and owner to the current calling process.
    pub(super) fn open_fd_list(&mut self, flags: u64) -> Result<u64> {
        // Directory flag is required by the caller. Additional flags
        // admitted are O_CLOEXEC, O_NOFOLLOW, O_LARGEFILE and O_NONBLOCK.
        if flags & !(lookup::DIRECTORY | CLOEXEC | 0x20000 | 0x8000 | 0x800) != 0 {
            return Err(13);
        }
        #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
        self.family
            .probe_file(crate::runtime::tail::Operation::Open, DIRECTORY);
        let mut desc = Descriptor::new(DIRECTORY.into(), 0, flags);
        desc.proc_data = Some(ProcFile::FdLinks {
            owner: self.family.pid(),
            confined: true,
        });
        desc.directory = Some(directory::Cursor::default());
        self.add(desc, 0)
    }

    pub(super) fn fd_list(&self, desc: &Descriptor) -> Result<bool> {
        if let Some(ProcFile::FdLinks { owner, confined }) = desc.proc_data {
            if owner != self.family.pid() || confined != self.family.root_owner().is_some() {
                return Err(13);
            }
            return Ok(true);
        }
        Ok(false)
    }

    // Follow means fstat of the live descriptor, including for a retained
    // outer directory. It never opens a target and never hides a directory
    // just because it cannot be used for relative path traversal.
    pub(super) fn fd_link_stat(&mut self, raw: &str, follow: bool) -> Result<[u8; 144]> {
        let fd = fdinfo::number(raw).ok_or(2)?;
        let desc = self.fds.get(&fd).ok_or(2)?;
        if follow {
            return self.stat_record(fd, "", true);
        }
        let permissions = match desc.status() & 3 {
            0 => 0o500,
            1 => 0o300,
            _ => 0o700,
        };
        let mut stat = [0; 144];
        let inode = self.locks.inode(&format!("{PREFIX}{fd}"));
        for (at, value) in [
            (0, 1u64),
            (8, inode),
            (16, 1),
            (
                24,
                0o120000 | permissions | u64::from(self.family.userns().uid()) << 32,
            ),
            (32, u64::from(self.family.userns().gid())),
            (48, 64),
            (56, 4096),
        ] {
            stat[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
        Ok(stat)
    }

    // Offsets refer to descriptor numbers, not ranks in a mutable map.
    // Closing an earlier fd during a short read must never skip a directory.
    pub(super) fn fd_dirents(&mut self, n: i32, at: u64, len: u64) -> Result<u64> {
        let desc = self.fd(n)?;
        if desc.status() & 0x20_0000 != 0 {
            return Err(9);
        }
        let mut pos = desc.offset.get();
        let capacity = len.min(MAX_IO as u64) as usize;
        let mut buf = Vec::new();
        if pos < 2 {
            let parent = if self.family.root_owner().is_some() {
                DIRECTORY
            } else {
                "/proc/self"
            };
            for (name, key) in [(".", DIRECTORY), ("..", parent)].into_iter().skip(pos) {
                if !directory::append(&mut buf, capacity, name, 4, self.locks.inode(key), pos + 1)?
                {
                    break;
                }
                pos += 1;
            }
        }
        if pos >= 2
            && let Ok(first) = i32::try_from(pos - 2)
        {
            for (fd, _) in self.fds.range(first..) {
                let next = *fd as usize + 3;
                let inode = self.locks.inode(&format!("{PREFIX}{fd}"));
                if !directory::append(&mut buf, capacity, &fd.to_string(), 10, inode, next)? {
                    break;
                }
                pos = next;
            }
        }
        self.vm.write(at, &buf)?;
        self.fd(n)?.offset.set(pos);
        Ok(buf.len() as u64)
    }
}
