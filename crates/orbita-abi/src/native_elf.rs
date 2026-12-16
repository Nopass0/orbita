//! Read-only format and range preflight for Orbita's native app loader.

use crate::{APP_BASE, APP_IMAGE_LIMIT, STD_HEAP_BASE, buffer_fits, is_std_heap};

/// Why a candidate does not meet the native loader's layout contract.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error { NotElf, UnsupportedElf, NoEntry, EntryOutOfRange, SegmentOutOfRange }

/// One verified copy and zero-fill description. This module writes no memory.
#[derive(Clone, Copy, Debug)]
pub struct Segment<'a> {
    /// Destination in the reserved application region.
    pub address: u64,
    /// Exact file bytes to copy.
    pub bytes: &'a [u8],
    /// Additional zero bytes to initialize after the copy.
    pub zero_bytes: usize,
}

/// A borrowed verified image, not an executing process or authentication.
pub struct NativeImage<'a> {
    image: &'a [u8],
    table: &'a [u8],
    ph_size: usize,
    entry: u64,
}

fn u16_at(data: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(data[offset..offset + 2].try_into().unwrap())
}
fn u32_at(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap())
}
fn u64_at(data: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(data[offset..offset + 8].try_into().unwrap())
}

impl<'a> NativeImage<'a> {
    /// Check the existing fixed native layout without loading or reserving pages.
    ///
    /// Only the image, its decoded header and the declared app-region limits
    /// participate. A successful preflight does not verify program behavior.
    pub fn parse(image: &'a [u8]) -> Result<Self, Error> {
        if image.len() < 64 || &image[..4] != b"\x7fELF" {
            return Err(Error::NotElf);
        }
        if image[4] != 2 || image[5] != 1 || u16_at(image, 16) != 2 || u16_at(image, 18) != 0x3e {
            return Err(Error::UnsupportedElf);
        }
        let entry = u64_at(image, 24);
        let offset = usize::try_from(u64_at(image, 32)).map_err(|_| Error::UnsupportedElf)?;
        let ph_size = usize::from(u16_at(image, 54));
        let ph_count = usize::from(u16_at(image, 56));
        if entry == 0 {
            return Err(Error::NoEntry);
        }
        if ph_size < 56 || ph_count == 0 {
            return Err(Error::UnsupportedElf);
        }
        let table_size = ph_count.checked_mul(ph_size).ok_or(Error::UnsupportedElf)?;
        let table = image.get(offset..).and_then(|tail| tail.get(..table_size)).ok_or(Error::UnsupportedElf)?;
        let headers = table.chunks_exact(ph_size).filter(|ph| u32_at(ph, 0) == 1);
        let heap = |ph: &[u8]| is_std_heap(u64_at(ph, 24), u64_at(ph, 32), u64_at(ph, 40), u32_at(ph, 4));
        let limit = if headers.clone().any(heap) { STD_HEAP_BASE } else { APP_IMAGE_LIMIT };
        if !(APP_BASE..limit).contains(&entry) {
            return Err(Error::EntryOutOfRange);
        }
        for ph in headers {
            let (off, addr, size, mem) = (u64_at(ph, 8), u64_at(ph, 24), u64_at(ph, 32), u64_at(ph, 40));
            if size > mem || off.checked_add(size).is_none_or(|end| end > image.len() as u64) {
                return Err(Error::UnsupportedElf);
            }
            if !heap(ph) && !buffer_fits(APP_BASE..limit, addr, mem) {
                return Err(Error::SegmentOutOfRange);
            }
        }
        Ok(Self { image, table, ph_size, entry })
    }

    /// Entry point accepted by the layout preflight.
    pub const fn entry(&self) -> u64 { self.entry }

    /// Yield validated source slices and destinations in file header order.
    pub fn segments(&self) -> impl Iterator<Item = Segment<'a>> + '_ {
        self.table.chunks_exact(self.ph_size).filter(|ph| u32_at(ph, 0) == 1)
            .map(|ph| {
                let offset = u64_at(ph, 8) as usize;
                let size = u64_at(ph, 32) as usize;
                Segment { address: u64_at(ph, 24), bytes: &self.image[offset..offset + size],
                    zero_bytes: u64_at(ph, 40) as usize - size }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn describes_an_ordinary_image_and_rejects_truncation() {
        let mut input = [0u8; 123];
        input[..4].copy_from_slice(b"\x7fELF");
        input[4] = 2;
        input[5] = 1;
        input[16..18].copy_from_slice(&2u16.to_le_bytes());
        input[18..20].copy_from_slice(&0x3eu16.to_le_bytes());
        input[24..32].copy_from_slice(&APP_BASE.to_le_bytes());
        input[32..40].copy_from_slice(&64u64.to_le_bytes());
        input[54..56].copy_from_slice(&56u16.to_le_bytes());
        input[56..58].copy_from_slice(&1u16.to_le_bytes());
        input[64..68].copy_from_slice(&1u32.to_le_bytes());
        input[72..80].copy_from_slice(&120u64.to_le_bytes());
        input[88..96].copy_from_slice(&APP_BASE.to_le_bytes());
        input[96..104].copy_from_slice(&3u64.to_le_bytes());
        input[104..112].copy_from_slice(&7u64.to_le_bytes());
        input[120..].copy_from_slice(b"orb");
        let result = NativeImage::parse(&input).unwrap();
        assert_eq!(result.entry(), APP_BASE);
        let segment = result.segments().next().unwrap();
        assert_eq!((segment.address, segment.bytes, segment.zero_bytes), (APP_BASE, &b"orb"[..], 4));
        assert_eq!(result.segments().count(), 1);
        assert!(matches!(NativeImage::parse(&input[..122]), Err(Error::UnsupportedElf)));
        assert!(matches!(NativeImage::parse(b"ordinary truncated file"), Err(Error::NotElf)));
    }
}
