//! Final-component symlinks in the mutable process tree. O_NOFOLLOW
//! applies to the leaf only, after resolving any parent links.
use super::{CLOEXEC, Descriptor, Machine, Result, lookup};
use alloc::string::String;

const PATH: u64 = 0x20_0000;
const NOFOLLOW: u64 = 0x2_0000;

impl Descriptor {
    pub(super) fn may_be_link(&self) -> bool {
        self.status() & (PATH | NOFOLLOW) == (PATH | NOFOLLOW)
    }
}

impl Machine<'_> {
    pub(super) fn private_link(
        &self, path: &str, raw: &str, flags: u64,
    ) -> Result<Option<String>> {
        // Keep the existing namespace and authorization logic for external
        // mounts, sealed resources and process-specific kernel objects.
        let exclusive = flags & (PATH | 192) == 192;
        if flags & NOFOLLOW == 0 && !exclusive || lookup::directory_suffix(raw)
            || self.family.root_owner().is_some() || self.fs.links.is_empty()
            || self.fs.immutable_path(path) || self.desktop_path(path)
        {
            return Ok(None);
        }
        let leaf = self.unfollowed(path)?;
        if !self.fs.links.contains_key(&leaf)
            || self.fs.immutable_path(&leaf) || self.desktop_path(&leaf)
        {
            return Ok(None);
        }
        for (end, _) in leaf.match_indices('/') {
            self.check_owner(&leaf[..end.max(1)], 1)?;
        }
        Ok(Some(leaf))
    }

    pub(super) fn open_link(&mut self, leaf: String, flags: u64) -> Result<u64> {
        if flags & PATH == 0 && flags & 192 == 192 {
            return Err(17);
        }
        if flags & lookup::DIRECTORY != 0 {
            return Err(20);
        }
        if flags & PATH == 0 {
            return Err(40);
        }
        let fd = self.free_fd(0)?;
        let mut desc = Descriptor::new(leaf, 0, flags & (PATH | NOFOLLOW | CLOEXEC));
        desc.lock = Some(self.locks.open(&desc.path));
        self.fds.insert(fd, desc);
        Ok(fd as u64)
    }

    pub(super) fn held_link(&self, dir: i32, key: &str) -> bool {
        self.fds.get(&dir).is_some_and(Descriptor::may_be_link)
            && self.fs.links.contains_key(key)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{CLOEXEC, Machine, lookup};
    use crate::store::Store;

    const LINK: u64 = 0x2_0000;
    const PATH: u64 = 0x20_0000;

    fn setup(fs: &mut Store, target: &str) {
        fs.insert("/tmp/dst", b"unchanged".to_vec());
        fs.mkdir_all("/tmp/folder");
        fs.links.insert("/tmp/test".into(), target.into());
    }

    #[test]
    fn final_nofollow_never_opens_the_referent_or_creates_a_dangling_target() {
        for target in ["dst", "folder", "missing", "test"] {
            let mut fs = Store::new();
            setup(&mut fs, target);
            let mut m = Machine::new(&mut fs, false);
            let p = m.vm.allocate(4096, 4096, 3).unwrap();
            m.vm.write(p, b"/tmp/test\0").unwrap();
            for (extra, error) in [
                (0, 40), (lookup::DIRECTORY, 20), (PATH | lookup::DIRECTORY, 20),
                (64 | 128, 17), (64 | 2, 40), (512 | 2, 40),
            ] {
                assert_eq!(m.files(2, [p, LINK | extra, 0o600, 0, 0, 0]), Err(error), "{target}");
            }
            assert_eq!(m.files(2, [p, 64 | 128, 0o600, 0, 0, 0]), Err(17));
            assert!(!m.fs.has_file("/tmp/missing"));
            assert_eq!(m.fs.file("/tmp/dst").unwrap().as_slice(), b"unchanged");
            if target == "folder" {
                m.vm.write(p, b"/tmp/test/\0").unwrap();
                let d = m.files(2, [p, LINK | lookup::DIRECTORY, 0, 0, 0, 0]).unwrap();
                assert_eq!(m.files(81, [d, 0, 0, 0, 0, 0]), Ok(0));
            }
        }
    }

    #[test]
    fn path_nofollow_pins_link_identity_through_rename_unlink_and_name_reuse() {
        for target in ["dst", "folder", "missing", "test"] {
            let mut fs = Store::new();
            setup(&mut fs, target);
            let mut m = Machine::new(&mut fs, false);
            let p = m.vm.allocate(4096, 4096, 3).unwrap();
            let (empty, out, buf) = (p + 128, p + 256, p + 512);
            m.vm.write(p, b"/tmp/test\0").unwrap();
            m.vm.write(p + 64, b"/tmp/moved\0").unwrap();
            m.files(6, [p, out, 0, 0, 0, 0]).unwrap();
            let inode = m.vm.word(out + 8).unwrap();
            let fd = m.files(2, [p, PATH | LINK | CLOEXEC, 0, 0, 0, 0]).unwrap();
            assert_eq!(m.files(5, [fd, out, 0, 0, 0, 0]), Ok(0));
            assert_eq!(m.vm.word(out + 8).unwrap(), inode);
            assert_eq!(m.vm.word(out + 24).unwrap() & 0o170000, 0o120000);
            assert_eq!(m.vm.word(out + 48).unwrap(), target.len() as u64);
            assert_eq!(m.files(81, [fd, 0, 0, 0, 0, 0]), Err(20));
            assert_eq!(m.files(267, [fd, empty, buf, 2, 0, 0]), Ok(2));
            assert_eq!(m.vm.read(buf, 2).unwrap(), &target.as_bytes()[..2]);
            m.files(82, [p, p + 64, 0, 0, 0, 0]).unwrap();
            let alias = m.files(32, [fd, 0, 0, 0, 0, 0]).unwrap();
            m.files(3, [fd, 0, 0, 0, 0, 0]).unwrap();
            assert_eq!(m.files(87, [p + 64, 0, 0, 0, 0, 0]), Ok(0));
            m.fs.links.insert("/tmp/moved".into(), "another".into());
            let key = m.fd(alias as i32).unwrap().current_path().into_owned();
            assert!(key.starts_with('\0'));
            assert_eq!(m.files(267, [alias, empty, buf, 64, 0, 0]), Ok(target.len() as u64));
            assert_eq!(m.vm.read(buf, target.len()).unwrap(), target.as_bytes());
            assert_eq!(m.files(262, [alias, empty, out, 0x1000, 0, 0]), Ok(0));
            assert_eq!(m.vm.word(out + 8).unwrap(), inode);
            assert_eq!(m.vm.word(out + 16).unwrap(), 0);
            assert_eq!(m.files(3, [alias, 0, 0, 0, 0, 0]), Ok(0));
            assert!(!m.fs.links.contains_key(&key));
            assert_eq!(m.fs.links.get("/tmp/moved").unwrap(), "another");
        }
    }

    #[test]
    fn empty_path_operates_on_the_link_without_touching_the_file() {
        let mut fs = Store::new();
        setup(&mut fs, "dst");
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"/tmp/test\0").unwrap();
        let fd = m.files(2, [p, PATH | LINK, 0, 0, 0, 0]).unwrap();
        let (empty, when, out) = (p + 64, p + 128, p + 256);
        for (i, time) in [45, 60, 51, 90].into_iter().enumerate() {
            m.vm.put(when + i as u64 * 8, time).unwrap();
        }
        assert_eq!(m.files(280, [fd, 0, when, 0, 0, 0]), Err(9));
        assert_eq!(m.files(280, [fd, empty, when, 0x1000, 0, 0]), Ok(0));
        assert_eq!(m.files(439, [fd, empty, 7, 0x1000, 0, 0]), Ok(0));
        assert_eq!(m.files(332, [fd, empty, 0x1000, 0x7ff, out, 0]), Ok(0));
        assert_eq!(m.vm.word(out + 112).unwrap(), 51);
        assert_eq!(m.fs.times["/tmp/test"][1], [51, 90]);
        assert!(!m.fs.times.contains_key("/tmp/dst"));
        m.vm.write(p + 512, b"/tmp/other\0").unwrap();
        assert_eq!(m.files(265, [fd, empty, (-100i64) as u64, p + 512, 0x1400, 0]), Err(95));
        assert!(!m.fs.has_file("/tmp/other"));
    }
}
