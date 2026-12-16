//! Decode one selected entry from an already sampled x86 IA32_PAT value.

/// Architected entry type selected from the page attribute table.
///
/// These names describe the PAT entry, not the effective memory type.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PatMemoryType {
    /// UC: uncacheable.
    Uncacheable,
    /// WC: write combining.
    WriteCombining,
    /// WT: write through.
    WriteThrough,
    /// WP: write protected.
    WriteProtected,
    /// WB: write back.
    WriteBack,
    /// UC-: uncacheable with different MTRR interaction.
    UncacheableMinus,
}

/// Why a sampled PAT entry cannot be interpreted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PatDecodeError {
    /// The selector is not a three-bit index.
    Selector,
    /// The chosen byte has a reserved encoding or a nonzero high bit.
    Reserved(u8),
}

/// Decode a three-bit page selector in the CPU's sampled IA32_PAT value.
///
/// `raw` is a previously sampled register and `selector` is the leaf's
/// PAT/PCD/PWT index. Returns only the selected entry; it does not read
/// an MSR, combine MTRRs, authorize access or prove effective memory type.
///
/// ```
/// use orbita_mm::paging::{pat_entry, PatMemoryType};
/// assert_eq!(pat_entry(0x0007_0406_0007_0406, 3), Ok(PatMemoryType::Uncacheable));
/// ```
pub fn pat_entry(raw: u64, selector: u8) -> Result<PatMemoryType, PatDecodeError> {
    if selector > 7 {
        return Err(PatDecodeError::Selector);
    }
    let value = (raw >> (u32::from(selector) * 8)) as u8;
    match value {
        0 => Ok(PatMemoryType::Uncacheable),
        1 => Ok(PatMemoryType::WriteCombining),
        4 => Ok(PatMemoryType::WriteThrough),
        5 => Ok(PatMemoryType::WriteProtected),
        6 => Ok(PatMemoryType::WriteBack),
        7 => Ok(PatMemoryType::UncacheableMinus),
        reserved => Err(PatDecodeError::Reserved(reserved)),
    }
}

#[cfg(test)]
mod tests {
    use super::{PatMemoryType::*, *};

    #[test]
    fn all_bytes_are_read_by_selector_in_little_endian_order() {
        let explicit = u64::from_le_bytes([0, 1, 4, 5, 6, 7, 1, 0]);
        for (selector, kind) in [
            Uncacheable, WriteCombining, WriteThrough, WriteProtected, WriteBack,
            UncacheableMinus, WriteCombining, Uncacheable,
        ].into_iter().enumerate() {
            assert_eq!(pat_entry(explicit, selector as u8), Ok(kind));
        }
    }

    #[test]
    fn rejects_reserved_selector_and_does_not_mask_high_bits() {
        assert_eq!(pat_entry(0, 8), Err(PatDecodeError::Selector));
        assert_eq!(pat_entry(0, 255), Err(PatDecodeError::Selector));
        for code in [2u8, 3, 8, 0x86, 0xff] {
            assert_eq!(pat_entry(u64::from(code) << 56, 7), Err(PatDecodeError::Reserved(code)));
        }
    }
}
