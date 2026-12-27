//! x86-64 statx. Translate the same private inode snapshot as stat and
//! fstat in kernel memory, with one checked write of the entire result.
use super::{CWD, Machine, Result};

const NOFOLLOW: u32 = 0x100;
const NO_AUTOMOUNT: u32 = 0x800;
const EMPTY: u32 = 0x1000;
const SYNC: u32 = 0x6000;
const BASIC: u32 = 0x7ff;

fn expanded(stat: &[u8; 144]) -> [u8; 256] {
    let mut out = [0; 256];
    // This volume has an epoch value for untouched times. No birth or
    // mount ID is advertised. Zero the 32-bit padding after each nsec.
    out[..4].copy_from_slice(&BASIC.to_le_bytes());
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
        if n == 137 {
            let name = self.vm.string(file)?;
            if name.is_empty() {
                return Err(2);
            }
            self.stat_record(&self.key(CWD, &name)?, true)?;
        } else {
            self.fd(file as i32)?;
        }
        let info = crate::kernel::services().ok_or(38)?;
        let bytes = volume(info.heap_bytes, (info.free_heap)());
        self.vm.write(dst, &bytes)?;
        Ok(0)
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
        let name = if path == 0 && flags & EMPTY != 0 {
            Default::default()
        } else {
            self.vm.string(path)?
        };
        if name.is_empty() && flags & EMPTY == 0 {
            return Err(2);
        }
        let key = if name.is_empty() && fd == CWD {
            self.cwd.clone()
        } else {
            self.key(fd, &name)?
        };
        let stat = self.stat_record(&key, flags & NOFOLLOW == 0)?;
        self.vm.write(dst, &expanded(&stat))?;
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(not(feature = "tools"))]
    use crate::prelude::*;
    use crate::store::Store;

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
        m.stat("/data/a", at + 1024, true).unwrap();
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
