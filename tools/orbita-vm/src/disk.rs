//! Fixed-capacity guest block images and read-only inspection of image files.

mod inspect;
pub use inspect::{DiskFormat, DiskReport, inspect_disk};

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
    if !(MIN_DISK_BYTES..=MAX_DISK_BYTES).contains(&capacity) || capacity % SECTOR_BYTES != 0 {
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

    /// Open a VM-owned image exclusively or create a sparse disk on first boot.
    /// Reopening requires a valid OrbitaFS spanning the expected capacity.
    pub fn open_volume(path: &Path, capacity: u64) -> io::Result<Self> {
        validate_capacity(capacity)?;
        let (file, fresh) = match OpenOptions::new().create_new(true).write(true).read(true).open(path) {
            Ok(file) => (file, true),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (inspect::open_image(path, true)?, false),
            Err(e) => return Err(e),
        };
        file.try_lock().map_err(io::Error::from)?;
        if fresh {
            file.set_len(capacity)?;
        } else {
            let report = inspect::inspect_file(file.try_clone()?)?;
            if report.bytes != capacity || !matches!(report.format, DiskFormat::OrbitaFs(ref meta) if u64::from(meta.total_sectors) * SECTOR_BYTES == capacity) {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "expected an existing OrbitaFS volume of matching size"));
            }
        }
        Ok(Self { file, capacity })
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
        if offset % SECTOR_BYTES != 0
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

#[cfg(test)]
mod tests {
    use super::*;
    use orbita_fs::diskfs::{OrbitaDiskFs, SECTOR, SectorDevice};
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    struct TempDir(PathBuf);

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

    // Exercise inspection against images written by the guest's formatter.
    struct FormatDevice(DiskImage);

    impl SectorDevice for FormatDevice {
        fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
            self.0.read_at(u64::from(lba) * SECTOR_BYTES, out).is_ok()
        }

        fn write_sector(&mut self, lba: u32, data: &[u8; SECTOR]) -> bool {
            self.0.write_at(u64::from(lba) * SECTOR_BYTES, data).is_ok()
        }
    }

    const FIXTURE_SECTORS: u32 = (MIN_DISK_BYTES / SECTOR_BYTES) as u32;

    fn formatted(path: &Path) -> FormatDevice {
        let mut device = FormatDevice(DiskImage::create_new(path, MIN_DISK_BYTES).unwrap());
        OrbitaDiskFs::format(&mut device, FIXTURE_SECTORS).unwrap();
        device
    }

    #[test]
    fn reports_raw_geometry_and_rejects_unaligned_files() {
        let tmp = TempDir::new();
        let path = tmp.0.join("raw.img");
        let image = DiskImage::create_new(&path, MIN_DISK_BYTES).unwrap();
        assert_eq!(
            inspect_disk(&path).unwrap(),
            DiskReport {
                bytes: MIN_DISK_BYTES,
                sectors: FIXTURE_SECTORS,
                format: DiskFormat::Raw
            }
        );
        image.file.set_len(MIN_DISK_BYTES + 1).unwrap();
        assert_eq!(
            inspect_disk(&path).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }

    #[test]
    fn reports_real_fs_counts_and_leaves_file_unchanged() {
        let tmp = TempDir::new();
        let path = tmp.0.join("native.img");
        let mut device = formatted(&path);
        let mut fs = OrbitaDiskFs::mount(&mut device).unwrap();
        assert!(fs.write_file(&mut device, "/scripts/start.sh", b"echo ready"));
        assert!(fs.write_file(&mut device, "/empty", &[]));
        device.0.sync_all().unwrap();
        let before = std::fs::read(&path).unwrap();
        let DiskFormat::OrbitaFs(report) = inspect_disk(&path).unwrap().format else {
            panic!("expected OrbitaFS");
        };
        assert_eq!(
            (
                report.version,
                report.total_sectors,
                report.free_sectors,
                report.files,
                report.directories
            ),
            (1, FIXTURE_SECTORS, fs.free_blocks_count(), 2, 2)
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn rejects_corrupt_checksum_and_forged_geometry() {
        let tmp = TempDir::new();
        let path = tmp.0.join("corrupt.img");
        let mut device = formatted(&path);
        let mut superblock = [0; SECTOR];
        assert!(device.read_sector(0, &mut superblock));
        superblock[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(device.write_sector(0, &superblock));
        assert!(
            inspect_disk(&path)
                .unwrap_err()
                .to_string()
                .contains("checksum")
        );
        let checksum: u32 = superblock[..32].iter().copied().map(u32::from).sum();
        superblock[32..36].copy_from_slice(&checksum.to_le_bytes());
        assert!(device.write_sector(0, &superblock));
        assert!(
            inspect_disk(&path)
                .unwrap_err()
                .to_string()
                .contains("geometry")
        );
    }

    #[test]
    fn rejects_cyclic_inode_ancestry() {
        let tmp = TempDir::new();
        let path = tmp.0.join("cycle.img");
        let mut device = formatted(&path);
        let mut fs = OrbitaDiskFs::mount(&mut device).unwrap();
        assert!(fs.create_dir(&mut device, "/folder"));
        let mut sector = [0; SECTOR];
        assert!(device.read_sector(0, &mut sector));
        let inode_sector = u32::from_le_bytes(sector[24..28].try_into().unwrap());
        assert!(device.read_sector(inode_sector, &mut sector));
        // Inode 1 is a directory that now points to itself as its parent.
        sector[128 + 72..128 + 76].copy_from_slice(&1u32.to_le_bytes());
        assert!(device.write_sector(inode_sector, &sector));
        assert!(
            inspect_disk(&path)
                .unwrap_err()
                .to_string()
                .contains("inode 1")
        );
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinks_and_nonregular_images() {
        let tmp = TempDir::new();
        let path = tmp.0.join("image");
        DiskImage::create_new(&path, MIN_DISK_BYTES).unwrap();
        let link = tmp.0.join("link");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        for path in [&link, &tmp.0, Path::new("/dev/null")] {
            assert_eq!(
                inspect_disk(path).unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
        }
    }
}
