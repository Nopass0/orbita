//! Admission of a one-page native reader, independent of hardware state.
//! The caller also checks the selected origin and the idle BSP.
use orbita_compat::native;
use orbita_process::startup::Startup;

pub(super) fn eligible(start: &Startup, entry: u64, stack_bytes: u64) -> bool {
    entry == native::BASE
        && stack_bytes == 2 * native::PAGE
        && start.pid != 0
        // Same unprivileged desktop identity required by DesktopFiles::bind.
        && (1000..u32::MAX).contains(&start.uid)
        && [
            start.real_uid,
            start.saved_uid,
            start.gid,
            start.real_gid,
            start.saved_gid,
        ]
        .into_iter()
        .all(|id| id == start.uid)
        && (start.capabilities
            | start.effective_capabilities
            | start.inheritable_capabilities
            | start.bounding_capabilities
            | start.ambient_capabilities)
            == 0
        && start.environment.is_empty()
        && start.cwd == b"/"
}
