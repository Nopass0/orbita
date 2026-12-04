impl OpenOptions {
    pub fn new() -> OpenOptions {
        Self { read: false, write: false, append: false, truncate: false,
            create: false, create_new: false, nofollow: false }
    }
    pub fn read(&mut self, value: bool) { self.read = value; }
    pub fn write(&mut self, value: bool) { self.write = value; }
    pub fn append(&mut self, value: bool) { self.append = value; }
    pub fn truncate(&mut self, value: bool) { self.truncate = value; }
    pub fn create(&mut self, value: bool) { self.create = value; }
    pub fn create_new(&mut self, value: bool) { self.create_new = value; }
    pub fn nofollow(&mut self, value: bool) { self.nofollow = value; }
}

const FD_CAPS: u64 = 15;
const FD_OPEN: u64 = 16;
const FD_READ: u64 = 17;
const FD_CLOSE: u64 = 18;
const FD_V1: u64 = 0x4f52_4246_4400_0001;
const MAX_READ: usize = 64 * 1024;

unsafe extern "C" {
    fn __orbita_request(op: u64, a1: u64, a2: u64, a3: u64) -> u64;
}

fn file_error(raw: u64) -> io::Error {
    match raw as i64 {
        -2 => io::ErrorKind::NotFound,
        -4 => io::ErrorKind::Unsupported,
        -5 => io::ErrorKind::InvalidInput,
        _ => io::ErrorKind::Other,
    }.into()
}

impl File {
    pub fn open(path: &Path, opts: &OpenOptions) -> io::Result<File> {
        if opts.write || opts.append || opts.truncate || opts.create || opts.create_new || opts.nofollow {
            return unsupported();
        }
        if !opts.read {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let path = path.to_str().ok_or(io::ErrorKind::InvalidInput)?;
        if path.is_empty() || path.len() > 4096 || path.as_bytes().contains(&0) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        // SAFETY: the capability query does not access pointers.
        if unsafe { __orbita_request(FD_CAPS, 0, 0, 0) } != FD_V1 {
            return unsupported();
        }
        // SAFETY: the UTF-8 slice remains readable through the synchronous request.
        let raw = unsafe { __orbita_request(FD_OPEN, path.as_ptr() as u64, path.len() as u64, 0) };
        if (raw as i64) > 0 {
            Ok(Self(crate::num::NonZeroU64::new(raw).unwrap()))
        } else {
            Err(file_error(raw))
        }
    }

    pub fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        let bound = buf.len().min(MAX_READ);
        if bound == 0 { return Ok(0); }
        // SAFETY: the exclusive destination is writable for the full bounded range.
        let raw = unsafe {
            __orbita_request(FD_READ, self.0.get(), buf.as_mut_ptr() as u64, bound as u64)
        };
        if (raw as i64) < 0 { return Err(file_error(raw)); }
        let n = usize::try_from(raw).map_err(|_| io::ErrorKind::InvalidData)?;
        if n > bound { return Err(io::ErrorKind::InvalidData.into()); }
        Ok(n)
    }

    pub fn read_vectored(&self, bufs: &mut [IoSliceMut<'_>]) -> io::Result<usize> {
        match bufs.iter_mut().find(|buf| !buf.is_empty()) {
            Some(buf) => self.read(buf),
            None => Ok(0),
        }
    }

    pub fn is_read_vectored(&self) -> bool { false }

    pub fn read_buf(&self, mut cursor: BorrowedCursor<'_, u8>) -> io::Result<()> {
        let read = self.read(cursor.ensure_init())?;
        cursor.advance_checked(read);
        Ok(())
    }

    pub fn file_attr(&self) -> io::Result<FileAttr> { unsupported() }
    pub fn fsync(&self) -> io::Result<()> { unsupported() }
    pub fn datasync(&self) -> io::Result<()> { unsupported() }
    pub fn lock(&self) -> io::Result<()> { unsupported() }
    pub fn lock_shared(&self) -> io::Result<()> { unsupported() }
    pub fn try_lock(&self) -> Result<(), TryLockError> { Err(TryLockError::Error(io::ErrorKind::Unsupported.into())) }
    pub fn try_lock_shared(&self) -> Result<(), TryLockError> { self.try_lock() }
    pub fn unlock(&self) -> io::Result<()> { unsupported() }
    pub fn truncate(&self, _size: u64) -> io::Result<()> { unsupported() }
    pub fn write(&self, _buf: &[u8]) -> io::Result<usize> { unsupported() }
    pub fn write_vectored(&self, _bufs: &[IoSlice<'_>]) -> io::Result<usize> { unsupported() }
    pub fn is_write_vectored(&self) -> bool { false }
    pub fn flush(&self) -> io::Result<()> { unsupported() }
    pub fn seek(&self, _pos: SeekFrom) -> io::Result<u64> { unsupported() }
    pub fn size(&self) -> Option<io::Result<u64>> { None }
    pub fn tell(&self) -> io::Result<u64> { unsupported() }
    pub fn duplicate(&self) -> io::Result<File> { unsupported() }
    pub fn set_permissions(&self, _perm: FilePermissions) -> io::Result<()> { unsupported() }
    pub fn set_times(&self, _times: FileTimes) -> io::Result<()> { unsupported() }
}

impl fmt::Debug for File {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("File").finish_non_exhaustive()
    }
}
