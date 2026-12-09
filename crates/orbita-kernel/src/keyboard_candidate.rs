//! One bounded boot-time validation probe; no runtime layout is installed.

use orbita_abi::keyboard_layout::{Layout, MAX_BYTES};
use orbita_fs::diskfs::{OrbitaDiskFs, SectorDevice};

/// Reserved only in the opt-in diagnostic build. Live USB does not use it.
pub(crate) const PATH: &str = "/etc/orbita-keyboard-candidate.orblayout";

/// Read one descriptor from the mounted persistent volume without passing
/// through application syscalls or the RAM mirror. The shared parser borrows
/// the bounded buffer. Neither settings nor stored files are changed.
pub(crate) fn probe<D: SectorDevice>(fs: &OrbitaDiskFs, disk: &mut D) {
    let Some(bytes) = fs.read_file_limited(disk, PATH, MAX_BYTES) else {
        orbita_platform::log_line("Orbita OS: keyboard candidate: unavailable");
        return;
    };
    match Layout::parse(&bytes) {
        Ok(layout) if !matches!(layout.id(), "en" | "ru") => {
            orbita_platform::log_line_fmt(format_args!(
                "Orbita OS: keyboard candidate: validated {} (not applied)",
                layout.id(),
            ));
        }
        _ => orbita_platform::log_line("Orbita OS: keyboard candidate: rejected"),
    }
}
