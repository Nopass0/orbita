//! Anonymous, non-executable files in the ELF family's private overlay.
//! Names are visible only to readlink. The backing key cannot be reached
//! through a guest pathname. Dup, fork and SCM_RIGHTS share the seal state.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use super::{CLOEXEC, Descriptor, Machine, Result};
use core::cell::Cell;
use alloc::rc::Rc;

const MFD_CLOEXEC: u64 = 1;
const ALLOW_SEALING: u64 = 2;
const NOEXEC_SEAL: u64 = 8;
const SEAL: u64 = 1;
const SHRINK: u64 = 2;
const GROW: u64 = 4;
const WRITE: u64 = 8;
const FUTURE_WRITE: u64 = 16;
const EXEC: u64 = 32;

impl Descriptor {
    #[cfg(not(feature = "tools"))]
    pub(in crate::runtime) fn keymap(lease: Rc<crate::runtime::locks::Lease>) -> Self {
        let mut d = Self::new("/memfd:orbita-xkb".into(), 0, 0);
        d.lock = Some(lease);
        d.memfd = Some(Rc::new(Cell::new(SEAL | SHRINK | GROW | WRITE | EXEC)));
        d
    }

    pub(super) fn seals(&self) -> u64 {
        self.memfd.as_ref().map_or(0, |flags| flags.get())
    }
    pub(super) fn sealed_for_writes(&self) -> bool {
        self.seals() & (WRITE | FUTURE_WRITE) != 0
    }
    pub(super) fn resize_allowed(&self, old: usize, target: usize) -> bool {
        (self.seals() & GROW == 0 || target <= old) && (self.seals() & SHRINK == 0 || target >= old)
    }
}

impl Machine<'_> {
    pub(super) fn memfd_create(&mut self, addr: u64, flags: u64) -> Result<u64> {
        // No hugetlb allocation, executable mode or arbitrary permissions.
        if flags & !(MFD_CLOEXEC | ALLOW_SEALING | NOEXEC_SEAL) != 0 {
            return Err(22);
        }
        let name = self
            .vm
            .argument(addr, 250)
            .map_err(|e| if e == 7 { 22 } else { e })?;
        let (key, lock) = self.locks.anonymous();
        let mode = if flags & MFD_CLOEXEC != 0 { CLOEXEC } else { 0 };
        let mut desc = Descriptor::new(format!("/memfd:{name}"), 0, 2 | mode);
        desc.lock = Some(lock);
        let initial = if flags & NOEXEC_SEAL != 0 {
            EXEC
        } else if flags & ALLOW_SEALING == 0 {
            SEAL
        } else {
            0
        };
        desc.memfd = Some(Rc::new(Cell::new(initial)));
        let fd = self.add(desc, 0);
        if fd.is_ok() {
            self.fs.modes.insert(key.clone(), 0o600);
            self.fs.files.insert(key, Rc::new(Vec::new().into()));
        } else {
            self.locks.collect(&mut self.fs, false);
        }
        fd
    }

    pub(super) fn memfd_seals(&mut self, fd: i32, cmd: u64, requested: u64) -> Result<u64> {
        let desc = self.fd(fd)?;
        let seals = desc.memfd.clone().ok_or(22)?;
        if cmd == 1034 {
            return Ok(seals.get());
        }
        if requested & !(SEAL | SHRINK | GROW | WRITE | FUTURE_WRITE | EXEC) != 0 {
            return Err(22);
        }
        if seals.get() & SEAL != 0 || desc.status() & 3 != 2 {
            return Err(1);
        }
        if requested & WRITE != 0 {
            let key = desc.current_path().into_owned();
            let inode = self.locks.inode(&key);
            if self.vm.shared_writable(inode)
                || self
                    .family
                    .parked_memory()
                    .any(|vm| vm.shared_writable(inode))
            {
                return Err(16);
            }
        }
        seals.set(seals.get() | requested);
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{memory::PAGE, store::Store};

    fn machine(fs: &mut Store) -> (Machine<'_>, u64) {
        let mut m = Machine::new(fs, false);
        let p = m.vm.allocate(PAGE, PAGE, 3).unwrap();
        m.vm.write(p, b"ipc\0/private\0").unwrap();
        (m, p)
    }

    #[test]
    fn descriptors_are_unique_unlinked_and_reclaimed_after_last_close() {
        let mut store = Store::new();
        let (mut m, p) = machine(&mut store);
        let files = m.fs.files.len();
        let a = m.files(319, [p, 11, 0, 0, 0, 0]).unwrap();
        let b = m.files(319, [p, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(72, [a, 1, 0, 0, 0, 0]), Ok(1));
        assert_eq!(m.files(72, [a, 1034, 0, 0, 0, 0]), Ok(EXEC));
        assert_eq!(m.files(72, [b, 1034, 0, 0, 0, 0]), Ok(SEAL));
        assert_eq!(m.files(72, [b, 1033, SHRINK, 0, 0, 0]), Err(1));
        assert_eq!(m.files(1, [a, p, 3, 0, 0, 0]), Ok(3));
        assert_eq!(m.files(5, [a, p + 128, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(p + 128 + 16), Ok(0));
        assert_eq!(m.vm.word(p + 128 + 48), Ok(3));
        assert!(m.file_data(b as i32).unwrap().is_empty());
        assert!(m.fs.file("/memfd:ipc").is_err());
        m.vm.write(p + 16, format!("/proc/self/fd/{a}\0").as_bytes())
            .unwrap();
        let n = m.files(89, [p + 16, p + 128, 128, 0, 0, 0]).unwrap();
        assert_eq!(
            m.vm.read(p + 128, n as usize).unwrap(),
            b"/memfd:ipc (deleted)"
        );
        let dup = m.files(32, [a, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(72, [dup, 1, 0, 0, 0, 0]), Ok(0));
        for fd in [a, b] {
            m.files(3, [fd, 0, 0, 0, 0, 0]).unwrap();
        }
        assert_eq!(m.fs.files.len(), files + 1);
        assert_eq!(&**m.file_data(dup as i32).unwrap(), b"ipc");
        m.files(3, [dup, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.fs.files.len(), files);
    }

    #[test]
    fn seals_apply_to_duplicates_and_every_mutating_operation() {
        let mut store = Store::new();
        let (mut m, p) = machine(&mut store);
        let fd = m.files(319, [p, ALLOW_SEALING, 0, 0, 0, 0]).unwrap();
        let duplicate = m.files(32, [fd, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(77, [fd, PAGE, 0, 0, 0, 0]), Ok(0));
        assert_eq!(
            m.files(72, [duplicate, 1033, SHRINK | GROW, 0, 0, 0]),
            Ok(0)
        );
        assert_eq!(m.files(72, [fd, 1034, 0, 0, 0, 0]), Ok(SHRINK | GROW));
        assert_eq!(m.files(77, [fd, PAGE - 1, 0, 0, 0, 0]), Err(1));
        assert_eq!(m.files(77, [fd, PAGE + 1, 0, 0, 0, 0]), Err(1));
        assert_eq!(m.files(285, [fd, 0, PAGE, 1, 0, 0]), Err(1));
        assert_eq!(m.files(18, [fd, p, 2, PAGE - 1, 0, 0]), Err(1));
        assert_eq!(m.files(18, [fd, p, 1, PAGE - 1, 0, 0]), Ok(1));
        let at = m.mmap([0, PAGE, 3, 1, fd, 0]).unwrap();
        assert_eq!(m.files(72, [fd, 1033, WRITE | SEAL, 0, 0, 0]), Err(16));
        assert_eq!(m.files(72, [fd, 1033, FUTURE_WRITE, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(1, [duplicate, p, 1, 0, 0, 0]), Err(1));
        assert_eq!(m.mmap([0, PAGE, 3, 1, duplicate, 0]), Err(1));
        let ro = m.mmap([0, PAGE, 1, 1, fd, 0]).unwrap();
        assert_eq!(m.vm.protect(ro, PAGE, 3), Err(13));
        m.vm.write(at, b"x").unwrap();
        assert_eq!(m.vm.read(ro, 1).unwrap(), b"x");
        m.vm.release(at, PAGE).unwrap();
        assert_eq!(m.files(72, [fd, 1033, WRITE | SEAL, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(72, [fd, 1033, SHRINK, 0, 0, 0]), Err(1));
        let private = m.mmap([0, PAGE, 3, 2, fd, 0]).unwrap();
        assert_eq!(m.vm.protect(private, PAGE, 7), Err(13));
        assert_eq!(m.mmap([0, PAGE, 5, 1, fd, 0]), Err(1));
        assert_eq!(m.files(91, [fd, 0o700, 0, 0, 0, 0]), Err(1));
    }

    #[test]
    fn parked_writer_prevents_sealing_until_its_last_mapping_goes_away() {
        let mut store = Store::new();
        let (mut m, p) = machine(&mut store);
        let fd = m.memfd_create(p, ALLOW_SEALING).unwrap();
        m.files(77, [fd, PAGE, 0, 0, 0, 0]).unwrap();
        let page = m.mmap([0, PAGE, 3, 1, fd, 0]).unwrap();
        let mut regs = crate::runtime::Registers::default();
        regs.rax = m.fork_process(&regs, [17, 0, 0, 0, 0, 0]).unwrap();
        m.rotate(&mut regs, false).unwrap();
        m.vm.release(page, PAGE).unwrap();
        assert_eq!(m.files(72, [fd, 1033, WRITE, 0, 0, 0]), Err(16));
        m.rotate(&mut regs, true).unwrap();
        m.vm.release(page, PAGE).unwrap();
        m.rotate(&mut regs, true).unwrap();
        assert_eq!(m.files(72, [fd, 1033, WRITE, 0, 0, 0]), Ok(0));
        m.rotate(&mut regs, true).unwrap();
        assert_eq!(m.files(1, [fd, p, 1, 0, 0, 0]), Err(1));
    }

    #[test]
    fn rejects_unknown_flags_oversized_names_and_unavailable_fds_without_leaks() {
        let mut store = Store::new();
        let (mut m, p) = machine(&mut store);
        let files = m.fs.files.len();
        for flags in [4, 16, 0x8000] {
            assert_eq!(m.memfd_create(p, flags), Err(22));
        }
        assert_eq!(m.memfd_create(0, 0), Err(14));
        assert_eq!(m.memfd_seals(-1, 1033, WRITE), Err(9));
        assert_eq!(m.memfd_seals(1, 1034, 0), Err(22));
        m.vm.write(p, &[b'a'; 250]).unwrap();
        assert_eq!(m.memfd_create(p, 0), Err(22));
        m.vm.write(p + 249, &[0]).unwrap();
        m.limits[7].0 = 3;
        assert_eq!(m.memfd_create(p, 0), Err(24));
        assert_eq!(m.fs.files.len(), files);
    }
}
