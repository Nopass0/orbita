//! Adapt a fully validated ORBIMG to the private physical frame loader.
//! This path needs neither an active user root nor a virtual APP pointer.
use orbita_abi::{
    APP_BASE, APP_END,
    image::{Image, MAX_REGIONS},
};
use orbita_mm::paging::{FrameMemory, UserSpaceLayout, map_image_user_space};

pub(crate) fn map(
    memory: &mut dyn FrameMemory,
    source: u64,
    layout: UserSpaceLayout,
    image: Image<'_>,
) -> Option<u64> {
    if layout.base != APP_BASE || layout.size != APP_END - APP_BASE {
        return None;
    }
    // Image::parse checked the entire segment, including BSS, and sorted
    // order. Empty regions, heaps and the stack inherit the default zeros.
    let mut parts = [(0, &[] as &[u8]); MAX_REGIONS];
    let mut count = 0;
    for region in image.regions().filter(|r| !r.data.is_empty()) {
        let offset = usize::try_from(region.address.checked_sub(APP_BASE)?).ok()?;
        parts[count] = (offset, region.data);
        count += 1;
    }
    map_image_user_space(memory, source, layout, &parts[..count])
}

// This module can also run as a host test crate with just orbita-abi and
// orbita-mm. There is no CR3 switch or virtual APP mapping on the host.
#[cfg(test)]
mod tests {
    extern crate alloc;
    use super::*;
    use alloc::{vec, vec::Vec};
    use orbita_abi::image::MAGIC;
    use orbita_mm::{
        MemoryRegion, MemoryRegionKind, PAGE_SIZE, PhysAddr, init_persistent_frames,
        paging::{ENTRIES, PRESENT, PageTableMapper, Phys, Virt},
    };

    #[derive(Clone)]
    #[repr(C, align(4096))]
    struct Page([u8; PAGE_SIZE]);

    struct Tables(Vec<[u64; ENTRIES]>);

    impl FrameMemory for Tables {
        fn alloc_frame(&mut self) -> Option<u64> {
            let address = self.0.len() * PAGE_SIZE;
            self.0.push([0; ENTRIES]);
            Some(address as u64)
        }

        fn frame_mut(&mut self, frame: u64) -> Option<&mut [u64; ENTRIES]> {
            self.0.get_mut(frame as usize / PAGE_SIZE)
        }

        fn frame(&self, frame: u64) -> Option<&[u64; ENTRIES]> {
            self.0.get(frame as usize / PAGE_SIZE)
        }
    }

    fn payload(descriptors: &[[u32; 4]]) -> Vec<u8> {
        let mut bytes = MAGIC.to_vec();
        bytes.extend(descriptors[0][0].to_le_bytes());
        bytes.extend((descriptors.len() as u32).to_le_bytes());
        for word in descriptors.iter().flatten() {
            bytes.extend(word.to_le_bytes());
        }
        for (i, region) in descriptors.iter().enumerate() {
            bytes.resize(bytes.len() + region[1] as usize, 1 + i as u8);
        }
        bytes
    }

    #[test]
    fn classic_editor_and_wide_std_match_an_in_place_load_without_activating_a_root() {
        let layout = UserSpaceLayout {
            base: APP_BASE,
            size: APP_END - APP_BASE,
        };
        let count = layout.size as usize / PAGE_SIZE;
        let mut pages = vec![Page([0xa5; PAGE_SIZE]); count];
        let region = MemoryRegion {
            start: PhysAddr(pages.as_mut_ptr() as u64),
            len_bytes: layout.size,
            kind: MemoryRegionKind::Usable,
        };
        let cases: &[&[[u32; 4]]] = &[
            &[[1, 4096, 4098, 5], [4100, 5, 6, 4], [4106, 3, 719, 6]],
            &[
                [0, 58584, 58584, 5],
                [61440, 344, 2440, 6],
                [3 << 20, 0, 4 << 20, 6],
            ],
            &[
                [(14 << 20) - 4101, 4101, 4101, 5],
                [14 << 20, 0, 1 << 20, 6],
            ],
        ];
        for &case in cases {
            let data = payload(case);
            let image = Image::parse(&data).unwrap();
            let mut expected = vec![0; layout.size as usize];
            for r in image.regions() {
                let at = (r.address - APP_BASE) as usize;
                expected[at..at + r.data.len()].copy_from_slice(r.data);
            }
            let mut tables = Tables(vec![[0; ENTRIES]; 4]);
            tables.0[1][0] = 2 * PAGE_SIZE as u64 | PRESENT;
            tables.0[2][0] = 3 * PAGE_SIZE as u64 | PRESENT;
            let source = PAGE_SIZE as u64;
            init_persistent_frames(&[region], 0, 0);
            let short = UserSpaceLayout {
                size: layout.size - PAGE_SIZE as u64,
                ..layout
            };
            assert!(map(&mut tables, source, short, image).is_none());
            assert_eq!(tables.0.len(), 4);
            let root = map(&mut tables, source, layout, image).unwrap();
            let mapper = PageTableMapper::new(root);
            for (i, bytes) in expected.chunks_exact(PAGE_SIZE).enumerate() {
                let offset = (i * PAGE_SIZE) as u64;
                let phys = mapper
                    .translate(&tables, Virt(APP_BASE + offset))
                    .unwrap()
                    .0;
                assert_eq!(phys, Phys(region.start.0 + offset));
                assert_eq!(pages[i].0, bytes);
            }
            init_persistent_frames(&[], 0, 0);
            pages.fill(Page([0xa5; PAGE_SIZE]));
        }
    }
}
