//! Separate the package's legacy APIC-ID capacity hint from booted CPUs.

use core::{arch::x86_64::__cpuid, num::NonZeroU8};

/// Information reported by legacy CPUID leaf 1 on the current processor.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct SmpInfo {
    /// Package-wide addressable ID capacity, not the number of running CPUs.
    pub package_apic_id_capacity: Option<NonZeroU8>,
    /// Legacy 8-bit initial APIC ID of the current processor.
    pub initial_apic_id: u8,
    /// Legacy CPUID.1:EDX.HTT flag; this does not prove SMT is enabled.
    pub htt_flag: bool,
}

impl SmpInfo {
    /// Decode the `ebx` and `edx` registers returned by CPUID leaf 1.
    ///
    /// If HTT is clear or the reported capacity is zero, the hint is
    /// unknown. This does not say how many CPUs the OS has started.
    ///
    /// # Examples
    ///
    /// ```
    /// use orbita_hw::SmpInfo;
    /// let result = SmpInfo::from_leaf_one(4 << 16, 1 << 28);
    /// assert_eq!(result.package_apic_id_capacity.map(|n| n.get()), Some(4));
    /// ```
    pub const fn from_leaf_one(ebx: u32, edx: u32) -> Self {
        let htt_flag = (edx & (1 << 28)) != 0;
        let package_apic_id_capacity = if htt_flag {
            NonZeroU8::new((ebx >> 16) as u8)
        } else {
            None
        };
        Self { package_apic_id_capacity, initial_apic_id: (ebx >> 24) as u8, htt_flag }
    }
}

/// Read and decode legacy leaf 1 without treating the hint as CPU inventory.
pub fn probe() -> SmpInfo {
    let cpuid = __cpuid(1);
    SmpInfo::from_leaf_one(cpuid.ebx, cpuid.edx)
}

#[cfg(test)]
mod tests {
    use super::SmpInfo;

    #[test]
    fn without_htt_reserved_capacity_is_ignored() {
        for capacity in [0, 1, 2, 4, 255] {
            let info = SmpInfo::from_leaf_one((37 << 24) | (capacity << 16) | 0xffff, 0);
            assert_eq!(info.package_apic_id_capacity, None);
            assert_eq!(info.initial_apic_id, 37);
            assert!(!info.htt_flag);
        }
    }

    #[test]
    fn htt_with_zero_capacity_is_still_unknown() {
        let info = SmpInfo::from_leaf_one(9 << 24, 1 << 28);
        assert_eq!(info.package_apic_id_capacity, None);
        assert_eq!(info.initial_apic_id, 9);
        assert!(info.htt_flag);
    }

    #[test]
    fn htt_with_nonzero_capacity_preserves_only_the_capacity_bits() {
        for capacity in [1, 2, 4, 255] {
            let info = SmpInfo::from_leaf_one((23 << 24) | (u32::from(capacity) << 16) | 0x12ff, 1 << 28);
            assert_eq!(info.package_apic_id_capacity.map(|n| n.get()), Some(capacity));
            assert_eq!(info.initial_apic_id, 23);
            assert!(info.htt_flag);
        }
    }
}
