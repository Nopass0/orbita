//! Read initial stack backing directly from the stopped process. A valid
//! stack has two guards, one committed top and at most one unbacked prefix.
use super::{Area, FileSnapshot, Memory, PAGE};
use crate::stack::SIZE;

fn private(a: &Area) -> bool {
    a.file == FileSnapshot::None
        && a.shared.is_none()
        && !a.immutable
        && !a.anonymous
        && !a.dont_fork
        && !a.wipe_on_fork
}

impl Memory {
    pub(crate) fn initial_stack_pages(&self, rsp: u64) -> Option<(u64, u64)> {
        let area = |at| {
            self.areas
                .get(self.first(at))
                .filter(|a| a.lo <= at && private(a))
        };
        let top = area(rsp)?;
        let low = top.hi.checked_sub(SIZE)?;
        if self.parked != 0
            || rsp & 15 != 0
            || top.lo < low
            || !top.backed
            || top.deferred_stack()
            || top.prot != 3
        {
            return None;
        }
        for at in [low.checked_sub(PAGE)?, top.hi] {
            let guard = area(at)?;
            if guard.backed || guard.deferred_stack() || guard.prot != 0 {
                return None;
            }
        }
        if top.lo > low {
            let prefix = area(low)?;
            if prefix.lo != low
                || prefix.hi != top.lo
                || prefix.backed
                || !prefix.deferred_stack()
                || prefix.prot != 3
            {
                return None;
            }
        }
        Some(((top.hi - top.lo) / PAGE, (top.lo - low) / PAGE))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::Loaded;

    #[test]
    fn count_initial_backing_and_check_both_guards() {
        for demand in [false, true] {
            for damage in 0..6 {
                let mut vm = Memory::default();
                let exe = Loaded {
                    base: crate::context::MAP_BASE,
                    entry: 1,
                    end: 2,
                    phnum: 3,
                    phdr: 4,
                };
                let args = ["program".into()];
                let (sp, _) =
                    crate::stack::prepare(&mut vm, &exe, 1, &args, &[], (1, 1), demand).unwrap();
                let sparse = demand && cfg!(feature = "demand-stack");
                let expected = if sparse { (16, 2032) } else { (2048, 0) };
                assert_eq!(vm.initial_stack_pages(sp), Some(expected));
                let index = vm.first(sp);
                let high = vm.areas[index].hi;
                let low = high - SIZE;
                let prefix = vm.first(low);
                match damage {
                    0 => vm.protect(low - PAGE, PAGE, 1).unwrap(),
                    1 => vm.release(high, PAGE).unwrap(),
                    2 => vm.areas[index].prot = 5,
                    3 => vm.areas[prefix].backed = sparse,
                    4 => vm.areas[prefix].immutable = true,
                    5 => vm.areas[prefix].lo += PAGE,
                    _ => unreachable!(),
                }
                assert_eq!(
                    vm.initial_stack_pages(sp),
                    None,
                    "damage={damage} sparse={sparse}"
                );
            }
        }
    }
}
