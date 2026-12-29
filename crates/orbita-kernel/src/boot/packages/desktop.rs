//! Optional read-only program medium. Mount metadata alone, without opening
//! an executable or a library. Nothing on this medium participates in autorun.
#[cfg(not(feature = "test-source-desktop-usb"))]
use super::{FatDirEntry, FatVolume, FsError, MemoryVolume, Packages};
#[cfg(not(feature = "test-source-desktop-usb"))]
use alloc::format;
use orbita_compat::native::image::source::{MAX_DESKTOP_FILE, mounted_program};
#[cfg(not(feature = "test-source-desktop-usb"))]
use orbita_fs::InodePermissions;

#[cfg(feature = "test-source-desktop-usb")]
mod usb;
#[cfg(feature = "test-source-desktop-usb")]
pub(crate) use usb::{attach, disk_source, report};

#[cfg(all(feature = "test-source-desktop-disk", not(feature = "test-source-desktop-usb")))]
mod disk;
#[cfg(all(feature = "test-source-desktop-disk", not(feature = "test-source-desktop-usb")))]
pub(crate) use disk::{DiskCounts, disk_source, report};

pub(crate) const LIBRARIES: &str = "/system/desktop.tar";

#[cfg(not(feature = "test-source-desktop-usb"))]
impl Packages {
    pub(crate) fn attach_desktop(
        &self, fs: &mut MemoryVolume, fat: &mut FatVolume<'_>,
    ) -> Result<usize, FsError> {
        #[cfg(feature = "test-source-desktop-disk")]
        disk::admit(self, fat)?;
        let entries = fat.list_dir("/system").map_err(|_| FsError::NotFound)?;
        let mut systems = entries.iter().filter(|entry| {
            !entry.is_dir && entry.name.eq_ignore_ascii_case("desktop.tar")
        });
        let system = systems.next().ok_or(FsError::NotFound)?;
        if systems.next().is_some() || system.size as usize != orbita_linux_abi::VOLUME_BYTES {
            return Err(FsError::Corrupted);
        }
        fs.create_dir_all("/system")?;
        self.attach_readonly(fs, LIBRARIES, system, 0o444)?;
        let Ok(entries) = fat.list_dir("/programs") else { return Ok(0) };
        fs.create_dir_all("/programs")?;
        let mut count = 0;
        for entry in &entries {
            if entry.is_dir || !(1 << 20..=MAX_DESKTOP_FILE).contains(&(entry.size as usize)) {
                continue;
            }
            let path = format!("/programs/{}", entry.name);
            if !mounted_program(&path) {
                continue;
            }
            self.attach_readonly(fs, &path, entry, 0o555)?;
            count += 1;
        }
        Ok(count)
    }

    fn attach_readonly(
        &self, fs: &mut MemoryVolume, path: &str, entry: &FatDirEntry, mode: u16,
    ) -> Result<(), FsError> {
        // An existing system node or link is never a destination for boot media.
        if !matches!(fs.stat_path_nofollow(path), Err(FsError::NotFound)) {
            return Err(FsError::PermissionDenied);
        }
        #[cfg(feature = "test-source-desktop-disk")]
        if path == disk::PROGRAM {
            disk::install(self, fs, entry)?;
        } else {
            self.attach(fs, path, entry)?;
        }
        #[cfg(not(feature = "test-source-desktop-disk"))]
        self.attach(fs, path, entry)?;
        fs.set_owner_path(path, 0, 0)?;
        fs.set_permissions_path(path, InodePermissions(mode))
    }
}
