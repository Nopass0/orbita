//! Native console descriptors. The pinned executable and /tmp stay private.
//! A foreground mount can also address the active desktop through a borrowed
//! view. Only typed handles, never the volume, survive in the process table.
mod desktop;
mod private;
mod proc_fd;
mod timestamps;
use super::{AGAIN, BAD_FD, CLOEXEC, FAULT, Files, INVALID, Kind, Memory, NO_ENTRY, NONBLOCK};
use alloc::{format, string::String, sync::Arc, vec::Vec};
use orbita_fs::{
    AccessRequest, DesktopDescription, DesktopFiles, DesktopHandle, DirectoryListingEntry,
};
use orbita_fs::{
    BlockSize, FileType, FsCapabilities, FsError, InodeId, InodeMetadata, InodePermissions,
    MemoryVolume, VolumeId,
};

const CWD: u64 = -100i64 as u64;
const DENIED: u64 = -13i64 as u64;
const EXISTS: u64 = -17i64 as u64;
const NOT_DIR: u64 = -20i64 as u64;
const IS_DIR: u64 = -21i64 as u64;
const BUSY: u64 = -26i64 as u64;
const FULL: u64 = -28i64 as u64;
const LONG: u64 = -36i64 as u64;
const LOOP: u64 = -40i64 as u64;
const IO: u64 = -5i64 as u64;
const MAX_NAME: usize = 4096;
const MAX_TRANSFER: u64 = 1 << 20;
const MAX_NODES: usize = 4096;
const CREATE: u64 = 0x40;
const EXCLUSIVE: u64 = 0x80;
const TRUNCATE: u64 = 0x200;
const APPEND: u64 = 0x400;
const DIRECTORY: u64 = 0x10000;
const NOFOLLOW: u64 = 0x20000;
const PATH: u64 = 0x200000;
const ALLOWED: u64 = 3
    | CREATE
    | EXCLUSIVE
    | 0x100
    | TRUNCATE
    | APPEND
    | NONBLOCK
    | 0x101000
    | 0x8000
    | DIRECTORY
    | NOFOLLOW
    | CLOEXEC
    | PATH;
type Result<T> = core::result::Result<T, u64>;

pub(super) struct Handle {
    inode: InodeId,
    desktop: Option<DesktopDescription>,
    name: String,
    offset: u64,
    directory: bool,
    lock: u32,
}

impl Handle {
    fn desktop_handle(&self) -> Option<DesktopHandle> {
        self.desktop.as_ref().map(DesktopDescription::handle)
    }
}

pub(in crate::linux) struct Storage {
    private: private::Private,
    uid: u32,
    gid: u32,
    umask: u16,
    created: usize,
    desktop: bool,
}

fn errno(error: FsError) -> u64 {
    match error {
        FsError::NotFound => NO_ENTRY,
        FsError::AlreadyExists => EXISTS,
        FsError::CrossDeviceLink => -18i64 as u64,
        FsError::NotDirectory => NOT_DIR,
        FsError::IsDirectory => IS_DIR,
        FsError::PermissionDenied | FsError::ReadOnly => DENIED,
        FsError::NoSpace => FULL,
        FsError::NameTooLong => LONG,
        FsError::InvalidPath | FsError::InvalidName => INVALID,
        FsError::NotEmpty => -39i64 as u64,
        FsError::Busy => -16i64 as u64,
        FsError::InvalidHandle => BAD_FD,
        FsError::WouldBlock => AGAIN,
        _ => IO,
    }
}

fn string(mem: &impl Memory, mut at: u64) -> Result<String> {
    let mut name = Vec::new();
    while name.len() < MAX_NAME {
        // A terminating NUL may be the last byte of a mapped page.
        let n = (MAX_NAME - name.len())
            .min(4096 - (at & 4095) as usize)
            .min(128);
        let chunk = mem.read(at, n).or_else(|| mem.read(at, 1)).ok_or(FAULT)?;
        if let Some(end) = chunk.iter().position(|b| *b == 0) {
            name.extend_from_slice(&chunk[..end]);
            return String::from_utf8(name).map_err(|_| -84i64 as u64);
        }
        name.extend_from_slice(chunk);
        at = at.checked_add(chunk.len() as u64).ok_or(FAULT)?;
    }
    Err(LONG)
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/')
        .map(|(p, _)| p)
        .filter(|p| !p.is_empty())
        .unwrap_or("/")
}

fn path(files: &Files, cwd: &[u8], fd: u64, name: String) -> Result<String> {
    if name.is_empty() {
        return Err(NO_ENTRY);
    }
    let full = if name.starts_with('/') {
        name
    } else {
        let base = if fd as i32 == -100 {
            core::str::from_utf8(cwd).map_err(|_| INVALID)?
        } else {
            let handle = files.handle(fd)?;
            if !handle.directory {
                return Err(NOT_DIR);
            }
            &handle.name
        };
        format!("{}/{}", base.trim_end_matches('/'), name)
    };
    if full.len() >= MAX_NAME {
        return Err(LONG);
    }
    // The RAM volume trims trailing whitespace. Refuse ambiguous aliases.
    if full.trim_end().len() != full.len() {
        return Err(INVALID);
    }
    Ok(full)
}

fn put(mem: &mut impl Memory, at: u64, bytes: &[u8]) -> Result<u64> {
    if !mem.write(at, bytes) {
        return Err(FAULT);
    }
    Ok(0)
}

fn mode(meta: &InodeMetadata) -> u32 {
    let ty = match meta.file_type {
        FileType::Directory => 0o040000,
        FileType::Symlink => 0o120000,
        _ => 0o100000,
    };
    ty | u32::from(meta.permissions.0 & 0o777)
}

impl Files {
    fn handle(&self, fd: u64) -> Result<&Handle> {
        match &self.object(self.id(fd).ok_or(BAD_FD)?).ok_or(BAD_FD)?.kind {
            Kind::File(handle) => Ok(handle),
            _ => Err(BAD_FD),
        }
    }

    fn handle_mut(&mut self, fd: u64) -> Result<&mut Handle> {
        let id = self.id(fd).ok_or(BAD_FD)?;
        match &mut self.object_mut(id).ok_or(BAD_FD)?.kind {
            Kind::File(handle) => Ok(handle),
            _ => Err(BAD_FD),
        }
    }

    fn flock(&mut self, fd: u64, op: u64) -> Result<u64> {
        let id = self.id(fd).ok_or(BAD_FD)?;
        let file = self.handle(fd)?;
        match op & !4 {
            8 => self.handle_mut(fd)?.lock = 0,
            t @ (1 | 2) => {
                if self.objects.iter().any(|o| {
                    o.id != id
                        && matches!(&o.kind,
                    Kind::File(h) if h.inode == file.inode && h.desktop.is_some() == file.desktop.is_some()
                        && h.lock != 0 && (t == 2 || h.lock == 2))
                }) {
                    return Err(AGAIN);
                }
                self.handle_mut(fd)?.lock = t as u32;
            }
            _ => return Err(INVALID),
        }
        Ok(0)
    }
}

impl Storage {
    pub(in crate::linux) fn new(
        executable: &str,
        image: Arc<Vec<u8>>,
        cwd: &str,
        home: Option<&str>,
        uid: u32,
        gid: u32,
    ) -> Result<Self> {
        Ok(Self {
            private: private::Private::new(
                executable,
                image,
                cwd,
                home,
                #[cfg(feature = "demand-private")]
                uid,
                #[cfg(feature = "demand-private")]
                gid,
            )?,
            uid,
            gid,
            umask: 0o022,
            created: 0,
            desktop: home.is_none(),
        })
    }

    #[cfg(feature = "console-profile")]
    pub(in crate::linux) fn pending(&self) -> bool {
        self.private.pending()
    }

    fn attributes(&self, mem: &mut impl Memory, out: u64, meta: InodeMetadata) -> Result<u64> {
        Self::stat(
            mem,
            out,
            InodeMetadata {
                uid: self.uid,
                gid: self.gid,
                ..meta
            },
            1,
            false,
            BlockSize(4096),
        )
    }

    fn stat(
        mem: &mut impl Memory,
        out: u64,
        meta: InodeMetadata,
        dev: u64,
        deleted: bool,
        unit: BlockSize,
    ) -> Result<u64> {
        let unit = unit.as_u64();
        let mut stat = [0; 144]; // Linux x86-64 struct stat
        stat[..8].copy_from_slice(&dev.to_le_bytes());
        stat[8..16].copy_from_slice(&meta.inode.0.to_le_bytes());
        let links = if deleted {
            0u64
        } else if meta.is_directory() {
            2
        } else {
            1
        };
        stat[16..24].copy_from_slice(&links.to_le_bytes());
        stat[24..28].copy_from_slice(&mode(&meta).to_le_bytes());
        stat[28..32].copy_from_slice(&meta.uid.to_le_bytes());
        stat[32..36].copy_from_slice(&meta.gid.to_le_bytes());
        stat[48..56].copy_from_slice(&meta.size_bytes.to_le_bytes());
        stat[56..64].copy_from_slice(&unit.to_le_bytes());
        let sectors = meta.blocks.saturating_mul(unit).div_ceil(512);
        stat[64..72].copy_from_slice(&sectors.to_le_bytes());
        for (slot, value) in stat[72..120]
            .chunks_exact_mut(8)
            .zip(meta.times.parts().into_iter().flatten())
        {
            slot.copy_from_slice(&value.to_le_bytes());
        }
        put(mem, out, &stat)
    }

    fn reserve(&self) -> Result<()> {
        if self.created >= MAX_NODES {
            Err(FULL)
        } else {
            Ok(())
        }
    }

    fn mutable(&mut self, meta: InodeMetadata) -> Result<InodeId> {
        if meta.inode == self.private.executable()? {
            return Err(BUSY);
        }
        Ok(meta.inode)
    }

    fn set_mode(&mut self, meta: InodeMetadata, bits: u64) -> Result<u64> {
        let inode = self.mutable(meta)?;
        self.private
            .volume()?
            .set_permissions_inode(inode, InodePermissions(bits as u16 & 0o777))
            .map_err(errno)?;
        Ok(0)
    }

    fn check_open(files: &Files, flags: u64) -> Result<()> {
        if flags & !ALLOWED != 0 || flags & 3 == 3 || flags & CREATE != 0 && flags & DIRECTORY != 0
        {
            return Err(INVALID);
        }
        if files.slots.iter().flatten().count() >= super::MAX_FDS {
            return Err(super::TOO_MANY);
        }
        Ok(())
    }

    fn open(&mut self, files: &mut Files, name: String, flags: u64, bits: u64) -> Result<u64> {
        Self::check_open(files, flags)?;
        let create = flags & CREATE != 0 && flags & PATH == 0;
        let mut fresh = false;
        match self.private.volume()?.stat_path_nofollow(&name) {
            Ok(m) => {
                if create && flags & EXCLUSIVE != 0 {
                    return Err(EXISTS);
                }
                if m.file_type == FileType::Symlink && flags & NOFOLLOW != 0 {
                    return Err(LOOP);
                }
            }
            Err(FsError::NotFound) if create => {
                self.reserve()?;
                self.private
                    .volume()?
                    .create_file_owned_exclusive(&name, Vec::new())
                    .map_err(errno)?;
                self.created += 1;
                self.private
                    .volume()?
                    .set_permissions_path(
                        &name,
                        InodePermissions(bits as u16 & 0o777 & !self.umask),
                    )
                    .map_err(errno)?;
                fresh = true;
            }
            Err(e) => return Err(errno(e)),
        }
        let meta = self.private.volume()?.stat_path(&name).map_err(errno)?;
        if flags & DIRECTORY != 0 && !meta.is_directory() {
            return Err(NOT_DIR);
        }
        let access = flags & 3;
        if flags & PATH == 0 {
            if !fresh && access != 1 && meta.permissions.0 & 0o400 == 0 {
                return Err(DENIED);
            }
            if access != 0 || flags & TRUNCATE != 0 {
                if meta.is_directory() {
                    return Err(IS_DIR);
                }
                self.mutable(meta)?;
                if !fresh && meta.permissions.0 & 0o200 == 0 {
                    return Err(DENIED);
                }
            }
            if flags & TRUNCATE != 0 {
                self.private
                    .volume()?
                    .resize_file_at(meta.inode, 0)
                    .map_err(errno)?;
            }
        }
        Self::install(files, name, flags, meta, None)
    }

    fn install(
        files: &mut Files,
        name: String,
        flags: u64,
        meta: InodeMetadata,
        desktop: Option<DesktopDescription>,
    ) -> Result<u64> {
        let handle = Handle {
            name,
            desktop,
            inode: meta.inode,
            offset: 0,
            directory: meta.is_directory(),
            lock: 0,
        };
        let fd = files.open(flags, Kind::File(handle));
        let id = files.id(fd).ok_or(super::TOO_MANY)?;
        files.object_mut(id).unwrap().flags =
            flags & (3 | APPEND | NONBLOCK | DIRECTORY | PATH | 0x8000);
        Ok(fd)
    }

    fn transfer(
        &mut self,
        files: &mut Files,
        mem: &mut impl Memory,
        nr: u64,
        args: [u64; 6],
        home: Option<&mut DesktopFiles<'_>>,
    ) -> Result<u64> {
        let [fd, ptr, len, pos, ..] = args;
        let writing = matches!(nr, 1 | 18);
        let flags = files
            .object(files.id(fd).ok_or(BAD_FD)?)
            .ok_or(BAD_FD)?
            .flags;
        let h = files.handle_mut(fd)?;
        if flags & PATH != 0 || writing && flags & 3 == 0 || !writing && flags & 3 == 1 {
            return Err(BAD_FD);
        }
        if h.directory {
            return Err(IS_DIR);
        }
        let append = writing && flags & APPEND != 0;
        let mut at = if nr >= 17 { pos } else { h.offset };
        if at > i64::MAX as u64 {
            return Err(INVALID);
        }
        let n = len.min(MAX_TRANSFER) as usize;
        if n == 0 {
            return Ok(0);
        }
        let (bytes, end) = if writing {
            let data = mem.read(ptr, n).ok_or(FAULT)?;
            let end = if let Some(handle) = &h.desktop {
                handle
                    .write(home.ok_or(DENIED)?, (!append).then_some(at), data)
                    .map_err(errno)?
            } else {
                if append {
                    at = self
                        .private
                        .volume()?
                        .stat_inode(h.inode)
                        .map_err(errno)?
                        .size_bytes;
                }
                self.private
                    .volume()?
                    .write_file_at(h.inode, at, data)
                    .map_err(errno)?;
                at + data.len() as u64
            };
            (data.len(), end)
        } else {
            let data = if let Some(handle) = &h.desktop {
                handle.read(home.ok_or(DENIED)?, at, n)
            } else {
                self.private.volume()?.regular_file_range(h.inode, at, n)
            }
            .map_err(errno)?;
            if !data.is_empty() {
                put(mem, ptr, data)?;
            }
            (data.len(), at + data.len() as u64)
        };
        if nr < 17 {
            h.offset = end;
        }
        Ok(bytes as u64)
    }

    fn directory(
        &mut self,
        h: &mut Handle,
        mem: &mut impl Memory,
        out: u64,
        len: u64,
    ) -> Result<u64> {
        if !h.directory {
            return Err(NOT_DIR);
        }
        if self
            .private
            .volume()?
            .stat_path(&h.name)
            .map_err(errno)?
            .inode
            != h.inode
        {
            return Err(NO_ENTRY);
        }
        let listing = self.private.volume()?.list_path(&h.name).map_err(errno)?;
        let parent = self
            .private
            .volume()?
            .stat_path(parent(&h.name))
            .map_err(errno)?
            .inode;
        Self::dirents(h, mem, out, len, &listing.entries, parent)
    }

    fn dirents(
        h: &mut Handle,
        mem: &mut impl Memory,
        out: u64,
        len: u64,
        entries: &[DirectoryListingEntry],
        parent: InodeId,
    ) -> Result<u64> {
        let mut data = Vec::new();
        let mut index = h.offset as usize;
        while index < entries.len() + 2 {
            let (inode, name, ty) = match index {
                0 => (h.inode, ".", 4),
                1 => (parent, "..", 4),
                _ => {
                    let e = &entries[index - 2];
                    (e.inode, e.name.as_str(), (mode(&e.metadata) >> 12) as u8)
                }
            };
            let size = (20 + name.len()).next_multiple_of(8);
            if data.len() + size > len.min(MAX_TRANSFER) as usize {
                if data.is_empty() {
                    return Err(INVALID);
                }
                break;
            }
            let start = data.len();
            data.resize(start + size, 0);
            let row = &mut data[start..];
            row[..8].copy_from_slice(&inode.0.to_le_bytes());
            row[8..16].copy_from_slice(&(index as u64 + 1).to_le_bytes());
            row[16..18].copy_from_slice(&(size as u16).to_le_bytes());
            row[18] = ty;
            row[19..19 + name.len()].copy_from_slice(name.as_bytes());
            index += 1;
        }
        if !data.is_empty() {
            put(mem, out, &data)?;
        }
        h.offset = index as u64;
        Ok(data.len() as u64)
    }

    // A private descriptor never needs to unwind, even with a desktop mount.
    pub(in crate::linux) fn owner(&self, files: &Files, nr: u64, fd: u64) -> Option<bool> {
        match nr {
            0 | 1 | 5 | 8 | 17 | 18 | 73..=75 | 77 | 81 | 91 | 217 | 285 => {
                Some(files.handle(fd).ok()?.desktop.is_some())
            }
            2
            | 4
            | 6
            | 21
            | 76
            | 80
            | 83..=85
            | 87..=90
            | 132
            | 235
            | 257
            | 258
            | 261
            | 262
            | 263
            | 266..=269
            | 280
            | 439 => Some(self.desktop),
            82 | 264 | 316 if self.desktop => Some(true),
            95 => Some(false),
            _ => None,
        }
    }

    pub(in crate::linux) fn syscall(
        &mut self,
        files: &mut Files,
        cwd: &mut Vec<u8>,
        mem: &mut impl Memory,
        nr: u64,
        args: [u64; 6],
        mut home: Option<&mut DesktopFiles<'_>>,
    ) -> Option<u64> {
        let [a, b, c, d, _, _] = args;
        if self.owner(files, nr, a)? != home.is_some()
            || home
                .as_deref()
                .is_some_and(|view| view.login_uid() != self.uid)
        {
            // A missed handoff must never fall through to a private inode
            // with the same number or to a shadow of the desktop path.
            return Some(DENIED);
        }
        let mut op = || -> Result<u64> {
            match nr {
                132 | 235 | 261 | 280 => {
                    return self.set_times(files, cwd, mem, (nr, args), home.as_deref_mut());
                }
                82 | 264 | 316 => {
                    let view = home.as_deref_mut().ok_or(DENIED)?;
                    return self.desktop_rename(view, files, cwd, mem, (nr, args));
                }
                0 | 1 | 17 | 18 => return self.transfer(files, mem, nr, args, home.as_deref_mut()),
                5 => {
                    if let Some(h) = &files.handle(a)?.desktop {
                        let view = home.as_deref().ok_or(DENIED)?;
                        return Self::stat(
                            mem,
                            b,
                            h.stat(view).map_err(errno)?,
                            2,
                            h.is_deleted(),
                            view.block_size(),
                        );
                    }
                    let meta = self
                        .private
                        .volume()?
                        .stat_inode(files.handle(a)?.inode)
                        .map_err(errno)?;
                    return self.attributes(mem, b, meta);
                }
                8 => {
                    let h = files.handle_mut(a)?;
                    let base = match c {
                        0 => 0,
                        1 => h.offset,
                        2 => {
                            if let Some(file) = &h.desktop {
                                file.stat(home.as_deref().ok_or(DENIED)?)
                            } else {
                                self.private.volume()?.stat_inode(h.inode)
                            }
                            .map_err(errno)?
                            .size_bytes
                        }
                        _ => return Err(INVALID),
                    };
                    h.offset = base
                        .checked_add_signed(b as i64)
                        .filter(|n| *n <= i64::MAX as u64)
                        .ok_or(INVALID)?;
                    return Ok(h.offset);
                }
                73 => return files.flock(a, b),
                74 | 75 => {
                    if let Some(h) = &files.handle(a)?.desktop {
                        h.flush(home.as_deref_mut().ok_or(DENIED)?).map_err(errno)?;
                    }
                    return Ok(0);
                }
                285 => {
                    if (c as i64) < 0 || (d as i64) <= 0 {
                        return Err(INVALID);
                    }
                    if b & !1 != 0 {
                        return Err(-95i64 as u64);
                    }
                    let flags = files.object(files.id(a).ok_or(BAD_FD)?).ok_or(BAD_FD)?.flags;
                    if flags & PATH != 0 || flags & 3 == 0 {
                        return Err(BAD_FD);
                    }
                    let end = c.checked_add(d).filter(|&v| v <= i64::MAX as u64)
                        .ok_or(-27i64 as u64)?;
                    let held = files.handle(a)?;
                    if let Some(h) = &held.desktop {
                        h.allocate(home.as_deref_mut().ok_or(DENIED)?, end, b == 1)
                    } else {
                        self.private.volume()?.allocate_file_at(held.inode, end, b == 1)
                    }.map_err(errno)?;
                    return Ok(0);
                }
                77 => {
                    if files.object(files.id(a).unwrap()).unwrap().flags & 3 == 0 {
                        return Err(INVALID);
                    }
                    if let Some(h) = &files.handle(a)?.desktop {
                        h.resize(home.as_deref_mut().ok_or(DENIED)?, b)
                            .map_err(errno)?;
                        return Ok(0);
                    }
                    self.private
                        .volume()?
                        .resize_file_at(files.handle(a)?.inode, b)
                        .map_err(errno)?;
                    return Ok(0);
                }
                81 => {
                    let handle = files.handle(a)?;
                    if !handle.directory {
                        return Err(NOT_DIR);
                    }
                    if let Some(view) = home.as_deref() {
                        desktop::check_dir(view, handle)?;
                    }
                    *cwd = handle.name.as_bytes().to_vec();
                    return Ok(0);
                }
                91 => {
                    if let Some(handle) = &files.handle(a)?.desktop {
                        if files.object(files.id(a).unwrap()).unwrap().flags & PATH != 0 {
                            return Err(BAD_FD);
                        }
                        if b & !0o777 != 0 {
                            return Err(DENIED);
                        }
                        handle
                            .chmod(home.as_deref_mut().ok_or(DENIED)?, b as u16)
                            .map_err(errno)?;
                        return Ok(0);
                    }
                    if self.desktop && !files.handle(a)?.name.starts_with("/tmp/") {
                        return Err(DENIED);
                    }
                    let meta = self
                        .private
                        .volume()?
                        .stat_inode(files.handle(a)?.inode)
                        .map_err(errno)?;
                    return self.set_mode(meta, b);
                }
                95 => return Ok(core::mem::replace(&mut self.umask, a as u16 & 0o777) as u64),
                217 => {
                    let h = files.handle_mut(a)?;
                    if let Some(file) = h.desktop_handle() {
                        let view = home.as_deref().ok_or(DENIED)?;
                        desktop::check_dir(view, h)?;
                        let list = view.entries(file).map_err(errno)?;
                        let parent = if h.name == desktop::HOME {
                            h.inode
                        } else {
                            view.lookup(parent(&h.name), AccessRequest::NONE)
                                .map_err(errno)?
                                .inode
                        };
                        return Self::dirents(h, mem, b, c, &list, parent);
                    }
                    return self.directory(h, mem, b, c);
                }
                _ => {}
            }
            let (fd, pointer) = match nr {
                88 => (CWD, b),
                266 => (b, c),
                257..=269 | 439 => (a, b),
                _ => (CWD, a),
            };
            let name = string(mem, pointer)?;
            // Accept one literal self/fd entry before normalization. No
            // application name, alias or numeric inode can select a source.
            if let Some(view) = home.as_deref()
                && let Some(raw) = name.strip_prefix("/proc/self/fd/")
            {
                return Self::proc_fd(view, files, mem, raw, (nr, args));
            }
            if nr == 262 && d & 0x1000 != 0 && name.is_empty() {
                if let Some(view) = home.as_deref() {
                    if a as i32 == -100 {
                        let dir = core::str::from_utf8(cwd).map_err(|_| INVALID)?;
                        if desktop::contains(dir) {
                            let meta = view.lookup(dir, AccessRequest::NONE).map_err(errno)?;
                            return Self::stat(mem, c, meta, 2, false, view.block_size());
                        }
                    } else if let Some(h) = &files.handle(a)?.desktop {
                        return Self::stat(mem, c, h.stat(view).map_err(errno)?, 2,
                                          h.is_deleted(), view.block_size());
                    }
                }
                let meta = if a as i32 == -100 {
                    self.private
                        .volume()?
                        .stat_path(core::str::from_utf8(cwd).map_err(|_| INVALID)?)
                } else {
                    self.private.volume()?.stat_inode(files.handle(a)?.inode)
                }
                .map_err(errno)?;
                return self.attributes(mem, c, meta);
            }
            if let Some(view) = home.as_deref()
                && !name.starts_with('/')
                && fd as i32 != -100
            {
                desktop::check_dir(view, files.handle(fd)?)?;
            }
            let mut name = path(files, cwd, fd, name)?;
            if let Some(view) = home.as_deref_mut() {
                // Do not let normalization turn rmdir("dir/.") or rmdir("..")
                // into deletion of a real directory under the desktop root.
                let last = name.trim_end_matches('/').rsplit('/').next();
                if matches!(nr, 84 | 87 | 263) && matches!(last, Some("." | "..")) {
                    return Err(INVALID);
                }
                if matches!(nr, 83 | 258) {
                    name.truncate(name.trim_end_matches('/').len().max(1));
                }
                name = self.canonical(view, name)?;
                if desktop::contains(&name) {
                    return self.desktop_path(view, files, cwd, mem, name, (nr, args));
                }
                // Executable directories and /proc stay read-only, even if
                // the private image has a directory with the requested name.
                if !name.starts_with("/tmp/") && desktop::mutating(nr, b, c) {
                    return Err(DENIED);
                }
            }
            match nr {
                2 => self.open(files, name, b, c),
                257 => self.open(files, name, c, d),
                85 => self.open(files, name, CREATE | TRUNCATE | 1, b),
                4 | 6 | 262 => {
                    if nr == 262 && d & !(0x100 | 0x800 | 0x1000) != 0 {
                        return Err(INVALID);
                    }
                    let meta = if nr == 6 || (nr == 262 && d & 0x100 != 0) {
                        self.private.volume()?.stat_path_nofollow(&name)
                    } else {
                        self.private.volume()?.stat_path(&name)
                    }
                    .map_err(errno)?;
                    self.attributes(mem, if nr == 262 { c } else { b }, meta)
                }
                21 | 269 | 439 => {
                    let rights = if nr == 21 { b } else { c };
                    if rights > 7 || nr == 439 && d & !(0x100 | 0x200) != 0 {
                        return Err(INVALID);
                    }
                    let meta = if nr == 439 && d & 0x100 != 0 {
                        self.private.volume()?.stat_path_nofollow(&name)
                    } else {
                        self.private.volume()?.stat_path(&name)
                    }
                    .map_err(errno)?;
                    if u64::from(meta.permissions.0 >> 6) & rights != rights {
                        return Err(DENIED);
                    }
                    Ok(0)
                }
                76 => {
                    let meta = self.private.volume()?.stat_path(&name).map_err(errno)?;
                    let inode = self.mutable(meta)?;
                    if meta.permissions.0 & 0o200 == 0 {
                        return Err(DENIED);
                    }
                    self.private
                        .volume()?
                        .resize_file_at(inode, b)
                        .map_err(errno)?;
                    Ok(0)
                }
                80 => {
                    let meta = self.private.volume()?.stat_path(&name).map_err(errno)?;
                    if !meta.is_directory() {
                        return Err(NOT_DIR);
                    }
                    *cwd = name.into_bytes();
                    Ok(0)
                }
                83 | 258 => {
                    if self.private.volume()?.stat_path_nofollow(&name).is_ok() {
                        return Err(EXISTS);
                    }
                    if !self
                        .private
                        .volume()?
                        .stat_path(parent(&name))
                        .map_err(errno)?
                        .is_directory()
                    {
                        return Err(NOT_DIR);
                    }
                    self.reserve()?;
                    self.private
                        .volume()?
                        .create_dir_all(&name)
                        .map_err(errno)?;
                    self.created += 1;
                    let bits = if nr == 83 { b } else { c };
                    self.private
                        .volume()?
                        .set_permissions_path(
                            &name,
                            InodePermissions(bits as u16 & 0o777 & !self.umask),
                        )
                        .map_err(errno)?;
                    Ok(0)
                }
                84 | 87 | 263 => {
                    if nr == 263 && c & !0x200 != 0 {
                        return Err(INVALID);
                    }
                    let meta = self
                        .private
                        .volume()?
                        .stat_path_nofollow(&name)
                        .map_err(errno)?;
                    let dir = nr == 84 || nr == 263 && c & 0x200 != 0;
                    if dir != meta.is_directory() {
                        return Err(if dir { NOT_DIR } else { IS_DIR });
                    }
                    self.mutable(meta)?;
                    // Descriptors refer to inodes. Never allow a stale fd to
                    // reach a replacement file after dropping the last name.
                    if files
                        .objects
                        .iter()
                        .any(|o| matches!(&o.kind, Kind::File(h) if h.desktop.is_none() && h.inode == meta.inode))
                    {
                        return Err(-16i64 as u64);
                    }
                    self.private.volume()?.remove_path(&name).map_err(errno)?;
                    self.created = self.created.saturating_sub(1);
                    Ok(0)
                }
                88 | 266 => {
                    let target = string(mem, a)?;
                    if self.desktop
                        && ((target.starts_with('/') && !target.starts_with("/tmp/"))
                            || target.split('/').any(|s| s == ".."))
                    {
                        return Err(DENIED);
                    }
                    if target.is_empty() {
                        return Err(NO_ENTRY);
                    }
                    self.reserve()?;
                    self.private
                        .volume()?
                        .create_symlink_path(&name, &target)
                        .map_err(errno)?;
                    self.created += 1;
                    Ok(0)
                }
                89 | 267 => {
                    let (at, count) = if nr == 89 { (b, c) } else { (c, d) };
                    if count == 0 {
                        return Err(INVALID);
                    }
                    let link = self
                        .private
                        .volume()?
                        .read_link_path(&name)
                        .map_err(errno)?;
                    let n = (count as usize).min(link.len());
                    put(mem, at, &link.as_bytes()[..n])?;
                    Ok(n as u64)
                }
                90 | 268 => {
                    let meta = self.private.volume()?.stat_path(&name).map_err(errno)?;
                    self.set_mode(meta, if nr == 90 { b } else { c })
                }
                _ => Err(INVALID),
            }
        };
        Some(op().unwrap_or_else(|e| e))
    }
}
