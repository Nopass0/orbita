//! Interpret sampled MTRR registers without touching the CPU or mapped memory.

/// Architected default type encodings defined for MTRRs (not PAT).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MtrrType {
    /// UC: uncacheable.
    Uncacheable,
    /// WC: write combining, when the processor advertises it.
    WriteCombining,
    /// WT: write through.
    WriteThrough,
    /// WP: write protected.
    WriteProtected,
    /// WB: write back.
    WriteBack,
}

/// Recorded MTRR controls. This does not describe any particular address.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MtrrDefault {
    /// Whether range evaluation is enabled globally.
    pub enabled: bool,
    /// Whether fixed MTRR ranges participate when running.
    pub fixed_active: bool,
    /// Count of variable-range register pairs the processor advertises.
    pub variable_capacity: u8,
    /// Configured fallback type, if MTRRs are enabled and no range matches.
    /// This value alone is not evidence that any address has that type.
    pub enabled_fallback: Option<MtrrType>,
}

/// Why the sample cannot be used as diagnostic evidence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MtrrDecodeError {
    /// IA32_MTRR_DEF_TYPE contains nonzero architecturally reserved bits.
    ReservedBits,
    /// A code is not a valid default MTRR encoding. In particular PAT's UC- is not allowed.
    ReservedType(u8),
    /// FE is set but IA32_MTRRCAP does not report fixed-range capability.
    FixedUnsupported,
    /// The sample configures WC but IA32_MTRRCAP does not report it.
    CombiningUnsupported,
}

/// Decode already sampled IA32_MTRRCAP and IA32_MTRR_DEF_TYPE values.
///
/// The caller supplies raw `capability` and `default` on a CPU where
/// both MSRs are known to be available. Returns the raw policy, not an
/// effective cache type. Reading variable/fixed ranges, accounting for
/// PAT or judging access permissions are deliberately out of scope.
///
/// ```
/// use orbita_mm::paging::{mtrr_default, MtrrType};
/// let sample = mtrr_default(8, 0x806).unwrap();
/// assert_eq!(sample.variable_capacity, 8);
/// assert_eq!(sample.enabled_fallback, Some(MtrrType::WriteBack));
/// ```
pub fn mtrr_default(capability: u64, default: u64) -> Result<MtrrDefault, MtrrDecodeError> {
    const FIX: u64 = 1 << 8;
    const WC: u64 = 1 << 10;
    const FE: u64 = 1 << 10;
    const E: u64 = 1 << 11;
    if default & !(0xff | FE | E) != 0 {
        return Err(MtrrDecodeError::ReservedBits);
    }
    let fixed_configured = default & FE != 0;
    if fixed_configured && capability & FIX == 0 {
        return Err(MtrrDecodeError::FixedUnsupported);
    }
    let configured = match default as u8 {
        0 => MtrrType::Uncacheable,
        1 if capability & WC != 0 => MtrrType::WriteCombining,
        1 => return Err(MtrrDecodeError::CombiningUnsupported),
        4 => MtrrType::WriteThrough,
        5 => MtrrType::WriteProtected,
        6 => MtrrType::WriteBack,
        reserved => return Err(MtrrDecodeError::ReservedType(reserved)),
    };
    let enabled = default & E != 0;
    Ok(MtrrDefault {
        enabled,
        fixed_active: enabled && fixed_configured,
        variable_capacity: capability as u8,
        enabled_fallback: enabled.then_some(configured),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn global_enable_gates_both_fixed_ranges_and_configured_fallback() {
        let caps = 8 | 1 << 8;
        assert_eq!(mtrr_default(caps, 0x406), Ok(MtrrDefault {
            enabled: false, fixed_active: false, variable_capacity: 8, enabled_fallback: None,
        }));
        assert_eq!(mtrr_default(caps, 0xc06), Ok(MtrrDefault {
            enabled: true, fixed_active: true, variable_capacity: 8,
            enabled_fallback: Some(MtrrType::WriteBack),
        }));
    }

    #[test]
    fn requires_feature_advertisement_and_does_not_truncate_reserved_bits() {
        for bit in [8, 9, 12, 63] {
            assert_eq!(mtrr_default(u64::MAX, 1u64 << bit), Err(MtrrDecodeError::ReservedBits));
        }
        assert_eq!(mtrr_default(8, 0xc06), Err(MtrrDecodeError::FixedUnsupported));
        assert_eq!(mtrr_default(8, 0x801), Err(MtrrDecodeError::CombiningUnsupported));
        assert_eq!(mtrr_default(0x408, 0x801).unwrap().enabled_fallback,
            Some(MtrrType::WriteCombining));
        for code in [2u8, 3, 7, 0x86, 0xff] {
            assert_eq!(mtrr_default(0x508, 0x800 | u64::from(code)),
                Err(MtrrDecodeError::ReservedType(code)));
        }
    }

    #[test]
    fn only_configured_fallback_is_interpreted() {
        for (code, kind) in [(0, MtrrType::Uncacheable), (4, MtrrType::WriteThrough),
            (5, MtrrType::WriteProtected), (6, MtrrType::WriteBack)] {
            let sample = mtrr_default(0xffff_ffff_0000_00fe, 0x800 | code).unwrap();
            assert!(!sample.fixed_active);
            assert_eq!(sample.variable_capacity, 0xfe);
            assert_eq!(sample.enabled_fallback, Some(kind));
        }
    }
}
