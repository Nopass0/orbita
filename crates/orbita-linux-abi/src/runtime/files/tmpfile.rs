//! Anonymous temporary files use the private inode table. A path is
//! published only by a successful linkat, never by open or close.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use super::{Descriptor, Machine, Result, lookup, timestamps};
use alloc::rc::Rc;

const ANONYMOUS: u64 = 0x40_0000;
const ONLY_PATH: u64 = 0x20_0000;
const EXCLUSIVE: u64 = 0x80;
const LARGE_FILE: u64 = 0x8000;
const NOFOLLOW: u64 = 0x2_0000;

pub(super) fn request(flags: u64) -> Result<bool> {
    if flags & (ANONYMOUS | ONLY_PATH) != ANONYMOUS {
        return Ok(false);
    }
    if flags & (lookup::DIRECTORY | 64) != lookup::DIRECTORY || !matches!(flags & 3, 1 | 2) {
        return Err(22);
    }
    Ok(true)
}

impl Descriptor {
    pub(in crate::runtime) fn temporary(&self) -> bool {
        self.status() & (ANONYMOUS | lookup::DIRECTORY) == ANONYMOUS | lookup::DIRECTORY
    }
}

impl Machine<'_> {
    pub(in crate::runtime) fn private_data_fd(&self, fd: i32) -> bool {
        self.fds.get(&fd).is_some_and(|d| d.memfd.is_some() || d.temporary())
    }

    pub(super) fn open_temporary(
        &mut self, path: &str, directory: &str, raw: &str, flags: u64, mode: u64,
    ) -> Result<u64> {
        if self.fs.immutable_path(directory) {
            return Err(13);
        }
        if flags & NOFOLLOW != 0 && !lookup::directory_suffix(raw)
            && self.fs.links.contains_key(&self.unfollowed(path)?)
        {
            return Err(20);
        }
        // Check search permission on the complete parent chain, then
        // require write and search on the actual directory.
        for (end, _) in directory.match_indices('/') {
            self.check_owner(&directory[..end.max(1)], 1)?;
        }
        self.check_owner(directory, 3)?;
        let number = self.free_fd(0)?;
        let (key, lease) = self.locks.temporary(flags & EXCLUSIVE == 0);
        let inode = self.locks.inode(&key);
        let display = format!("{}/#{inode}", directory.trim_end_matches('/'));
        let mut desc = Descriptor::new(display, 0, (flags & !(EXCLUSIVE | 512)) | LARGE_FILE);
        desc.lock = Some(lease);
        // A private scratch inode never grants execution. Its display
        // name cannot be looked up and must not generate a creation event.
        self.fs.modes.insert(key.clone(), self.family.mode(mode) & !0o111);
        self.fs.times.insert(key.clone(), [timestamps::now(); 3]);
        self.fs.files.insert(key, Rc::new(Vec::new().into()));
        self.fds.insert(number, desc);
        Ok(number as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{CLOEXEC, CWD, Machine};
    use crate::store::Store;
    #[cfg(not(feature = "tools"))]
    use crate::prelude::*;

    const TMP: u64 = 0x41_0000;
    const EMPTY: u64 = 0x1000;
    const AT: u64 = CWD as u64;

    fn setup(m: &mut Machine<'_>) -> u64 {
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"/tmp\0").unwrap();
        m.vm.write(p + 64, b"/tmp/report\0").unwrap();
        m.vm.write(p + 128, b"private\0").unwrap();
        p
    }

    fn links(m: &mut Machine<'_>, fd: u64, target: u64) -> (u64, u64) {
        m.files(5, [fd, target, 0, 0, 0, 0]).unwrap();
        (m.vm.word(target + 8).unwrap(), m.vm.word(target + 16).unwrap())
    }

    #[test]
    fn unnamed_cache_uses_an_inode_with_no_name_and_a_shared_file_offset() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = setup(&mut m);
        m.files(95, [0o027, 0, 0, 0, 0, 0]).unwrap();
        let fd = m.files(257, [AT, p, TMP | 2 | CLOEXEC, 0o666, 0, 0]).unwrap();
        let (id, count) = links(&mut m, fd, p + 512);
        assert_eq!(count, 0);
        assert_eq!(m.vm.word(p + 536).unwrap() & 0o177777, 0o100640);
        assert_eq!(m.files(72, [fd, 1, 0, 0, 0, 0]), Ok(1));
        assert_eq!(m.files(72, [fd, 3, 0, 0, 0, 0]), Ok(TMP | 2 | 0x8000));
        let display = format!("/tmp/#{id}");
        assert!(!m.fs.has_file(&display));
        m.vm.write(p + 256, format!("/proc/self/fd/{fd}\0").as_bytes()).unwrap();
        let len = m.files(89, [p + 256, p + 512, 128, 0, 0, 0]).unwrap();
        assert_eq!(m.vm.read(p + 512, len as usize).unwrap(), format!("{display} (deleted)").as_bytes());
        let alias = m.files(32, [fd, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(1, [fd, p + 128, 7, 0, 0, 0]), Ok(7));
        assert_eq!(m.files(8, [alias, 0, 1, 0, 0, 0]), Ok(7));
        assert_eq!(m.files(74, [alias, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(91, [alias, 0o700, 0, 0, 0, 0]), Err(1));
        assert_eq!(m.mmap([0, 4096, 5, 2, fd, 0]), Err(1));
        let mapped = m.mmap([0, 4096, 1, 2, fd, 0]).unwrap();
        assert_eq!(m.vm.read(mapped, 7).unwrap(), b"private");
        assert_eq!(m.vm.protect(mapped, 4096, 5), Err(13));
        let key = m.fd(fd as i32).unwrap().current_path().into_owned();
        assert!(key.starts_with('\0'));
        m.files(3, [fd, 0, 0, 0, 0, 0]).unwrap();
        assert!(m.fs.has_file(&key));
        assert_eq!(links(&mut m, alias, p + 512), (id, 0));
        m.files(3, [alias, 0, 0, 0, 0, 0]).unwrap();
        assert!(!m.fs.has_file(&key));
        assert_eq!(m.vm.read(mapped, 7).unwrap(), b"private");
    }

    #[test]
    fn publishing_is_atomic_and_cannot_be_repeated_after_the_last_unlink() {
        let mut fs = Store::new();
        fs.insert("/tmp/busy", b"old".to_vec());
        let mut m = Machine::new(&mut fs, false);
        let p = setup(&mut m);
        m.vm.write(p + 256, b"/tmp/busy\0").unwrap();
        for excl in [0, 128] {
            let fd = m.files(2, [p, TMP | 2 | excl, 0o600, 0, 0, 0]).unwrap();
            assert_eq!(m.files(1, [fd, p + 128, 7, 0, 0, 0]), Ok(7));
            let (inode, count) = links(&mut m, fd, p + 512);
            assert_eq!(count, 0);
            let alias = m.files(32, [fd, 0, 0, 0, 0, 0]).unwrap();
            m.files(3, [fd, 0, 0, 0, 0, 0]).unwrap();
            assert_eq!(m.files(265, [alias, p + 192, AT, p + 256, EMPTY, 0]), Err(17));
            assert_eq!(m.fs.file("/tmp/busy").unwrap().as_slice(), b"old");
            let publish = [alias, p + 192, AT, p + 64, EMPTY, 0];
            if excl == 0 {
                assert_eq!(m.files(265, publish), Ok(0));
                assert_eq!(links(&mut m, alias, p + 512), (inode, 1));
                assert_eq!(m.fs.file("/tmp/report").unwrap().as_slice(), b"private");
                assert_eq!(m.files(87, [p + 64, 0, 0, 0, 0, 0]), Ok(0));
                assert_eq!(links(&mut m, alias, p + 512), (inode, 0));
            }
            assert_eq!(m.files(265, publish), Err(2));
            assert!(!m.fs.has_file("/tmp/report"));
            assert_eq!(m.files(17, [alias, p + 512, 7, 0, 0, 0]), Ok(7));
            assert_eq!(m.vm.read(p + 512, 7).unwrap(), b"private");
        }
    }

    #[test]
    fn tmpfile_requires_a_writable_directory_and_valid_access_flags() {
        let mut fs = Store::new();
        fs.insert("/tmp/item", b"regular".to_vec());
        fs.links.insert("/tmp/link".into(), "/tmp".into());
        fs.mkdir_all("/tmp/readonly");
        fs.modes.insert("/tmp/readonly".into(), 0o500);
        let mut m = Machine::new(&mut fs, false);
        let p = setup(&mut m);
        let start = m.fds.len();
        for (target, flags, error) in [
            ("/tmp", TMP, 22),
            ("/tmp", TMP | 2 | 64, 22),
            ("/tmp", 0x40_0000 | 2, 22),
            ("/tmp/missing", TMP | 2, 2),
            ("/tmp/item", TMP | 2, 20),
            ("/tmp/link", TMP | 2 | 0x20000, 20),
            ("/tmp/readonly", TMP | 2, 13),
            ("/proc", TMP | 2, 13),
        ] {
            m.vm.write(p, format!("{target}\0").as_bytes()).unwrap();
            assert_eq!(m.files(257, [AT, p, flags, 0o600, 0, 0]), Err(error), "{target} {flags:x}");
            assert_eq!(m.fds.len(), start);
        }
        assert!(!m.fs.files.keys().any(|name| name.starts_with('\0')));
        m.vm.write(p, b"/tmp/link\0").unwrap();
        let dir = m.files(2, [p, TMP | 0x20_0000, 0, 0, 0, 0]).unwrap();
        m.vm.write(p, b".\0").unwrap();
        let file = m.files(257, [dir, p, TMP | 1, 0o600, 0, 0]).unwrap();
        assert_eq!(m.files(0, [file, p + 512, 1, 0, 0, 0]), Err(9));
        assert_eq!(m.files(1, [file, p + 128, 7, 0, 0, 0]), Ok(7));
    }
}
