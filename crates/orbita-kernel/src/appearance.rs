//! Session-wide appearance snapshot and its bounded persistent encoding.

use core::sync::atomic::{AtomicU64, Ordering};
use orbita_abi::appearance::{Appearance, Snapshot};

/// A separate runtime setting; never imports permissions or shell commands.
pub(crate) const PATH: &str = "/etc/orbita-appearance.dat";
/// Length of the v1 on-disk scalar.
pub(crate) const FILE_SIZE: usize = 8;
static STATE: AtomicU64 = AtomicU64::new(Snapshot {
    appearance: Appearance {
        theme: orbita_abi::appearance::Theme::Dark,
        language: orbita_abi::appearance::Language::Russian,
    },
    revision: 0,
}.encode());

/// Return the packed wire snapshot read atomically.
pub(crate) fn wire() -> u64 {
    STATE.load(Ordering::Relaxed)
}

/// Read the already committed session snapshot; invalid internal data fall
/// back to the original theme/language without changing the stored word.
pub(crate) fn current() -> Snapshot {
    Snapshot::decode(wire()).unwrap_or_default()
}

/// Called by the desktop or boot configuration, never via guest syscall.
/// A repeated value is a no-op. Only the shell publishes on the BSP.
pub(crate) fn publish(value: Appearance) {
    if let Some(new) = commit(value) { log(new); }
}

/// Publish the new wire value on the BSP before returning a stable snapshot
/// for logging. The diagnostics worker must never mutate the session.
pub(crate) fn commit(value: Appearance) -> Option<Snapshot> {
    let old = current();
    let new = old.updated(value);
    if new == old { return None; }
    STATE.store(new.encode(), Ordering::Relaxed);
    Some(new)
}

/// Emit exactly the revision committed by the caller, even if the desktop
/// switched themes again while a preceding message was being written.
pub(crate) fn log(new: Snapshot) {
    let value = new.appearance;
    orbita_std::println!("Orbita OS: appearance theme={} lang={} revision={}",
                        value.theme.key(), value.language.key(), new.revision);
}

/// Parse a bounded v1 file; revisions are process-local and not read from disk.
pub(crate) fn restore(bytes: &[u8]) -> Option<Appearance> {
    let value = Snapshot::decode(u64::from_le_bytes(bytes.try_into().ok()?))?;
    (value.revision == 0).then_some(value.appearance)
}

/// Store theme/language only, never the previous boot's revision.
pub(crate) fn persist(value: Appearance) -> [u8; FILE_SIZE] {
    Snapshot { appearance: value, revision: 0 }.encode().to_le_bytes()
}
