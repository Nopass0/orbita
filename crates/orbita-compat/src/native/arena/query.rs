//! VirtualQuery over the current process's validated layout only. No page-table
//! walk, frame identity, supervisor mappings or other process state is needed.
use super::{Error, PAGE, WinHeap};
use crate::native::{AddressSpace, GATES, ia32};

const COMMIT: u32 = 0x1000;
const RESERVE: u32 = 0x2000;
const FREE: u32 = 0x10000;
const PRIVATE: u32 = 0x20000;
const IMAGE: u32 = 0x1000000;
const READ: u32 = 2;
const READ_WRITE: u32 = 4;
const EXECUTE_READ: u32 = 0x20;

/// One run of equally protected pages at or after a Windows query address.
/// The Windows ABI serializes these fields using the caller's pointer width.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WinRegion {
    pub(crate) base: u64,
    pub(crate) allocation: u64,
    pub(crate) initial: u32,
    pub(crate) size: u64,
    pub(crate) state: u32,
    pub(crate) protect: u32,
    pub(crate) kind: u32,
}

impl WinRegion {
    fn free(base: u64, end: u64) -> Self {
        Self {
            base,
            allocation: 0,
            initial: 0,
            size: end - base,
            state: FREE,
            protect: 0,
            kind: 0,
        }
    }

    fn mapped(base: u64, end: u64, allocation: u64, protect: u32, kind: u32) -> Self {
        Self {
            base,
            allocation,
            initial: protect,
            size: end - base,
            state: COMMIT,
            protect,
            kind,
        }
    }
}

impl WinHeap {
    /// Describe pages starting at the page containing the supplied address.
    /// Only a validated PE task can invoke this service, so its RX import
    /// page is present in addition to the fixed image, TLS, stack and heap.
    pub fn query(&self, fixed: &AddressSpace, address: u64) -> Result<WinRegion, Error> {
        if !self.valid() {
            return Err(Error::Service);
        }
        let (_, last, _) = Self::system_layout(self.ia32);
        if address > last {
            return Err(Error::Address);
        }
        let page = address & !(PAGE - 1);
        let mut next = last + 1;
        let index = self.blocks.partition_point(|span| span.range.end <= page);
        if let Some(span) = self.blocks.get(index) {
            let allocation = span.range.start;
            if page >= allocation {
                let parts = span.blocks();
                let i = parts.partition_point(|r| r.end <= page);
                if let Some(part) = parts.get(i)
                    && page >= part.start
                {
                    return Ok(WinRegion::mapped(
                        page, part.end, allocation, READ_WRITE, PRIVATE,
                    ));
                }
                let end = parts.get(i).map_or(span.range.end, |r| r.start);
                return Ok(WinRegion {
                    base: page,
                    allocation,
                    initial: READ_WRITE,
                    size: end - page,
                    state: RESERVE,
                    protect: 0,
                    kind: PRIVATE,
                });
            }
            next = allocation;
        }

        // Gate bytes are deliberately excluded from AddressSpace::allows.
        // Describing that page must never make it an I/O or copy buffer.
        let gate = if self.ia32 { ia32::GATES } else { GATES };
        if page == gate {
            return Ok(WinRegion::mapped(
                page,
                page + PAGE,
                gate,
                EXECUTE_READ,
                PRIVATE,
            ));
        }
        if page < gate {
            next = next.min(gate);
        }
        let areas = fixed.windows_areas();
        let i = areas.partition_point(|&(_, hi, _)| hi <= page);
        let Some(&(lo, mut end, rights)) = areas.get(i) else {
            return Ok(WinRegion::free(page, next));
        };
        if page < lo {
            return Ok(WinRegion::free(page, next.min(lo)));
        }
        let protection = match rights {
            1 => READ,
            3 => READ_WRITE,
            5 => EXECUTE_READ,
            _ => return Err(Error::Service),
        };
        // A PE image is one allocation. Contiguous sections with identical
        // page rights form one run. Stack and TLS are separate allocations.
        let (allocation, kind) = if page < gate {
            for &(start, hi, other) in &areas[i + 1..] {
                if start >= gate || start != end || other != rights {
                    break;
                }
                end = hi;
            }
            (areas[0].0, IMAGE)
        } else {
            (lo, PRIVATE)
        };
        Ok(WinRegion::mapped(page, end, allocation, protection, kind))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Task,
        native::{Program, STACK_SIZE},
    };

    fn both(mut check: impl FnMut(WinHeap, AddressSpace, &Program<'_>)) {
        for ia32 in [true, false] {
            let image = if ia32 {
                include_bytes!("../../../tests/examples/window32.exe").as_slice()
            } else {
                include_bytes!("../../../tests/examples/window.exe").as_slice()
            };
            let task = Task::new("window.exe", image.to_vec(), &[])
                .unwrap()
                .with_window()
                .unwrap();
            let program = if ia32 {
                task.native_ia32()
            } else {
                task.native_window()
            }
            .unwrap()
            .unwrap();
            check(
                WinHeap::for_program(&program),
                program.address_space(),
                &program,
            );
        }
    }

    #[test]
    fn virtual_query_reports_just_the_remaining_equal_pages_in_one_allocation() {
        both(|mut heap, fixed, _| {
            let a = heap.reserve(16 * PAGE).unwrap();
            let b = heap.allocate(PAGE, |_, _| true).unwrap();
            assert_eq!(b, a + 16 * PAGE);
            assert_eq!(heap.query(&fixed, a - 1), Ok(WinRegion::free(a - PAGE, a)));
            let whole = heap.query(&fixed, a).unwrap();
            assert_eq!((whole.allocation, whole.size), (a, 16 * PAGE));
            assert_eq!(
                (whole.state, whole.initial, whole.protect, whole.kind),
                (RESERVE, READ_WRITE, 0, PRIVATE)
            );
            heap.commit(a + PAGE, 3 * PAGE, |_, _| true).unwrap();
            heap.commit(b - PAGE, PAGE, |_, _| true).unwrap();
            for (i, count, state) in [
                (0, 1, RESERVE),
                (1, 3, COMMIT),
                (2, 2, COMMIT),
                (3, 1, COMMIT),
                (4, 11, RESERVE),
                (14, 1, RESERVE),
                (15, 1, COMMIT),
                (16, 1, COMMIT),
            ] {
                let address = a + i * PAGE;
                let value = heap.query(&fixed, address + PAGE - 1).unwrap();
                assert_eq!(
                    (value.base, value.size, value.state),
                    (address, count * PAGE, state)
                );
                assert_eq!(value.allocation, if i == 16 { b } else { a });
                assert_eq!(value.protect, if state == COMMIT { READ_WRITE } else { 0 });
            }
            heap.commit(a, 16 * PAGE, |_, _| true).unwrap();
            assert_eq!(heap.query(&fixed, a).unwrap().size, 16 * PAGE);
            assert!(heap.release(a, |_, _| true));
            assert_eq!(heap.query(&fixed, a), Ok(WinRegion::free(a, b)));
            assert_eq!(heap.query(&fixed, b).unwrap().allocation, b);
            assert!(!heap.release(b, |_, _| false));
            assert_eq!(heap.query(&fixed, a), Err(Error::Service));
        })
    }

    #[test]
    fn immutable_image_stack_and_gate_do_not_gain_new_copy_permissions() {
        both(|heap, fixed, program| {
            let base = program.regions()[0].address();
            let entry = program.entry();
            let gate = program.gate_base();
            let stack = program.stack_base();
            assert_eq!(heap.query(&fixed, 0), Ok(WinRegion::free(0, base)));
            let code = heap.query(&fixed, entry).unwrap();
            assert_eq!(
                (code.allocation, code.state, code.protect, code.kind),
                (base, COMMIT, EXECUTE_READ, IMAGE)
            );
            assert_eq!(
                heap.query(&fixed, gate + 31),
                Ok(WinRegion::mapped(
                    gate,
                    gate + PAGE,
                    gate,
                    EXECUTE_READ,
                    PRIVATE
                ))
            );
            assert_eq!(
                heap.query(&fixed, stack + PAGE),
                Ok(WinRegion::mapped(
                    stack + PAGE,
                    stack + STACK_SIZE,
                    stack,
                    READ_WRITE,
                    PRIVATE
                ))
            );
            assert!(!fixed.allows(gate, 1, false));
            assert!(!fixed.allows(entry, 1, true));
            assert!(fixed.allows(stack, STACK_SIZE as usize, true));
            let (_, last, _) = WinHeap::system_layout(program.ia32());
            assert_eq!(
                heap.query(&fixed, last),
                Ok(WinRegion::free(last + 1 - PAGE, last + 1))
            );
            for bad in [last + 1, u64::MAX] {
                assert_eq!(heap.query(&fixed, bad), Err(Error::Address));
            }
        })
    }

    #[test]
    fn a_query_from_inside_an_image_stops_at_the_next_change_of_rights() {
        let mut program =
            Program::parse(include_bytes!("../../../tests/examples/hello.exe")).unwrap();
        let image = program.regions[0].address;
        assert_eq!(program.regions.len(), 3);
        for (n, region) in program.regions.iter_mut().enumerate() {
            region.address = image + n as u64 * PAGE;
            region.length = PAGE;
            region.rights = if n < 2 { 1 } else { 5 };
        }
        let heap = WinHeap::for_program(&program);
        let fixed = program.address_space();
        assert_eq!(
            heap.query(&fixed, image + 123),
            Ok(WinRegion::mapped(
                image,
                image + 2 * PAGE,
                image,
                READ,
                IMAGE
            ))
        );
        assert_eq!(
            heap.query(&fixed, image + PAGE + 123),
            Ok(WinRegion::mapped(
                image + PAGE,
                image + 2 * PAGE,
                image,
                READ,
                IMAGE
            ))
        );
        assert_eq!(
            heap.query(&fixed, image + 2 * PAGE + 123),
            Ok(WinRegion::mapped(
                image + 2 * PAGE,
                image + 3 * PAGE,
                image,
                EXECUTE_READ,
                IMAGE
            ))
        );
    }
}
