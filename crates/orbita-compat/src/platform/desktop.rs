//! Synchronous Win64 file imports backed by the active Orbita login.
//! C:\ names only /home/user. No path can select another drive or a device.
use super::{Api, Console, Memory, ProcessCall, Reply, file_pointer};
use alloc::{string::String, vec::Vec};
use orbita_fs::{AccessRequest, DesktopDescription, DesktopFiles, FsError, InodeMetadata};

mod information;
mod moves;
mod names;
#[cfg(test)]
mod path_tests;
mod search;
mod times;
use search::Search;

const ROOT: &str = "/home/user";
const FIRST: u64 = 0x4000_0000;
const LAST: u64 = 0x7fff_ffff;
const INVALID: u32 = 87;
const DENIED: u32 = 5;
const ADDRESS: u32 = 998;
const BAD_HANDLE: u32 = 6;
const MAX_IO: usize = 1 << 20;
type Result<T> = core::result::Result<T, u32>;

struct File {
    token: u64,
    description: DesktopDescription,
    path: String,
    position: u64,
    rights: u32,
    read_attributes: bool,
    write_attributes: bool,
    sharing: u32,
    append: bool,
}

pub(crate) struct Files {
    cwd: Option<String>,
    next: u64,
    open: Vec<File>,
    searches: Vec<Search>,
}

fn winerror(error: FsError) -> u32 {
    match error {
        FsError::NotFound => 2,
        FsError::NotDirectory => 3,
        FsError::AlreadyExists => 80,
        FsError::PermissionDenied | FsError::ReadOnly | FsError::IsDirectory => DENIED,
        FsError::InvalidHandle => BAD_HANDLE,
        FsError::NoSpace => 112,
        FsError::NameTooLong => 206,
        FsError::InvalidPath | FsError::InvalidName => 123,
        FsError::Busy | FsError::WouldBlock => 32,
        _ => 1117,
    }
}

fn parameter(mem: &Memory, sp: u64, slot: u64) -> Result<u64> {
    mem.stack_arg(sp, slot).map_err(|_| ADDRESS)
}

// Borrow up to one page of already authorized memory at a time. An exact
// code-unit fallback keeps strings ending at short allocations valid. Only
// an unaligned UTF-16 unit straddling two pages can request both at once.
fn text(mem: &Memory, at: u64, wide: bool) -> Result<String> {
    const PAGE: usize = crate::native::PAGE as usize;
    let width = if wide { 2 } else { 1 };
    let mut prefix = Vec::new();
    let bytes = loop {
        let remaining = 4096 * width - prefix.len();
        if remaining == 0 {
            return Err(206);
        }
        let ptr = at.checked_add(prefix.len() as u64).ok_or(ADDRESS)?;
        let page = PAGE - (ptr as usize % PAGE);
        let span = remaining.min(page).min(256);
        let n = (span / width).max(1) * width;
        let chunk = match mem.read(ptr, n) {
            Ok(bytes) => bytes,
            Err(_) if n > width => mem.read(ptr, width).map_err(|_| ADDRESS)?,
            Err(_) => return Err(ADDRESS),
        };
        let end = if wide {
            chunk.chunks_exact(2).position(|p| p == [0, 0]).map(|i| i * 2)
        } else {
            chunk.iter().position(|b| *b == 0)
        };
        let part = &chunk[..end.unwrap_or(chunk.len())];
        if wide && end.is_some() && prefix.is_empty() {
            break part;
        }
        prefix.try_reserve(part.len()).map_err(|_| 8u32)?;
        prefix.extend_from_slice(part);
        if end.is_some() {
            if !wide {
                return String::from_utf8(prefix).map_err(|_| 1113u32);
            }
            break prefix.as_slice();
        }
    };
    // Decode only after the terminator. A surrogate pair can span chunks.
    let mut out = String::new();
    out.try_reserve_exact(bytes.len() / 2).map_err(|_| 8u32)?;
    let units = bytes.chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]]));
    for unit in core::char::decode_utf16(units) {
        let ch = unit.map_err(|_| 1113u32)?;
        out.try_reserve(ch.len_utf8()).map_err(|_| 8u32)?;
        out.push(ch);
    }
    Ok(out)
}

fn store(mem: &mut Memory, at: u64, bytes: &[u8]) -> Result<()> {
    if at == 0 {
        return Err(ADDRESS);
    }
    mem.write(at, bytes).map_err(|_| ADDRESS)
}

fn display(
    mem: &mut Memory,
    at: u64,
    capacity: u64,
    path: &str,
    wide: bool,
    final_name: bool,
) -> Result<u64> {
    let prefix = if final_name { r"\\?\C:\" } else { r"C:\" };
    let tail = if path == ROOT {
        ""
    } else {
        path.strip_prefix("/home/user/").ok_or(DENIED)?
    };
    // A size query needs no staging buffer. Otherwise encode directly
    // into one checked copy, in UTF-8 bytes or UTF-16 code units.
    let units = if wide {
        tail.encode_utf16().count()
    } else {
        tail.len()
    };
    let count = prefix.len() + units + 1;
    if (capacity as u32 as usize) < count {
        return Ok(count as u64);
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(count * if wide { 2 } else { 1 })
        .map_err(|_| 8u32)?;
    if wide {
        for unit in prefix.encode_utf16().chain(tail.encode_utf16()).chain([0]) {
            let ch = if unit == u16::from(b'/') {
                u16::from(b'\\')
            } else {
                unit
            };
            bytes.extend_from_slice(&ch.to_le_bytes());
        }
    } else {
        bytes.extend_from_slice(prefix.as_bytes());
        bytes.extend(tail.bytes().map(|b| if b == b'/' { b'\\' } else { b }));
        bytes.push(0);
    }
    store(mem, at, &bytes)?;
    Ok(count as u64 - 1)
}

fn attributes(meta: &InodeMetadata) -> u32 {
    if meta.is_directory() {
        0x10
    } else if meta.permissions.0 & 0o222 == 0 {
        1
    } else {
        0x80
    }
}

fn write_attributes(data: &mut [u8], meta: &InodeMetadata, size: usize) {
    data[..4].copy_from_slice(&attributes(meta).to_le_bytes());
    for (at, ticks) in [4, 12, 20].into_iter().zip(times::values(meta)) {
        data[at..at + 8].copy_from_slice(&ticks.to_le_bytes());
    }
    data[size..size + 4].copy_from_slice(&((meta.size_bytes >> 32) as u32).to_le_bytes());
    data[size + 4..size + 8].copy_from_slice(&(meta.size_bytes as u32).to_le_bytes());
}

fn information(mem: &mut Memory, at: u64, meta: InodeMetadata, links: Option<u32>) -> Result<u64> {
    let by_handle = links.is_some();
    let mut data = [0; 52];
    write_attributes(&mut data, &meta, if by_handle { 32 } else { 28 });
    if let Some(links) = links {
        data[28..32].copy_from_slice(&2u32.to_le_bytes());
        data[40..44].copy_from_slice(&links.to_le_bytes());
        data[44..48].copy_from_slice(&((meta.inode.0 >> 32) as u32).to_le_bytes());
        data[48..].copy_from_slice(&(meta.inode.0 as u32).to_le_bytes());
    }
    store(mem, at, if by_handle { &data[..] } else { &data[..36] })?;
    Ok(1)
}

impl Files {
    pub(crate) fn new(cwd: &str) -> Self {
        Self {
            cwd: (cwd == ROOT || cwd.starts_with("/home/user/")).then(|| String::from(cwd)),
            next: FIRST,
            open: Vec::new(),
            searches: Vec::new(),
        }
    }

    pub(crate) fn handles(api: Api, token: u64) -> bool {
        match api {
            Api::FindFirstFileA
            | Api::FindFirstFileExA
            | Api::FindFirstFileW
            | Api::FindFirstFileExW
            | Api::CreateFileW
            | Api::CreateFileA
            | Api::MoveFileA
            | Api::MoveFileW
            | Api::MoveFileExA
            | Api::MoveFileExW
            | Api::CreateDirectoryA
            | Api::CreateDirectoryW
            | Api::RemoveDirectoryA
            | Api::RemoveDirectoryW
            | Api::DeleteFileA
            | Api::DeleteFileW
            | Api::DirectoryA
            | Api::DirectoryW
            | Api::Process(
                ProcessCall::FullPath
                | ProcessCall::FullPathA
                | ProcessCall::SetCurrent
                | ProcessCall::SetCurrentA,
            )
            | Api::GetFileAttributesA
            | Api::GetFileAttributesW
            | Api::GetFileAttributesExA
            | Api::GetFileAttributesExW => true,
            Api::FindNextFileA
            | Api::FindNextFileW
            | Api::ReadFile
            | Api::WriteFile
            | Api::GetFileType
            | Api::SetFilePointer
            | Api::SetFilePointerEx
            | Api::GetFileSize
            | Api::GetFileSizeEx
            | Api::GetFileInformationByHandle
            | Api::GetFileInformationByHandleEx
            | Api::GetFileTime
            | Api::SetFileTime
            | Api::SetEndOfFile
            | Api::GetFinalPathNameByHandleA
            | Api::GetFinalPathNameByHandleW => (FIRST..=LAST).contains(&token),
            _ => false,
        }
    }

    // Dropping a process-local token does not touch an inode or require
    // the volume owner. Reserved but already closed tokens must not fall
    // through to pipes or the separately reviewed document table.
    pub(crate) fn close(
        &mut self,
        console: &mut Console,
        token: u64,
        api: Api,
    ) -> Option<super::Result<Reply>> {
        if !(FIRST..=LAST).contains(&token) {
            return None;
        }
        if api == Api::FindClose {
            let Some(index) = self.searches.iter().position(|s| s.token == token) else {
                return Some(console.failure(BAD_HANDLE));
            };
            self.searches.swap_remove(index);
        } else {
            let Some(index) = self.open.iter().position(|file| file.token == token) else {
                return Some(console.failure(BAD_HANDLE));
            };
            self.open.swap_remove(index);
        }
        Some(Ok(Reply::Value(1)))
    }

    fn path(&self, home: &DesktopFiles<'_>, input: String) -> Result<String> {
        let rest = input
            .strip_prefix("C:")
            .or_else(|| input.strip_prefix("c:"))
            .unwrap_or(&input);
        let separator = ['/', '\\'];
        let rooted = rest.starts_with(separator);
        if rest.is_empty()
            || rooted && rest[1..].starts_with(separator)
            || rest.contains([':', '"', '<', '>', '|', '?', '*'])
            || (rest.len() != input.len() && !rooted)
        {
            return Err(123);
        }
        let base = if rooted { ROOT } else { self.cwd.as_deref().ok_or(DENIED)? };
        let mut path = String::new();
        path.try_reserve_exact(base.len() + 1 + rest.len()).map_err(|_| 8u32)?;
        path.push_str(base);
        for part in rest.split(separator) {
            match part {
                "" => {}
                "." | ".." => {
                    if !home
                        .lookup(&path, AccessRequest::EXECUTE)
                        .map_err(winerror)?
                        .is_directory()
                    {
                        return Err(3);
                    }
                    if part == ".." {
                        if path == ROOT {
                            return Err(DENIED);
                        }
                        path.truncate(path.rfind('/').ok_or(DENIED)?);
                    }
                }
                _ => {
                    if part.ends_with(['.', ' ']) || part.chars().any(char::is_control) {
                        return Err(123);
                    }
                    path.push('/');
                    path.push_str(part);
                }
            }
        }
        Ok(path)
    }

    fn limit_reached(&self) -> bool {
        self.open.len() + self.searches.len() >= 256 || self.next > LAST
    }

    fn create(
        &mut self,
        home: &mut DesktopFiles<'_>,
        mem: &Memory,
        path: String,
        [_, desired, sharing, security]: [u64; 4],
        sp: u64,
    ) -> Result<(u64, u32)> {
        let desired = desired as u32;
        let sharing = sharing as u32;
        let disposition = parameter(mem, sp, 4)? as u32;
        let flags = parameter(mem, sp, 5)? as u32;
        if desired & !0xc000_0187 != 0
            || sharing & !7 != 0
            || security != 0
            || !(1..=5).contains(&disposition)
            || flags & !0x1a00_0080 != 0
            || flags & 0x1800_0000 == 0x1800_0000
            || parameter(mem, sp, 6)? != 0
        {
            return Err(INVALID);
        }
        let data = AccessRequest {
            read: desired & 0x8000_0001 != 0,
            write: desired & 0x4000_0006 != 0,
            execute: false,
        };
        // An attribute grant must pass the live ACL checks, but never
        // grants data I/O, truncation or a sharing veto on the contents.
        let read_attributes = desired & 0x8000_0080 != 0;
        let write_attributes = desired & 0x4000_0100 != 0;
        if desired != 0 && !data.read && !data.write && disposition != 3 {
            return Err(DENIED);
        }
        let access = AccessRequest {
            read: data.read || read_attributes,
            write: data.write || write_attributes,
            execute: false,
        };
        let append = desired & 4 != 0 && desired & 0x4000_0002 == 0;
        let truncate = matches!(disposition, 2 | 5);
        if truncate && (!data.write || append) {
            return Err(DENIED);
        }
        if self.limit_reached() {
            return Err(4);
        }
        let rights = u32::from(data.read) | (u32::from(data.write) << 1);
        // OPEN_EXISTING cannot create or truncate. With no sharing
        // constraints we can check the object type on the authorized
        // handle and avoid walking the path twice for the first Open.
        let first_existing = disposition == 3 && self.open.is_empty();
        let allow_directory = flags & 0x0200_0000 != 0;
        let existing = if first_existing {
            None
        } else {
            match home.lookup(&path, AccessRequest::NONE) {
                Ok(meta) => Some(meta),
                Err(FsError::NotFound) => None,
                Err(e) => return Err(winerror(e)),
            }
        };
        // Resolve all possible conflicts before any creation or truncation.
        if let Some(meta) = existing {
            if disposition == 1 {
                return Err(80);
            }
            if meta.is_directory() && !allow_directory {
                return Err(DENIED);
            }
            for file in &self.open {
                // Compatible grants cannot conflict even on the same
                // inode. Resolve identity only when rights can collide.
                if (file.rights & !sharing != 0 || rights & !file.sharing != 0)
                    && file.description.stat(home).is_ok_and(|m| m.inode == meta.inode)
                {
                    return Err(32);
                }
            }
        }
        let create = matches!(disposition, 1 | 2 | 4).then_some(0o644);
        self.open.try_reserve(1).map_err(|_| 8u32)?;
        let description = home
            .open_description(&path, access, create, disposition == 1, truncate, false)
            .map_err(winerror)?;
        if first_existing && !allow_directory && description.handle().is_directory() {
            return Err(DENIED);
        }
        // The independent process that renames this file may borrow
        // the same volume much later, without our local handle table.
        let description = if sharing & 4 == 0 {
            description.deny_delete()
        } else {
            description
        };
        let token = self.next;
        self.next += 1;
        self.open.push(File {
            token,
            description,
            path,
            position: 0,
            rights,
            read_attributes,
            write_attributes,
            sharing,
            append,
        });
        Ok((
            token,
            if existing.is_some() && matches!(disposition, 2 | 4) {
                183
            } else {
                0
            },
        ))
    }

    fn perform(
        &mut self,
        mem: &mut Memory,
        home: &mut DesktopFiles<'_>,
        api: Api,
        args: [u64; 4],
        sp: u64,
        last: &mut u32,
    ) -> Result<u64> {
        let [a, b, c, d] = args;
        match api {
            Api::FindFirstFileA
            | Api::FindFirstFileExA
            | Api::FindFirstFileW
            | Api::FindFirstFileExW => {
                return self.find_first(mem, home, api, args, sp);
            }
            Api::FindNextFileA | Api::FindNextFileW => {
                let search = self
                    .searches
                    .iter_mut()
                    .find(|s| s.token == a)
                    .ok_or(BAD_HANDLE)?;
                return search
                    .next(mem, home, b, api == Api::FindNextFileW)
                    .map(|()| 1);
            }
            Api::DirectoryA | Api::DirectoryW => {
                let cwd = self.cwd.as_deref().ok_or(DENIED)?;
                return display(mem, b, a, cwd, api == Api::DirectoryW, false);
            }
            Api::Process(call @ (ProcessCall::SetCurrent | ProcessCall::SetCurrentA)) => {
                let path = self.path(home, text(mem, a, call == ProcessCall::SetCurrent)?)?;
                if !home
                    .lookup(&path, AccessRequest::EXECUTE)
                    .map_err(winerror)?
                    .is_directory()
                {
                    return Err(3);
                }
                self.cwd = Some(path);
                return Ok(1);
            }
            Api::Process(call @ (ProcessCall::FullPath | ProcessCall::FullPathA)) => {
                let wide = call == ProcessCall::FullPath;
                let raw = text(mem, a, wide)?;
                let trailing = raw.ends_with(['/', '\\']);
                let mut path = self.path(home, raw)?;
                if trailing && path != ROOT {
                    path.try_reserve(1).map_err(|_| 8u32)?;
                    path.push('/');
                }
                let length = display(mem, c, b, &path, wide, false)?;
                if d != 0 && length < u64::from(b as u32) {
                    let part = if path == ROOT || trailing {
                        0
                    } else {
                        let name = path.rsplit('/').next().ok_or(INVALID)?;
                        let units = if wide {
                            name.encode_utf16().count()
                        } else {
                            name.len()
                        };
                        let offset = length.checked_sub(units as u64).ok_or(ADDRESS)?;
                        c.checked_add(if wide { 2 * offset } else { offset })
                            .ok_or(ADDRESS)?
                    };
                    store(mem, d, &part.to_le_bytes())?;
                }
                return Ok(length);
            }
            Api::MoveFileA | Api::MoveFileW | Api::MoveFileExA | Api::MoveFileExW => {
                return self.move_file(mem, home, api, args);
            }
            Api::CreateDirectoryA
            | Api::CreateDirectoryW
            | Api::RemoveDirectoryA
            | Api::RemoveDirectoryW
            | Api::DeleteFileA
            | Api::DeleteFileW => {
                return self.change_entry(mem, home, api, a, b);
            }
            Api::CreateFileA | Api::CreateFileW => {
                let name = text(mem, a, api == Api::CreateFileW)?;
                let directory = name.ends_with(['/', '\\']);
                let path = self.path(home, name)?;
                if directory
                    && !home
                        .lookup(&path, AccessRequest::NONE)
                        .map_err(winerror)?
                        .is_directory()
                {
                    return Err(3);
                }
                let (token, code) = self.create(home, mem, path, args, sp)?;
                *last = code;
                return Ok(token);
            }
            Api::GetFileAttributesA
            | Api::GetFileAttributesW
            | Api::GetFileAttributesExA
            | Api::GetFileAttributesExW => {
                let wide = matches!(api, Api::GetFileAttributesW | Api::GetFileAttributesExW);
                let path = self.path(home, text(mem, a, wide)?)?;
                let meta = home.lookup(&path, AccessRequest::NONE).map_err(winerror)?;
                if matches!(api, Api::GetFileAttributesA | Api::GetFileAttributesW) {
                    return Ok(u64::from(attributes(&meta)));
                }
                if b as u32 != 0 {
                    return Err(INVALID);
                }
                return information(mem, c, meta, None);
            }
            _ => {}
        }
        let index = self
            .open
            .iter()
            .position(|h| h.token == a)
            .ok_or(BAD_HANDLE)?;
        let file = &mut self.open[index];
        let handle = &file.description;
        match api {
            Api::GetFileType => {
                handle.stat(home).map_err(winerror)?;
            }
            Api::GetFileSize => {
                let size = handle.stat(home).map_err(winerror)?.size_bytes;
                return file_pointer::split(mem, b, size, last);
            }
            Api::GetFileSizeEx => {
                let size = handle.stat(home).map_err(winerror)?.size_bytes;
                store(mem, b, &size.to_le_bytes())?;
            }
            Api::GetFileTime => file.get_times(mem, home, [b, c, d])?,
            Api::SetFileTime => file.set_times(mem, home, [b, c, d])?,
            Api::GetFileInformationByHandleEx => {
                file.information_ex(mem, home, b as u32, c, d as u32)?;
            }
            Api::GetFileInformationByHandle => {
                let meta = handle.stat(home).map_err(winerror)?;
                return information(mem, b, meta, Some(u32::from(!handle.is_deleted())));
            }
            Api::GetFinalPathNameByHandleA | Api::GetFinalPathNameByHandleW => {
                if d as u32 != 0 {
                    return Err(INVALID);
                }
                let meta = handle.stat(home).map_err(winerror)?;
                if handle.is_deleted()
                    || home
                        .lookup(&file.path, AccessRequest::NONE)
                        .map_err(winerror)?
                        .inode
                        != meta.inode
                {
                    return Err(winerror(FsError::NotFound));
                }
                return display(
                    mem,
                    b,
                    c,
                    &file.path,
                    api == Api::GetFinalPathNameByHandleW,
                    true,
                );
            }
            Api::SetEndOfFile => {
                // Use the open file's current 64-bit position. Seeking
                // past EOF never allocates and resize never changes the cursor.
                if file.rights & 2 == 0 || file.append {
                    return Err(DENIED);
                }
                handle
                    .check_access(home, AccessRequest::WRITE)
                    .map_err(winerror)?;
                handle.resize(home, file.position).map_err(winerror)?;
            }
            Api::SetFilePointer => {
                return file_pointer::seek(mem, args, &mut file.position, last, || {
                    handle
                        .stat(home)
                        .map(|meta| meta.size_bytes)
                        .map_err(winerror)
                });
            }
            Api::SetFilePointerEx => {
                let base = match d as u32 {
                    0 => 0,
                    1 => file.position,
                    2 => handle.stat(home).map_err(winerror)?.size_bytes,
                    _ => return Err(INVALID),
                };
                let next = base
                    .checked_add_signed(b as i64)
                    .filter(|v| *v <= i64::MAX as u64)
                    .ok_or(131u32)?;
                if c != 0 {
                    store(mem, c, &next.to_le_bytes())?;
                }
                file.position = next;
            }
            Api::ReadFile | Api::WriteFile => {
                if parameter(mem, sp, 4)? != 0 || d == 0 {
                    return Err(INVALID);
                }
                // Validate the synchronous byte-count output before publishing a write.
                store(mem, d, &0u32.to_le_bytes())?;
                let count = (c as u32 as usize).min(MAX_IO);
                let (next, n) = if api == Api::WriteFile {
                    if file.rights & 2 == 0 {
                        return Err(DENIED);
                    }
                    let data = if count == 0 {
                        &[]
                    } else {
                        mem.read(b, count).map_err(|_| ADDRESS)?
                    };
                    let next = handle
                        .write(home, (!file.append).then_some(file.position), data)
                        .map_err(winerror)?;
                    (next, data.len())
                } else {
                    if file.rights & 1 == 0 {
                        return Err(DENIED);
                    }
                    let data = handle.read(home, file.position, count).map_err(winerror)?;
                    if !data.is_empty() {
                        store(mem, b, data)?;
                    }
                    (file.position + data.len() as u64, data.len())
                };
                store(mem, d, &(n as u32).to_le_bytes())?;
                file.position = next;
            }
            _ => return Err(INVALID),
        }
        Ok(1)
    }

    pub(crate) fn call(
        &mut self,
        console: &mut Console,
        mem: &mut Memory,
        home: &mut DesktopFiles<'_>,
        api: Api,
        args: [u64; 4],
        sp: u64,
    ) -> super::Result<Reply> {
        match self.perform(mem, home, api, args, sp, &mut console.last_error) {
            Ok(value) => Ok(Reply::Value(value)),
            Err(code) => {
                console.last_error = code;
                Ok(Reply::Value(match api {
                    Api::CreateFileA
                    | Api::CreateFileW
                    | Api::FindFirstFileA
                    | Api::FindFirstFileExA
                    | Api::FindFirstFileW
                    | Api::FindFirstFileExW => u64::MAX,
                    Api::GetFileAttributesA
                    | Api::GetFileAttributesW
                    | Api::GetFileSize
                    | Api::SetFilePointer => u64::from(u32::MAX),
                    _ => 0,
                }))
            }
        }
    }
}
