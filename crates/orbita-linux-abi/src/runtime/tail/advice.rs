//! Rejected madvise requests in the original startup group. Keep just
//! the first range classification, never a register or a byte count.
use crate::memory::{
    Memory, PAGE,
    policy::{Access, Source},
};
use core::fmt;

#[derive(Default)]
pub(in crate::runtime) struct Advice {
    count: u32,
    kinds: u32,
    first: Option<(u8, Range)>,
}

enum Range {
    Unaligned,
    Empty,
    Mapped(Source, Access),
}

// Bit order shared with scripts/desktop_origin_progress.py. Unrecognized
// integers, including future Linux hints, always share one category.
fn kind(hint: u32) -> u8 {
    match hint {
        4 => 0,        // DONTNEED
        8 => 1,        // FREE
        9 => 2,        // REMOVE
        10 | 11 => 3,  // DONTFORK, DOFORK
        12 | 13 => 4,  // MERGEABLE, UNMERGEABLE
        14 | 15 => 5,  // HUGEPAGE, NOHUGEPAGE
        16 => 6,       // DONTDUMP
        17 => 7,       // DODUMP
        18 | 19 => 8,  // WIPEONFORK, KEEPONFORK
        20 => 9,       // COLD
        21 => 10,      // PAGEOUT
        22 | 23 => 11, // POPULATE_READ, POPULATE_WRITE
        24 => 12,      // DONTNEED_LOCKED
        25 => 13,      // COLLAPSE
        0..=3 => 14,   // ordinary access pattern
        102 => 16,     // GUARD_INSTALL
        103 => 17,     // GUARD_REMOVE
        _ => 15,
    }
}

impl Advice {
    pub(in crate::runtime) fn reject(&mut self, memory: &Memory, at: u64, len: u64, hint: u32) {
        let index = kind(hint);
        self.count = self.count.saturating_add(1);
        self.kinds |= 1 << index;
        if self.first.is_none() {
            let shape = if at % PAGE != 0 {
                Range::Unaligned
            } else if len == 0 {
                Range::Empty
            } else {
                let (source, access) = memory.policy_range(at, len);
                Range::Mapped(source, access)
            };
            self.first = Some((index, shape));
        }
    }

    pub(in crate::runtime) fn write(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some((index, shape)) = &self.first else {
            return Ok(());
        };
        write!(f, " advice={}/{}/{index}/", self.count, self.kinds)?;
        match shape {
            Range::Unaligned => f.write_str("Unaligned/Unknown"),
            Range::Empty => f.write_str("Empty/Unknown"),
            Range::Mapped(kind, access) => write!(f, "{kind:?}/{access:?}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        runtime::{Machine, Registers},
        store::{
            Store,
            desktop::file::{DesktopFile, tests::Synthetic},
        },
    };
    use alloc::{rc::Rc, string::ToString};

    fn call(m: &mut Machine<'_>, at: u64, len: u64, hint: u64) -> Result<u64, i32> {
        let mut regs = Registers {
            rax: 28,
            ..Default::default()
        };
        m.dispatch(&mut regs, [at, len, hint, 0, 0, 0]).unwrap()
    }

    fn attach(m: &mut Machine<'_>) {
        m.fs.pending.origin = Some(Rc::new(DesktopFile::open(Synthetic::new(1 << 20)).unwrap()));
    }

    #[test]
    fn rejection_pins_only_the_first_shape_and_filters_children_and_non_einval() {
        assert!(core::mem::size_of::<Advice>() <= 12);
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let mut regs = Registers::default();
        let page = m.vm.allocate_as(PAGE, PAGE, 3, true).unwrap();
        m.vm.put(page, 0x12345678).unwrap();
        assert_eq!(call(&mut m, page + 1, PAGE, 4), Err(22));
        attach(&mut m);
        assert_eq!(call(&mut m, page, PAGE, 0), Ok(0));
        assert_eq!(call(&mut m, 0, PAGE, 4), Err(12));
        assert_eq!(m.tail.advice.count, 0);
        assert_eq!(
            m.dispatch(
                &mut Registers {
                    rax: 10,
                    ..Default::default()
                },
                [page, PAGE, 1, 0, 0, 0]
            ),
            Some(Ok(0))
        );
        assert_eq!(call(&mut m, page, PAGE, 4), Err(22));
        assert!(
            m.startup_activity()
                .to_string()
                .ends_with(" advice=1/1/0/Anonymous/R")
        );
        assert_eq!(call(&mut m, page + 1, PAGE, 4), Err(22));
        assert_eq!(call(&mut m, page, 0, u64::MAX), Err(22));
        assert_eq!(m.vm.word(page), Ok(0x12345678));
        assert!(
            m.startup_activity()
                .to_string()
                .ends_with(" advice=3/32769/0/Anonymous/R")
        );
        let child = m.fork_process(&regs, [17, 0, 0, 0, 0, 0]).unwrap();
        regs.rax = child;
        m.rotate(&mut regs, false).unwrap();
        assert_eq!(m.family.pid(), child);
        assert_eq!(call(&mut m, page + 1, PAGE, 8), Err(22));
        assert_eq!(m.tail.advice.count, 3);
    }

    #[test]
    fn guard_hints_have_separate_categories_without_promoting_unknown_values() {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        attach(&mut m);
        let p = m.vm.allocate_as(PAGE, PAGE, 3, true).unwrap();
        for (hint, expected) in [
            (102, " advice=1/65536/16/Anonymous/Rw"),
            (103, " advice=2/196608/16/Anonymous/Rw"),
            (104, " advice=3/229376/16/Anonymous/Rw"),
        ] {
            m.tail.advice.reject(&m.vm, p, PAGE, hint);
            assert!(m.startup_activity().to_string().ends_with(expected));
        }
    }

    #[test]
    fn unaligned_and_zero_length_requests_do_not_expose_an_address_or_unknown_hint() {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        attach(&mut m);
        for (offset, hint, suffix) in [
            (1, 8, " advice=1/2/1/Unaligned/Unknown"),
            (0, u64::MAX, " advice=1/32768/15/Empty/Unknown"),
        ] {
            m.tail.advice = Advice::default();
            assert_eq!(call(&mut m, 0x12345000 + offset, 0, hint), Err(22));
            let text = m.startup_activity().to_string();
            assert!(text.ends_with(suffix), "{text}");
            assert!(!text.contains("305418") && !text.contains("12345"));
        }
    }
}
