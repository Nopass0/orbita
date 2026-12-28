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
        let result = self.install_regions(file, vm, base, 0, None, false);
        if result.is_err() {
            vm.release(base, self.end)
                .map_err(|_| "image rollback failed")?;
        }
        result
    }

    /// Original offsets of the RX tail and every complete R page. Keep
    /// both partial final pages out of the deferred mapping.
    #[cfg(feature = "demand-primary")]
    pub(crate) fn primary_data(&self) -> Option<(core::ops::Range<usize>, core::ops::Range<usize>)> {
        let [rx, data, mutable] = self.segments.as_slice() else { return None };
        let (text, _) = self.primary_text()?;
        let end = data.offset.checked_add(data.immutable_len()? as usize)?;
        if !cfg!(feature = "demand-readonly")
            || text.end >= rx.file
            || data.protection() != 1
            || data.address != data.offset as u64
            || data.address != up(rx.file as u64)?
            || mutable.protection() != 3
            || down(mutable.offset as u64) < end as u64
        {
            return None;
        }
        Some((text.end..rx.file, data.offset..end))
    }

    #[cfg(feature = "demand-primary")]
    pub(crate) fn load_deferred(
        &self,
        main: &crate::store::pending::Primary,
        vm: &mut Memory,
    ) -> Result<Loaded, &'static str> {
        let (text, entry) = self.primary_text().ok_or("primary text")?;
        let data = if let Some(tail) = &main.rx_tail {
            let (required, range) = self.primary_data().ok_or("invalid primary data")?;
            if required.len() != tail.len() {
                return Err("invalid primary tail");
            }
            Some(range)
        } else {
            None
        };
        let origin = data.as_ref().map_or(text.end, |r| r.end);
        if origin.checked_add(main.suffix.len()) != Some(main.file.len)
            || self.text_range(0..text.end as u64) != Some(0..text.end)
        {
            return Err("inconsistent primary extent");
        }
        let base = vm
            .allocate(self.end, self.alignment, 0)
            .map_err(|_| "no primary address range")?;
        let result = (|| {
            let data = data.map(|r| r.start as u64..r.end as u64);
            vm.reserve_primary(base, text.end as u64, data, main.file.clone())
                .map_err(|_| "primary reservation")?;
            let loaded = self.install_regions(&main.suffix, vm, base, origin, main.rx_tail.as_deref(), false)?;
            // The verified loader passes AT_PHDR to the interpreter. Resolve
            // its complete table and initial PC before the first user entry.
            for at in (0..text.start).step_by(super::PAGE as usize) {
                vm.prepare_primary_pc(base + at as u64).map_err(|_| "primary headers")?;
            }
            vm.prepare_primary_pc(base + entry as u64).map_err(|_| "primary entry")?;
            Ok(loaded)
        })();
        if result.is_err() {
            vm.release(base, self.end).map_err(|_| "primary rollback")?;
        }
        result
    }

    pub(super) fn install_regions(
        &self,
        file: &[u8],
        vm: &mut Memory,
        base: u64,
        origin: usize,
        rx_tail: Option<&[u8]>,
        command: bool,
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
            // When the following R segment is also deferred, its preceding
            // RX tail was read independently. Install just those file bytes
            // and let the kernel zero the remainder of the physical frame.
            if start == 0 && let Some(tail) = rx_tail {
                let at = p.immutable_len().ok_or("invalid primary text")?;
                if p.protection() != 5 || tail.is_empty() || at + tail.len() as u64 != p.file as u64
                    || end.checked_sub(at) != Some(super::PAGE)
                {
                    return Err("invalid primary tail");
                }
                vm.commit_image(base + at, super::PAGE, 5, tail)
                    .map_err(|_| "primary tail initialization failed")?;
                cursor = end;
                continue;
            }
            // Only complete immutable pages already reserved above can be
            // absent from this suffix. A writable segment may repeat bytes
            // of the previous partial page through its own unaligned prefix.
            let skip = origin.saturating_sub(source);
            if skip != 0 && (source as u64 != start || skip as u64 != p.immutable_len().unwrap_or(0)) {
                return Err("invalid primary skip");
            }
            #[cfg(feature = "command-pages")]
            let skip = if command { p.command_prefix() as usize } else { skip };
            #[cfg(not(feature = "command-pages"))]
            debug_assert!(!command);
            let from = source.checked_add(skip).and_then(|at| at.checked_sub(origin))
                .ok_or("missing segment start")?;
            let to = (p.offset + p.file).checked_sub(origin).ok_or("missing segment end")?;
            let bytes = file.get(from..to).ok_or("segment changed")?;
            let start = start.checked_add(skip as u64).filter(|&at| at <= end)
                .ok_or("invalid segment skip")?;
            if start < end {
                vm.commit_image(base + start, end - start, p.protection(), bytes)
                    .map_err(|_| "image page initialization failed")?;
            }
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
