//! Opt-in read-only check of a complete layout snapshot on the mounted volume.

use orbita_abi::keyboard_layout::installed::{InstalledIndex, INSTALLED_INDEX_PATH};
use orbita_fs::diskfs::{OrbitaDiskFs, ReadFileError, SectorDevice};
use orbita_ui::input::session_layouts::{RestoreLayoutsError, SessionLayouts};

/// Validate and construct a complete session snapshot without enabling it.
///
/// Returns the fully verified snapshot on success, with its requested
/// position for diagnostics. The caller must explicitly decide how to
/// present it; this function writes nothing and never changes input.
pub(crate) fn probe<D: SectorDevice>(fs: &OrbitaDiskFs, disk: &mut D) -> Option<SessionLayouts> {
    let bytes = match fs.read_file_checked(disk, INSTALLED_INDEX_PATH, InstalledIndex::MAX_BYTES) {
        Ok(bytes) => bytes,
        Err(ReadFileError::NotFound) => {
            orbita_platform::log_line("Orbita OS: installed layouts absent (not applied)");
            return None;
        }
        Err(error) => {
            orbita_platform::log_line_fmt(format_args!("Orbita OS: installed index rejected: {error:?}"));
            return None;
        }
    };
    let mut session = SessionLayouts::default();
    let result = session.restore(&bytes, |path, maximum| {
        fs.read_file_checked(disk, path, maximum)
    });
    match result {
        Ok(()) => {
            orbita_platform::log_line_fmt(format_args!(
                "Orbita OS: installed layouts verified count={} requested={} (not applied)",
                session.entries().len(),
                session.active().map_or("builtin", |pack| pack.id()),
            ));
            return Some(session);
        }
        Err(RestoreLayoutsError::Index(error)) => orbita_platform::log_line_fmt(format_args!(
            "Orbita OS: installed index rejected: {error:?}",
        )),
        Err(RestoreLayoutsError::Identity(position)) => orbita_platform::log_line_fmt(format_args!(
            "Orbita OS: installed pack {position} rejected: ID mismatch",
        )),
        Err(RestoreLayoutsError::Read(position, error)) => orbita_platform::log_line_fmt(format_args!(
            "Orbita OS: installed pack {position} rejected: {error:?}",
        )),
        Err(RestoreLayoutsError::Format(position, error)) => orbita_platform::log_line_fmt(format_args!(
            "Orbita OS: installed pack {position} rejected: {error:?}",
        )),
        Err(RestoreLayoutsError::State(error)) => orbita_platform::log_line_fmt(format_args!(
            "Orbita OS: installed snapshot rejected: {error:?}",
        )),
    }
    None
}

/// Apply only an explicitly saved stable ID that is still installed.
#[cfg(feature = "keyboard-installed-persist")]
pub(crate) fn restore_choice<D: SectorDevice>(
    fs: &OrbitaDiskFs, disk: &mut D, session: &mut SessionLayouts,
) {
    use orbita_abi::keyboard_layout::preference::InstalledPreference;
    let Ok(bytes) = fs.read_file_checked(disk, InstalledPreference::PATH, InstalledPreference::SIZE) else {
        return;
    };
    let Some(choice) = InstalledPreference::decode(&bytes) else {
        orbita_platform::log_line("Orbita OS: saved keyboard choice ignored: format");
        return;
    };
    if session.select(choice.custom_id()).is_err() {
        orbita_platform::log_line("Orbita OS: saved keyboard choice ignored: not installed");
    } else {
        orbita_platform::log_line_fmt(format_args!(
            "Orbita OS: saved keyboard choice restored={}", choice.custom_id().unwrap_or("built-in"),
        ));
    }
}
