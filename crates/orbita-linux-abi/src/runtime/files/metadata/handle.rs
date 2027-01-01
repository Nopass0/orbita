//! name_to_handle_at for the two mounts visible inside one desktop family.
//! The opaque payload identifies the same inode as stat. It grants neither
//! descriptor access nor an alternative way to open a name.
use super::{EMPTY, Machine, Result, mount_id};

const UNIQUE: u32 = 1;
const CONNECTABLE: u32 = 2;
const FID: u32 = 0x200;
const FOLLOW: u32 = 0x400;
const MAX_HANDLE: u32 = 128;
const BYTES: u32 = 12;

impl Machine<'_> {
    pub(in crate::runtime::files) fn name_to_handle_at(
        &mut self,
        dir: i32,
        path: u64,
        handle: u64,
        mount: u64,
        flags: u32,
    ) -> Result<u64> {
        if flags & !(UNIQUE | CONNECTABLE | FID | FOLLOW | EMPTY) != 0
            || flags & CONNECTABLE != 0 && flags & (FID | EMPTY) != 0
        {
            return Err(22);
        }
        // Unlike statx, an empty pathname here must still be a real string.
        if path == 0 {
            return Err(14);
        }
        let name = self.at_name(dir, path, flags)?;
        let stat = self.stat_record(dir, &name, flags & FOLLOW != 0)?;
        let kind = u16::from_le_bytes([stat[24], stat[25]]) & 0o170000;
        if flags & CONNECTABLE != 0 || !matches!(kind, 0o040000 | 0o100000 | 0o120000) {
            return Err(95);
        }
        let capacity = self.vm.word(handle)? as u32;
        if capacity > MAX_HANDLE {
            return Err(22);
        }

        // tmpfs reports the required 12 bytes and FILEID_INVALID (255)
        // on a size probe. The header itself is not part of handle_bytes.
        let short = capacity < BYTES;
        let mut data = [0; 20];
        data[..4].copy_from_slice(&BYTES.to_le_bytes());
        data[4..8].copy_from_slice(&(if short { 255u32 } else { 1 }).to_le_bytes());
        if !short {
            // The volume tag keeps equal inode numbers on different mounts
            // distinct. Inode numbers are never derived from user addresses.
            data[8..12].copy_from_slice(&stat[..4]);
            data[12..].copy_from_slice(&stat[8..16]);
        }
        let unique = flags & UNIQUE != 0;
        let id = mount_id(&stat, unique);
        let size = if unique { 8 } else { 4 };
        let used = if short { 8 } else { data.len() };
        // Validate both outputs together. Input may overlap either one.
        self.vm.writable(mount, size)?;
        self.vm.writable(handle, used)?;
        self.vm.write(mount, &id[..size])?;
        self.vm.write(handle, &data[..used])?;
        if short { Err(75) } else { Ok(0) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(not(feature = "tools"))]
    use crate::prelude::*;
    use crate::{runtime::Registers, store::Store};

    const CWD: u64 = (-100i64) as u64;

    fn call(
        m: &mut Machine<'_>,
        dir: u64,
        path: u64,
        out: u64,
        id: u64,
        flags: u64,
    ) -> Result<u64> {
        m.syscall(
            &mut Registers {
                rax: 303,
                ..Default::default()
            },
            [dir, path, out, id, flags, 0],
        )
    }

    #[test]
    fn probe_reports_required_bytes_without_reading_or_overwriting_the_payload() {
        let mut fs = Store::new();
        fs.insert("/tmp/file", vec![42]);
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"/tmp/file\0").unwrap();
        let id = p + 128;
        let out = p + 4096 - 8;
        for capacity in [0, 1, 4, 8, 11] {
            m.vm.put(out, capacity).unwrap();
            m.vm.put(id, u64::MAX).unwrap();
            assert_eq!(call(&mut m, CWD, p, out, id, 0), Err(75));
            assert_eq!(m.vm.word(out), Ok(12 | (255 << 32)));
            assert_eq!(m.vm.word(id), Ok(0xffff_ffff_0000_0001));
        }
        m.vm.put(out, 12).unwrap();
        m.vm.put(id, 123).unwrap();
        assert_eq!(call(&mut m, CWD, p, out, id, 0), Err(14));
        assert_eq!(m.vm.word(id), Ok(123));
        assert_eq!(m.vm.word(out), Ok(12));
        m.vm.put(out, 129).unwrap();
        assert_eq!(call(&mut m, CWD, p, out, id, 0), Err(22));
        assert_eq!(m.vm.word(id), Ok(123));
        let out = p + 256;
        m.vm.put(out, 128).unwrap();
        assert_eq!(call(&mut m, CWD, p, out, p + 4092, 1), Err(14));
        assert_eq!(m.vm.word(out), Ok(128));
        assert_eq!(call(&mut m, CWD, p, out, p + 4092, 0), Ok(0));
        assert_eq!(m.vm.word(out), Ok(12 | (1 << 32)));
        assert_eq!(m.files(304, [CWD, out, 0, 0, 0, 0]), Err(38));
    }

    #[test]
    fn file_identity_survives_hard_links_and_rename_and_follows_only_when_requested() {
        let mut fs = Store::new();
        fs.insert("/tmp/file", vec![42]);
        fs.links.insert("/tmp/link".into(), "file".into());
        fs.links.insert("/tmp/dangling".into(), "absent".into());
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let (out, id, stat) = (p + 512, p + 768, p + 1024);
        m.vm.write(p, b"/tmp/file\0").unwrap();
        let fd = m.files(2, [p, 0, 0, 0, 0, 0]).unwrap();
        m.vm.write(p + 32, b"/tmp\0").unwrap();
        let dir = m.files(2, [p + 32, 0x10000, 0, 0, 0, 0]).unwrap();
        m.vm.write(out, &[0xb5; 32]).unwrap();
        m.vm.put(out, 128).unwrap();
        assert_eq!(call(&mut m, u64::MAX, p, out, id, 0), Ok(0));
        let original = m.vm.read(out, 20).unwrap();
        assert_eq!(m.vm.read(out + 20, 12).unwrap(), &[0xb5; 12]);
        assert_eq!(m.files(332, [CWD, p, 0, 0x1000, stat, 0]), Ok(0));
        assert_eq!(m.vm.word(out + 12), m.vm.word(stat + 32));
        assert_eq!(m.vm.word(id), m.vm.word(stat + 144));
        assert_eq!(m.vm.word(stat).unwrap() & 0x5000, 0x1000);
        assert_eq!(call(&mut m, dir, p + 5, out, id, 0x201), Ok(0));
        assert_eq!(m.vm.read(out, 20).unwrap(), original);
        assert_eq!(m.files(332, [dir, p + 5, 0, 0x5000, stat, 0]), Ok(0));
        assert_eq!(m.vm.word(stat).unwrap() & 0x5000, 0x4000);
        assert_eq!(m.vm.word(id), m.vm.word(stat + 144));
        assert!(m.vm.word(id).unwrap() > u32::MAX as u64);
        m.vm.write(p + 48, b"/tmp/alias\0").unwrap();
        assert_eq!(m.files(86, [p, p + 48, 0, 0, 0, 0]), Ok(0));
        assert_eq!(call(&mut m, CWD, p + 48, out, id, 0), Ok(0));
        assert_eq!(m.vm.read(out, 20).unwrap(), original);
        m.vm.write(p + 64, b"/tmp/link\0").unwrap();
        assert_eq!(call(&mut m, CWD, p + 64, out, id, 0), Ok(0));
        assert_ne!(m.vm.read(out, 20).unwrap(), original);
        assert_eq!(call(&mut m, CWD, p + 64, out, id, 0x400), Ok(0));
        assert_eq!(m.vm.read(out, 20).unwrap(), original);
        m.vm.write(p + 80, b"/tmp/dangling\0").unwrap();
        assert_eq!(call(&mut m, CWD, p + 80, out, id, 0), Ok(0));
        assert_eq!(call(&mut m, CWD, p + 80, out, id, 0x400), Err(2));
        m.vm.write(p + 96, b"/tmp/moved\0").unwrap();
        assert_eq!(m.files(82, [p, p + 96, 0, 0, 0, 0]), Ok(0));
        assert_eq!(call(&mut m, CWD, p + 96, out, id, 0), Ok(0));
        assert_eq!(m.vm.read(out, 20).unwrap(), original);
        assert_eq!(call(&mut m, fd, p + 9, out, id, 0x1000), Ok(0));
        assert_eq!(m.vm.read(out, 20).unwrap(), original);
    }

    #[test]
    fn invalid_flags_and_names_do_not_publish_metadata_or_consume_a_file_offset() {
        let mut fs = Store::new();
        fs.insert("/tmp/file", vec![1, 2, 3]);
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let (out, id) = (p + 512, p + 768);
        m.vm.write(p, b"/tmp/file\0").unwrap();
        let fd = m.files(2, [p, 0, 0, 0, 0, 0]).unwrap();
        m.vm.put(id, 42).unwrap();
        m.vm.put(out, 128).unwrap();
        for (flags, errno) in [(0x100, 22), (0x800, 22), (2, 95), (0x202, 22), (0x1002, 22)] {
            assert_eq!(call(&mut m, CWD, p, out, id, flags), Err(errno));
        }
        assert_eq!(call(&mut m, fd, p + 9, out, id, 0), Err(2));
        assert_eq!(call(&mut m, fd, 0, out, id, 0x1000), Err(14));
        assert_eq!(call(&mut m, u64::MAX, p + 9, out, id, 0x1000), Err(9));
        assert_eq!(call(&mut m, fd, p + 5, out, id, 0), Err(20));
        m.vm.write(p, b"/tmp/file/\0").unwrap();
        assert_eq!(call(&mut m, CWD, p, out, id, 0), Err(20));
        m.vm.write(p, b"/tmp/missing\0").unwrap();
        assert_eq!(call(&mut m, CWD, p, 0, 0, 0), Err(2));
        assert_eq!(m.vm.word(id), Ok(42));
        assert_eq!(m.vm.word(out), Ok(128));
        assert_eq!(call(&mut m, fd, p + 12, out, id, 0x1_0000_1000), Ok(0));
        assert_eq!(m.files(0, [fd, p + 16, 1, 0, 0, 0]), Ok(1));
        assert_eq!(m.vm.read(p + 16, 1).unwrap(), &[1]);
    }
}
