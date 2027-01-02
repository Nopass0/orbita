//! One immutable child of the complete private distribution. A helper with
//! the same basename from another application cannot obtain this binding.
use super::{
    Arc, DesktopSupplement, DiskImage, Error, FileSource, FsError, Gate, HEADER,
    MemoryVolume, Pair, RECORD, Result, SPLIT_REPLY, USED, bind, word,
};
use super::super::SPLIT_PROFILE;

/// Exact child basename in this owner's private directory.
pub const NAME: &str = "chrome_crashpad_handler";
/// No search directory or public alias is consulted.
pub const PATH: &str = "/programs/.Discord.tools/chrome_crashpad_handler";
/// Original length of the executable in the pinned 1.0.177 x64 archive.
pub const BYTES: usize = 1_918_544;

pub(super) const PAGES: [u8; 32] = [
    0x5a, 0x05, 0xc2, 0xf3, 0xda, 0x7f, 0x3e, 0x6c,
    0x22, 0x3e, 0xb3, 0xe5, 0x25, 0xd8, 0xe2, 0xcb,
    0xdd, 0x3c, 0x3f, 0xeb, 0x58, 0x6d, 0x1d, 0x94,
    0x2b, 0xd1, 0x80, 0x3d, 0xf3, 0x54, 0x8b, 0xae,
];

// libc, libdl, libm, libpthread, libglib, the interpreter and libgcc_s.
const IMPORTS: u64 = 0xf | (1 << 10) | (1 << 14) | (1 << 29);
const LOADS: [[u32; 5]; 4] = [
    [0, 0, 239_484, 239_484, 4],
    [243_584, 239_488, 1_547_440, 1_547_440, 5],
    [1_795_136, 1_786_944, 57_472, 60_352, 6],
    [1_859_584, 1_847_296, 68_224, 136_896, 6],
];

impl Pair {
    /// Verify all four page tables before publishing any sibling.
    pub fn install_with_reporter(
        fs: &mut MemoryVolume,
        owner: (Arc<dyn FileSource>, &'static [u8]),
        library: (Arc<dyn FileSource>, &'static [u8]),
        addon: (Arc<dyn FileSource>, &'static [u8]),
        reporter: (Arc<dyn FileSource>, &'static [u8]),
    ) -> core::result::Result<Self, FsError> {
        if [&owner.0, &library.0, &addon.0].into_iter().any(|f| Arc::ptr_eq(f, &reporter.0)) {
            return Err(FsError::Corrupted);
        }
        let mut pair = Self::with_extension(owner.0, owner.1, library.0, library.1, addon.0, addon.1)?;
        pair.reporter = Some(bind(reporter.0, reporter.1, BYTES, PAGES)?);
        pair.mount(fs)
    }

    /// Only the installed inode can supply the reader's input.
    pub fn reporter(&self) -> Option<&Arc<dyn FileSource>> { self.reporter.as_ref() }
}

/// Both the owner and disk image must still match when dispatched.
pub struct Reporter {
    owner: Arc<dyn FileSource>,
    image: DiskImage,
}

impl Reporter {
    /// Exact immutable owner supplied by the authenticated installation.
    pub fn owner(&self) -> &Arc<dyn FileSource> { &self.owner }

    /// The independently admitted four-span source.
    pub fn image(&self) -> &DiskImage { &self.image }
}

fn shape(size: usize, used: usize, reply: &[u8]) -> bool {
    if size != BYTES || used != USED || reply.len() != SPLIT_REPLY
        || word(reply, 12) as usize != super::HEADERS || word(reply, 16) != 4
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
    pub(in crate::native) fn finish_origin_reporter(
        self, source: Arc<dyn FileSource>, size: usize, used: usize, reply: &[u8],
        files: &Pair, extra: &DesktopSupplement,
    ) -> Result<Reporter> {
        if !files.available() || !files.reporter().is_some_and(|f| Arc::ptr_eq(f, &source))
            || !shape(size, used, reply)
            || self.extra.as_ref() != Some(&(1_841_848..1_842_376))
            || self.desktop.as_ref().and_then(|m| m.0[0].as_ref()) != Some(&(736..764))
            || !extra.available() || Arc::ptr_eq(&source, extra.archive())
        {
            return Err(Error::Layout);
        }
        let image = self.finish_disk(source, size, used, reply, || Some(extra.clone()))?;
        if !files.available() || image.imports() != IMPORTS
            || !image.supplement().is_some_and(DesktopSupplement::available)
        {
            return Err(Error::Layout);
        }
        Ok(Reporter { owner: files.owner().clone(), image })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    fn reply() -> Vec<u8> {
        let mut out = Vec::from(*b"ORBRNG\x01\x01");
        for value in [LOADS[1][0], 12, 4, SPLIT_PROFILE] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        for row in LOADS {
            for value in row { out.extend_from_slice(&value.to_le_bytes()); }
        }
        out.extend_from_slice(&IMPORTS.to_le_bytes());
        out
    }

    #[test]
    fn exact_child_has_its_own_length_geometry_and_seven_imports() {
        let mut data = reply();
        assert_eq!(IMPORTS.count_ones(), 7);
        assert!(shape(BYTES, USED, &data));
        assert!(!shape(1_724_304, USED, &data));
        assert!(!shape(BYTES, USED - 1, &data));
        for n in 0..data.len() {
            assert!(!shape(BYTES, USED, &data[..n]));
        }
        for i in 12..data.len() {
            data[i] ^= 1;
            assert!(!shape(BYTES, USED, &data));
            data[i] ^= 1;
        }
    }

    #[test]
    fn normal_gate_checks_the_entry_and_read_ranges() {
        use super::super::super::{GENERAL, validate};
        let check = |data: &[u8]| validate(
            BYTES, USED, data, 1_841_848..1_842_376,
            [736..764, 12_488..12_920], Some(23_106..23_367), GENERAL,
            #[cfg(feature = "source-desktop-tool")] None,
        );
        let mut data = reply();
        assert!(check(&data).is_ok());
        for (offset, value) in [(8, 0u32), (0, 0), (8, LOADS[2][0])] {
            data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            assert!(shape(BYTES, USED, &data));
            assert!(check(&data).is_err());
            data = reply();
        }
    }
}
