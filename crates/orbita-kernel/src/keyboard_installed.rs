//! Opt-in read-only check of a full layout index on the mounted volume.

use orbita_abi::keyboard_layout::{
    Layout, MAX_BYTES,
    installed::{InstalledIndex, InstalledPackPath, INSTALLED_INDEX_PATH},
};
use orbita_fs::diskfs::{OrbitaDiskFs, ReadFileError, SectorDevice};

/// Validate every declared descriptor before reporting a usable index.
/// Does not activate a custom selection or modify the volume.
pub(crate) fn probe<D: SectorDevice>(fs: &OrbitaDiskFs, disk: &mut D) {
    let bytes = match fs.read_file_checked(disk, INSTALLED_INDEX_PATH, InstalledIndex::MAX_BYTES) {
        Ok(bytes) => bytes,
        Err(ReadFileError::NotFound) => {
            orbita_platform::log_line("Orbita OS: installed layouts absent (not applied)");
            return;
        }
        Err(error) => {
            orbita_platform::log_line_fmt(format_args!("Orbita OS: installed index rejected: {error:?}"));
            return;
        }
    };
    let index = match InstalledIndex::decode(&bytes) {
        Ok(index) => index,
        Err(error) => {
            orbita_platform::log_line_fmt(format_args!("Orbita OS: installed index rejected: {error:?}"));
            return;
        }
    };
    for (position, &expected) in index.ids().iter().enumerate() {
        let Some(path) = InstalledPackPath::for_id(expected).ok() else { return; };
        let bytes = match fs.read_file_checked(disk, path.as_str(), MAX_BYTES) {
            Ok(bytes) => bytes,
            Err(error) => {
                orbita_platform::log_line_fmt(format_args!(
                    "Orbita OS: installed pack {position} rejected: {error:?}"
                ));
                return;
            }
        };
        match Layout::parse(&bytes) {
            Ok(pack) if pack.id() == expected => {}
            Ok(_) => {
                orbita_platform::log_line_fmt(format_args!(
                    "Orbita OS: installed pack {position} rejected: ID mismatch"
                ));
                return;
            }
            Err(error) => {
                orbita_platform::log_line_fmt(format_args!(
                    "Orbita OS: installed pack {position} rejected: {error:?}"
                ));
                return;
            }
        }
    }
    orbita_platform::log_line_fmt(format_args!(
        "Orbita OS: installed layouts verified count={} requested={} (not applied)",
        index.ids().len(), index.selected().unwrap_or("builtin"),
    ));
}
