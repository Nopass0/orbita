//! Bounded PNG export to a dedicated directory in the desktop RAM volume.

use orbita_fs::{FsError, MemoryVolume};

use super::{CaptureError, RegionImage};
use crate::clipboard::MAX_PNG_BYTES;
use crate::shell::Desktop;

const DIR: &str = "/home/user/Screenshots";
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
    /// The encoded PNG would exceed [MAX_PNG_BYTES].
    TooLarge,
    /// All eight reserved names are already in use.
    SlotsFull,
    /// PNG encoding failed without changing the crop.
    Encode(CaptureError),
    /// The RAM volume refused the directory or file operation.
    Volume(FsError),
}

/// Why an explicitly selected screenshot notice could not be exported.
#[derive(Debug, Eq, PartialEq)]
pub enum NoticeSaveError {
    /// The supervising desktop did not provide a save-capable volume.
    SaveDisabled,
    /// The notification or its exact clipboard capture no longer exists.
    MissingCapture,
    /// The trusted image could not be published.
    Save(RegionSaveError),
}

/// Save `image` as RGB8 PNG at the first free fixed name, returning that path.
///
/// Each PNG is limited to [MAX_PNG_BYTES]. Existing files and directories are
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
    let path = next_slot(volume)?;
    let png = image.encode_bounded_png(MAX_PNG_BYTES).map_err(|error| match error {
        CaptureError::TooLarge => RegionSaveError::TooLarge,
        error => RegionSaveError::Encode(error),
    })?;
    write_png(volume, path, &png)
}

/// Save the screenshot belonging to `notice_id` after an explicit desktop action.
///
/// The supervising shell supplies the live volume only when saving is allowed.
/// With `None` (including read-only Live sessions), a missing notice, an expired
/// capture, or a disabled action, no file or folder is created. A valid action
/// writes the existing bounded clipboard PNG byte-for-byte; no decoding, second
/// encoding, clipboard mutation or notification is performed. It does not
/// guarantee a durable disk sync and is not an app-facing file or clipboard ABI.
pub fn save_notice(
    desktop: &Desktop,
    notice_id: u64,
    volume: Option<&mut MemoryVolume>,
) -> Result<&'static str, NoticeSaveError> {
    let volume = volume.ok_or(NoticeSaveError::SaveDisabled)?;
    let png = desktop.screenshot_png_for_notice(notice_id)
        .ok_or(NoticeSaveError::MissingCapture)?;
    if png.len() > MAX_PNG_BYTES {
        return Err(NoticeSaveError::Save(RegionSaveError::TooLarge));
    }
    let path = next_slot(volume).map_err(NoticeSaveError::Save)?;
    write_png(volume, path, png).map_err(NoticeSaveError::Save)
}

fn write_png(
    volume: &mut MemoryVolume,
    path: &'static str,
    png: &[u8],
) -> Result<&'static str, RegionSaveError> {
    volume.create_dir_all(DIR).map_err(RegionSaveError::Volume)?;
    volume.replace_file_path(path, png).map_err(RegionSaveError::Volume)?;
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
    fn large_flat_selection_fits_small_volume_without_losing_pixels() {
        let mut v = volume(256);
        let pixels = vec![0xaabbcc; 861 * 660];
        let image = SoftwareFrame::new(&pixels, 861, 660, 861).unwrap()
            .capture((0.0, 0.0), (861.0, 660.0), 1.0).unwrap();
        assert!(image.rgb().len() > 1024 * 1024);
        let path = save_region(&mut v, &image).unwrap();
        let bytes = v.read_file_path(path).unwrap();
        let mut reader = png::Decoder::new(bytes.as_slice()).read_info().unwrap();
        let mut rgb = vec![0; reader.output_buffer_size()];
        reader.next_frame(&mut rgb).unwrap();
        assert_eq!(rgb.as_slice(), image.rgb());
    }

    #[test]
    fn oversize_and_full_volume_do_not_publish_a_partial_file() {
        let mut v = volume(32);
        let large = crate::screenshot::tests::noisy_crop();
        assert_eq!(save_region(&mut v, &large), Err(RegionSaveError::TooLarge));
        assert!(!v.try_exists(DIR).unwrap());
        let pixels = vec![0u32; 160 * 160];
        let frame = SoftwareFrame::new(&pixels, 160, 160, 160).unwrap();
        let smaller = frame.capture((0.0, 0.0), (160.0, 160.0), 1.0).unwrap();
        assert_eq!(save_region(&mut v, &smaller), Err(RegionSaveError::Volume(FsError::NoSpace)));
        for path in SLOTS { assert!(!v.try_exists(path).unwrap()); }
    }

    #[test]
    fn notice_save_requires_authority_and_the_exact_current_capture() {
        use crate::shell::{Notice, Status};

        let mut v = volume(128);
        let mut desktop = Desktop::new(crate::system::DemoSystem::boxed());
        desktop.settings.dnd = true;
        desktop.ui.clipboard.set_text("unchanged").unwrap();
        let image = SoftwareFrame::new(&[0x010203], 1, 1, 1).unwrap()
            .capture((0.0, 0.0), (1.0, 1.0), 1.0).unwrap();
        let notice = |desktop: &mut Desktop| {
            desktop.ui.clipboard.set_capture_png(&image).unwrap();
            let key = desktop.ui.clipboard.capture_key().unwrap();
            desktop.notify(Notice::new("Capture", "PNG", Status::Success).with_capture(key));
            desktop.notices[0].id
        };

        let old = notice(&mut desktop);
        let current = notice(&mut desktop);
        assert!(desktop.toasts.is_empty());
        assert!(!v.try_exists(DIR).unwrap());
        assert_eq!(save_notice(&desktop, current, None), Err(NoticeSaveError::SaveDisabled));
        assert_eq!(save_notice(&desktop, old, Some(&mut v)), Err(NoticeSaveError::MissingCapture));
        assert!(!v.try_exists(DIR).unwrap());

        v.create_dir_all(DIR).unwrap();
        v.replace_file_path(SLOTS[0], b"keep").unwrap();
        let exact = desktop.ui.clipboard.png().unwrap();
        assert_eq!(save_notice(&desktop, current, Some(&mut v)), Ok(SLOTS[1]));
        assert_eq!(v.read_file_path(SLOTS[1]).unwrap(), exact);
        assert_eq!(v.read_file_path(SLOTS[0]).unwrap(), b"keep");
        assert_eq!(desktop.ui.clipboard.text(), "unchanged");
        assert_eq!(desktop.notices.len(), 2);
        desktop.ui.clipboard.clear_png();
        assert_eq!(save_notice(&desktop, current, Some(&mut v)), Err(NoticeSaveError::MissingCapture));
        assert!(!v.try_exists(SLOTS[2]).unwrap());
    }

}
