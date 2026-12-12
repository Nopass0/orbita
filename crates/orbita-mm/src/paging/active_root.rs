//! Compare a sampled execution mode with an owned four-level table root.

use super::{ADDR_MASK, PageTableMapper};

const CR4_LA57: u64 = 1 << 12;
const CR4_PCIDE: u64 = 1 << 17;
const CR3_LEGACY_CACHE_FLAGS: u64 = (1 << 3) | (1 << 4);

/// Why a sampled root cannot authorize even a table-only observation.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum ActiveRootError {
    /// The supplied mode uses five levels, which this walker cannot inspect.
    FiveLevels,
    /// The mapper does not name a nonzero, page-aligned physical root.
    MapperRoot,
    /// The sample contains control bits this narrow policy does not admit.
    InvalidCr3,
    /// The sample points to a different, possibly process-owned table.
    DifferentRoot,
}

impl PageTableMapper {
    /// Compare this mapper's root with sampled x86-64 CR3 and CR4.
    ///
    /// `cr3` and `cr4` must come from the same active CPU and execution
    /// context. No registers are read here. With PCIDE set, low CR3 bits
    /// are the PCID; otherwise only PWT/PCD are accepted there. Rejects
    /// five-level mode and other unexpected bits rather than guessing.
    /// Success is only a root match, not a live CR3 lock, a device-memory
    /// type proof, or permission to dereference any MMIO address.
    ///
    /// ```
    /// use orbita_mm::paging::{ActiveRootError, PageTableMapper};
    /// let map = PageTableMapper::new(0x2000);
    /// assert_eq!(map.check_active_root(0x2008, 0), Ok(()));
    /// assert_eq!(map.check_active_root(0x3010, 0), Err(ActiveRootError::DifferentRoot));
    /// ```
    pub fn check_active_root(&self, cr3: u64, cr4: u64) -> Result<(), ActiveRootError> {
        use ActiveRootError::{DifferentRoot, FiveLevels, InvalidCr3, MapperRoot};
        if cr4 & CR4_LA57 != 0 { return Err(FiveLevels); }
        let expected = self.pml4_frame;
        if expected == 0 || expected & !ADDR_MASK != 0 { return Err(MapperRoot); }
        let permitted_low = if cr4 & CR4_PCIDE != 0 { 0xfff } else { CR3_LEGACY_CACHE_FLAGS };
        if cr3 & !(ADDR_MASK | permitted_low) != 0 { return Err(InvalidCr3); }
        if cr3 & ADDR_MASK != expected { return Err(DifferentRoot); }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::ActiveRootError::*;
    use super::*;

    #[test]
    fn accepts_root_with_the_mode_specific_low_bits() {
        let map = PageTableMapper::new(0x2000);
        assert_eq!(map.check_active_root(0x2018, 0), Ok(()));
        assert_eq!(map.check_active_root(0x2abc, CR4_PCIDE), Ok(()));
        assert_eq!(map.check_active_root(0x2abc, 0), Err(InvalidCr3));
        assert_eq!(map.check_active_root(0x3018, 0), Err(DifferentRoot));
    }

    #[test]
    fn rejects_unsupported_or_malformed_roots_before_walking() {
        let map = PageTableMapper::new(0x2000);
        assert_eq!(map.check_active_root(0x2000, CR4_LA57), Err(FiveLevels));
        assert_eq!(map.check_active_root((1 << 63) | 0x2000, CR4_PCIDE), Err(InvalidCr3));
        assert_eq!(PageTableMapper::new(0x2001).check_active_root(0x2000, 0), Err(MapperRoot));
        assert_eq!(PageTableMapper::new(0).check_active_root(0, 0), Err(MapperRoot));
    }
}
