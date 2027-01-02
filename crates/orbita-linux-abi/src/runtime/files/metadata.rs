//! x86-64 statx. Translate the same private inode snapshot as stat and
//! fstat in kernel memory, with one checked write of the entire result.
use super::{CWD, Machine, Result};
use alloc::string::String;

mod handle;

const NOFOLLOW: u32 = 0x100;
const NO_AUTOMOUNT: u32 = 0x800;
const EMPTY: u32 = 0x1000;
const SYNC: u32 = 0x6000;
const BASIC: u32 = 0x7ff;

const MOUNT: u32 = 0x1000;
const UNIQUE_MOUNT: u32 = 0x4000;

// The private tree and the bound desktop volume each occupy one fixed
// mount for the lifetime of this family. Their device tags are 1 and 2.
// Keep the 64-bit mount namespace distinct without exporting a volume UUID.
fn mount_id(stat: &[u8; 144], unique: bool) -> [u8; 8] {
    let mut id = [0; 8];
    id[..4].copy_from_slice(&stat[..4]);
    id[4] = u8::from(unique);
    id
}

fn expanded(stat: &[u8; 144], mask: u32) -> [u8; 256] {
    let mut out = [0; 256];
    // The two mount values share one field. Linux gives the unique ID
    // priority when both are requested. Birth time remains unavailable.
    let mount = if mask & UNIQUE_MOUNT != 0 { UNIQUE_MOUNT } else { mask & MOUNT };
    if mount != 0 {
        out[144..152].copy_from_slice(&mount_id(stat, mount == UNIQUE_MOUNT));
    }
    out[..4].copy_from_slice(&(BASIC | mount).to_le_bytes());
    for (dst, src, size) in [
        (4, 56, 4),
        (16, 16, 4),
        (20, 28, 4),
        (24, 32, 4),
        (28, 24, 2),
        (32, 8, 8),
        (40, 48, 8),
        (48, 64, 8),
        (64, 72, 12),
        (96, 104, 12),
        (112, 88, 12),
        // The private tree has one device with major 0 and minor 1.
        (140, 0, 4),
    ] {
        out[dst..dst + size].copy_from_slice(&stat[src..src + size]);
    }
    out
}

/// Linux statfs64 for the private tmpfs. Anonymous memory and file data
/// share the underlying pool with the desktop. Free space is a snapshot,
/// not a reservation. Inode availability has no separate fixed quota.
#[cfg(not(feature = "tools"))]
fn volume(total: usize, available: usize) -> [u8; 120] {
    let mut out = [0; 120];
    let free = available.min(total) as u64 / 4096;
    for (at, value) in [
        (0, 0x0102_1994u64), // TMPFS_MAGIC
        (8, 4096),
        (16, total as u64 / 4096),
        (24, free),
        (32, free),
        (56, 1),
        (64, 4095),
        (72, 4096),
        (80, 0x22), // ST_VALID | ST_NOSUID
    ] {
        out[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
    out
}

impl Machine<'_> {
    #[cfg(not(feature = "tools"))]
    pub(super) fn statfs(&mut self, n: u64, file: u64, dst: u64) -> Result<u64> {
        let desktop = if n == 137 {
            let name = self.vm.string(file)?;
            if name.is_empty() {
                return Err(2);
            }
            self.stat_record(CWD, &name, true)?[..8] == 2u64.to_le_bytes()
        } else if let Some(desc) = &self.fd(file as i32)?.desktop {
            desc.stat(self.desktop_files.as_ref().ok_or(9)?).map_err(super::desktop::errno)?;
            true
        } else {
            false
        };
        if desktop {
            let stats = self.desktop_files.as_ref().ok_or(9)?.space();
            let mut record = [0; 120];
            for (at, value) in [
                (0, 0x4f52_4246u64), // ORBF
                (8, u64::from(stats.block_size.0)),
                (16, stats.total_blocks),
                (24, stats.free_blocks),
                (32, stats.free_blocks),
                (56, 2),
                (64, 255),
                (72, u64::from(stats.block_size.0)),
                (80, 0x2e), // ST_VALID | ST_NOEXEC | ST_NODEV | ST_NOSUID
            ] {
                record[at..at + 8].copy_from_slice(&value.to_le_bytes());
            }
            self.vm.write(dst, &record)?;
            return Ok(0);
        }
        let info = crate::kernel::services().ok_or(38)?;
        let bytes = volume(info.heap_bytes, (info.free_heap)());
        self.vm.write(dst, &bytes)?;
        Ok(0)
    }

    // Only AT_EMPTY_PATH permits an empty name to select a descriptor.
    // Keep an empty name for fds so stat_record can see any pinned snapshot.
    pub(super) fn at_name(&self, fd: i32, path: u64, flags: u32) -> Result<String> {
        let name = if path == 0 && flags & EMPTY != 0 {
            String::new()
        } else {
            self.vm.string(path)?
        };
        if !name.is_empty() {
            return Ok(name);
        }
        if flags & EMPTY == 0 {
            return Err(2);
        }
        Ok(if fd == CWD { self.cwd.clone() } else { name })
    }

    pub(super) fn stat_at(&mut self, fd: i32, path: u64, flags: u32, dst: u64) -> Result<u64> {
        if flags & !(NOFOLLOW | NO_AUTOMOUNT | EMPTY) != 0 {
            return Err(22);
        }
        let name = self.at_name(fd, path, flags)?;
        self.stat(fd, &name, dst, flags & NOFOLLOW == 0)
    }

    pub(super) fn statx(
        &mut self,
        fd: i32,
        path: u64,
        flags: u32,
        mask: u32,
        dst: u64,
    ) -> Result<u64> {
        if flags & !(NOFOLLOW | NO_AUTOMOUNT | EMPTY | SYNC) != 0
            || flags & SYNC == SYNC
            || mask & (1 << 31) != 0
        {
            return Err(22);
        }
        let name = self.at_name(fd, path, flags)?;
        // AT_EMPTY_PATH may have supplied the current directory instead of a name.
        #[cfg(all(feature = "source-key-proof", feature = "source-origin",
                  not(any(feature = "tools", target_os = "orbita"))))]
        if flags & EMPTY == 0 {
            self.tail.probes.select(&name);
        }
        let stat = self.stat_record(fd, &name, flags & NOFOLLOW == 0)?;
        self.vm.write(dst, &expanded(&stat, mask))?;
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(not(feature = "tools"))]
    use crate::prelude::*;
    use crate::store::Store;

    #[test]
    fn an_empty_name_is_not_an_implicit_descriptor_lookup() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let out = p + 256;
        m.vm.write(p, b"/etc/hosts\0").unwrap();
        let fd = m.files(2, [p, 0, 0, 0, 0, 0]).unwrap();
        m.vm.write(p, b"\0").unwrap();
        m.vm.write(out, &[0xaa; 256]).unwrap();
        for (call, args) in [
            (4, [p, out, 0, 0, 0, 0]),
            (6, [p, out, 0, 0, 0, 0]),
            (21, [p, 0, 0, 0, 0, 0]),
            (80, [p, 0, 0, 0, 0, 0]),
            (262, [fd, p, out, 0, 0, 0]),
            (262, [u64::MAX, p, out, NOFOLLOW as u64, 0, 0]),
            (269, [fd, p, 0, 0, 0, 0]),
            (332, [fd, p, 0, 0, out, 0]),
            (439, [fd, p, 0, 0, 0, 0]),
        ] {
            assert_eq!(m.files(call, args), Err(2), "syscall {call}");
        }
        assert_eq!(m.files(262, [fd, 0, out, 0, 0, 0]), Err(14));
        assert_eq!(m.files(262, [fd, p, out, 0x400, 0, 0]), Err(22));
        assert_eq!(m.files(262, [u64::MAX, p, out, EMPTY as u64, 0, 0]), Err(9));
        assert_eq!(m.vm.read(out, 256).unwrap(), [0xaa; 256]);
    }

    #[test]
    fn empty_path_describes_the_fd_or_cwd_consistently() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let out = p + 256;
        m.vm.write(p, b"/etc/hosts\0").unwrap();
        let fd = m.files(2, [p, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(5, [fd, out, 0, 0, 0, 0]), Ok(0));
        let inode = m.vm.word(out + 8).unwrap();
        m.vm.write(p, b".\0").unwrap();
        assert_eq!(m.files(4, [p, out, 0, 0, 0, 0]), Ok(0));
        let cwd_inode = m.vm.word(out + 8).unwrap();
        assert_ne!(inode, cwd_inode);
        let flags = (EMPTY | NO_AUTOMOUNT) as u64;
        for (dir, expected) in [(fd, inode), (CWD as u64, cwd_inode)] {
            for path in [p + 1, 0] {
                assert_eq!(m.files(262, [dir, path, out, flags, 0, 0]), Ok(0));
                assert_eq!(m.vm.word(out + 8), Ok(expected));
                assert_eq!(m.files(332, [dir, path, flags, 0, out, 0]), Ok(0));
                assert_eq!(m.vm.word(out + 32), Ok(expected));
                let access = if path == 0 { Err(14) } else { Ok(0) };
                assert_eq!(m.files(439, [dir, path, 0, EMPTY as u64, 0, 0]), access);
            }
        }
    }

    #[test]
    fn wayland_parent_and_socket_are_distinct_from_an_absent_display() {
        let mut fs = Store::new();
        let mut env = crate::runtime::environment(&mut fs);
        let mut m = Machine::new(&mut fs, false);
        m.start_display(&mut env).unwrap();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let out = p + 256;
        m.vm.write(p, b"/run/user/1000/\0").unwrap();
        let dir = m.files(2, [p, 0x10000, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(262, [dir, 0, out, EMPTY as u64, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(out + 24).unwrap() & 0o170777, 0o40700);
        for (path, errno) in [("wayland-1", 2), ("wayland-0", 20), ("wayland-0/sub", 20)] {
            m.vm.write(p, format!("{path}\0").as_bytes()).unwrap();
            assert_eq!(m.files(257, [dir, p, 0x10000, 0, 0, 0]), Err(errno));
        }
        m.vm.write(p, b"wayland-0\0").unwrap();
        assert_eq!(m.files(262, [dir, p, out, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(out + 24).unwrap() & 0o170000, 0o140000);
        let inode = m.vm.word(out + 8).unwrap();
        assert_eq!(m.files(332, [dir, p, 0, BASIC as u64, out, 0]), Ok(0));
        assert_eq!(m.vm.word(out + 32), Ok(inode));
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn statfs_reports_only_the_ram_pool_and_checks_paths_before_a_write() {
        let data = volume(32 * 4096, 8 * 4096 + 37);
        let value = |i: usize| u64::from_le_bytes(data[i..i + 8].try_into().unwrap());
        assert_eq!(value(0), 0x0102_1994);
        assert_eq!(value(16), 32);
        assert_eq!(value(24), 8);
        assert_eq!(value(32), 8);
        assert_eq!(&data[88..], &[0; 32]);
        assert_eq!(volume(4096, usize::MAX), volume(4096, 4096));
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let at = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(at, b"/missing\0").unwrap();
        assert_eq!(m.statfs(137, at, at), Err(2));
        assert_eq!(m.statfs(138, u64::MAX, at), Err(9));
        assert_eq!(m.vm.string(at).unwrap(), "/missing");
    }

    #[test]
    fn statx_describes_the_same_file_links_and_timestamps_as_stat() {
        let mut fs = Store::new();
        fs.insert("/data/a", vec![7; 513]);
        fs.links.insert("/b".into(), "/data/a".into());
        fs.times.insert("/data/a".into(), [[2, 3], [4, 5], [6, 7]]);
        let mut m = Machine::new(&mut fs, false);
        let at = m.vm.allocate(4096, 4096, 3).unwrap();
        let dst = at + 512;
        m.vm.write(at, b"/b\0").unwrap();
        let call = [u64::MAX, at, NO_AUTOMOUNT as u64, 0xfff, dst, 0];
        assert_eq!(m.files(332, call), Ok(0));
        m.stat(CWD, "/data/a", at + 1024, true).unwrap();
        let bytes = m.vm.read(dst, 256).unwrap();
        assert_eq!(m.vm.word(dst + 32), m.vm.word(at + 1032));
        assert_eq!(m.vm.word(dst + 40), Ok(513));
        assert_eq!(m.vm.word(dst + 48), Ok(2));
        assert_eq!(m.vm.word(dst + 64), Ok(2));
        assert_eq!(m.vm.word(dst + 96), Ok(6));
        assert_eq!(m.vm.word(dst + 112), Ok(4));
        assert_eq!(m.vm.word(dst + 120), Ok(5));
        assert_eq!(&bytes[..4], &BASIC.to_le_bytes());
        assert_eq!(&bytes[28..30], &0o100755u16.to_le_bytes());
        assert_eq!(&bytes[80..96], &[0; 16]);
        assert_eq!(&bytes[144..], &[0; 112]);
        assert_eq!(m.statx(CWD, at, NOFOLLOW, 0, dst), Ok(0));
        assert_eq!(m.vm.word(dst + 40), Ok(7));
        assert_eq!(m.vm.read(dst + 28, 2).unwrap(), 0o120777u16.to_le_bytes());
    }

    #[test]
    fn empty_path_sync_flags_and_cross_page_output_follow_linux_errors() {
        let mut fs = Store::new();
        fs.insert("/a", vec![42]);
        let mut m = Machine::new(&mut fs, false);
        let at = m.vm.allocate(4096, 4096, 3).unwrap();
        let dst = at + 64;
        m.vm.write(at, b"/a\0").unwrap();
        let fd = m.files(2, [at, 0, 0, 0, 0, 0]).unwrap() as i32;
        assert_eq!(m.statx(fd, at + 2, 0, 0, dst), Err(2));
        assert_eq!(m.statx(fd, 0, EMPTY, BASIC, dst), Ok(0));
        assert_eq!(m.vm.word(dst + 40), Ok(1));
        assert_eq!(m.statx(CWD, at + 2, EMPTY, BASIC, dst), Ok(0));
        assert_eq!(m.vm.word(dst + 40), Ok(4096));
        assert_eq!(m.statx(-1, at + 2, EMPTY, 0, dst), Err(9));
        assert_eq!(m.statx(CWD, at, SYNC, 0, dst), Err(22));
        assert_eq!(m.statx(CWD, at, 1, 0, dst), Err(22));
        assert_eq!(m.statx(CWD, at, 0, 1 << 31, dst), Err(22));
        m.vm.write(at + 4090, &[17; 6]).unwrap();
        assert_eq!(m.statx(CWD, at, 0, BASIC, at + 4090), Err(14));
        assert_eq!(m.vm.read(at + 4090, 6).unwrap(), [17; 6]);
    }
}
