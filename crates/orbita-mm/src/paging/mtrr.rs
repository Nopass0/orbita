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
    let configured = decode_type(default as u8, capability & WC != 0)?;
    let enabled = default & E != 0;
    Ok(MtrrDefault {
        enabled,
        fixed_active: enabled && fixed_configured,
        variable_capacity: capability as u8,
        enabled_fallback: enabled.then_some(configured),
    })
}

/// One already sampled, enabled variable MTRR range, not an effective type.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MtrrVariable {
    /// First address in the physical interval, in bytes.
    pub start: u64,
    /// First address after the interval, in bytes.
    pub end_exclusive: u64,
    /// Configured type prior to fixed ranges, overlaps and PAT resolution.
    pub kind: MtrrType,
}

/// Why an active variable pair did not describe a conservative interval.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MtrrVariableError {
    /// The supplied physical-address width is outside this x86 decoder's range.
    PhysicalWidth,
    /// An active address field has reserved bits outside the architectural mask.
    ReservedBits,
    /// The physical mask is discontinuous or the base is not interval-aligned.
    NonCanonicalRange,
    /// The declared cache type is unsupported or reserved.
    Type(MtrrDecodeError),
}

/// Decode already sampled `base` and `mask` for one MTRR register pair.
///
/// `physical_bits` is the CPU's MAXPHYADDR (32–52 for this decoder);
/// `wc_supported` reports architectural write-combining capability.
/// A clear validity bit returns `Ok(None)`. A set bit requires a contiguous,
/// naturally aligned interval. This conservative diagnostic does not read or
/// write MSRs, resolve overlaps, account for PAT, or authorize device access.
///
/// # Example
/// ```
/// use orbita_mm::paging::{mtrr_variable, MtrrType};
/// let pair = mtrr_variable(0x200006, 0xfffe00800, 36, false).unwrap().unwrap();
/// assert_eq!((pair.start, pair.end_exclusive, pair.kind),
///     (0x200000, 0x400000, MtrrType::WriteBack));
/// ```
pub fn mtrr_variable(
    base: u64, mask: u64, physical_bits: u8, wc_supported: bool,
) -> Result<Option<MtrrVariable>, MtrrVariableError> {
    const VALID: u64 = 1 << 11;
    const LOW: u64 = (1 << 12) - 1;
    if !(32..=52).contains(&physical_bits) {
        return Err(MtrrVariableError::PhysicalWidth);
    }
    if mask & VALID == 0 {
        return Ok(None);
    }
    let limit = 1u64 << physical_bits;
    let addr_bits = (limit - 1) & !LOW;
    if base & !(addr_bits | 0xff) != 0 || mask & !(addr_bits | VALID) != 0 {
        return Err(MtrrVariableError::ReservedBits);
    }
    let start = base & addr_bits;
    let size = ((!mask & addr_bits) | LOW) + 1;
    if !size.is_power_of_two() || start & (size - 1) != 0 {
        return Err(MtrrVariableError::NonCanonicalRange);
    }
    let end_exclusive = start.checked_add(size).filter(|&end| end <= limit)
        .ok_or(MtrrVariableError::NonCanonicalRange)?;
    let kind = decode_type(base as u8, wc_supported).map_err(MtrrVariableError::Type)?;
    Ok(Some(MtrrVariable { start, end_exclusive, kind }))
}

/// Conservative coverage summary for one physical interval.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MtrrCoverage {
    /// Global range evaluation is disabled; no variable pairs were examined.
    Disabled,
    /// Configured-variable evidence only, without resolving effective memory type.
    Active {
        /// Number of valid variable ranges intersecting the interval.
        intersecting: u8,
        /// Number of those ranges covering the entire interval.
        containing: u8,
        /// The intersecting ranges encode more than one type. No precedence inferred.
        multiple_configured_types: bool,
        /// Fixed-range evaluation is enabled and the request includes a byte below 1 MiB.
        fixed_region: bool,
    },
}

/// Why a complete coverage check could not be performed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MtrrCoverageError {
    /// Invalid address width, empty interval, or outside the physical-address space.
    AddressRange,
    /// Enabled sample must contain exactly the advertised number of variable pairs.
    PairCount,
    /// A supplied register pair at the indicated slot could not be decoded.
    Pair(u8, MtrrVariableError),
}

/// Summarize which sampled MTRR ranges intersect `[start, end_exclusive)`.
///
/// `physical_bits` is the captured address width; `pairs` holds raw base
/// and mask values in slot order, including disabled slots. If MTRRs are
/// enabled, their count must equal `policy.variable_capacity`. Incomplete
/// or malformed samples produce no diagnostic summary. This is not a PAT
/// resolver or an authorization check and makes no hardware accesses.
///
/// ```
/// use orbita_mm::paging::{mtrr_default, mtrr_coverage, MtrrCoverage};
/// let policy = mtrr_default(1, 0x806).unwrap();
/// let pairs = [(0x200006, 0xfffe00800)];
/// assert_eq!(mtrr_coverage(policy, &pairs, 36, false, 0x200000, 0x400000).unwrap(),
///     MtrrCoverage::Active { intersecting: 1, containing: 1,
///         multiple_configured_types: false, fixed_region: false });
/// ```
pub fn mtrr_coverage(
    policy: MtrrDefault, pairs: &[(u64, u64)], physical_bits: u8,
    wc_supported: bool, start: u64, end_exclusive: u64,
) -> Result<MtrrCoverage, MtrrCoverageError> {
    if !(32..=52).contains(&physical_bits) || start >= end_exclusive
        || end_exclusive > (1u64 << physical_bits)
    {
        return Err(MtrrCoverageError::AddressRange);
    }
    if !policy.enabled { return Ok(MtrrCoverage::Disabled); }
    if pairs.len() != usize::from(policy.variable_capacity) {
        return Err(MtrrCoverageError::PairCount);
    }
    let (mut intersecting, mut containing) = (0, 0);
    let mut first = None;
    let mut multiple_configured_types = false;
    for (index, &(base, mask)) in pairs.iter().enumerate() {
        let item = mtrr_variable(base, mask, physical_bits, wc_supported)
            .map_err(|error| MtrrCoverageError::Pair(index as u8, error))?;
        let Some(item) = item else { continue };
        if item.start >= end_exclusive || start >= item.end_exclusive { continue; }
        intersecting += 1;
        containing += u8::from(item.start <= start && item.end_exclusive >= end_exclusive);
        multiple_configured_types |= *first.get_or_insert(item.kind) != item.kind;
    }
    Ok(MtrrCoverage::Active {
        intersecting, containing, multiple_configured_types,
        fixed_region: policy.fixed_active && start < 1 << 20,
    })
}

/// Decode the type field common to default and variable MTRRs.
fn decode_type(code: u8, wc_supported: bool) -> Result<MtrrType, MtrrDecodeError> {
    match code {
        0 => Ok(MtrrType::Uncacheable),
        1 if wc_supported => Ok(MtrrType::WriteCombining),
        1 => Err(MtrrDecodeError::CombiningUnsupported),
        4 => Ok(MtrrType::WriteThrough),
        5 => Ok(MtrrType::WriteProtected),
        6 => Ok(MtrrType::WriteBack),
        reserved => Err(MtrrDecodeError::ReservedType(reserved)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_distinguishes_boundaries_nested_types_and_fixed_region() {
        let policy = mtrr_default(3 | (1 << 8), 0xc06).unwrap();
        let pairs = [(0x000006, 0xfffc00800), (0x200004, 0xfffe00800), (u64::MAX, 0)];
        assert_eq!(mtrr_coverage(policy, &pairs, 36, false, 0x100000, 0x200000),
            Ok(MtrrCoverage::Active { intersecting: 1, containing: 1,
                multiple_configured_types: false, fixed_region: false }));
        assert_eq!(mtrr_coverage(policy, &pairs, 36, false, 0xff000, 0x201000),
            Ok(MtrrCoverage::Active { intersecting: 2, containing: 1,
                multiple_configured_types: true, fixed_region: true }));
        assert_eq!(mtrr_coverage(policy, &pairs, 36, false, 0x400000, 0x401000),
            Ok(MtrrCoverage::Active { intersecting: 0, containing: 0,
                multiple_configured_types: false, fixed_region: false }));
    }

    #[test]
    fn coverage_requires_complete_enabled_samples_and_rejects_crossing_address_limit() {
        let off = mtrr_default(1, 6).unwrap();
        let policy = mtrr_default(1, 0x806).unwrap();
        assert_eq!(mtrr_coverage(off, &[], 32, false, 0, 1), Ok(MtrrCoverage::Disabled));
        assert_eq!(mtrr_coverage(policy, &[], 32, false, 0, 1), Err(MtrrCoverageError::PairCount));
        assert_eq!(mtrr_coverage(policy, &[(1 << 63, 0x800)], 32, false, 0, 1),
            Err(MtrrCoverageError::Pair(0, MtrrVariableError::ReservedBits)));
        for (start, end) in [(0, 0), (2, 1), (0, (1u64 << 32) + 1)] {
            assert_eq!(mtrr_coverage(policy, &[(0, 0)], 32, false, start, end),
                Err(MtrrCoverageError::AddressRange));
        }
    }

    #[test]
    fn all_255_slots_and_boundary_bytes_match_bounded_reference() {
        const N: usize = u8::MAX as usize;
        let policy = mtrr_default(u64::from(u8::MAX), 0x806).unwrap();
        // Three disjoint groups of repeated 4 KiB windows, each with its own
        // type. The ranges cross neither address width nor decode boundaries.
        let descriptors = [(0u64, 0u8), (0x1000, 4), (0x2000, 6)];
        let mut pairs = [(0, 0); N];
        for (slot, pair) in pairs.iter_mut().enumerate() {
            let (base, kind) = descriptors[slot % descriptors.len()];
            *pair = (base | u64::from(kind), 0xffff_f800);
        }
        let points = [0, 1, 0x0fff, 0x1000, 0x1fff, 0x2000, 0x2fff, 0x3000, 0x3001];
        for (from, &start) in points.iter().enumerate() {
            for &end in &points[from + 1..] {
                let mut intersections = 0u8;
                let mut full = 0u8;
                let mut kinds = 0u8;
                for (index, &(base, _)) in descriptors.iter().enumerate() {
                    let mut hits = (start..end).map(|address| address / 4096 == base / 4096);
                    let first = hits.next().unwrap();
                    let (mut any, mut all) = (first, first);
                    for hit in hits {
                        any |= hit;
                        all &= hit;
                    }
                    if any {
                        intersections += 85;
                        kinds |= 1 << index;
                    }
                    if all { full += 85; }
                }
                assert_eq!(mtrr_coverage(policy, &pairs, 32, false, start, end),
                    Ok(MtrrCoverage::Active { intersecting: intersections, containing: full,
                        multiple_configured_types: kinds.count_ones() > 1, fixed_region: false }),
                    "interval {start:#x}..{end:#x}");
            }
        }
        pairs[N - 1].0 |= 1 << 63;
        assert_eq!(mtrr_coverage(policy, &pairs, 32, false, 0, 1),
            Err(MtrrCoverageError::Pair(254, MtrrVariableError::ReservedBits)));
    }

    #[test]
    fn variable_ranges_preserve_high_address_bounds_and_detect_unaligned_bases() {
        for bits in [32, 36, 52] {
            let limit = 1u64 << bits;
            let size = 2 << 20;
            let mask = ((limit - 1) & !(size - 1)) | 0x800;
            let base = limit - size;
            let result = mtrr_variable(base | 6, mask, bits, false).unwrap().unwrap();
            assert_eq!((result.start, result.end_exclusive, result.kind),
                (base, limit, MtrrType::WriteBack));
            assert_eq!(mtrr_variable(base | 0x1006, mask, bits, false),
                Err(MtrrVariableError::NonCanonicalRange));
            assert_eq!(mtrr_variable(base | 6, mask & !(1 << 24), bits, false),
                Err(MtrrVariableError::NonCanonicalRange));
            assert_eq!(mtrr_variable(base | 6, mask | limit, bits, false),
                Err(MtrrVariableError::ReservedBits));
        }
    }

    #[test]
    fn variable_ranges_do_not_authorize_disabled_pairs_or_bad_types() {
        assert_eq!(mtrr_variable(u64::MAX, 0, 36, false), Ok(None));
        assert_eq!(mtrr_variable(0, 0, 53, false), Err(MtrrVariableError::PhysicalWidth));
        let mask = 0xfffe00800;
        assert_eq!(mtrr_variable(0x200001, mask, 36, false),
            Err(MtrrVariableError::Type(MtrrDecodeError::CombiningUnsupported)));
        assert_eq!(mtrr_variable(0x200007, mask, 36, true),
            Err(MtrrVariableError::Type(MtrrDecodeError::ReservedType(7))));
        assert_eq!(mtrr_variable(0x200106, mask, 36, false),
            Err(MtrrVariableError::ReservedBits));
        assert_eq!(mtrr_variable(0x200006, mask | 1, 36, false),
            Err(MtrrVariableError::ReservedBits));
    }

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
