//! The full overlay remains the default for any cross-table image.
use super::v2_root::Layout;
use orbita_abi::context;
use orbita_compat::native::Program;

pub(super) fn single(layout: Layout, program: &Program<'_>) -> Option<u64> {
    const SIZE: u64 = context::MAP_CHUNK;
    const _: () = assert!(SIZE == 2 << 20);
    if layout != Layout::Fixed {
        return None;
    }
    let base = program.entry() & !(SIZE - 1);
    let end = base.checked_add(SIZE)?;
    if base < context::FIXED_BASE || end > context::FIXED_END || program.regions().is_empty() {
        return None;
    }
    for r in program.regions() {
        if r.address() < base || r.address().checked_add(r.length())? > end {
            return None;
        }
    }
    Some(base)
}
