//! Orbita x86-64 executable image, stored in the payload of an ORBEXEC.
//!
//! All numbers are little endian. Offsets in memory are relative to
//! [APP_BASE]. File data follows the descriptor table in the same order,
//! without padding, file offsets, relocations or linker metadata.
//! The kernel validates the entire image before changing any mappings.

pub mod command;

use crate::{APP_BASE, APP_IMAGE_LIMIT, STD_IMAGE_LIMIT, is_std_heap};

/// Version 1, architecture 1 (x86-64).
pub const MAGIC: [u8; 8] = *b"ORBIMG\x01\x01";
/// Magic, entry offset and number of regions.
pub const HEADER_SIZE: usize = 16;
/// Offset in memory, initialized length, total length and permissions.
pub const REGION_SIZE: usize = 16;
/// Bound validation work without allocating a table in kernel memory.
pub const MAX_REGIONS: usize = 32;

/// A malformed image cannot be executed, even in a privileged boot package.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// Unknown version, architecture or format.
    Format,
    /// Invalid region count, truncated bytes or unclaimed data.
    Length,
    /// Only read-only, read/execute and read/write regions are supported.
    Permissions,
    /// Overlap, invalid lengths or address outside the application window.
    Region,
    /// The entry must point into initialized executable bytes.
    Entry,
}

/// One validated memory range. The part following `data` is zero-filled.
#[derive(Clone, Copy, Debug)]
pub struct Region<'a> {
    /// Virtual address in the Orbita process.
    pub address: u64,
    /// Initialized bytes borrowed directly from the package.
    pub data: &'a [u8],
    /// Full in-memory size including the zero-filled tail.
    pub size: usize,
    /// True only for the dedicated zero-fill std heap.
    pub heap: bool,
    /// 4 = read, 5 = read and execute, 6 = read and write.
    pub flags: u32,
}

/// A validated, immutable view. No allocation or references to unaligned
/// structures are needed to load an image.
#[derive(Clone, Copy, Debug)]
pub struct Image<'a> {
    entry: u64,
    table: &'a [u8],
    data: &'a [u8],
}

fn word(bytes: &[u8], index: usize) -> u32 {
    u32::from_le_bytes(bytes[index..index + 4].try_into().unwrap())
}

impl<'a> Image<'a> {
    /// Validate every region and its source before exposing the first one.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, Error> {
        let (header, bytes) = bytes.split_at_checked(HEADER_SIZE).ok_or(Error::Length)?;
        if header[..8] != MAGIC {
            return Err(Error::Format);
        }
        let count = word(header, 12) as usize;
        if !(1..=MAX_REGIONS).contains(&count) {
            return Err(Error::Length);
        }
        let (table, data) = bytes
            .split_at_checked(count * REGION_SIZE)
            .ok_or(Error::Length)?;
        let entry = APP_BASE + u64::from(word(header, 8));
        // A std heap must be last. Nothing else can widen the classic window.
        let last = &table[table.len() - REGION_SIZE..];
        let heap_base = APP_BASE + u64::from(word(last, 0));
        let limit = if is_std_heap(
            heap_base,
            word(last, 4).into(),
            word(last, 8).into(),
            word(last, 12),
        ) {
            heap_base
        } else {
            APP_IMAGE_LIMIT
        };
        let mut end = APP_BASE;
        let mut remaining = data.len();
        let mut executable = false;
        for descriptor in table.chunks_exact(REGION_SIZE) {
            let start = APP_BASE + u64::from(word(descriptor, 0));
            let initialized = u64::from(word(descriptor, 4));
            let size = u64::from(word(descriptor, 8));
            let flags = word(descriptor, 12);
            if !matches!(flags, 4..=6) {
                return Err(Error::Permissions);
            }
            // All wire fields are u32, so these additions fit in u64.
            let heap = is_std_heap(start, initialized, size, flags);
            if start < end
                || size == 0
                || initialized > size
                || (heap && start != limit)
                || (!heap && start + size > limit)
            {
                return Err(Error::Region);
            }
            end = start + size;
            remaining = remaining
                .checked_sub(initialized as usize)
                .ok_or(Error::Length)?;
            executable |= flags == 5 && (start..start + initialized).contains(&entry);
        }
        if remaining != 0 {
            return Err(Error::Length);
        }
        if !executable || entry >= STD_IMAGE_LIMIT {
            return Err(Error::Entry);
        }
        Ok(Self { entry, table, data })
    }

    /// Absolute address of the SDK entry point.
    pub fn entry(self) -> u64 {
        self.entry
    }

    /// Iterate in increasing address order over previously validated bytes.
    pub fn regions(self) -> impl ExactSizeIterator<Item = Region<'a>> {
        let mut data = self.data;
        self.table.chunks_exact(REGION_SIZE).map(move |d| {
            let address = APP_BASE + u64::from(word(d, 0));
            let len = word(d, 4) as usize;
            let size = word(d, 8) as usize;
            let flags = word(d, 12);
            let (source, tail) = data.split_at(len);
            data = tail;
            Region {
                address,
                data: source,
                size,
                flags,
                heap: is_std_heap(address, len as u64, size as u64, flags),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    extern crate alloc;
    use super::*;
    use alloc::vec::Vec;

    fn image(entry: u32, regions: &[[u32; 4]], data: &[u8]) -> Vec<u8> {
        let mut result = MAGIC.to_vec();
        result.extend(entry.to_le_bytes());
        result.extend((regions.len() as u32).to_le_bytes());
        for v in regions.iter().flatten() {
            result.extend(v.to_le_bytes());
        }
        result.extend(data);
        result
    }

    #[test]
    fn exact_bytes_bss_and_heap() {
        let bytes = image(
            1,
            &[[0, 2, 2, 5], [4096, 1, 7, 6], [3 << 20, 0, 4 << 20, 6]],
            b"abc",
        );
        let app = Image::parse(&bytes).unwrap();
        assert_eq!(app.entry(), APP_BASE + 1);
        let mut ranges = app.regions();
        assert_eq!(ranges.len(), 3);
        assert_eq!(ranges.next().unwrap().data, b"ab");
        let data = ranges.next().unwrap();
        assert_eq!(
            (data.address, data.data, data.size, data.heap),
            (APP_BASE + 4096, &b"c"[..], 7, false)
        );
        let heap = ranges.next().unwrap();
        assert!(heap.heap && heap.data.is_empty());
        assert_eq!(heap.size, 4 << 20);
        for n in 0..bytes.len() {
            assert!(Image::parse(&bytes[..n]).is_err());
        }
        drop(ranges);
        let mut extra = bytes;
        extra.push(0);
        assert_eq!(Image::parse(&extra).unwrap_err(), Error::Length);
    }

    #[test]
    fn rejects_other_formats_and_unknown_architectures() {
        let mut bytes = image(0, &[[0, 1, 1, 5]], b"x");
        for i in 0..MAGIC.len() {
            bytes[i] ^= 1;
            assert_eq!(Image::parse(&bytes).unwrap_err(), Error::Format);
            bytes[i] ^= 1;
        }
        bytes[..4].copy_from_slice(b"\x7fELF");
        assert_eq!(Image::parse(&bytes).unwrap_err(), Error::Format);
        for n in [0, 33, u32::MAX] {
            let mut raw = image(0, &[[0, 1, 1, 5]], b"x");
            raw[12..16].copy_from_slice(&n.to_le_bytes());
            assert_eq!(Image::parse(&raw).unwrap_err(), Error::Length);
        }
    }

    #[test]
    fn checks_entry_permissions_order_and_file_extent() {
        for entry in [0, 5, 8, 4096, u32::MAX] {
            let bytes = image(entry, &[[4, 1, 4, 5], [4096, 1, 1, 6]], b"ab");
            assert_eq!(Image::parse(&bytes).unwrap_err(), Error::Entry);
        }
        for flags in [0, 1, 2, 3, 7, 8, u32::MAX] {
            assert_eq!(
                Image::parse(&image(0, &[[0, 1, 2, flags]], b"x")).unwrap_err(),
                Error::Permissions
            );
        }
        for bad in [
            [1, 1, 1, 4],
            [0, 1, 1, 6],
            [2, 1, 0, 6],
            [2, 0, 0, 6],
            [2, 1, u32::MAX, 6],
            [u32::MAX, 1, 1, 4],
            [512 << 10, 1, 1, 5],
        ] {
            let bytes = image(0, &[[0, 1, 2, 5], bad], b"xy");
            assert_eq!(Image::parse(&bytes).unwrap_err(), Error::Region);
        }
    }

    #[test]
    fn only_a_single_final_heap_can_extend_the_window() {
        let text = [1 << 20, 1, 1, 5];
        let heap = [3 << 20, 0, 4 << 20, 6];
        let wide = [10 << 20, 0, 5 << 20, 6];
        for desc in [&[text, heap][..], &[text, wide]] {
            assert!(Image::parse(&image(text[0], desc, b"x")).is_ok());
        }
        for desc in [
            &[text][..],
            &[text, heap, wide],
            &[text, wide, heap],
            &[text, [3 << 20, 0, 1, 6]],
            &[text, [2 << 20, 0, (1 << 20) + 1, 6], heap],
            &[text, [14 << 20, 0, 2 << 20, 6]],
        ] {
            assert_eq!(
                Image::parse(&image(text[0], desc, b"x")).unwrap_err(),
                Error::Region
            );
        }
    }
}
