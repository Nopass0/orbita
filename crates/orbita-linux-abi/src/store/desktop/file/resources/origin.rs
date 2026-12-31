//! Only the immutable library paired with the exact source image at admission.
//! No path search or execution authority is derived from a data file.
use super::{
    Arc, BAD, Bound, DENIED, DesktopFile, FileSource, IO, Input, Member, MemoryVolume, Plan, Range,
    Rc, Reader, Result, Store, Vec,
};
use orbita_compat::native::image::source::origin::{LIBRARY_BYTES as BYTES, OWNER_BYTES};
use sha2::{Digest, Sha256};

const MAIN: &str = "/opt/Discord/Discord";
const DISK: &str = "/programs/.Discord.tools/libffmpeg.so";
const GUEST: &str = "/opt/Discord/libffmpeg.so";

// Reviewed 1.0.177 x64 metadata. The empty 16-byte TLS template contains
// no input bytes. Its aligned anchor is the first RW segment. No mapped
// payload outside the source headers is changed.
const SOURCE: [u8; 32] = [
    0x9c, 0xb6, 0x46, 0xdf, 0x7e, 0xb, 0xb1, 0xa1, 0xb7, 0xcf, 0x20, 0xe9, 0xac, 0xf5, 0x5b, 0xfd,
    0x27, 0x3c, 0x95, 0xdd, 0x2e, 0xd7, 0x12, 0x22, 0xff, 0xd0, 0xf7, 0xd5, 0xfb, 0x3e, 0x3b, 0x1c,
];
const IMAGE: [u8; 32] = [
    0xcd, 0xa6, 0xf2, 0x9f, 0x71, 0x21, 0x5, 0x4b, 0x6e, 0xc, 0xeb, 0xe8, 0x58, 0x4a, 0x37, 0xa6,
    0xa7, 0x29, 0x98, 0x47, 0x65, 0x49, 0x22, 0x5b, 0x95, 0xc6, 0x9, 0x4c, 0xd3, 0x5, 0xfc, 0xc,
];
const FIRST: usize = 64 + 11 * 56;
const LAST: usize = 2_217_312;
const ROWS: [[u32; 7]; 10] = [
    [1, 1, 0, 0, 567280, 567280, 4096],
    [1, 5, 567280, 571376, 1480048, 1480048, 4096],
    [1, 3, 2047328, 2055520, 169816, 172704, 4096],
    [1, 3, 2217144, 2229432, 168, 777992, 4096],
    [3, 1, 2047328, 2055520, 0, 16, 8],
    [2, 3, 2214944, 2223136, 528, 528, 8],
    [5, 1, 2047328, 2055520, 169816, 172704, 1],
    [4, 1, 544364, 544364, 3532, 3532, 4],
    [6, 3, 0, 0, 0, 0, 0],
    [7, 1, 680, 680, 36, 36, 4],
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

impl Plan {
    pub(crate) fn with_origin(
        mut self,
        fs: &MemoryVolume,
        source: Arc<dyn FileSource>,
    ) -> Result<Self> {
        if self.main.guest != MAIN
            || self.main.len != OWNER_BYTES
            || self.files.is_empty()
            || self.origin.is_some()
            || self.epoch != fs.desktop_epoch()
        {
            return Err(DENIED);
        }
        #[cfg(feature = "source-tools")]
        if self.tool.is_some() {
            return Err(DENIED);
        }
        self.main.check(fs, self.uid, true)?;
        let input = Input::bind(fs, self.uid, DISK.into(), GUEST.into(), source, false)?;
        if input.len != BYTES
            || input.inode == self.main.inode
            || self
                .files
                .iter()
                .any(|file| file.inode == input.inode || file.guest.eq_ignore_ascii_case(GUEST))
        {
            return Err(DENIED);
        }
        self.origin = Some(input);
        Ok(self)
    }
}

impl Bound {
    pub(crate) fn is_origin_module(&self, key: &str) -> bool {
        key == GUEST && self.plan.origin.is_some()
    }
}

struct Module {
    file: DesktopFile,
    owner: Arc<dyn FileSource>,
}

pub(super) fn install(
    store: &mut Store,
    main: &Input,
    input: &Input,
) -> core::result::Result<Rc<dyn Reader>, &'static str> {
    if store.pending.origin.is_some()
        || main.guest != MAIN
        || !main.current()
        || main.len != OWNER_BYTES
        || input.guest != GUEST
        || input.disk != DISK
        || !input.current()
        || input.len != BYTES
        || !store
            .pending
            .system
            .as_ref()
            .is_some_and(|s| s.authorized())
        || !store.pending.owner.as_ref().is_some_and(|s| s.authorized())
        || store.has_file(GUEST)
        || store.dirs.contains(GUEST)
        || store.links.contains_key(GUEST)
        || store.hardlinks.contains_key(GUEST)
        || store.command_images.contains_key(GUEST)
    {
        return Err(BAD);
    }
    let reader = Rc::new(Module {
        file: DesktopFile::open(input.source.clone()).map_err(|_| BAD)?,
        owner: main.source.clone(),
    });
    let member = Member::new(GUEST.into(), BYTES, reader.clone());
    store.pending.files.insert(GUEST.into(), Rc::new(member));
    store.modes.insert(GUEST.into(), 0o444);
    store.pending.origin = Some(reader.clone());
    Ok(reader)
}

impl Module {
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
            || self.owner.range_failed()
            || self.owner.range_len() != Some(OWNER_BYTES)
    }
    fn authorized(&self) -> bool {
        !self.failed() && self.file.authorized()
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
        if result.is_err() {
            self.file.failed.set(true);
        }
        result.map(Some)
    }
}

#[cfg(test)]
mod tests;
