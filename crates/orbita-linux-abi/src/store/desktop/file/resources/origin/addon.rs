//! The reviewed sibling uses ordinary descriptor and library mappings.
//! No search, executable registration or automatic loading is performed.
use super::*;
use orbita_compat::native::image::source::origin::{ADDON_BYTES, ADDON_PATH};

pub(super) const PROFILE: Layout = Layout {
    disk: ADDON_PATH,
    guest: "/opt/Discord/updater.node",
    bytes: ADDON_BYTES,
    first: 64 + 9 * 56,
    last: 5_743_768,
    entry: 352_960,
    rows: &[
        [1, 1, 0, 0, 348824, 348824, 4096],
        [1, 5, 352256, 352256, 3508561, 3508561, 4096],
        [1, 1, 3862528, 3862528, 1610576, 1610576, 4096],
        [1, 3, 5475088, 5479184, 268680, 270208, 4096],
        [2, 3, 5722864, 5726960, 592, 592, 8],
        [3, 1, 5475088, 5479184, 152, 736, 8],
        [4, 1, 5001896, 5001896, 71212, 71212, 4],
        [6, 3, 0, 0, 0, 0, 16],
        [5, 1, 5475088, 5479184, 251120, 251120, 1],
    ],
    original: [
        0xad, 0x9b, 0xd1, 0x23, 0x73, 0x3b, 0xa2, 0x90, 0x37, 0x01, 0x8c, 0x66, 0xc4, 0x63, 0x7a,
        0xfd, 0x1f, 0xd7, 0xbf, 0xb5, 0xff, 0x09, 0x4e, 0x6c, 0xa1, 0xf8, 0xf9, 0xef, 0x76, 0xb0,
        0xfb, 0x6b,
    ],
    expected: [
        0x8a, 0x87, 0xef, 0x71, 0xc4, 0x62, 0x81, 0x9a, 0x79, 0xb0, 0x78, 0x79, 0x7c, 0xa3, 0x83,
        0x99, 0x8e, 0xfa, 0x82, 0x74, 0x00, 0xe8, 0x94, 0x81, 0xf1, 0x71, 0xb9, 0x35, 0x0e, 0xa7,
        0x03, 0xd9,
    ],
};

impl Plan {
    pub(crate) fn with_addon(
        mut self,
        fs: &MemoryVolume,
        source: Arc<dyn FileSource>,
    ) -> Result<Self> {
        let media = self.origin.as_ref().ok_or(DENIED)?;
        if self.main.guest != MAIN
            || self.main.len != OWNER_BYTES
            || self.epoch != fs.desktop_epoch()
            || self.addon.is_some()
            || !self
                .files
                .iter()
                .any(|f| f.guest == ARCHIVE_GUEST && f.len == ARCHIVE_BYTES)
        {
            return Err(DENIED);
        }
        self.main.check(fs, self.uid, true)?;
        media.check(fs, self.uid, false)?;
        let input = Input::bind(
            fs,
            self.uid,
            PROFILE.disk.into(),
            PROFILE.guest.into(),
            source,
            false,
        )?;
        if input.len != PROFILE.bytes
            || input.inode == self.main.inode
            || input.inode == media.inode
            || self
                .files
                .iter()
                .any(|f| f.inode == input.inode || f.guest.eq_ignore_ascii_case(PROFILE.guest))
        {
            return Err(DENIED);
        }
        self.addon = Some(input);
        Ok(self)
    }
}

pub(super) struct Extension(pub(super) Rc<Module>);

impl Reader for Extension {
    fn whole_on_read(&self) -> bool {
        true
    }
    fn failed(&self) -> bool {
        self.0.failed()
    }
    fn authorized(&self) -> bool {
        self.0.authorized()
    }
    fn io_usage(&self) -> Option<(u64, u64)> {
        self.0.addon.as_ref()?.io_usage()
    }
    fn load(
        &self,
        name: &str,
        range: Range<usize>,
        rights: Option<u32>,
    ) -> Result<Option<Vec<u8>>> {
        let file = self.0.addon.as_ref().ok_or(DENIED)?;
        self.0.load_library(file, &PROFILE, name, range, rights)
    }
}

#[cfg(all(feature = "source-key-proof", not(feature = "tools")))]
fn covers_code(offset: u64, size: u64) -> bool {
    // Only initialized bytes in an RX load count, never its padding or BSS.
    size != 0
        && PROFILE
            .rows
            .iter()
            .any(|&[kind, rights, start, _, stored, _, _]| {
                let start = u64::from(start);
                kind == 1
                    && rights == 5
                    && stored != 0
                    && offset < start + u64::from(stored)
                    && offset.saturating_add(size) > start
            })
}

#[cfg(all(feature = "source-key-proof", not(feature = "tools")))]
impl Bound {
    pub(crate) fn addon_status(&self) -> Option<u8> {
        let (member, mapped) = self.addon_receipt.as_ref()?;
        // Presence, verified image and a successful RX mmap are distinct.
        Some(1 | u8::from(member.complete_image().is_some()) << 1 | u8::from(mapped.get()) << 2)
    }

    pub(crate) fn addon_rx(&self, bytes: &crate::store::Bytes, offset: u64, size: u64) {
        if let Some((member, mapped)) = &self.addon_receipt
            && !mapped.get()
            && member
                .complete_image()
                .is_some_and(|image| Rc::ptr_eq(image, bytes))
            && covers_code(offset, size)
        {
            mapped.set(true);
        }
    }
}

#[cfg(all(test, feature = "source-key-proof", not(feature = "tools")))]
#[test]
fn rx_observation_needs_a_nonempty_intersection_with_stored_code() {
    let start = 352_256;
    let end = start + 3_508_561;
    for (offset, count) in [(0, start), (start, 0), (end, 4096), (u64::MAX, 4096)] {
        assert!(!covers_code(offset, count));
    }
    for (offset, count) in [(0, start + 1), (start, 1), (end - 1, 1), (start, 4096)] {
        assert!(covers_code(offset, count));
    }
}
