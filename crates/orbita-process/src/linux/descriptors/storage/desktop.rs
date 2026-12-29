//! Translate the static x86-64 file ABI to Orbita's active login view.
use super::*;

mod rename;

pub(super) const HOME: &str = "/home/user";

pub(super) fn contains(name: &str) -> bool {
    name == HOME || name.starts_with("/home/user/")
}

pub(super) fn mutating(nr: u64, b: u64, c: u64) -> bool {
    match nr {
        2 | 257 => {
            let flags = if nr == 2 { b } else { c };
            flags & PATH == 0 && flags & (3 | CREATE | TRUNCATE) != 0
        }
        21 | 269 | 439 => (if nr == 21 { b } else { c }) & 2 != 0,
        76 | 83..=85 | 87 | 88 | 90 | 258 | 263 | 266 | 268 => true,
        _ => false,
    }
}

pub(super) fn chmod(view: &mut DesktopFiles<'_>, file: DesktopHandle, mode: u64) -> Result<u64> {
    if mode & !0o777 != 0 {
        return Err(DENIED);
    }
    view.chmod(file, mode as u16).map_err(errno)?;
    Ok(0)
}

pub(super) fn check_dir(view: &DesktopFiles<'_>, h: &Handle) -> Result<()> {
    if !h.directory {
        return Err(NOT_DIR);
    }
    if let Some(file) = h.desktop_handle() {
        // A dirfd is an inode reference. If the path was replaced, never
        // rebind it to the new directory during relative path resolution.
        let meta = view.stat(file).map_err(errno)?;
        let dir = view
            .lookup(&h.name, AccessRequest::EXECUTE)
            .map_err(errno)?;
        if meta.inode != dir.inode {
            return Err(NO_ENTRY);
        }
    }
    Ok(())
}

impl Storage {
    pub(super) fn canonical(&mut self, view: &DesktopFiles<'_>, name: String) -> Result<String> {
        if !name.starts_with('/') {
            return Err(INVALID);
        }
        if !name[1..].split('/').any(|s| matches!(s, "" | "." | "..")) {
            return Ok(name);
        }
        let mut path = String::with_capacity(name.len());
        let mut segments = name[1..].split('/').peekable();
        while let Some(segment) = segments.next() {
            if segment.is_empty() && segments.peek().is_some() {
                continue;
            }
            if !matches!(segment, "" | "." | "..") {
                path.push('/');
                path.push_str(segment);
                continue;
            }
            if path.is_empty() {
                continue;
            }
            // Check traversal *before* dropping a component. This prevents
            // using denied/.. to walk through an inaccessible directory.
            let dir = if contains(&path) {
                view.lookup(&path, AccessRequest::EXECUTE)
            } else {
                self.private.volume()?.stat_path(&path)
            }
            .map_err(errno)?;
            if !dir.is_directory() {
                return Err(NOT_DIR);
            }
            if segment == ".." {
                if path == HOME {
                    return Err(DENIED);
                }
                path.truncate(path.rfind('/').ok_or(INVALID)?);
            }
        }
        if path.is_empty() {
            path.push('/');
        }
        Ok(path)
    }

    pub(super) fn desktop_path(
        &self,
        view: &mut DesktopFiles<'_>,
        files: &mut Files,
        cwd: &mut Vec<u8>,
        mem: &mut impl Memory,
        name: String,
        call: (u64, [u64; 6]),
    ) -> Result<u64> {
        let (nr, [_, b, c, d, ..]) = call;
        match nr {
            2 | 85 | 257 => {
                let (flags, bits) = match nr {
                    2 => (b, c),
                    85 => (CREATE | TRUNCATE | 1, b),
                    _ => (c, d),
                };
                Self::check_open(files, flags)?;
                let data = flags & PATH == 0;
                let access = AccessRequest {
                    read: data && flags & 3 != 1,
                    write: data && flags & 3 != 0,
                    execute: false,
                };
                let create =
                    (data && flags & CREATE != 0).then_some(bits as u16 & 0o777 & !self.umask);
                let handle = view
                    .open_description(
                        &name,
                        access,
                        create,
                        flags & EXCLUSIVE != 0,
                        data && flags & TRUNCATE != 0,
                        flags & DIRECTORY != 0,
                    )
                    .map_err(errno)?;
                let meta = view.stat(handle.handle()).map_err(errno)?;
                Self::install(files, name, flags, meta, Some(handle))
            }
            4 | 6 | 262 => {
                if nr == 262 && d & !(0x100 | 0x800 | 0x1000) != 0 {
                    return Err(INVALID);
                }
                let meta = view.lookup(&name, AccessRequest::NONE).map_err(errno)?;
                Self::stat(mem, if nr == 262 { c } else { b }, meta, 2, false, view.block_size())
            }
            21 | 269 | 439 => {
                let rights = if nr == 21 { b } else { c };
                if rights > 7 || nr == 439 && d & !(0x100 | 0x200) != 0 {
                    return Err(INVALID);
                }
                view.lookup(
                    &name,
                    AccessRequest {
                        read: rights & 4 != 0,
                        write: rights & 2 != 0,
                        execute: rights & 1 != 0,
                    },
                )
                .map_err(errno)?;
                Ok(0)
            }
            76 => {
                let file = view
                    .open(&name, AccessRequest::WRITE, None, false, false, false)
                    .map_err(errno)?;
                view.resize(file, b).map_err(errno)?;
                Ok(0)
            }
            80 => {
                if !view
                    .lookup(&name, AccessRequest::EXECUTE)
                    .map_err(errno)?
                    .is_directory()
                {
                    return Err(NOT_DIR);
                }
                *cwd = name.into_bytes();
                Ok(0)
            }
            83 | 258 => {
                let bits = if nr == 83 { b } else { c };
                view.mkdir(&name, bits as u16 & 0o777 & !self.umask)
                    .map_err(errno)?;
                Ok(0)
            }
            84 | 87 | 263 => {
                if nr == 263 && c & !0x200 != 0 {
                    return Err(INVALID);
                }
                let dir = nr == 84 || nr == 263 && c & 0x200 != 0;
                if name == HOME || dir && cwd.as_slice() == name.as_bytes() {
                    return Err(errno(FsError::Busy));
                }
                if dir {
                    view.remove(&name, true).map_err(errno)?;
                } else {
                    view.unlink_file(&name).map_err(errno)?;
                }
                Ok(0)
            }
            90 | 268 => {
                let file = view
                    .open(&name, AccessRequest::NONE, None, false, false, false)
                    .map_err(errno)?;
                chmod(view, file, if nr == 90 { b } else { c })
            }
            // No symlinks or private-volume fallbacks.
            _ => Err(DENIED),
        }
    }
}
