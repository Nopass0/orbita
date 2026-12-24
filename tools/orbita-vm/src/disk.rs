//! Fixed-capacity guest block images backed by a newly created host file.
//!
//! Creation always requires a new file. Only the direct machine can reopen
//! an existing regular file, with an exclusive lock and verified geometry.

use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
};

/// Guest sector size in bytes.
pub const SECTOR_BYTES: u64 = 512;
/// Minimum guest disk capacity, in bytes (1 MiB).
pub const MIN_DISK_BYTES: u64 = 1024 * 1024;
/// Maximum guest disk capacity, in bytes (64 GiB).
pub const MAX_DISK_BYTES: u64 = 64 * 1024 * 1024 * 1024;

/// Validates the byte capacity of a fixed-size guest volume.
///
/// `capacity: u64` is the logical image length, not host free space.
/// Returns `Ok(())` when the size is in bounds and a whole number of sectors.
///
/// # Errors
///
/// Returns [`io::ErrorKind::InvalidInput`] for an unaligned or unsupported size.
///
/// # Example
///
/// `validate_capacity(MIN_DISK_BYTES)` succeeds; adding a single byte fails.
pub fn validate_capacity(capacity: u64) -> io::Result<()> {
    if !(MIN_DISK_BYTES..=MAX_DISK_BYTES).contains(&capacity)
        || !capacity.is_multiple_of(SECTOR_BYTES)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "disk capacity must be sector-aligned and between 1 MiB and 64 GiB",
        ));
    }
    Ok(())
}

/// An exclusively created, logically fixed-capacity guest disk file.
#[derive(Debug)]
pub struct DiskImage {
    file: File,
    capacity: u64,
}

impl DiskImage {
    /// Creates a zero-filled disk image without eagerly writing the entire file.
    ///
    /// `path: impl AsRef<Path>` is a fresh image path in an existing directory.
    /// `capacity: u64` is its aligned logical length in bytes. Returns the open
    /// `DiskImage`; sparse allocation depends on the host filesystem.
    ///
    /// # Errors
    ///
    /// Rejects invalid sizes before opening a file. An existing file, device,
    /// or final-component symlink is never opened or overwritten. Host I/O
    /// errors are propagated; a failed resize can leave the newly created file.
    ///
    /// # Example
    ///
    /// `DiskImage::create_new("guest.img", MIN_DISK_BYTES)` creates a fresh 1 MiB image.
    pub fn create_new(path: impl AsRef<Path>, capacity: u64) -> io::Result<Self> {
        validate_capacity(capacity)?;
        let file = OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .open(path)?;
        file.set_len(capacity)?;
        Ok(Self { file, capacity })
    }

    /// Exclusively creates a new OrbitaFS data volume. No existing file or
    /// device can be passed to the formatter. The returned image is mounted
    /// once for validation and flushed before the caller can start a VM.
    ///
    /// Returns an I/O error if creation, format, validation or sync fails.
    /// The original zero-filled constructor remains available as [Self::create_new].
    pub fn create_orbitafs(path: impl AsRef<Path>, capacity: u64) -> io::Result<Self> {
        use orbita_fs::diskfs::OrbitaDiskFs;
        let mut image = Self::create_new(path, capacity)?;
        let sectors = capacity / SECTOR_BYTES;
        OrbitaDiskFs::format(&mut image, sectors as u32)
            .and_then(|()| OrbitaDiskFs::mount_for_device(&mut image, sectors))
            .map_err(|error| io::Error::other(format!("creating OrbitaFS: {error:?}")))?;
        image.sync_all()?;
        Ok(image)
    }

    /// Open one persistent virtual disk for the lifetime of a direct boot.
    /// A pre-existing volume is never formatted, resized or repaired here.
    /// Only a file we have just created may be initialized.
    #[cfg(feature = "machine")]
    pub fn open_volume(path: &Path, capacity: u64) -> io::Result<Self> {
        use orbita_fs::diskfs::OrbitaDiskFs;
        validate_capacity(capacity)?;
        let mut options = OpenOptions::new();
        options.read(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // Open the final reparse point itself, not the target.
            options.custom_flags(0x0020_0000).share_mode(0);
        }
        let (file, fresh) = match options.create_new(true).open(path) {
            Ok(file) => (file, true),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                let meta = std::fs::symlink_metadata(path)?;
                if !meta.is_file() || meta.len() != capacity {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "expected a regular OrbitaFS image of the selected size",
                    ));
                }
                (options.create_new(false).open(path)?, false)
            }
            Err(error) => return Err(error),
        };
        let meta = file.metadata()?;
        if !meta.is_file() {
            return Err(io::Error::other("virtual disk must be a regular file"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.nlink() != 1 {
                return Err(io::Error::other("virtual disk must have one name"));
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Err(io::Error::other("reparse points are not virtual disks"));
            }
        }
        file.try_lock().map_err(|e| {
            io::Error::other(format!("virtual disk is in use or cannot be locked: {e}"))
        })?;
        if fresh {
            file.set_len(capacity)?;
        } else if file.metadata()?.len() != capacity {
            return Err(io::Error::other("virtual disk size changed"));
        }
        let mut image = Self { file, capacity };
        let sectors = capacity / SECTOR_BYTES;
        if fresh {
            OrbitaDiskFs::format(&mut image, sectors as u32)
                .map_err(|e| io::Error::other(format!("initializing new disk: {e:?}")))?;
            image.sync_all()?;
        }
        OrbitaDiskFs::mount_for_device(&mut image, sectors).map_err(|e| {
            io::Error::other(format!(
                "invalid OrbitaFS image ({e:?}), disk left unchanged"
            ))
        })?;
        Ok(image)
    }

    /// Returns the immutable logical capacity in bytes.
    ///
    /// `&self` is the image handle. Returns `u64`, irrespective of how much
    /// host storage is currently allocated.
    ///
    /// # Example
    ///
    /// After creating a 1 MiB image, `image.capacity() == MIN_DISK_BYTES`.
    pub fn capacity(&self) -> u64 {
        self.capacity
    }

    /// Reads complete sectors at the given byte address.
    ///
    /// `&mut self` owns the cursor, `offset: u64` is the guest byte address,
    /// and `buf: &mut [u8]` is filled on success. Both offset and length must
    /// be sector-aligned. Returns `Ok(())` on a complete read.
    ///
    /// # Errors
    ///
    /// Returns `InvalidInput` for an invalid range before touching the buffer.
    /// A subsequent I/O error may leave the buffer partly modified.
    ///
    /// # Example
    ///
    /// `image.read_at(0, &mut [0u8; 512])` reads the first sector.
    pub fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        self.validate_range(offset, buf.len())?;
        self.file.seek(SeekFrom::Start(offset))?;
        self.file.read_exact(buf)
    }

    /// Writes complete sectors at the given byte address without extending the disk.
    ///
    /// `&mut self` owns the cursor, `offset: u64` is the guest byte address,
    /// and `buf: &[u8]` supplies complete sectors. Returns `Ok(())` on a
    /// complete write; this alone does not guarantee durability.
    ///
    /// # Errors
    ///
    /// Rejects unaligned, overflowing, and out-of-bounds requests before writing
    /// anything. A host I/O failure after validation may leave a partial write.
    ///
    /// # Example
    ///
    /// `image.write_at(512, &[0x2a; 512])` writes the second sector.
    pub fn write_at(&mut self, offset: u64, buf: &[u8]) -> io::Result<()> {
        self.validate_range(offset, buf.len())?;
        self.file.seek(SeekFrom::Start(offset))?;
        self.file.write_all(buf)
    }

    /// Requests persistence of image contents and metadata through the host.
    ///
    /// `&self` is the open image handle. Returns `Ok(())` on success and
    /// propagates host I/O failures.
    ///
    /// # Example
    ///
    /// Call `image.sync_all()?` after writing when the caller requires a flush.
    pub fn sync_all(&self) -> io::Result<()> {
        self.file.sync_all()
    }

    /// Checks a guest byte address and buffer size without altering the image.
    ///
    /// `&self` provides the capacity; `offset: u64` and `len: usize` specify
    /// a byte range. Returns `Ok(())` for an aligned range wholly in bounds;
    /// otherwise returns `InvalidInput`. An empty range at capacity is valid.
    ///
    /// # Example
    ///
    /// `image.validate_range(image.capacity(), 512)` fails.
    fn validate_range(&self, offset: u64, len: usize) -> io::Result<()> {
        let length = u64::try_from(len)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid disk I/O length"))?;
        if !offset.is_multiple_of(SECTOR_BYTES)
            || length % SECTOR_BYTES != 0
            || offset
                .checked_add(length)
                .is_none_or(|end| end > self.capacity)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "disk I/O must be sector aligned and within capacity",
            ));
        }
        Ok(())
    }
}

impl orbita_fs::diskfs::SectorDevice for DiskImage {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; 512]) -> bool {
        self.read_at(u64::from(lba) * SECTOR_BYTES, out).is_ok()
    }
    fn write_sector(&mut self, lba: u32, data: &[u8; 512]) -> bool {
        self.write_at(u64::from(lba) * SECTOR_BYTES, data).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    struct TempDir(PathBuf);

    #[cfg(feature = "machine")]
    #[test]
    fn a_machine_disk_survives_reopen_and_refuses_parallel_use_or_reformat() {
        let dir = TempDir::new();
        let path = dir.0.join("persist.img");
        let cap = MIN_DISK_BYTES * 4;
        let mut disk = DiskImage::open_volume(&path, cap).unwrap();
        disk.write_at(cap - 512, &[0x5a; 512]).unwrap();
        disk.sync_all().unwrap();
        assert!(DiskImage::open_volume(&path, cap).is_err());
        drop(disk);
        let mut reopened = DiskImage::open_volume(&path, cap).unwrap();
        let mut block = [0; 512];
        reopened.read_at(cap - 512, &mut block).unwrap();
        assert_eq!(block, [0x5a; 512]);
        drop(reopened);
        let bytes = std::fs::read(&path).unwrap();
        assert!(DiskImage::open_volume(&path, cap * 2).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        #[cfg(unix)]
        {
            let link = dir.0.join("linked.img");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            assert!(DiskImage::open_volume(&link, cap).is_err());
        }
        let damaged = vec![0x55; cap as usize];
        std::fs::write(&path, &damaged).unwrap();
        assert!(DiskImage::open_volume(&path, cap).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), damaged);
    }

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "orbita-vm-test-{}-{stamp}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn provisions_only_a_new_file_and_preserves_existing_contents() {
        use orbita_fs::diskfs::OrbitaDiskFs;
        let tmp = TempDir::new();
        let path = tmp.0.join("persist.img");
        let mut disk = DiskImage::create_orbitafs(&path, 2 * MIN_DISK_BYTES).unwrap();
        let mut fs = OrbitaDiskFs::mount(&mut disk).unwrap();
        assert!(fs.write_file(&mut disk, "/home/note", b"keep me"));
        disk.sync_all().unwrap();
        assert_eq!(
            DiskImage::create_orbitafs(&path, MIN_DISK_BYTES)
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        let fs = OrbitaDiskFs::mount(&mut disk).unwrap();
        assert_eq!(
            fs.read_file(&mut disk, "/home/note").as_deref(),
            Some(&b"keep me"[..])
        );
    }

    #[test]
    fn zero_reads_and_round_trips_without_extension() {
        let tmp = TempDir::new();
        let path = tmp.0.join("guest.img");
        let mut disk = DiskImage::create_new(&path, MIN_DISK_BYTES).unwrap();
        assert_eq!(disk.capacity(), MIN_DISK_BYTES);
        let mut block = [0xff; 512];
        disk.read_at(0, &mut block).unwrap();
        assert_eq!(block, [0; 512]);
        disk.write_at(MIN_DISK_BYTES - SECTOR_BYTES, &[0x42; 512])
            .unwrap();
        disk.sync_all().unwrap();
        disk.read_at(MIN_DISK_BYTES - SECTOR_BYTES, &mut block)
            .unwrap();
        assert_eq!(block, [0x42; 512]);
        assert_eq!(std::fs::metadata(path).unwrap().len(), MIN_DISK_BYTES);
    }

    #[test]
    fn invalid_requests_never_alter_or_extend_data() {
        let tmp = TempDir::new();
        let path = tmp.0.join("guest.img");
        let mut disk = DiskImage::create_new(&path, MIN_DISK_BYTES).unwrap();
        for (offset, len) in [
            (1, 512),
            (0, 511),
            (MIN_DISK_BYTES, 512),
            (MIN_DISK_BYTES - SECTOR_BYTES, 1024),
            (u64::MAX - (SECTOR_BYTES - 1), 512),
        ] {
            assert_eq!(
                disk.write_at(offset, &[0x42; 1024][..len])
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::InvalidInput
            );
            let mut buf = [0xff; 1024];
            assert_eq!(
                disk.read_at(offset, &mut buf[..len]).unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
            assert_eq!(buf, [0xff; 1024]);
        }
        disk.write_at(MIN_DISK_BYTES, &[]).unwrap();
        let mut last = [1; 512];
        disk.read_at(MIN_DISK_BYTES - SECTOR_BYTES, &mut last)
            .unwrap();
        assert_eq!(last, [0; 512]);
        assert_eq!(std::fs::metadata(path).unwrap().len(), MIN_DISK_BYTES);
    }

    #[test]
    fn existing_files_are_not_overwritten() {
        let tmp = TempDir::new();
        let path = tmp.0.join("existing.img");
        std::fs::write(&path, b"preserve me").unwrap();
        assert_eq!(
            DiskImage::create_new(&path, MIN_DISK_BYTES)
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(std::fs::read(path).unwrap(), b"preserve me");
    }

    #[cfg(unix)]
    #[test]
    fn symlink_is_not_followed() {
        let tmp = TempDir::new();
        let source = tmp.0.join("source.img");
        let link = tmp.0.join("link.img");
        std::fs::write(&source, b"preserve me").unwrap();
        std::os::unix::fs::symlink(&source, &link).unwrap();
        assert_eq!(
            DiskImage::create_new(&link, MIN_DISK_BYTES)
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(std::fs::read(source).unwrap(), b"preserve me");
    }

    #[test]
    fn invalid_caps_do_not_create_files() {
        let tmp = TempDir::new();
        let path = tmp.0.join("guest.img");
        for n in [
            0,
            MIN_DISK_BYTES - SECTOR_BYTES,
            MIN_DISK_BYTES + 1,
            MAX_DISK_BYTES + SECTOR_BYTES,
        ] {
            assert_eq!(
                DiskImage::create_new(&path, n).unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
            assert!(!path.exists());
        }
        validate_capacity(MIN_DISK_BYTES).unwrap();
        validate_capacity(MAX_DISK_BYTES).unwrap();
    }
}
