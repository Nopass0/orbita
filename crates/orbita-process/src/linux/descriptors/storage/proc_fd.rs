//! Exact /proc/self/fd/N operations on an existing desktop file only.
//! No directory walking or lookups through a former file name.
use super::*;

impl Storage {
    pub(super) fn proc_fd(
        view: &DesktopFiles<'_>,
        files: &mut Files,
        mem: &mut impl Memory,
        raw: &str,
        call: (u64, [u64; 6]),
    ) -> Result<u64> {
        if (raw.len() > 1 && raw.starts_with('0')) || !raw.bytes().all(|c| c.is_ascii_digit()) {
            return Err(NO_ENTRY);
        }
        let source = raw.parse::<u64>().map_err(|_| NO_ENTRY)?;
        let h = files.handle(source).map_err(|_| NO_ENTRY)?;
        let description = h.desktop.as_ref().ok_or(NO_ENTRY)?;
        let meta = description.stat(view).map_err(errno)?;
        if h.directory {
            return Err(DENIED);
        }
        let (nr, [_, b, c, d, ..]) = call;
        match nr {
            2 | 257 => {
                let flags = if nr == 2 { b } else { c };
                if flags & NOFOLLOW != 0 {
                    return Err(LOOP);
                }
                if flags & DIRECTORY != 0 {
                    return Err(NOT_DIR);
                }
                if flags & !(3 | APPEND | NONBLOCK | 0x8000 | CLOEXEC) != 0 {
                    return Err(DENIED);
                }
                Self::check_open(files, flags)?;
                let access = AccessRequest {
                    read: flags & 3 != 1,
                    write: flags & 3 != 0,
                    execute: false,
                };
                let reopened = description.reopen(view, access).map_err(errno)?;
                let name = h.name.clone();
                Self::install(files, name, flags, meta, Some(reopened))
            }
            4 | 262 => {
                if nr == 262 && d & !(0x800 | 0x1000) != 0 {
                    return Err(INVALID);
                }
                Self::stat(
                    mem,
                    if nr == 4 { b } else { c },
                    meta,
                    2,
                    description.is_deleted(),
                    view.block_size(),
                )
            }
            89 | 267 => {
                let (at, limit) = if nr == 89 { (b, c) } else { (c, d) };
                if limit == 0 || limit > i32::MAX as u64 {
                    return Err(INVALID);
                }
                let deleted;
                let text = if description.is_deleted() {
                    deleted = format!("{} (deleted)", h.name);
                    &deleted
                } else {
                    // An independent actor may have moved the source.
                    // Never advertise a replacement as its current name.
                    if view
                        .lookup(&h.name, AccessRequest::NONE)
                        .map_err(errno)?
                        .inode
                        != meta.inode
                    {
                        return Err(NO_ENTRY);
                    }
                    &h.name
                };
                let size = text.len().min(limit as usize);
                put(mem, at, &text.as_bytes()[..size])?;
                Ok(size as u64)
            }
            _ => Err(DENIED),
        }
    }
}
