//! Load an Orbita PIE into its own sparse address space. The image
//! reader already rejects overlapping pages and unsorted regions.
use super::{Image, Loaded, Memory, down, up};

impl Image {
    pub(super) fn load_private(
        &self,
        file: &[u8],
        vm: &mut Memory,
    ) -> Result<Loaded, &'static str> {
        let base = vm
            .allocate(self.end, self.alignment, 0)
            .map_err(|_| "no address range for executable")?;
        let result = self.install_regions(file, vm, base);
        if result.is_err() {
            vm.release(base, self.end)
                .map_err(|_| "image rollback failed")?;
        }
        result
    }

    fn install_regions(
        &self,
        file: &[u8],
        vm: &mut Memory,
        base: u64,
    ) -> Result<Loaded, &'static str> {
        let mut cursor = 0;
        for p in &self.segments {
            let start = down(p.address);
            let end = up(p.address + p.memory).ok_or("region overflow")?;
            if start < cursor || end > self.end {
                return Err("invalid image ordering");
            }
            if cursor < start {
                // Preserve the existing loader's writable, zeroed gaps.
                vm.protect(base + cursor, start - cursor, 3)
                    .map_err(|_| "no memory for executable gap")?;
            }
            // A partial first page includes the prefix preceding the
            // segment. The partial last page and BSS must end in zeros.
            let prefix = (p.address - start) as usize;
            let source = p.offset.checked_sub(prefix).ok_or("region prefix")?;
            let bytes = file
                .get(source..p.offset + p.file)
                .ok_or("segment changed")?;
            vm.commit_image(base + start, end - start, p.protection(), bytes)
                .map_err(|_| "image page initialization failed")?;
            cursor = end;
        }
        if cursor != self.end {
            return Err("incomplete image");
        }
        Ok(self.addresses(base))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::{COMMIT, PROTECT};
    use crate::image::{PAGE, import_member, tests::sample};
    use alloc::vec::Vec;
    use core::cell::RefCell;

    std::thread_local! {
        static OPS: RefCell<Vec<(u64, u64, u32)>> = const { RefCell::new(Vec::new()) };
    }

    // Text/BSS, a page-sized gap and a writable region starting 123
    // bytes into a page. Data past the source region contains a real
    // mapping plan that must never appear in the final data page.
    fn example() -> Vec<u8> {
        let mut data = sample();
        data.resize(2 * PAGE as usize, 0x77);
        data[56] = 2;
        data[24..32].copy_from_slice(&192u64.to_le_bytes());
        data[120..176].fill(0);
        data[120] = 1;
        data[124] = 6;
        for (at, v) in [
            (128, PAGE + 123),
            (136, 3 * PAGE + 123),
            (152, 17),
            (160, PAGE + 3),
            (168, PAGE),
        ] {
            data[at..at + 8].copy_from_slice(&v.to_le_bytes());
        }
        data[192] = 0xcc;
        data[PAGE as usize..PAGE as usize + 123].fill(0x33);
        import_member(&mut data).unwrap();
        data
    }

    #[test]
    fn final_rights_on_first_publication_preserve_the_old_byte_layout() {
        let file = example();
        let image = Image::parse(&file).unwrap();
        let mut old = Memory::default();
        let base = old.allocate(image.end, image.alignment, 3).unwrap();
        let expected = image.populate(&file, &mut old, base, &[]).unwrap();
        let mut vm = Memory::default();
        vm.page_probe = Some(|op, _, length, rights| {
            OPS.with(|ops| ops.borrow_mut().push((op, length, rights)));
            op != PROTECT
        });
        let actual = image.load(&file, &mut vm).unwrap();
        assert_eq!(actual.base, expected.base);
        assert_eq!(actual.entry, expected.entry);
        assert_eq!(actual.phdr, expected.phdr);
        assert_eq!(actual.phnum, expected.phnum);
        assert_eq!(actual.end, expected.end);
        assert_eq!(
            OPS.take(),
            [
                (COMMIT, 2 * PAGE, 5),
                (COMMIT, PAGE, 3),
                (COMMIT, 2 * PAGE, 3)
            ]
        );
        let n = (actual.end - actual.base) as usize;
        assert_eq!(vm.read(base, n), old.read(base, n));
        assert_eq!(vm.read(actual.entry, 1).unwrap(), [0xcc]);
        assert_eq!(vm.read(base + 3 * PAGE + 122, 2).unwrap(), [0x33, 0x77]);
        assert_eq!(vm.read(base + 3 * PAGE + 139, 2).unwrap(), [0x77, 0]);
        for i in 0..5 {
            let at = base + i * PAGE;
            assert_eq!(vm.executable_at(at), i < 2);
            assert_eq!(vm.writable(at, 1).is_ok(), i >= 2);
        }
    }

    #[test]
    fn changed_second_segment_rolls_back_the_whole_new_span() {
        let file = example();
        let image = Image::parse(&file).unwrap();
        let mut vm = Memory::default();
        let guard = vm.allocate(PAGE, PAGE, 3).unwrap();
        vm.write(guard, b"still here").unwrap();
        let base = guard + PAGE;
        assert!(matches!(
            image.load(&file[..PAGE as usize], &mut vm),
            Err("segment changed")
        ));
        assert_eq!(vm.read(guard, 10).unwrap(), b"still here");
        assert!(vm.read(base, 1).is_err());
        assert_eq!(image.load(&file, &mut vm).unwrap().base, base);
    }
}
