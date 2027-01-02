//! fsync and fdatasync use the open file description. A pathname
//! alone does not imply a data stream or a sync method.
use super::{Machine, Result, desktop, store};

impl Machine<'_> {
    pub(super) fn sync_file(&mut self, fd: i32) -> Result<u64> {
        let desc = self.fd(fd)?;
        if desc.status() & 0x20_0000 != 0 {
            return Err(9);
        }
        if let Some(file) = desc.desktop.clone() {
            return file.flush(self.desktop_files.as_mut().ok_or(9)?)
                .map(|_| 0).map_err(desktop::errno);
        }
        let path = desc.current_path();
        if desc.proc_data.is_some() || desc.audio.is_some() || desc.console()
            || store::is_kernel_tree(&path)
            || matches!(path.as_ref(), "/dev/zero" | "/dev/null" | "/dev/random" | "/dev/urandom")
        {
            return Err(22);
        }
        // The private overlay is already shared by all branches. Follow
        // its live backing even when a cache file was renamed or unlinked.
        if self.fs.has_file(&path) || self.fs.dirs.contains(path.as_ref()) {
            Ok(0)
        } else {
            Err(22)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Machine;
    use crate::runtime::{Registers, Store};

    const PATH: u64 = 0x20_0000;
    const DIRECTORY: u64 = 0x1_0000;

    fn open(m: &mut Machine<'_>, p: u64, name: &[u8], flags: u64) -> u64 {
        m.vm.write(p, name).unwrap();
        m.files(2, [p, flags, 0o600, 0, 0, 0]).unwrap()
    }

    fn check(m: &mut Machine<'_>, fd: u64, expected: Result<u64, i32>) {
        for number in [74, 75] {
            let mut regs = Registers { rax: number, ..Default::default() };
            assert_eq!(m.syscall(&mut regs, [fd, 0, 0, 0, 0, 0]), expected, "syscall {number}");
        }
    }

    #[test]
    fn path_only_descriptions_cannot_sync_the_file_or_directory() {
        let mut fs = Store::new();
        fs.mkdir_all("/home/.config/example/logs");
        fs.insert("/home/.config/example/logs/start", [1].to_vec());
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        for (name, flags) in [
            (b"/home/.config/example/logs/start\0".as_slice(), PATH),
            (b"/home/.config/example/logs\0", PATH | DIRECTORY),
            (b"/dev/null\0", PATH),
        ] {
            let fd = open(&mut m, p, name, flags);
            check(&mut m, fd, Err(9));
        }
        check(&mut m, u64::MAX, Err(9));
    }

    #[test]
    fn a_named_device_or_proc_snapshot_is_not_a_syncable_cache_file() {
        let mut fs = Store::new();
        fs.insert("/proc/meminfo", [1].to_vec());
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        for name in [
            b"/dev/null\0".as_slice(), b"/dev/zero\0", b"/dev/random\0", b"/dev/urandom\0",
            b"/proc\0", b"/proc/self/status\0", b"/proc/meminfo\0",
        ] {
            let fd = open(&mut m, p, name, 0);
            check(&mut m, fd, Err(22));
        }
        let mut regs = Registers { rax: 22, ..Default::default() };
        m.syscall(&mut regs, [p, 0, 0, 0, 0, 0]).unwrap();
        let first = m.vm.word(p).unwrap() as u32;
        check(&mut m, u64::from(first), Err(22));
    }

    #[test]
    fn sync_preserves_anonymous_renamed_and_unlinked_file_identity() {
        let mut fs = Store::new();
        fs.mkdir_all("/home/.config/example/logs");
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let dir = open(&mut m, p, b"/home/.config/example/logs\0", DIRECTORY);
        check(&mut m, dir, Ok(0));
        let fd = open(&mut m, p, b"/home/.config/example/logs/start\0", 2 | 64 | 512);
        m.vm.write(p + 64, b"/home/.config/example/logs/latest\0").unwrap();
        m.vm.write(p + 128, b"data\0").unwrap();
        assert_eq!(m.files(1, [fd, p + 128, 4, 0, 0, 0]), Ok(4));
        check(&mut m, fd, Ok(0));
        assert_eq!(m.files(82, [p, p + 64, 0, 0, 0, 0]), Ok(0));
        check(&mut m, fd, Ok(0));
        assert_eq!(m.files(87, [p + 64, 0, 0, 0, 0, 0]), Ok(0));
        check(&mut m, fd, Ok(0));
        assert_eq!(m.files(8, [fd, 0, 1, 0, 0, 0]), Ok(4));
        let anonymous = m.files(319, [p + 128, 0, 0, 0, 0, 0]).unwrap();
        check(&mut m, anonymous, Ok(0));
        let shared = open(&mut m, p, b"/dev/shm/shared\0", 2 | 64);
        check(&mut m, shared, Ok(0));
    }
}
