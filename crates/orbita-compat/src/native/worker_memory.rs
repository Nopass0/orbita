//! Physical-page accounting for a single private, relocatable script image.
//! Plans hold counts only. No page, address space or tab is reserved at boot.
use super::{PAGE, PIE_LOAD, PIE_SPAN, Platform, Program, STACK_BASE, STACK_SIZE};

const MIB: u64 = 1 << 20;
const LARGE: u64 = 512 * MIB / PAGE;
const HEADROOM: u64 = 128 * MIB / PAGE;
const MIN_HEADROOM: u64 = 32 * MIB / PAGE;
const HEAP: usize = 48 << 20;

/// A conservative image footprint, including BSS, stack and all page tables.
/// Default is the legacy admission rule, used for fixed-address images.
#[derive(Clone, Copy, Default)]
pub struct ScriptMemory {
    small: Option<Compact>,
}

#[derive(Clone, Copy)]
struct Compact {
    root: u64,
    ceiling: u64,
    immutable: u64,
    floor: u64,
}

/// Applied by the scheduler to each physical commit, including new tables.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScriptQuota(Option<(u64, u64)>);

impl ScriptQuota {
    /// Check new physical frames against the root's running total and the
    /// free, unpromised pool. Releases and protection changes cost no pages.
    pub fn allows(self, available: u64, used: usize, new: usize) -> bool {
        let Some((floor, ceiling)) = self.0 else {
            // The allocator enforces availability for ordinary mappings.
            return true;
        };
        let Ok(new) = u64::try_from(new) else {
            return false;
        };
        let Ok(used) = u64::try_from(used) else {
            return false;
        };
        available.checked_sub(new).is_some_and(|n| n >= floor)
            && used.checked_add(new).is_some_and(|n| n <= ceiling)
    }
}

// One leaf per 4 KiB plus one table for each touched prefix. Counting
// shared ancestors again across adjacent regions only overestimates cost.
fn footprint(start: u64, size: u64) -> Option<u64> {
    if (start | size) % PAGE != 0 || size == 0 {
        return None;
    }
    let last = start.checked_add(size)? - 1;
    let mut count = size / PAGE;
    for shift in [21, 30, 39] {
        count += (last >> shift) - (start >> shift) + 1;
    }
    Some(count)
}

impl ScriptMemory {
    /// A larger browser source may overlap six compressed inputs, their
    /// outputs, integrity checks and a pending IPC copy. Require additional
    /// free kernel heap and a full worker growth margin above normal admission.
    /// This is an eligibility check, not a reservation or a change of quota.
    pub fn wide_classic(frames: u64, heap: usize) -> bool {
        frames >= LARGE + HEADROOM && heap >= HEAP + (160 << 20)
    }

    /// The extra source capacity can overlap six encoded and decoded
    /// responses, a 16 MiB history ring and an IPC copy. Require 112 MiB
    /// of additional free heap above the 8 MiB profile, plus room for the
    /// worker. This does not reserve or replenish any physical pages.
    pub fn large_classic(frames: u64, heap: usize) -> bool {
        cfg!(target_arch = "x86_64") && frames >= 1024 * MIB / PAGE && heap >= 320 << 20
    }

    /// Plan only a validated, import-free Linux PIE. A low fixed image
    /// needs a separate lease, so its original threshold stays in force.
    /// `app_bytes` and `jobs` come from the kernel's desktop configuration.
    pub fn inspect(program: &Program<'_>, app_bytes: u64, jobs: usize) -> Self {
        if program.platform() != Platform::Linux
            || !program.imports().is_empty()
            || program.stack_base() != STACK_BASE
            || !(PIE_LOAD..PIE_LOAD + PIE_SPAN).contains(&program.entry())
        {
            return Self::default();
        }
        Self {
            small: Compact::plan(
                program
                    .regions()
                    .iter()
                    .map(|r| (r.address(), r.length(), r.rights())),
                app_bytes,
                jobs,
            ),
        }
    }

    /// Take one snapshot of free frames after outstanding copy-on-write
    /// promises. If capacity later shrinks, the same quota is enforced
    /// again on the actual allocation.
    pub fn admit(self, frames: u64, heap: usize) -> Option<ScriptQuota> {
        self.admit_shared(frames, heap, 0)
    }

    /// The caller must retain the exact executable's complete R/RX set
    /// through admission and installation. Credit only those data pages.
    /// Tables, stack, RW and heap remain private. Limit discretionary growth
    /// to the physical balance left after the image and all desktop slots.
    pub fn admit_shared(self, frames: u64, heap: usize, held: usize) -> Option<ScriptQuota> {
        if heap < HEAP {
            return None;
        }
        if frames >= LARGE {
            return Some(ScriptQuota::default());
        }
        let p = self.small?;
        let held = u64::try_from(held).ok()?;
        if held != 0 && held != p.immutable {
            return None;
        }
        // Borrowed leaves still count against logical usage. Credit them
        // once, when converting the free physical pool to a logical limit.
        let balance = frames
            .checked_sub(p.floor)?
            .checked_sub(p.root)?
            .checked_add(held)?;
        let ceiling = balance.min(p.ceiling);
        let minimum = p.ceiling.checked_sub(HEADROOM - MIN_HEADROOM)?;
        (ceiling >= minimum).then_some(ScriptQuota(Some((p.floor, ceiling))))
    }
}

impl Compact {
    fn plan(
        regions: impl Iterator<Item = (u64, u64, u32)>,
        app_bytes: u64,
        jobs: usize,
    ) -> Option<Self> {
        if app_bytes == 0 || !app_bytes.is_multiple_of(2 * MIB) || jobs == 0 {
            return None;
        }
        let root = 3 + app_bytes / (2 * MIB);
        // Keep enough unpromised capacity for one full SDK region and
        // its private tables for each desktop slot.
        let floor = (app_bytes / PAGE + root).checked_mul(u64::try_from(jobs).ok()?)?;
        let mut ceiling = footprint(STACK_BASE, STACK_SIZE)? + HEADROOM;
        let mut cursor = PIE_LOAD;
        let mut immutable = 0u64;
        for (at, len, rights) in regions {
            let end = at.checked_add(len)?;
            if at < cursor || end > PIE_LOAD + PIE_SPAN {
                return None;
            }
            ceiling = ceiling.checked_add(footprint(at, len)?)?;
            match rights {
                1 | 5 => immutable = immutable.checked_add(len / PAGE)?,
                3 => {}
                _ => return None,
            }
            cursor = end;
        }
        (cursor != PIE_LOAD).then_some(Self {
            root,
            ceiling,
            immutable,
            floor,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn large_classics_cannot_replace_the_smaller_memory_profile() {
        let frames = 1024 * MIB / PAGE;
        let heap = 320 << 20;
        assert_eq!(ScriptMemory::large_classic(frames, heap), cfg!(target_arch = "x86_64"));
        for (f, h) in [(frames - 1, heap), (frames, heap - 1)] {
            assert!(!ScriptMemory::large_classic(f, h));
            assert!(ScriptMemory::wide_classic(f, h));
        }
    }

    #[test]
    fn wide_classics_require_both_heap_and_physical_headroom() {
        let frames = LARGE + HEADROOM;
        let heap = HEAP + (160 << 20);
        assert!(ScriptMemory::wide_classic(frames, heap));
        assert!(!ScriptMemory::wide_classic(frames - 1, heap));
        assert!(!ScriptMemory::wide_classic(frames, heap - 1));
        assert!(ScriptMemory::default().admit(LARGE, HEAP).is_some());
    }

    const SDK: u64 = 16 * MIB;

    fn sample() -> ScriptMemory {
        // Four regions of the static worker used for the 768 MiB run.
        // The last region includes 4,899,864 bytes absent from the file.
        let image = [
            (0, 1302528, 1),
            (1302528, 32747520, 5),
            (34050048, 17948672, 1),
            (51998720, 5595136, 3),
        ];
        ScriptMemory {
            small: Compact::plan(
                image
                    .into_iter()
                    .map(|(a, l, rights)| (PIE_LOAD + a, l, rights)),
                SDK,
                16,
            ),
        }
    }

    #[test]
    fn exact_boundary_includes_stack_bss_root_and_all_ancestors() {
        let plan = sample();
        let quota = plan.admit(113106, HEAP).unwrap();
        assert_eq!(quota, ScriptQuota(Some((65712, 47383))));
        assert_eq!(plan.admit(116851, 126347560), Some(quota));
        assert_eq!(
            plan.admit(113105, HEAP),
            Some(ScriptQuota(Some((65712, 47382))))
        );
        assert_eq!(
            plan.admit(88530, HEAP),
            Some(ScriptQuota(Some((65712, 22807))))
        );
        assert_eq!(plan.admit(88529, HEAP), None);
        assert_eq!(plan.admit(65712, HEAP), None);
        assert_eq!(plan.admit(0, HEAP), None);
        assert_eq!(plan.admit(113106, HEAP - 1), None);
        assert_eq!(plan.admit(LARGE, HEAP), Some(ScriptQuota::default()));
        assert_eq!(ScriptMemory::default().admit(LARGE - 1, HEAP), None);
        assert_eq!(ScriptMemory::default().admit(LARGE, HEAP - 1), None);
    }

    #[test]
    fn only_a_pinned_complete_immutable_set_reduces_the_physical_requirement() {
        let p = sample();
        let quota = p.admit(113106, HEAP).unwrap();
        assert_eq!(p.admit_shared(100411, HEAP, 12695), Some(quota));
        let minimum = ScriptQuota(Some((65712, 22807)));
        assert_eq!(p.admit_shared(75835, HEAP, 12695), Some(minimum));
        assert_eq!(p.admit_shared(75834, HEAP, 12695), None);
        assert_eq!(p.admit_shared(75835, HEAP, 0), None);
        for n in [1, 12694, 12696, usize::MAX] {
            assert_eq!(p.admit_shared(100411, HEAP, n), None);
        }
        assert_eq!(p.admit_shared(100411, HEAP - 1, 12695), None);
        assert!(quota.allows(65713, 12695, 1));
        assert!(!quota.allows(65712, 12695, 1));
    }

    #[test]
    fn second_tab_uses_the_measured_balance_without_borrowing_desktop_pages() {
        let p = sample();
        let quota = p.admit_shared(99967, HEAP, 12695).unwrap();
        assert_eq!(quota, ScriptQuota(Some((65712, 46939))));
        assert_eq!(
            p.admit(99967, HEAP),
            Some(ScriptQuota(Some((65712, 34244))))
        );
        assert!(quota.allows(65713, 46938, 1));
        assert!(!quota.allows(65712, 46938, 1));
        assert!(!quota.allows(99967, 46938, 2));
        // Later clients must also pay for their own tables, stack and BSS.
        assert!(!quota.allows(99967, 12695, 34245));
        assert!(quota.allows(99967, 12695, 34244));
    }

    #[test]
    fn check_every_commit_even_after_admission_and_return_credits_on_release() {
        let quota = sample().admit(116851, HEAP).unwrap();
        assert!(quota.allows(65713, 47382, 1));
        assert!(!quota.allows(65712, 0, 1));
        assert!(!quota.allows(u64::MAX, 47382, 2));
        assert!(!quota.allows(u64::MAX, usize::MAX, 1));
        assert!(quota.allows(65712 + 512, 47383 - 512, 512));
        assert!(!quota.allows(65712 + 512, 47383 - 512, 513));
        // A newly needed PT consumes the same budget as a data frame.
        assert!(!quota.allows(65712 + 512, 0, 513));
        assert!(!quota.allows(0, 0, 1));
    }

    #[test]
    fn prefix_boundaries_and_ineligible_layouts_are_conservative() {
        assert_eq!(footprint(PIE_LOAD, PAGE), Some(4));
        for (shift, count) in [(21, 6), (30, 7), (39, 8)] {
            assert_eq!(footprint((1 << shift) - PAGE, 2 * PAGE), Some(count));
        }
        for (at, len) in [
            (PIE_LOAD - PAGE, PAGE),
            (PIE_LOAD + 1, PAGE),
            (PIE_LOAD, 0),
            (PIE_LOAD, PAGE - 1),
            (PIE_LOAD + PIE_SPAN, PAGE),
            (u64::MAX - PAGE + 1, PAGE),
        ] {
            assert!(Compact::plan([(at, len, 1)].into_iter(), SDK, 16).is_none());
        }
        assert!(Compact::plan([(PIE_LOAD, PAGE, 7)].into_iter(), SDK, 16).is_none());
        let a = (PIE_LOAD, PAGE, 1);
        assert!(Compact::plan([a, a].into_iter(), SDK, 16).is_none());
        assert!(Compact::plan([a].into_iter(), SDK, 0).is_none());
        assert!(Compact::plan([a].into_iter(), SDK - PAGE, 16).is_none());
        assert!(Compact::plan([a].into_iter(), SDK, usize::MAX).is_none() || usize::BITS < 64);
        assert!(Compact::plan(core::iter::empty(), SDK, 16).is_none());
    }
}
