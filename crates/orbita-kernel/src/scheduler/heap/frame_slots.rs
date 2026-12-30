//! Short-lived addresses for a single transaction on a stopped root.
//! Never retain physical frames, file bytes or user mappings between calls.
extern crate alloc;
use alloc::vec::Vec;

// Even a paired 128 KiB fault fits with three missing levels below PML4.
// The count already includes table frames, including any interleaved ones.
const INLINE: usize = 32 + 3;

pub(super) fn with(count: usize, run: impl FnOnce(&mut [u64]) -> Option<()>) -> Option<()> {
    if count <= INLINE {
        // An existing branch can require zero new tables. Still invoke
        // the publisher exactly once so it installs its borrowed leaves.
        let mut slots = [0; INLINE];
        run(&mut slots[..count])
    } else {
        let mut slots = Vec::new();
        slots.try_reserve_exact(count).ok()?;
        slots.resize(count, 0);
        run(&mut slots)
    }
}
