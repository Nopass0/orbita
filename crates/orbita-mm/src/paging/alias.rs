//! Bounded table-only consistency check for two declared aliases.

use super::{FrameMemory, PageTableMapper, Phys, Virt};
use crate::PAGE_SIZE;

/// At most this many 4 KiB slices of a device window are inspected.
pub const MAX_ALIAS_PAGES: u64 = 16;

/// Exclusive upper physical bound shared by the two low kernel mappings.
pub const LOW_ALIAS_PHYSICAL_END: u64 = 0x1_0000_0000;

/// Virtual base of the high half mapping for the low physical range.
pub const LOW_ALIAS_HIGH_BASE: u64 = 0xffff_8000_0000_0000;

/// Derive the identity and high-half starts for a bounded low physical window.
///
/// `physical` and positive `len` must be page-aligned, at most
/// [MAX_ALIAS_PAGES] pages long, and entirely below [LOW_ALIAS_PHYSICAL_END].
/// A range ending exactly at that boundary is valid. `None` means the shape
/// cannot be described by the two-alias layout; it does not imply RAM or MMIO
/// is absent. Returned addresses are candidates only, not verified mappings.
///
/// ```
/// use orbita_mm::paging::{low_kernel_aliases, Phys, Virt, LOW_ALIAS_HIGH_BASE};
/// assert_eq!(low_kernel_aliases(Phys(0x8000), 4096),
///     Some([Virt(0x8000), Virt(LOW_ALIAS_HIGH_BASE + 0x8000)]));
/// assert_eq!(low_kernel_aliases(Phys(0xffff_f000), 8192), None);
/// ```
pub fn low_kernel_aliases(physical: Phys, len: u64) -> Option<[Virt; 2]> {
    let page = PAGE_SIZE as u64;
    if len == 0 || len > page * MAX_ALIAS_PAGES || len % page != 0
        || physical.0 % page != 0 || physical.0.checked_add(len)? > LOW_ALIAS_PHYSICAL_END
    {
        return None;
    }
    Some([Virt(physical.0), Virt(LOW_ALIAS_HIGH_BASE.checked_add(physical.0)?)])
}

#[cfg(test)]
mod low_tests {
    use super::*;

    #[test]
    fn ends_at_limit_but_does_not_cross_it() {
        let start = LOW_ALIAS_PHYSICAL_END - PAGE_SIZE as u64;
        assert_eq!(low_kernel_aliases(Phys(start), PAGE_SIZE as u64),
            Some([Virt(start), Virt(LOW_ALIAS_HIGH_BASE + start)]));
        assert_eq!(low_kernel_aliases(Phys(start), 2 * PAGE_SIZE as u64), None);
        assert_eq!(low_kernel_aliases(Phys(LOW_ALIAS_PHYSICAL_END), PAGE_SIZE as u64), None);
    }

    #[test]
    fn rejects_unbounded_unaligned_or_wrapping_requests() {
        let page = PAGE_SIZE as u64;
        assert_eq!(low_kernel_aliases(Phys(0), 0), None);
        assert_eq!(low_kernel_aliases(Phys(1), page), None);
        assert_eq!(low_kernel_aliases(Phys(0), page - 1), None);
        assert_eq!(low_kernel_aliases(Phys(0), (MAX_ALIAS_PAGES + 1) * page), None);
        assert_eq!(low_kernel_aliases(Phys(u64::MAX - page + 1), page), None);
        assert!(low_kernel_aliases(Phys(0), MAX_ALIAS_PAGES * page).is_some());
    }
}

/// Observed properties of both aliases; left/right follow input order.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct AliasWindowObservation {
    /// One leaf PAT selector shared across both aliases and the whole range.
    /// This is not the effective memory type.
    pub pat_index: u8,
    /// At least one page in the corresponding alias permits table-level writes.
    pub any_writable: [bool; 2],
    /// Every page in the corresponding alias has table-level XD.
    pub all_execute_disabled: [bool; 2],
}

/// Why the two declared aliases could not be confirmed.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum AliasWindowError {
    /// Misalignment, empty/over-budget length, overflow or overlapping aliases.
    Shape,
    /// A page is absent, malformed, noncanonical or uses an unsupported leaf.
    NoMapping {
        /// Input alias index, 0 or 1.
        alias: usize,
        /// Zero-based page index within the requested window.
        page: u64,
    },
    /// The page does not point to the expected sequential physical address.
    WrongPhysical {
        /// Input alias index, 0 or 1.
        alias: usize,
        /// Zero-based page index within the requested window.
        page: u64,
    },
    /// A page is reachable from user mode according to the table bits.
    UserPage {
        /// Input alias index, 0 or 1.
        alias: usize,
        /// Zero-based page index within the requested window.
        page: u64,
    },
    /// A page's PAT selector differs from the first page of the first alias.
    DifferentPat {
        /// Input alias index, 0 or 1.
        alias: usize,
        /// Zero-based page index within the requested window.
        page: u64,
    },
}

impl PageTableMapper {
    /// Check two page-aligned virtual ranges against the same physical window.
    ///
    /// `aliases` names two nonoverlapping virtual starts, `physical` is their
    /// expected physical start, and `len` is a positive page-multiple byte
    /// length. `mem` holds stable frame data for this walk. For each of up to
    /// [MAX_ALIAS_PAGES] pages, both mappings must be supervisor-only, point
    /// to the expected physical page and share one PAT selector.
    ///
    /// This checks only the supplied tables and names, not their active CR3,
    /// another process's root, unlisted aliases, PAT/MTRR or TLB contents.
    /// A successful report does not authorize device access.
    ///
    /// ```
    /// use orbita_mm::paging::{AliasWindowError, FrameMemory, PageTableMapper, Phys, Virt, ENTRIES};
    /// struct Empty;
    /// impl FrameMemory for Empty {
    ///     fn alloc_frame(&mut self) -> Option<u64> { None }
    ///     fn frame_mut(&mut self, _: u64) -> Option<&mut [u64; ENTRIES]> { None }
    ///     fn frame(&self, _: u64) -> Option<&[u64; ENTRIES]> { None }
    /// }
    /// assert_eq!(
    ///     PageTableMapper::new(0).observe_supervisor_aliases(
    ///         &Empty, [Virt(0x4000), Virt(0x8000)], Phys(0x4000), 4096,
    ///     ),
    ///     Err(AliasWindowError::NoMapping { alias: 0, page: 0 }),
    /// );
    /// ```
    pub fn observe_supervisor_aliases(
        &self,
        mem: &dyn FrameMemory,
        aliases: [Virt; 2],
        physical: Phys,
        len: u64,
    ) -> Result<AliasWindowObservation, AliasWindowError> {
        use AliasWindowError::{DifferentPat, NoMapping, Shape, UserPage, WrongPhysical};
        let size = PAGE_SIZE as u64;
        if len == 0 || len > size * MAX_ALIAS_PAGES || len % size != 0
            || physical.0 % size != 0 || aliases.iter().any(|v| v.0 % size != 0)
        {
            return Err(Shape);
        }
        let last = len - 1;
        let ends = [
            aliases[0].0.checked_add(last).ok_or(Shape)?,
            aliases[1].0.checked_add(last).ok_or(Shape)?,
        ];
        physical.0.checked_add(last).ok_or(Shape)?;
        if aliases[0].0 <= ends[1] && aliases[1].0 <= ends[0] {
            return Err(Shape);
        }

        let mut result = AliasWindowObservation {
            pat_index: 0,
            any_writable: [false; 2],
            all_execute_disabled: [true; 2],
        };
        for (alias, start) in aliases.into_iter().enumerate() {
            for page in 0..(len / size) {
                let offset = page * size;
                let observed = self.observe_mapping(mem, Virt(start.0 + offset))
                    .ok_or(NoMapping { alias, page })?;
                if observed.physical != Phys(physical.0 + offset) {
                    return Err(WrongPhysical { alias, page });
                }
                if observed.user {
                    return Err(UserPage { alias, page });
                }
                if alias == 0 && page == 0 {
                    result.pat_index = observed.pat_index;
                } else if observed.pat_index != result.pat_index {
                    return Err(DifferentPat { alias, page });
                }
                result.any_writable[alias] |= observed.writable;
                result.all_execute_disabled[alias] &= observed.execute_disabled;
            }
        }
        Ok(result)
    }
}
