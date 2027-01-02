//! Owned Windows continuation data. Captured pages never include code,
//! gate bytes, a physical address, a page table or a borrowed pointer.
use super::{
    Error, Host, PAGE, Platform, Program, Result, STACK_SIZE, WinCall, WinHeap,
};
use alloc::vec::Vec;
use core::ops::Range;

const SIZE: usize = PAGE as usize;
const MAX_BYTES: usize = 16 << 20;
const ZERO: [u8; SIZE] = [0; SIZE];

/// Data needed to resume a blocked Windows dialog in a fresh private root.
/// Writable image and stack pages may contain initial data. Preserve their
/// zeroes explicitly, and skip untouched anonymous pages.
#[derive(Default)]
pub struct SavedPages {
    index: Vec<(u64, Option<usize>)>,
    data: Vec<u8>,
}

impl SavedPages {
    /// Capture only the current thread's checked private memory.
    pub fn capture(program: &Program<'_>, heap: &WinHeap, host: &impl Host) -> Result<Self> {
        if program.platform() != Platform::Windows
            || !program
                .imports()
                .iter()
                .any(|call| call.message_box() || *call == WinCall::Modal)
            || !heap.valid()
        {
            return Err(Error::Service);
        }
        let mut saved = Self::default();
        for r in program.regions().iter().filter(|r| r.rights() == 3) {
            saved.region(host, r.address()..r.address() + r.length(), false)?;
        }
        let stack = program.stack_base();
        saved.region(host, stack..stack + STACK_SIZE, false)?;
        for r in heap.blocks() {
            saved.region(host, r, true)?;
        }
        Ok(saved)
    }

    fn region(&mut self, host: &impl Host, range: Range<u64>, anonymous: bool) -> Result<()> {
        let n = (range.end - range.start) as usize;
        let data = host
            .read(range.start, n)
            .filter(|data| data.len() == n)
            .ok_or(Error::Address)?;
        for (page, bytes) in data.as_chunks::<SIZE>().0.iter().enumerate() {
            let at = range.start + page as u64 * PAGE;
            let source = if bytes == &ZERO {
                if anonymous {
                    continue;
                }
                None
            } else {
                let offset = self.data.len();
                if offset >= MAX_BYTES {
                    return Err(Error::Limit);
                }
                self.data.try_reserve(SIZE).map_err(|_| Error::Limit)?;
                self.data.extend_from_slice(bytes);
                Some(offset)
            };
            self.index.try_reserve(1).map_err(|_| Error::Limit)?;
            self.index.push((at, source));
        }
        Ok(())
    }

    /// Write only through the new root's page checks. A failed restore
    /// makes this invocation unusable and must abort before user entry.
    pub fn restore(&self, host: &mut impl Host) -> Result<()> {
        for &(at, offset) in &self.index {
            let bytes = offset.map_or(ZERO.as_slice(), |i| &self.data[i..i + SIZE]);
            if !host.write(at, bytes) {
                return Err(Error::Address);
            }
        }
        Ok(())
    }

    /// Storage used by nonzero pages, excluding the bounded page index.
    pub fn bytes(&self) -> usize {
        self.data.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    struct Buffer(Vec<u8>);
    impl Host for Buffer {
        fn read(&self, at: u64, n: usize) -> Option<&[u8]> {
            self.0.get(at as usize..)?.get(..n)
        }
        fn write(&mut self, at: u64, data: &[u8]) -> bool {
            let Some(dest) = self
                .0
                .get_mut(at as usize..)
                .and_then(|b| b.get_mut(..data.len()))
            else {
                return false;
            };
            dest.copy_from_slice(data);
            true
        }
        fn nanos(&self) -> u64 {
            0
        }
        fn unix(&self) -> Option<u64> {
            None
        }
        fn random(&mut self, _: &mut [u8]) -> bool {
            false
        }
    }

    #[test]
    fn zeroed_stack_data_clears_initial_contents_without_storing_an_empty_heap() {
        let mut saved = SavedPages::default();
        let mut original = Buffer(vec![0; 4 * SIZE]);
        original.0[SIZE] = 92;
        original.0[4 * SIZE - 1] = 15;
        saved.region(&original, 0..2 * PAGE, false).unwrap();
        saved.region(&original, 2 * PAGE..4 * PAGE, true).unwrap();
        assert_eq!(saved.index.len(), 3);
        assert_eq!(saved.bytes(), 2 * SIZE);
        let mut dest = Buffer(vec![0; 4 * SIZE]);
        dest.0[..2 * SIZE].fill(42);
        saved.restore(&mut dest).unwrap();
        assert_eq!(dest.0, original.0);
        dest.0.truncate(3 * SIZE);
        assert_eq!(saved.restore(&mut dest), Err(Error::Address));
        assert_eq!(
            saved.region(&dest, 2 * PAGE..4 * PAGE, true),
            Err(Error::Address)
        );
    }

    #[test]
    fn dialog_capture_skips_uncommitted_pages_and_restores_only_live_application_bytes() {
        struct Data {
            base: u64,
            pages: Vec<u8>,
            other: Vec<u8>,
        }
        impl Host for Data {
            fn read(&self, at: u64, n: usize) -> Option<&[u8]> {
                if at < self.base {
                    return self.other.get(..n);
                }
                let offset = (at - self.base) as usize;
                if n != SIZE || !matches!(offset / SIZE, 1 | 3) {
                    return None;
                }
                self.pages.get(offset..)?.get(..n)
            }
            fn write(&mut self, at: u64, bytes: &[u8]) -> bool {
                if at < self.base {
                    return bytes == ZERO;
                }
                let offset = (at - self.base) as usize;
                assert_eq!(bytes.len(), SIZE);
                assert!(matches!(offset / SIZE, 1 | 3));
                self.pages[offset..offset + SIZE].copy_from_slice(bytes);
                true
            }
            fn nanos(&self) -> u64 {
                0
            }
            fn unix(&self) -> Option<u64> {
                None
            }
            fn random(&mut self, _: &mut [u8]) -> bool {
                false
            }
        }
        for ia32 in [true, false] {
            let image = if ia32 {
                include_bytes!("../../tests/examples/window32.exe").as_slice()
            } else {
                include_bytes!("../../tests/examples/window.exe").as_slice()
            };
            let task = crate::Task::new("window.exe", image.to_vec(), &[])
                .unwrap()
                .with_window()
                .unwrap();
            let program = if ia32 {
                task.native_ia32()
            } else {
                task.native_window()
            }
            .unwrap()
            .unwrap();
            let mut heap = WinHeap::for_program(&program);
            let base = heap.reserve(5 * PAGE).unwrap();
            let mut host = Data {
                base,
                pages: vec![0; 5 * SIZE],
                other: vec![0; STACK_SIZE as usize],
            };
            for i in [1, 3] {
                heap.commit(base + i * PAGE, PAGE, |_, _| true).unwrap();
                host.pages[i as usize * SIZE + 9] = i as u8;
            }
            let saved = SavedPages::capture(&program, &heap, &host).unwrap();
            assert_eq!(saved.bytes(), 2 * SIZE);
            host.pages.fill(0);
            saved.restore(&mut host).unwrap();
            assert_eq!(host.pages[SIZE + 9], 1);
            assert_eq!(host.pages[3 * SIZE + 9], 3);
            assert_eq!(heap.commit(base, 5 * PAGE, |_, _| true), Ok(base));
            assert!(heap.allows(base, 5 * SIZE));
        }
    }
}
