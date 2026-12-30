//! One immutable private module from the same verified browser release.
//! The USB file is untouched. No package scan, interpreter or parsing of
//! untrusted program headers is performed in the kernel.
use super::{
    BAD, Bound, DENIED, DesktopFile, Input, Member, Queued, Reader, Result, Store, parent,
};
use alloc::{rc::Rc, vec::Vec};
#[cfg(feature = "source-child-proof")]
use core::cell::Cell;
use core::ops::Range;
use sha2::{Digest, Sha256};

const DISK: &str = "/programs/.yandex_browser.tools/yandex-widget.so";
const GUEST: &str = "/opt/yandex_browser/widgets/common.so";
const BYTES: usize = 9_585_568;
const IO: i32 = 5;

// Reviewed metadata from scripts/desktop_library_report.py, Yandex
// 26.12.1.2549-1. The six ORBIMG4 records describe this digest only.
const SOURCE: [u8; 32] = [
    0x4d, 0x77, 0xd6, 0x24, 0xcd, 0x60, 0x6e, 0x26, 0x5a, 0x1f, 0xf5, 0xb8, 0x8e, 0xf, 0x9c, 0x7f,
    0x5e, 0xf, 0xd5, 0x6b, 0x99, 0xfe, 0x46, 0xf8, 0xb0, 0xfd, 0x19, 0x45, 0x8a, 0x41, 0x18, 0x83,
];
const IMAGE: [u8; 32] = [
    0xcc, 0x7e, 0xcf, 0xdb, 0xf2, 0xa0, 0x1b, 0xa9, 0x8c, 0x88, 0x8, 0x28, 0x80, 0x75, 0xf2, 0xed,
    0x32, 0xd4, 0x93, 0x87, 0x70, 0xe1, 0xdc, 0x95, 0xb1, 0x7, 0xff, 0x98, 0x9f, 0xc, 0xc9, 0xe2,
];
const FIRST: usize = 64 + 7 * 56;
const LAST: usize = 9_584_768;
const ROWS: [[u32; 7]; 6] = [
    [1, 1, 0, 0, 3_168_114, 3_168_114, 16384],
    [1, 5, 3_178_496, 3_178_496, 6_395_184, 6_395_184, 16384],
    [1, 3, 9_584_640, 9_584_640, 128, 128, 16384],
    [7, 1, 456, 456, 32, 32, 4],
    [2, 3, 9_584_640, 9_584_640, 96, 96, 8],
    [6, 3, 0, 0, 0, 0, 1],
];

fn native(bytes: &mut [u8], original: [u8; 32], expected: [u8; 32]) -> Result<()> {
    if bytes.len() != BYTES || Sha256::digest(&*bytes)[..] != original {
        return Err(IO);
    }
    bytes[..FIRST].fill(0);
    bytes[LAST..].fill(0);
    bytes[..8].copy_from_slice(b"ORBIMG\x04\x01");
    let size = 64 + ROWS.len() * 28;
    for (slot, word) in bytes[12..24]
        .chunks_exact_mut(4)
        .zip([BYTES, ROWS.len(), size])
    {
        slot.copy_from_slice(&(word as u32).to_le_bytes());
    }
    for (slot, word) in bytes[64..size]
        .chunks_exact_mut(4)
        .zip(ROWS.iter().flatten())
    {
        slot.copy_from_slice(&word.to_le_bytes());
    }
    crate::image::validate_library(bytes).map_err(|_| IO)?;
    if Sha256::digest(&*bytes)[..] != expected {
        return Err(IO);
    }
    Ok(())
}

impl Queued {
    pub(crate) fn with_widget(mut self, fs: &orbita_fs::MemoryVolume) -> Result<Self> {
        if self.widget.is_some()
            || self.input.guest != "/opt/yandex_browser/chrome_crashpad_handler"
            || self.epoch != fs.desktop_epoch()
            || parent(&self.input.disk) != parent(DISK)
        {
            return Err(DENIED);
        }
        self.check(fs)?;
        let source = fs.file_source(DISK).map_err(|_| DENIED)?;
        let file = Input::bind(fs, self.uid, DISK.into(), GUEST.into(), source, false)?;
        if file.len != BYTES || file.inode == self.input.inode {
            return Err(DENIED);
        }
        self.widget = Some(file);
        Ok(self)
    }
}

pub(super) struct Module {
    file: DesktopFile,
    #[cfg(feature = "source-child-proof")]
    verified: Cell<Option<bool>>,
}

impl Module {
    pub(super) fn install(
        input: &Input,
        store: &mut Store,
    ) -> core::result::Result<Rc<Self>, &'static str> {
        let dir = parent(GUEST);
        if input.guest != GUEST
            || input.disk != DISK
            || !input.current()
            || input.len != BYTES
            || !store
                .pending
                .system
                .as_ref()
                .is_some_and(|s| s.authorized())
            || !store.pending.owner.as_ref().is_some_and(|s| s.authorized())
            || [dir, GUEST].iter().any(|&p| {
                store.has_file(p)
                    || store.dirs.contains(p)
                    || store.links.contains_key(p)
                    || store.hardlinks.contains_key(p)
                    || store.command_images.contains_key(p)
            })
        {
            return Err(BAD);
        }
        let module = Rc::new(Self {
            file: DesktopFile::open(input.source.clone()).map_err(|_| BAD)?,
            #[cfg(feature = "source-child-proof")]
            verified: Cell::new(None),
        });
        store.mkdir_all(dir);
        store.modes.insert(dir.into(), 0o555);
        store.modes.insert(GUEST.into(), 0o444);
        let member = Member::new(GUEST.into(), BYTES, module.clone());
        store.pending.files.insert(GUEST.into(), Rc::new(member));
        Ok(module)
    }

    fn read_once(&self) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(BYTES).map_err(|_| 12)?;
        bytes.resize(BYTES, 0);
        self.file.read(0, &mut bytes)?;
        native(&mut bytes, SOURCE, IMAGE)?;
        if !self.authorized() {
            return Err(IO);
        }
        Ok(bytes)
    }
}

impl Reader for Module {
    fn whole_on_read(&self) -> bool {
        true
    }
    fn failed(&self) -> bool {
        self.file.failed()
    }
    fn authorized(&self) -> bool {
        self.file.authorized()
    }
    fn io_usage(&self) -> Option<(u64, u64)> {
        self.file.io_usage()
    }

    fn load(
        &self,
        name: &str,
        range: Range<usize>,
        rights: Option<u32>,
    ) -> Result<Option<Vec<u8>>> {
        if name != GUEST || !self.authorized() {
            return Err(IO);
        }
        // Use the ordinary, complete-library mmap and W^X policy. A private
        // descriptor never supplies unauthenticated individual mappings.
        if rights.is_some() {
            return Ok(None);
        }
        if range != (0..BYTES) {
            return Err(DENIED);
        }
        let result = self.read_once();
        #[cfg(feature = "source-child-proof")]
        self.verified.set(Some(result.is_ok()));
        if result.is_err() {
            self.file.failed.set(true);
        }
        result.map(Some)
    }
}

impl Bound {
    pub(crate) fn is_widget(&self, key: &str) -> bool {
        key == GUEST && self.tool.as_ref().is_some_and(|t| t.widget.is_some())
    }

    #[cfg(feature = "source-child-proof")]
    pub(crate) fn take_widget_result(&self) -> Option<bool> {
        self.tool.as_ref()?.widget.as_ref()?.verified.take()
    }
}

#[cfg(test)]
mod tests;
