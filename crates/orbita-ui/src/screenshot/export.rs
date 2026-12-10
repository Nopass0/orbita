//! Bounded PNG export to a dedicated directory in the desktop RAM volume.

use orbita_fs::{FsError, MemoryVolume};

use super::{CaptureError, RegionImage};

const DIR: &str = "/home/user/Screenshots";
const MAX_PNG: usize = 1024 * 1024;
const SLOTS: [&str; 8] = [
    "/home/user/Screenshots/screenshot-01.png",
    "/home/user/Screenshots/screenshot-02.png",
    "/home/user/Screenshots/screenshot-03.png",
    "/home/user/Screenshots/screenshot-04.png",
    "/home/user/Screenshots/screenshot-05.png",
    "/home/user/Screenshots/screenshot-06.png",
    "/home/user/Screenshots/screenshot-07.png",
    "/home/user/Screenshots/screenshot-08.png",
];

/// Why an already captured region could not be saved.
#[derive(Debug, Eq, PartialEq)]
pub enum RegionSaveError {
    /// The uncompressed PNG would exceed the 1 MiB pilot limit.
    TooLarge,
    /// All eight reserved names are already in use.
    SlotsFull,
    /// PNG encoding failed without changing the crop.
    Encode(CaptureError),
    /// The RAM volume refused the directory or file operation.
    Volume(FsError),
}

/// Save `image` as RGB8 PNG at the first free fixed name, returning that path.
///
/// The pilot limits each PNG to 1 MiB. Existing files and directories are
/// skipped, never replaced. A single exclusive volume borrow covers lookup
/// and write. Success describes the RAM volume only, not disk sync. This
/// function does not touch the clipboard or publish a notification.
///
/// # Example
/// ```
/// use orbita_fs::{BlockSize, FsCapabilities, MemoryVolume, VolumeId};
/// use orbita_ui::screenshot::{export::save_region, SoftwareFrame};
/// let rgb = SoftwareFrame::new(&[0x00123456], 1, 1, 1).unwrap()
///     .capture((0.0, 0.0), (1.0, 1.0), 1.0).unwrap();
/// let mut volume = MemoryVolume::new(VolumeId(1), BlockSize(512), 128, FsCapabilities { block_size: BlockSize(512), features: &[] });
/// let path = save_region(&mut volume, &rgb).unwrap();
/// assert!(volume.read_file_path(path).unwrap().starts_with(b"\x89PNG"));
/// ```
pub fn save_region(
    volume: &mut MemoryVolume,
    image: &RegionImage,
) -> Result<&'static str, RegionSaveError> {
    // Exact length before allocation: PNG signature, chunk envelopes and IHDR;
    // zlib header/trailer, filter byte per scanline and 5 bytes per block.
    let scanline_bytes = image.rgb().len() + image.height();
    let png_bytes = 63 + scanline_bytes + 5 * scanline_bytes.div_ceil(u16::MAX as usize);
    if png_bytes > MAX_PNG {
        return Err(RegionSaveError::TooLarge);
    }
    let path = next_slot(volume)?;
    let png = image.encode_png().map_err(RegionSaveError::Encode)?;
    debug_assert_eq!(png.len(), png_bytes);
    volume.create_dir_all(DIR).map_err(RegionSaveError::Volume)?;
    volume.replace_file_path(path, &png).map_err(RegionSaveError::Volume)?;
    Ok(path)
}

fn next_slot(volume: &MemoryVolume) -> Result<&'static str, RegionSaveError> {
    for path in SLOTS {
        if !volume.try_exists(path).map_err(RegionSaveError::Volume)? {
            return Ok(path);
        }
    }
    Err(RegionSaveError::SlotsFull)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screenshot::SoftwareFrame;
    use alloc::vec;
    use orbita_fs::{BlockSize, FsCapabilities, VolumeId};

    fn volume(blocks: u64) -> MemoryVolume {
        MemoryVolume::new(VolumeId(1), BlockSize(512), blocks, FsCapabilities { block_size: BlockSize(512), features: &[] })
    }

    #[test]
    fn keeps_existing_files_and_directories_and_writes_exact_rgb() {
        let mut v = volume(128);
        v.create_dir_all(DIR).unwrap();
        v.replace_file_path(SLOTS[0], b"keep").unwrap();
        v.create_dir_all(SLOTS[1]).unwrap();
        let pixels = [0xff010203, 0x8010abef];
        let image = SoftwareFrame::new(&pixels, 2, 1, 2).unwrap()
            .capture((0.0, 0.0), (2.0, 1.0), 1.0).unwrap();
        let path = save_region(&mut v, &image).unwrap();
        assert_eq!(path, SLOTS[2]);
        assert_eq!(v.read_file_path(SLOTS[0]).unwrap(), b"keep");
        assert!(v.list_path(SLOTS[1]).is_ok());
        let bytes = v.read_file_path(path).unwrap();
        let mut reader = png::Decoder::new(bytes.as_slice()).read_info().unwrap();
        let mut rgb = [0u8; 6];
        let frame = reader.next_frame(&mut rgb).unwrap();
        assert_eq!((frame.width, frame.height), (2, 1));
        assert_eq!(rgb, [1, 2, 3, 16, 171, 239]);
        for path in &SLOTS[3..] { v.replace_file_path(path, b"keep").unwrap(); }
        assert_eq!(save_region(&mut v, &image), Err(RegionSaveError::SlotsFull));
    }

    #[test]
    fn oversize_and_full_volume_do_not_publish_a_partial_file() {
        let mut v = volume(32);
        let pixels = vec![0u32; 1024*1024];
        let frame = SoftwareFrame::new(&pixels, 1024, 1024, 1024).unwrap();
        let large = frame.capture((0.0, 0.0), (1024.0, 1024.0), 1.0).unwrap();
        assert_eq!(save_region(&mut v, &large), Err(RegionSaveError::TooLarge));
        assert!(!v.try_exists(DIR).unwrap());
        let smaller = frame.capture((0.0, 0.0), (160.0, 160.0), 1.0).unwrap();
        assert_eq!(save_region(&mut v, &smaller), Err(RegionSaveError::Volume(FsError::NoSpace)));
        for path in SLOTS { assert!(!v.try_exists(path).unwrap()); }
    }
}
