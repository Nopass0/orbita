//! Linux eventfd has a single read iterator. Even a semaphore readv
//! consumes only one value, which may span multiple user buffers.
use super::{Counter, Events, Memory, Result, Source};

impl Counter {
    #[inline]
    pub(super) fn consume(
        &mut self,
        semaphore: bool,
        n: usize,
        copy: impl FnOnce(u64) -> Result<()>,
    ) -> Result<usize> {
        if n < 8 {
            return Err(22);
        }
        if self.value == 0 {
            return Err(11);
        }
        let value = if semaphore { 1 } else { self.value };
        copy(value)?;
        self.value -= value;
        self.reads = self.reads.wrapping_add(1);
        Ok(8)
    }

    fn scatter(&mut self, semaphore: bool, vm: &mut Memory, iov: u64, count: u64) -> Result<u64> {
        // The caller already checked the entire table and limited its
        // length to 1024. Capture all used ranges before writing any byte.
        // Their addresses may alias the iovec table itself.
        let mut spans = [(0u64, 0usize); 8];
        let (mut slots, mut total) = (0, 0);
        for i in 0..count {
            let entry = iov + 16 * i;
            let size = vm.word(entry + 8)?;
            if size == 0 {
                continue;
            }
            let n = size.min((8 - total) as u64) as usize;
            spans[slots] = (vm.word(entry)?, n);
            total += n;
            slots += 1;
            if total == 8 {
                break;
            }
        }
        if total == 0 {
            return Ok(0);
        }
        self.consume(semaphore, total, |value| {
            let spans = &spans[..slots];
            for &(p, n) in spans {
                vm.writable(p, n)?;
            }
            let data = value.to_le_bytes();
            let mut offset = 0;
            for &(p, n) in spans {
                vm.write(p, &data[offset..offset + n])?;
                offset += n;
            }
            Ok(())
        })
        .map(|n| n as u64)
    }
}

impl Events {
    pub(in crate::runtime) fn counter_readv(
        &self,
        vm: &mut Memory,
        fd: i32,
        iov: u64,
        count: u64,
    ) -> Option<Result<u64>> {
        let Source::Counter {
            count: counter,
            semaphore,
        } = self.0.get(&fd)?
        else {
            return None;
        };
        Some(counter.borrow_mut().scatter(*semaphore, vm, iov, count))
    }
}

#[cfg(test)]
mod tests {
    use super::super::Machine;
    use crate::{runtime::Registers, store::Store};

    fn vectors(m: &mut Machine<'_>, p: u64, parts: &[(u64, u64)]) -> u64 {
        for (i, (at, len)) in parts.iter().enumerate() {
            let q = p + 16 * i as u64;
            m.vm.put(q, *at).unwrap();
            m.vm.put(q + 8, *len).unwrap();
        }
        parts.len() as u64
    }

    #[test]
    fn one_value_spans_empty_and_short_vectors_and_preserves_the_tail() {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let fd = m.event_syscall(290, [0, 0x800, 0, 0, 0, 0]).unwrap();
        let data = 0x123456789abcdef0u64.to_le_bytes();
        assert_eq!(m.events.write(fd as i32, &data, 1), Ok(8));
        let first = p + 128;
        let last = p + 160;
        m.vm.put(first, u64::MAX).unwrap();
        m.vm.put(last, u64::MAX).unwrap();
        let count = vectors(&mut m, p, &[(0, 0), (first, 3), (0, 0), (last, 7)]);
        assert_eq!(m.files(19, [fd, p, 1, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(19, [fd, p, 3, 0, 0, 0]), Err(22));
        assert_eq!(m.files(19, [fd, p, count, 0, 0, 0]), Ok(8));
        assert_eq!(m.vm.read(first, 3).unwrap(), &data[..3]);
        assert_eq!(m.vm.read(last, 5).unwrap(), &data[3..]);
        assert_eq!(m.vm.read(first + 3, 5).unwrap(), &[255; 5]);
        assert_eq!(m.vm.read(last + 5, 3).unwrap(), &[255; 3]);
        assert_eq!(m.files(19, [fd, p, count, 0, 0, 0]), Err(11));
    }

    #[test]
    fn readv_consumes_only_one_semaphore_unit_and_checks_the_whole_result() {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let fd = m.event_syscall(290, [2, 0x801, 0, 0, 0, 0]).unwrap();
        let out = p + 64;
        m.vm.put(out, 29).unwrap();
        m.vm.put(out + 8, 37).unwrap();
        let args = [fd, p, 2, 0, 0, 0];
        vectors(&mut m, p, &[(out, 4), (p + 4094, 4)]);
        assert_eq!(m.files(19, args), Err(14));
        assert_eq!(m.vm.word(out), Ok(29));
        vectors(&mut m, p, &[(out, 8), (out + 8, 8)]);
        assert_eq!(m.files(19, args), Ok(8));
        assert_eq!(m.vm.word(out), Ok(1));
        assert_eq!(m.vm.word(out + 8), Ok(37));
        assert_eq!(m.files(0, [fd, out, 8, 0, 0, 0]), Ok(8));
        assert_eq!(m.files(19, args), Err(11));
    }

    #[test]
    fn parked_readv_retries_with_the_original_table_even_when_the_destinations_alias_it() {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let fd = m.event_syscall(284, [0; 6]).unwrap();
        let args = [fd, p, 2, 0, 0, 0];
        vectors(&mut m, p, &[(p + 16, 4), (p + 32, 4)]);
        let mut r = Registers {
            rax: 19,
            rdi: fd,
            rsi: p,
            rdx: 2,
            ..Default::default()
        };
        let sibling = m.thread(&r, [0x10100, p + 4096, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.dispatch(&mut r, args), None);
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.tid, sibling);
        let data = 0x1122334455667788u64.to_le_bytes();
        assert_eq!(m.events.write(fd as i32, &data, 1), Ok(8));
        m.yield_thread();
        m.rotate(&mut r, false).unwrap();
        assert!(m.tasks.take_io_retry());
        assert_eq!((m.tid, r.rax, r.rdi, r.rsi, r.rdx), (1, 19, fd, p, 2));
        assert_eq!(m.dispatch(&mut r, args), Some(Ok(8)));
        assert_eq!(m.vm.read(p + 16, 4).unwrap(), &data[..4]);
        assert_eq!(m.vm.read(p + 32, 4).unwrap(), &data[4..]);
    }
}
