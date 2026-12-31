//! Optional read-only program medium. Mount metadata alone, without opening
//! an executable or a library. Nothing on this medium participates in autorun.
#[cfg(not(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files")))]
use super::{FatDirEntry, FatVolume, FsError, MemoryVolume, Packages};
#[cfg(not(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files", feature = "source-desktop-index")))]
use alloc::format;
#[cfg(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files", not(feature = "source-desktop-index")))]
use orbita_compat::native::image::source::{MAX_DESKTOP_FILE, mounted_program};
#[cfg(not(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files", feature = "source-desktop-index")))]
use orbita_fs::InodePermissions;

#[cfg(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))]
mod usb;
#[cfg(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))]
pub(crate) use usb::{attach, disk_source, report};
#[cfg(feature = "desktop-tcp-pages")]
pub(crate) use usb::page_receipt;
#[cfg(feature = "desktop-tcp-meter")]
pub(crate) use usb::PAGE_METER;
#[cfg(feature = "desktop-tcp-retain")]
pub(crate) use usb::collect_client_pages;
#[cfg(all(feature = "desktop-usb-hold", not(any(feature = "source-desktop-index", feature = "desktop-usb-index"))))]
pub(crate) use usb::collect_archive;
#[cfg(feature = "desktop-usb-resources")]
pub(crate) use usb::program_data;
#[cfg(feature = "desktop-usb-origin")]
pub(crate) use usb::program_origin;
#[cfg(feature = "desktop-usb-tools")]
pub(crate) use usb::{program_tool, tool_network_profile};
#[cfg(feature = "desktop-usb-crashpad")]
pub(crate) use usb::program_crashpad;
#[cfg(feature = "desktop-usb-work")]
pub(crate) use usb::program_counts;

#[cfg(all(feature = "test-source-desktop-disk", not(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))))]
mod disk;
#[cfg(all(feature = "test-source-desktop-disk", not(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))))]
pub(crate) use disk::{DiskCounts, disk_source, report};

#[cfg(any(feature = "source-desktop-index", feature = "desktop-usb-index"))]
mod index;
#[cfg(any(feature = "source-desktop-index", feature = "desktop-usb-index"))]
pub(crate) const INDEX: &str = "/system/desktop.idx";
#[cfg(any(feature = "desktop-usb-index", all(feature = "source-desktop-index", any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))))]
pub(crate) use usb::system_files;
#[cfg(feature = "desktop-usb-extra")]
pub(crate) use usb::supplement_files;
#[cfg(all(feature = "source-desktop-index", not(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))))]
pub(crate) use disk::system_files;

pub(crate) const LIBRARIES: &str = "/system/desktop.tar";

#[cfg(not(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files")))]
impl Packages {
    #[cfg(feature = "source-desktop-index")]
    pub(crate) fn attach_desktop(
        &self, fs: &mut MemoryVolume, fat: &mut FatVolume<'_>,
    ) -> Result<usize, FsError> {
        disk::admit(self, fat)?;
        disk::install_indexed(self, fs, fat)
    }

    #[cfg(not(feature = "source-desktop-index"))]
    pub(crate) fn attach_desktop(
        &self, fs: &mut MemoryVolume, fat: &mut FatVolume<'_>,
    ) -> Result<usize, FsError> {
        #[cfg(any(feature = "test-source-desktop-disk", feature = "desktop-usb-files"))]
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

    #[cfg(not(feature = "source-desktop-index"))]
    fn attach_readonly(
        &self, fs: &mut MemoryVolume, path: &str, entry: &FatDirEntry, mode: u16,
    ) -> Result<(), FsError> {
        // An existing system node or link is never a destination for boot media.
        if !matches!(fs.stat_path_nofollow(path), Err(FsError::NotFound)) {
            return Err(FsError::PermissionDenied);
        }
        #[cfg(any(feature = "test-source-desktop-disk", feature = "desktop-usb-files"))]
        if path == disk::PROGRAM {
            disk::install(self, fs, entry)?;
        } else {
            self.attach(fs, path, entry)?;
        }
        #[cfg(not(any(feature = "test-source-desktop-disk", feature = "desktop-usb-files")))]
        self.attach(fs, path, entry)?;
        fs.set_owner_path(path, 0, 0)?;
        fs.set_permissions_path(path, InodePermissions(mode))
    }
}
