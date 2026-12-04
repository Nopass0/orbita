use super::{SECTOR_BYTES, validate_capacity};
use orbita_fs::diskfs::{SECTOR, SectorDevice, inspect};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

/// Formats recognized by read-only image inspection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskFormat {
    /// A sector-aligned file without ORBFS1 magic.
    Raw,
    /// A native OrbitaFS filesystem with checked metadata.
    OrbitaFs(inspect::Metadata),
}

/// Logical disk capacity and detected filesystem data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskReport {
    /// Image length in bytes.
    pub bytes: u64,
    /// Number of 512-byte sectors in the image file.
    pub sectors: u32,
    /// Detected format and any checked metadata.
    pub format: DiskFormat,
}

/// Inspects an existing regular disk image without modifying its contents.
///
/// Call with the VM stopped for a stable view of the filesystem. Reads are
/// bounded by the image length and the VM disk size policy. Images without
/// native magic receive a raw geometry report.
///
/// # Errors
/// Rejects symlinks at the image path, nonregular files, invalid image sizes,
/// malformed native metadata, detected concurrent modifications and I/O errors.
pub fn inspect_disk(path: impl AsRef<Path>) -> io::Result<DiskReport> {
    inspect_file(open_image(path.as_ref(), false)?)
}

pub(super) fn inspect_file(file: File) -> io::Result<DiskReport> {
    let before = file.metadata()?;
    let bytes = before.len();
    validate_capacity(bytes)?;
    let sectors = (bytes / SECTOR_BYTES) as u32;
    let mut device = ReadOnlyDevice {
        file,
        bytes,
        failure: None,
    };
    let format = match inspect::metadata(&mut device, sectors) {
        Ok(Some(report)) => DiskFormat::OrbitaFs(report),
        Ok(None) => DiskFormat::Raw,
        Err(error) => {
            return Err(device
                .failure
                .unwrap_or_else(|| io::Error::new(io::ErrorKind::InvalidData, error.to_string())));
        }
    };
    let after = device.file.metadata()?;
    if after.len() != bytes || after.modified().ok() != before.modified().ok() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "image changed during inspection",
        ));
    }
    Ok(DiskReport {
        bytes,
        sectors,
        format,
    })
}

fn regular_file(kind: fs::FileType) -> io::Result<()> {
    if kind.is_file() {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a regular disk image file",
        ))
    }
}

#[cfg(target_os = "linux")]
pub(super) fn open_image(path: &Path, writable: bool) -> io::Result<File> {
    use std::os::{fd::AsRawFd, unix::fs::OpenOptionsExt};

    // Pin the directory entry without activating devices or blocking on FIFOs.
    // Reopen that exact inode for reading after its type has been checked.
    let handle = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
        .open(path)?;
    regular_file(handle.metadata()?.file_type())?;
    OpenOptions::new().read(true).write(writable).open(format!("/proc/self/fd/{}", handle.as_raw_fd()))
}

#[cfg(not(target_os = "linux"))]
pub(super) fn open_image(path: &Path, writable: bool) -> io::Result<File> {
    regular_file(fs::symlink_metadata(path)?.file_type())?;
    let mut options = OpenOptions::new();
    options.read(true).write(writable);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path)?;
    regular_file(file.metadata()?.file_type())?;
    Ok(file)
}

struct ReadOnlyDevice {
    file: File,
    bytes: u64,
    failure: Option<io::Error>,
}

impl SectorDevice for ReadOnlyDevice {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
        self.read_sectors(lba, out)
    }

    fn read_sectors(&mut self, lba: u32, out: &mut [u8]) -> bool {
        let offset = u64::from(lba) * SECTOR_BYTES;
        if !out.len().is_multiple_of(SECTOR)
            || offset
                .checked_add(out.len() as u64)
                .is_none_or(|end| end > self.bytes)
        {
            return false;
        }
        match self
            .file
            .seek(SeekFrom::Start(offset))
            .and_then(|_| self.file.read_exact(out))
        {
            Ok(()) => true,
            Err(error) => {
                self.failure = Some(error);
                false
            }
        }
    }

    fn write_sector(&mut self, _lba: u32, _data: &[u8; SECTOR]) -> bool {
        false
    }
}
