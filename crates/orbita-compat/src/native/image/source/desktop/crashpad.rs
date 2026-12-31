//! One independently admitted reporting helper for the verified browser.
//! Names and layout are additional restrictions. Only the pinned reader
//! can produce a disk image, and the kernel authenticates both sources.
use super::{
    AUX, Arc, DiskImage, Error, Gate, HEADER, RECORD, REQUEST, Result, SPLIT_PROFILE,
    SPLIT_REPLY, extra::DesktopSupplement, word,
};
use orbita_fs::FileSource;

/// Exact basename of the selected file on the protected volume.
pub const OWNER: &str = "yandex_browser";
/// Sole executable sibling admitted by this profile.
pub const HANDLER: &str = "chrome_crashpad_handler";
/// Logical length covered by the independently pinned owner page table.
pub const BROWSER_BYTES: usize = 307_981_736;
/// Logical length covered by the independently pinned helper page table.
pub const HANDLER_BYTES: usize = 1_724_304;

const HEADERS: usize = 12;
const USED: usize = REQUEST + AUX * HEADERS;
// libc, libdl, libm, libpthread, the interpreter and libgcc_s.
const IMPORTS: u64 = 0xf | (1 << 14) | (1 << 29);
const LOADS: [[u32; 5]; 4] = [
    [0, 0, 241_272, 241_272, 4],
    [245_376, 241_280, 1_347_440, 1_347_440, 5],
    [1_596_928, 1_588_736, 62_352, 66_048, 6],
    [1_667_072, 1_654_784, 66_408, 138_752, 6],
];

/// A constrained result of the ordinary four-load desktop gate.
pub struct Handler(DiskImage);

impl Handler {
    /// Borrow the checked plan for one independently authorized tool.
    pub fn image(&self) -> &DiskImage { &self.0 }
}

fn shape(size: usize, used: usize, reply: &[u8]) -> bool {
    if size != HANDLER_BYTES || used != USED || reply.len() != SPLIT_REPLY
        || word(reply, 12) as usize != HEADERS || word(reply, 16) != 4
        || word(reply, 20) != SPLIT_PROFILE
        || reply[SPLIT_REPLY - 8..] != IMPORTS.to_le_bytes()
    {
        return false;
    }
    reply[HEADER..SPLIT_REPLY - 8].chunks_exact(RECORD).zip(LOADS).all(|(row, expected)| {
        expected.iter().enumerate().all(|(i, &value)| word(row, i * 4) == value)
    })
}

impl Gate {
    pub(in crate::native) fn finish_crashpad(
        self, source: Arc<dyn FileSource>, size: usize, used: usize, reply: &[u8],
        extra: &DesktopSupplement,
    ) -> Result<Handler> {
        if source.range_failed() || !shape(size, used, reply)
            || self.extra.as_ref() != Some(&(1_648_608..1_649_120))
            || self.desktop.as_ref().and_then(|m| m.0[0].as_ref()) != Some(&(736..764))
            || !extra.available() || Arc::ptr_eq(&source, extra.archive())
        {
            return Err(Error::Layout);
        }
        // Preserve every normal entry, offset, protection and import check.
        // The child cannot request a different supplement from the medium.
        let image = self.finish_disk(source, size, used, reply, || Some(extra.clone()))?;
        if image.source().range_failed() || image.source().range_len() != Some(size)
            || image.supplement().is_none() || image.imports() != IMPORTS || !extra.available()
        {
            return Err(Error::Layout);
        }
        Ok(Handler(image))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    fn reply() -> Vec<u8> {
        let mut out = Vec::from(*b"ORBRNG\x01\x01");
        for value in [245_376, HEADERS as u32, 4, SPLIT_PROFILE] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        for row in LOADS {
            for value in row { out.extend_from_slice(&value.to_le_bytes()); }
        }
        out.extend_from_slice(&IMPORTS.to_le_bytes());
        out
    }

    #[test]
    fn helper_geometry_and_all_six_direct_imports_are_exact() {
        let mut data = reply();
        assert!(shape(HANDLER_BYTES, USED, &data));
        assert!(!shape(BROWSER_BYTES, USED, &data));
        assert!(!shape(HANDLER_BYTES, USED - 1, &data));
        for n in 0..data.len() {
            assert!(!shape(HANDLER_BYTES, USED, &data[..n]));
        }
        for i in 12..data.len() {
            data[i] ^= 1;
            assert!(!shape(HANDLER_BYTES, USED, &data));
            data[i] ^= 1;
        }
    }

    #[test]
    fn ordinary_gate_still_owns_entry_and_range_validation() {
        let mut data = reply();
        for (offset, value) in [(8, 0u32), (0, 0), (8, 1_596_928)] {
            data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            assert!(shape(HANDLER_BYTES, USED, &data));
            assert!(validate(&data).is_err());
            data = reply();
        }
        assert!(validate(&data).is_ok());
    }

    fn validate(reply: &[u8]) -> Result<super::super::Plan> {
        super::super::validate(
            HANDLER_BYTES, USED, reply, 1_648_608..1_649_120,
            [736..764, 12_384..12_816], Some(22_935..23_179), super::super::GENERAL,
            #[cfg(feature = "source-desktop-tool")] None,
        )
    }
}
