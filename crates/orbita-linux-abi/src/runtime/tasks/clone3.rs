//! Translate a copied clone_args into the existing checked thread or
//! process creator. No thread ID, TLS pointer or fd is installed on parse
//! errors. Namespace requests must describe private forks.
use super::{Machine, Registers, Result};
use crate::runtime::{process::pids::namespace_clone, userns::NAMESPACES};

const VM: u64 = 0x100;
const FS: u64 = 0x200;
const FILES: u64 = 0x400;
const SIGHAND: u64 = 0x800;
const PIDFD: u64 = 0x1000;
const THREAD: u64 = 0x10000;
const SYSVSEM: u64 = 0x40000;
const TLS: u64 = 0x80000;
const PARENT_TID: u64 = 0x100000;
const CLEAR_TID: u64 = 0x200000;
const CHILD_TID: u64 = 0x1000000;
const CLEAR_SIGHAND: u64 = 1 << 32;
const SHARED: u64 = VM | FS | FILES | SIGHAND | THREAD;
const ACCEPT: u64 = SHARED | SYSVSEM | TLS | PARENT_TID | CLEAR_TID | CHILD_TID;

impl Machine<'_> {
    pub(in crate::runtime) fn clone3(&mut self, r: &Registers, ptr: u64, size: u64) -> Result<u64> {
        if size < 64 {
            return Err(22);
        }
        if size > 4096 {
            return Err(7);
        }
        let bytes = self.vm.read(ptr, size as usize)?;
        if bytes
            .get(88..)
            .is_some_and(|tail| tail.iter().any(|b| *b != 0))
        {
            return Err(7);
        }
        let mut fields = [0u64; 11];
        for (out, chunk) in fields.iter_mut().zip(bytes.chunks(8)) {
            let mut word = [0; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            *out = u64::from_le_bytes(word);
        }
        let [
            flags,
            pidfd,
            child,
            parent,
            signal,
            stack,
            len,
            tls,
            tids,
            count,
            cgroup,
        ] = fields;
        #[cfg(all(feature = "source-key-proof", feature = "source-origin",
                  not(any(feature = "tools", target_os = "orbita"))))]
        self.tail.forks.clone3(flags);
        if flags & 0xff != 0
            || flags & NAMESPACES != 0 && (signal != 17 || !namespace_clone(flags | signal))
            || flags & (CLEAR_SIGHAND | SIGHAND) == CLEAR_SIGHAND | SIGHAND
            || signal > 64
            || (stack == 0) != (len == 0)
            || (count == 0) != (tids == 0)
            || count > 32
        {
            return Err(22);
        }
        if count != 0 || cgroup != 0 || (flags & !CLEAR_SIGHAND) >> 32 != 0 {
            return Err(38);
        }
        let top = stack.checked_add(len).ok_or(22)?;
        if len != 0 {
            self.vm
                .writable(top.checked_sub(8).filter(|v| *v >= stack).ok_or(22)?, 8)?;
        }
        if flags & THREAD != 0 {
            if flags & (VM | SIGHAND) != VM | SIGHAND
                || flags & PIDFD != 0
                || signal != 0
                || stack == 0
            {
                return Err(22);
            }
            if flags & !ACCEPT != 0 || flags & SHARED != SHARED {
                return Err(38);
            }
            self.thread(r, [flags, top, parent, child, tls, 0])
        } else {
            if flags & PIDFD != 0 && flags & PARENT_TID != 0 {
                return Err(38);
            }
            let parent_output = if flags & PIDFD != 0 { pidfd } else { parent };
            let clear_handlers = flags & CLEAR_SIGHAND != 0;
            let flags = (flags & !CLEAR_SIGHAND) | signal;
            self.spawn_process(
                r,
                [flags, top, parent_output, child, tls, 0],
                clear_handlers,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    #[test]
    fn pthread_shape_preserves_tls_stack_top_and_parent_and_child_ids() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut r = Registers::default();
        let p = m.vm.allocate(3 * 4096, 4096, 3).unwrap();
        let top = p + 8192;
        let flags = SHARED | SYSVSEM | TLS | PARENT_TID | CLEAR_TID | CHILD_TID;
        for (i, n) in [
            flags,
            p + 112,
            p + 108,
            p + 104,
            0,
            p + 4096,
            4096,
            p + 256,
            0,
            0,
            0,
        ]
        .into_iter()
        .enumerate()
        {
            m.vm.put(p + 8 * i as u64, n).unwrap();
        }
        let tid = m.clone3(&r, p, 88).unwrap();
        assert_eq!(m.u32_at(p + 104), Ok(tid as u32));
        assert_eq!(m.u32_at(p + 108), Ok(tid as u32));
        m.rotate(&mut r, true).unwrap();
        assert_eq!((m.tid, r.rax, r.rsp, r.fs_base), (tid, 0, top, p + 256));
        m.exit_thread(0);
        m.rotate(&mut r, false).unwrap();
        assert_eq!((m.tid, m.u32_at(p + 108)), (1, Ok(0)));
        assert_eq!(m.u32_at(p + 104), Ok(tid as u32));
    }

    #[test]
    fn invalid_clone_requests_have_no_effect_on_the_thread_queue() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let r = Registers::default();
        assert_eq!(m.clone3(&r, p, 63), Err(22));
        assert_eq!(m.clone3(&r, p, 4097), Err(7));
        assert_eq!(m.clone3(&r, p + 4090, 64), Err(14));
        m.vm.put(p + 88, 1).unwrap();
        assert_eq!(m.clone3(&r, p, 96), Err(7));
        m.vm.put(p, SHARED).unwrap();
        m.vm.put(p + 40, u64::MAX).unwrap();
        m.vm.put(p + 48, 4096).unwrap();
        assert_eq!(m.clone3(&r, p, 64), Err(22));
        m.vm.put(p + 40, p).unwrap();
        m.vm.put(p + 32, 17).unwrap();
        assert_eq!(m.clone3(&r, p, 64), Err(22));
        m.vm.put(p + 32, 0).unwrap();
        m.vm.put(p, SHARED | 0x1000_0000).unwrap();
        assert_eq!(m.clone3(&r, p, 64), Err(22));
        m.vm.put(p, SHARED | PARENT_TID).unwrap();
        m.vm.put(p + 24, p + 4096).unwrap();
        assert_eq!(m.clone3(&r, p, 64), Err(14));
        assert!(m.tasks.pending.is_empty());
    }
}
