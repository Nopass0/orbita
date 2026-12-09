//! One bounded boot-time candidate; it is not installed or activated here.

use orbita_abi::keyboard_layout::{Layout, MAX_BYTES};
use orbita_fs::diskfs::{OrbitaDiskFs, SectorDevice};
use orbita_ui::input::session_layout::SessionLayout;

/// Reserved only in the opt-in diagnostic build. Live USB does not use it.
pub(crate) const PATH: &str = "/etc/orbita-keyboard-candidate.orblayout";

/// Read one descriptor from the mounted persistent volume without passing
/// through application syscalls or the RAM mirror. The shared parser borrows
/// the bounded buffer. Neither settings nor stored files are changed.
pub(crate) fn probe<D: SectorDevice>(fs: &OrbitaDiskFs, disk: &mut D) -> Option<SessionLayout> {
    let Some(bytes) = fs.read_file_limited(disk, PATH, MAX_BYTES) else {
        orbita_platform::log_line("Orbita OS: keyboard candidate: unavailable");
        return None;
    };
    match Layout::parse(&bytes).ok().and_then(SessionLayout::new) {
        Some(layout) => {
            orbita_platform::log_line_fmt(format_args!(
                "Orbita OS: keyboard candidate: validated {} (not applied)",
                layout.id(),
            ));
            Some(layout)
        }
        None => {
            orbita_platform::log_line("Orbita OS: keyboard candidate: rejected");
            None
        }
    }
}
