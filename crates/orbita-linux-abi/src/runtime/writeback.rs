//! Write shared file spans to the ELF process tree's private overlay.
//! No path here is interpreted as an Orbita or host filesystem path.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use super::{Machine, PAGE, Result};


impl Machine<'_> {
    pub(super) fn msync(&mut self, at: u64, len: u64, flags: u64) -> Result<u64> {
        if at % PAGE != 0 || flags & !7 != 0 || flags & 5 == 5 {
            return Err(22);
        }
        // The entire overlay is memory-resident. Both MS_SYNC and MS_ASYNC
        // can finish before return, and there is no separate block cache.
        if len != 0 {
            self.writeback(at, len, false)?;
        }
        Ok(0)
    }

    pub(super) fn writeback(&mut self, at: u64, len: u64, holes: bool) -> Result<()> {
        let mut modified = Vec::new();
        let mut scratch = Vec::new();
        for (inode, offset, addr, size) in self.vm.writebacks(at, len, holes)? {
            let Some(name) = self.locks.path_for_inode(inode) else {
                // All links and open descriptors have gone away. Other
                // mappings of this inode still access the shared pages.
                continue;
            };
            let Some(length) = self.fs.file_len(name) else {
                continue;
            };
            // Do not extend through the zero-filled tail of a partial page
            // or through a range truncated after mmap.
            let start = offset as usize;
            let n = (size as usize).min(length.saturating_sub(start));
            let mut dirty = false;
            for i in (0..n).step_by(65536) {
                let count = (n - i).min(65536);
                scratch.resize(count, 0);
                self.vm.copy_out(addr + i as u64, &mut scratch)?;
                let range = start + i..start + i + count;
                if let Some(file) = self.fs.blocks.get(name) {
                    let mut different = false;
                    file.read(range.start, count, |delta, part| {
                        different |= part != &scratch[delta..delta + part.len()];
                        Ok(())
                    })?;
                    if different {
                        self.fs.edit_blocks(name, |file, pool| file.write(pool, range.start, &scratch))?;
                        dirty = true;
                    }
                } else if let Some(bytes) = self.fs.files.get_mut(name)
                    && bytes[range.clone()] != scratch
                {
                    crate::store::edit(bytes)?[range].copy_from_slice(&scratch);
                    dirty = true;
                }
            }
            if dirty {
                modified.push(name.to_owned());
            }
        }
        for name in modified {
            self.changed(&name, false);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    fn setup(root: &mut Store) -> (Machine<'_>, u64, u64) {
        root.insert("/home/clip", vec![0; PAGE as usize + 3]);
        let mut m = Machine::new(root, false);
        let name = m.vm.allocate(PAGE, PAGE, 3).unwrap();
        m.vm.write(name, b"clip\0move\0").unwrap();
        let fd = m.files(2, [name, 2, 0, 0, 0, 0]).unwrap();
        (m, name, fd)
    }

    #[test]
    fn sync_uses_inode_and_file_offset_without_extending_a_partial_page() {
        let mut root = Store::new();
        let (mut m, name, fd) = setup(&mut root);
        let page = m.mmap([0, PAGE, 3, 1, fd, PAGE]).unwrap();
        m.files(3, [fd, 0, 0, 0, 0, 0]).unwrap();
        m.files(82, [name, name + 5, 0, 0, 0, 0]).unwrap();
        m.fs.insert("/home/clip", b"new".to_vec());
        m.vm.write(page, b"abc123").unwrap();
        assert_eq!(m.msync(page, 1, 4), Ok(0));
        let saved = m.fs.file("/home/move").unwrap();
        assert_eq!(&saved[PAGE as usize - 1..], b"\0abc");
        assert_eq!(&**m.fs.file("/home/clip").unwrap(), b"new");
        assert!(m.fs.times.contains_key("/home/move"));
        m.vm.write(page, b"def").unwrap();
        assert_eq!(m.msync(page, PAGE, 3), Ok(0));
        let current = m.fs.file("/home/move").unwrap();
        assert_eq!(&current[PAGE as usize..], b"def");
        assert_eq!(&saved[PAGE as usize..], b"abc");
    }

    #[test]
    fn sync_checks_all_pages_before_writing_and_skips_private_and_anonymous_mappings() {
        let mut root = Store::new();
        let (mut m, _, fd) = setup(&mut root);
        let page = m.mmap([0, PAGE * 2, 3, 1, fd, 0]).unwrap();
        m.vm.write(page, b"new").unwrap();
        m.vm.release(page + PAGE, PAGE).unwrap();
        assert_eq!(m.msync(page + 1, 1, 4), Err(22));
        assert_eq!(m.msync(page, 1, 5), Err(22));
        assert_eq!(m.msync(page, 1, 8), Err(22));
        assert_eq!(m.msync(page, 0, 4), Ok(0));
        assert_eq!(m.msync(page, PAGE + 1, 4), Err(12));
        assert_eq!(m.msync(page, u64::MAX, 4), Err(12));
        assert_eq!(m.file_data(fd as i32).unwrap()[0], 0);
        m.writeback(page, PAGE * 2, true).unwrap();
        let private = m.mmap([0, PAGE, 3, 2, fd, 0]).unwrap();
        let anon = m.mmap([0, PAGE, 3, 33, 0, 0]).unwrap();
        for at in [private, anon] {
            m.vm.write(at, b"old").unwrap();
            m.msync(at, PAGE, 0).unwrap();
        }
        assert_eq!(&m.file_data(fd as i32).unwrap()[..3], b"new");
    }

    #[test]
    fn fixed_replacement_loads_the_new_contents_and_truncate_caps_writeback() {
        let mut root = Store::new();
        let (mut m, _, fd) = setup(&mut root);
        let page = m.mmap([0, PAGE, 3, 1, fd, 0]).unwrap();
        m.vm.write(page, b"new").unwrap();
        assert_eq!(m.mmap([page, PAGE, 3, 17, fd, 0]), Ok(page));
        assert_eq!(m.vm.read(page, 3).unwrap(), b"new");
        m.vm.write(page, b"old").unwrap();
        m.files(77, [fd, 1, 0, 0, 0, 0]).unwrap();
        m.msync(page, PAGE, 4).unwrap();
        assert_eq!(&**m.file_data(fd as i32).unwrap(), b"o");
    }
}
