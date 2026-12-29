//! Direct operations on the current Orbita volume. The mount exists only
//! while the shell has lent the process family its exclusive desktop borrow.
use super::{CLOEXEC, Descriptor, Machine, Result, directory, lookup};
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use alloc::rc::Rc;
#[cfg(not(feature = "tools"))]
use orbita_fs::DesktopFiles;
use orbita_fs::{AccessRequest as Access, DesktopHandle, FsError, InodeMetadata};

pub(super) fn errno(error: FsError) -> i32 {
    match error {
        FsError::NotFound => 2,
        FsError::InvalidHandle => 9,
        FsError::PermissionDenied => 13,
        FsError::AlreadyExists => 17,
        FsError::CrossDeviceLink => 18,
        FsError::NotDirectory => 20,
        FsError::IsDirectory => 21,
        FsError::InvalidName | FsError::InvalidPath => 22,
        FsError::NoSpace => 28,
        FsError::ReadOnly => 30,
        FsError::NameTooLong => 36,
        FsError::NotEmpty => 39,
        FsError::Busy => 16,
        FsError::WouldBlock => 11,
        FsError::Unsupported => 95,
        _ => 5,
    }
}

impl Descriptor {
    pub(super) fn desktop_deleted(&self) -> bool {
        self.desktop.as_ref().is_some_and(|file| file.is_deleted())
    }

    pub(in crate::runtime) fn desktop_file(&self) -> Option<DesktopHandle> {
        self.desktop.as_deref().map(orbita_fs::DesktopDescription::handle)
    }
}

impl<'a> Machine<'a> {
    #[cfg(not(feature = "tools"))]
    pub(in crate::runtime) fn bind_files(
        &mut self,
        files: DesktopFiles<'a>,
        cwd: &str,
        env: &mut Vec<String>,
    ) {
        // A user-supplied PWD is not a grant. The native shell owns cwd.
        let current = if files
            .lookup(cwd, Access::EXECUTE)
            .is_ok_and(|m| m.is_directory())
        {
            cwd
        } else {
            "/home/user"
        };
        self.cwd = current.into();
        env.retain(|s| !s.starts_with("HOME=") && !s.starts_with("PWD="));
        env.push("HOME=/home/user".into());
        env.push(format!("PWD={current}"));
        self.desktop_files = Some(files);
    }

    pub(super) fn desktop_path(&self, key: &str) -> bool {
        self.desktop_files.is_some() && (key == "/home/user" || key.starts_with("/home/user/"))
    }

    pub(super) fn resolve_file(&self, key: &str) -> Result<String> {
        if self.desktop_files.is_none() {
            return self.fs.resolve(key);
        }
        self.fs.resolve_until(key, |path| self.desktop_path(path))
    }

    pub(super) fn desktop_lookup(&self, key: &str, requested: u64) -> Result<InodeMetadata> {
        if requested & !7 != 0 {
            return Err(22);
        }
        let request = Access {
            read: requested & 4 != 0,
            write: requested & 2 != 0,
            execute: requested & 1 != 0,
        };
        let m = self
            .desktop_files
            .as_ref()
            .ok_or(2)?
            .lookup(key, request)
            .map_err(errno)?;
        if request.execute && !m.is_directory() {
            // The desktop mount supplies only data. Code requires a separate
            // validated, immutable program entry from the image directory.
            return Err(13);
        }
        Ok(m)
    }

    // AT_EMPTY_PATH checks the still-open object, even after unlink or
    // a rename outside the old directory. Never start a fresh path walk.
    pub(super) fn desktop_access_fd(&self, fd: i32, requested: u64) -> Result<u64> {
        let file = self.fd(fd)?.desktop.as_ref().ok_or(9)?;
        let view = self.desktop_files.as_ref().ok_or(9)?;
        let request = Access {
            read: requested & 4 != 0,
            write: requested & 2 != 0,
            execute: requested & 1 != 0,
        };
        file.check_access(view, request).map_err(errno)?;
        Ok(0)
    }

    pub(super) fn desktop_stat(&self, mut m: InodeMetadata) -> Result<[u8; 144]> {
        let view = self.desktop_files.as_ref().ok_or(9)?;
        let uid = view.login_uid();
        let ns = self.family.userns();
        // Only the authenticated desktop owner has an identity in this
        // process namespace. Never use projected numbers for permission checks.
        m.uid = if m.uid == uid { ns.uid() } else { 65534 };
        m.gid = if m.gid == uid { ns.gid() } else { 65534 };
        Ok(stat(m, view.block_size().as_u64()))
    }

    pub(super) fn desktop_chmod(&mut self, path: &str, fd: Option<i32>, mode: u64) -> Result<u64> {
        if mode & 0o7000 != 0 {
            return Err(1);
        }
        if let Some(fd) = fd {
            let desc = self.fd(fd)?;
            if desc.status() & 0x20_0000 != 0 {
                return Err(9);
            }
            let file = desc.desktop.clone().ok_or(9)?;
            let home = self.desktop_files.as_mut().ok_or(9)?;
            if file.stat(home).map_err(errno)?.uid != home.login_uid() {
                return Err(1);
            }
            file.chmod(home, mode as u16 & 0o777).map_err(errno)?;
            if !file.is_deleted() {
                self.changes.attributes(path, file.handle().is_directory());
            }
            return Ok(0);
        }
        let file = self.desktop_files.as_mut().ok_or(2)?
            .open(path, Access::NONE, None, false, false, false)
            .map_err(errno)?;
        let home = self.desktop_files.as_mut().ok_or(9)?;
        if home.stat(file).map_err(errno)?.uid != home.login_uid() {
            return Err(1);
        }
        home.chmod(file, mode as u16 & 0o777).map_err(errno)?;
        self.changes.attributes(path, file.is_directory());
        Ok(0)
    }

    // Reject a missing, non-directory or non-searchable native component
    // before lexical normalization could erase it with a subsequent "..".
    pub(super) fn path_at(&self, base: &str, name: &str) -> Result<String> {
        let path = crate::store::path(base, name)?;
        if self.desktop_files.is_some() && name.contains("..") {
            let mut offset = 0;
            for part in name.split('/') {
                if part == ".." && offset != 0 {
                    let prefix = self.resolve_file(&crate::store::path(base, &name[..offset])?)?;
                    if self.desktop_path(&prefix) {
                        if !self.desktop_lookup(&prefix, 0)?.is_directory() {
                            return Err(20);
                        }
                        self.desktop_lookup(&prefix, 1)?;
                    }
                }
                offset += part.len() + 1;
            }
        }
        Ok(path)
    }

    /// Only the explicit AT_EMPTY_PATH operations may use an empty name.
    /// Mutations must validate the original final component even when
    /// normalization happens to yield a valid, different object.
    pub(super) fn removal_name(&self, fd: i32, ptr: u64, directory: bool) -> Result<String> {
        let raw = self.at_name(fd, ptr, 0)?;
        match raw.trim_end_matches('/').rsplit('/').next() {
            Some(".") => return Err(22),
            Some("..") => return Err(39),
            _ => {}
        }
        let key = self.unfollowed(&self.key(fd, &raw)?)?;
        if !directory && raw.ends_with('/') && !self.is_directory(&key) {
            return Err(self.directory_error(&key));
        }
        Ok(key)
    }

    pub(super) fn desktop_open(
        &mut self,
        key: String,
        raw: &str,
        flags: u64,
        mode: u64,
    ) -> Result<u64> {
        let path_only = flags & 0x20_0000 != 0;
        if flags & 0x40_0000 != 0 {
            return Err(95); // O_TMPFILE must not create a named entry.
        }
        let access = if path_only {
            Access::NONE
        } else {
            match flags & 3 {
                0 => Access::READ,
                1 => Access::WRITE,
                2 => Access::READ_WRITE,
                _ => return Err(22),
            }
        };
        let create = !path_only && flags & 64 != 0;
        let directory = flags & lookup::DIRECTORY != 0 || lookup::directory_suffix(raw);
        if create && directory {
            return Err(21);
        }
        let truncate = !path_only && flags & 512 != 0;
        let permissions = create.then(|| self.family.mode(mode) as u16);
        // Reserve a number before changing the volume (including O_TRUNC).
        let number = self.free_fd(0)?;
        let home = self.desktop_files.as_mut().ok_or(2)?;
        let new = create && home.lookup(&key, Access::NONE) == Err(FsError::NotFound);
        let description = home
            .open_description(
                &key,
                access,
                permissions,
                flags & 128 != 0,
                truncate,
                directory,
            )
            .map_err(errno)?;
        let flags = if path_only {
            flags & (0x20_0000 | lookup::DIRECTORY | 0x20000 | CLOEXEC)
        } else {
            flags & !(64 | 128 | 512)
        };
        let mut desc = Descriptor::new(key, 0, flags);
        let handle = description.handle();
        let inode = description.stat(home).map_err(errno)?.inode;
        desc.desktop = Some(Rc::new(description));
        desc.lock = Some(self.locks.open_desktop(&desc.path, inode));
        if handle.is_directory() {
            desc.directory = Some(directory::Cursor::default());
        }
        if new {
            self.changes.created(&desc.path, false);
        }
        if truncate && !new {
            self.changed(&desc.path, false);
        }
        if !path_only {
            self.changes.opened(&desc.path, handle.is_directory());
        }
        self.fds.insert(number, desc);
        Ok(number as u64)
    }

    // No O_PATH, directory, creation or truncation through proc. A
    // successful open starts at offset zero regardless of the source fd.
    pub(super) fn desktop_reopen(&mut self, source: i32, flags: u64) -> Result<u64> {
        const ALLOWED: u64 = 3 | 1024 | 2048 | 0x8000 | CLOEXEC;
        if flags & 0x20000 != 0 {
            return Err(40);
        }
        if flags & lookup::DIRECTORY != 0 {
            return Err(20);
        }
        if flags & !ALLOWED != 0 {
            return Err(13);
        }
        let access = match flags & 3 {
            0 => Access::READ,
            1 => Access::WRITE,
            2 => Access::READ_WRITE,
            _ => return Err(22),
        };
        let desc = self.fd(source)?;
        if desc.status() & 0x20_0000 != 0 || desc.directory.is_some() {
            return Err(13);
        }
        let file = desc.desktop.as_ref().ok_or(9)?
            .reopen(self.desktop_files.as_ref().ok_or(9)?, access)
            .map_err(errno)?;
        let number = self.free_fd(0)?;
        let mut opened = Descriptor::new(desc.current_path().into_owned(), 0, flags);
        opened.lock = Some(desc.lock.as_ref().ok_or(9)?.reopen());
        if !file.is_deleted() {
            self.changes.opened(&opened.path, false);
        }
        opened.desktop = Some(Rc::new(file));
        self.fds.insert(number, opened);
        Ok(number as u64)
    }

    pub(super) fn desktop_resize(
        &mut self,
        file: DesktopHandle,
        size: u64,
        key: &str,
    ) -> Result<u64> {
        self.desktop_files
            .as_mut()
            .ok_or(9)?
            .resize(file, size)
            .map_err(errno)?;
        self.changed(key, false);
        Ok(0)
    }

    pub(super) fn desktop_remove(&mut self, key: &str, dir: bool) -> Result<u64> {
        if key == "/home/user"
            || (dir && (self.cwd == key || self.family.parked_dirs().any(|p| *p == key)))
        {
            return Err(16);
        }
        let home = self.desktop_files.as_mut().ok_or(2)?;
        if dir {
            home.remove(key, true).map_err(errno)?;
        } else {
            home.unlink_file(key).map_err(errno)?;
        }
        // The old lock remains attached to its open descriptions. Do not
        // allocate a hidden overlay name or bind future opens to this lock.
        self.locks.unlink(key);
        self.changes.deleted(key, dir);
        Ok(0)
    }
}

/// x86-64 stat layout. Use a separate device number so a private package
/// inode never compares equal to an unrelated object on the native volume.
fn stat(m: InodeMetadata, unit: u64) -> [u8; 144] {
    let mut b = [0; 144];
    let kind = if m.is_directory() {
        0o040000u64
    } else {
        0o100000
    };
    let mode = kind | u64::from(m.permissions.0 & 0o777);
    for (off, value) in [
        (0, 2u64),
        (8, m.inode.0),
        (16, if m.is_directory() { 2 } else { 1 }),
        (24, mode | (u64::from(m.uid) << 32)),
        (32, u64::from(m.gid)),
        (48, m.size_bytes),
        (56, unit),
        // st_blocks counts 512-byte units, even on a 4 KiB volume.
        (64, m.blocks.saturating_mul(unit).div_ceil(512)),
    ] {
        b[off..off + 8].copy_from_slice(&value.to_le_bytes());
    }
    for (slot, value) in b[72..120].chunks_exact_mut(8).zip(m.times.parts().into_iter().flatten()) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
    b
}

#[cfg(all(test, not(feature = "tools")))]
mod tests;
