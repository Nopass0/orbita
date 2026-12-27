//! Linux close_range(2) operates only on this guest's descriptor table.
//! Iterate the open entries even when glibc supplies UINT_MAX as the end.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use super::{Machine, Result};

const UNSHARE: u32 = 2;
const ON_EXEC: u32 = 4;

impl Machine<'_> {
    pub(super) fn close_range(&mut self, first: u32, last: u32, flags: u32) -> Result<u64> {
        if first > last || flags & !(UNSHARE | ON_EXEC) != 0 {
            return Err(22);
        }
        // Each process gets its own table at fork. Threads share one table.
        // Never close another thread's files if it requested a private copy.
        if flags & UNSHARE != 0 && self.tasks.has_siblings() {
            return Err(38);
        }
        if first > i32::MAX as u32 {
            return Ok(0);
        }
        let range = first as i32..=last.min(i32::MAX as u32) as i32;
        if flags & ON_EXEC != 0 {
            for (_, file) in self.fds.range_mut(range) {
                file.cloexec = true;
            }
        } else {
            // Use the same path as close(2), including pipe, epoll and
            // record-lock cleanup. Gaps in the interval are valid.
            let fds: Vec<_> = self.fds.range(range).map(|(&fd, _)| fd).collect();
            for fd in fds {
                self.close_fd(fd);
            }
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{runtime::Registers, store::Store};

    #[test]
    fn close_range_ignores_holes_and_releases_event_watchers() {
        let mut root = Store::new();
        let mut m = Machine::new(&mut root, false);
        let fd = m.event_syscall(290, [0; 6]).unwrap();
        assert_eq!(m.files(33, [fd, 21, 0, 0, 0, 0]), Ok(21));
        assert_eq!(m.files(33, [fd, 60, 0, 0, 0, 0]), Ok(60));
        assert!(m.events.has(21) && m.events.has(60));
        assert_eq!(m.files(436, [21, 59, 0, 0, 0, 0]), Ok(0));
        assert!(!m.events.has(21) && !m.fds.contains_key(&21));
        assert!(m.events.has(60) && m.fds.contains_key(&60));
        // A duplicate below the interval still refers to the same event.
        assert_eq!(m.events.write(60, &2u64.to_le_bytes(), 1), Ok(8));
        assert_eq!(m.files(436, [60, u64::MAX, 0, 0, 0, 0]), Ok(0));
        assert!(!m.events.has(60) && !m.fds.contains_key(&60));
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        assert_eq!(m.files(0, [fd, p, 8, 0, 0, 0]), Ok(8));
        assert_eq!(m.vm.word(p), Ok(2));
        assert_eq!(m.files(436, [u64::MAX, u64::MAX, 0, 0, 0, 0]), Ok(0));
        assert!(m.fds.contains_key(&(fd as i32)));
    }

    #[test]
    fn close_range_validates_before_mutation_and_rejects_false_unshare() {
        let mut root = Store::new();
        let mut m = Machine::new(&mut root, false);
        assert_eq!(m.files(436, [2, 1, 0, 0, 0, 0]), Err(22));
        assert_eq!(m.files(436, [0, 2, 1, 0, 0, 0]), Err(22));
        let stack = m.vm.allocate(4096, 4096, 3).unwrap() + 4096;
        m.thread(&Registers::default(), [0x10100, stack, 0, 0, 0, 0])
            .unwrap();
        for flags in [UNSHARE, UNSHARE | ON_EXEC] {
            assert_eq!(m.files(436, [0, 2, flags as u64, 0, 0, 0]), Err(38));
        }
        for fd in 0..=2 {
            assert_eq!(m.files(72, [fd, 1, 0, 0, 0, 0]), Ok(0));
        }
        assert_eq!(m.files(436, [1, 1, ON_EXEC as u64, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(72, [1, 1, 0, 0, 0, 0]), Ok(1));
        assert_eq!(m.files(72, [2, 1, 0, 0, 0, 0]), Ok(0));
    }
}
