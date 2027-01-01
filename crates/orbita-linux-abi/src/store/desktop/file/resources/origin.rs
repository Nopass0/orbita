//! Only the immutable library paired with the exact source image at admission.
//! No path search or execution authority is derived from a data file.
use super::{
    Arc, BAD, Bound, DENIED, DesktopFile, FileSource, IO, Input, Member, MemoryVolume, Plan, Range,
    Rc, Reader, Result, Store, Vec,
};
use alloc::string::String;
use orbita_compat::native::image::source::origin::{ARCHIVE, ARCHIVE_BYTES, OWNER};
use orbita_compat::native::image::source::origin::{LIBRARY_BYTES as BYTES, OWNER_BYTES};
use sha2::{Digest, Sha256};

#[cfg(feature = "source-origin-addon")]
mod addon;

pub(super) const ARCHIVE_GUEST: &str = "/opt/Discord/resources/app.asar";
const ARCHIVE_SHA256: [u8; 32] = [
    0x3a, 0x40, 0xb5, 0x60, 0x79, 0xd7, 0xf7, 0xec, 0x48, 0x88, 0x87, 0x18, 0xf2, 0xa9, 0x16, 0xa0,
    0x76, 0x87, 0xe9, 0xca, 0x4a, 0xca, 0xcf, 0x84, 0xf6, 0x2b, 0xe1, 0xb0, 0x2b, 0x79, 0xb1, 0x1a,
];

// This original archive contains script code. Never accept an arbitrary
// extension or return a prefix until the complete pinned content is in
// private memory. The same immutable allocation backs all later requests.
pub(super) fn archive(file: &DesktopFile) -> Result<crate::store::Bytes> {
    checked_archive(file, ARCHIVE_SHA256)
}

fn checked_archive(file: &DesktopFile, pin: [u8; 32]) -> Result<crate::store::Bytes> {
    if file.len() != ARCHIVE_BYTES || !file.authorized() {
        return Err(IO);
    }
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(ARCHIVE_BYTES).map_err(|_| 12)?;
    bytes.resize(ARCHIVE_BYTES, 0);
    file.read(0, &mut bytes)?;
    if Sha256::digest(&bytes)[..] != pin
        || !file.authorized()
        || bytes.starts_with(b"\x7fELF")
        || bytes.starts_with(b"MZ")
        || bytes.starts_with(b"#!")
        || bytes.starts_with(b"ORBIMG")
    {
        file.failed.set(true);
        return Err(IO);
    }
    Ok(Rc::new(bytes.into()))
}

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

// Only fixed, reviewed records are written. No extension supplies a path,
// permissions, entry point or load layout for any other file.
struct Layout {
    disk: &'static str,
    guest: &'static str,
    bytes: usize,
    first: usize,
    last: usize,
    entry: u32,
    rows: &'static [[u32; 7]],
    original: [u8; 32],
    expected: [u8; 32],
}

const MEDIA: Layout = Layout {
    disk: DISK,
    guest: GUEST,
    bytes: BYTES,
    first: FIRST,
    last: LAST,
    entry: 0,
    rows: &ROWS,
    original: SOURCE,
    expected: IMAGE,
};

fn native(bytes: &mut [u8], layout: &Layout) -> Result<()> {
    if bytes.len() != layout.bytes || Sha256::digest(&*bytes)[..] != layout.original {
        return Err(IO);
    }
    bytes[..layout.first].fill(0);
    bytes[layout.last..].fill(0);
    bytes[..8].copy_from_slice(b"ORBIMG\x04\x01");
    bytes[8..12].copy_from_slice(&layout.entry.to_le_bytes());
    let size = 64 + layout.rows.len() * 28;
    for (slot, word) in
        bytes[12..24]
            .chunks_exact_mut(4)
            .zip([layout.bytes, layout.rows.len(), size])
    {
        slot.copy_from_slice(&(word as u32).to_le_bytes());
    }
    for (slot, word) in bytes[64..size]
        .chunks_exact_mut(4)
        .zip(layout.rows.iter().flatten())
    {
        slot.copy_from_slice(&word.to_le_bytes());
    }
    crate::image::validate_library(bytes).map_err(|_| IO)?;
    if Sha256::digest(&*bytes)[..] != layout.expected {
        return Err(IO);
    }
    Ok(())
}

impl Plan {
    pub(crate) fn for_origin(
        fs: &mut MemoryVolume,
        uid: u32,
        path: &str,
        files: Vec<(String, Arc<dyn FileSource>)>,
        library: Arc<dyn FileSource>,
    ) -> Result<Self> {
        let plan = Self::collect_with(fs, uid, path, files, false, |owner, relative| {
            super::valid_name(owner, relative) || owner == OWNER && relative == ARCHIVE
        })?;
        if let Some(input) = plan.files.iter().find(|input| input.guest == ARCHIVE_GUEST)
            && (input.len != ARCHIVE_BYTES
                || plan
                    .files
                    .iter()
                    .any(|other| other.inode == input.inode && other.guest != ARCHIVE_GUEST))
        {
            return Err(DENIED);
        }
        plan.with_origin(fs, library)
    }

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
    /// Copy directly from the already authenticated archive of this owner.
    /// Other files still use their bounded reader. Never materialize an
    /// intermediate allocation proportional to an unchecked user count.
    #[cfg(not(feature = "tools"))]
    pub(crate) fn read_archive(
        &self,
        store: &Store,
        access: Option<&super::Access<'_>>,
        key: &str,
        member: &Member,
        (start, requested): (usize, u64),
        copy: impl FnOnce(&[u8]) -> Result<()>,
    ) -> Result<Option<usize>> {
        if key != ARCHIVE_GUEST {
            return Ok(None);
        }
        let reader = self.bound_reader(store, access, key, member)?;
        if reader.archive.is_none() || member.len != ARCHIVE_BYTES {
            return Err(DENIED);
        }
        let data = reader.checked_bytes().ok_or(DENIED)?;
        if data.len() != ARCHIVE_BYTES {
            return Err(IO);
        }
        let rest = data.get(start..).unwrap_or_default();
        let count = requested.min(rest.len() as u64) as usize;
        if count != 0 {
            copy(&rest[..count])?;
            #[cfg(feature = "source-outcome")]
            reader.count(1, count as u64);
        }
        Ok(Some(count))
    }

    pub(crate) fn is_origin_module(&self, key: &str) -> bool {
        #[cfg(feature = "source-origin-addon")]
        if key == addon::PROFILE.guest {
            return self.plan.addon.is_some();
        }
        key == GUEST && self.plan.origin.is_some()
    }
}

// Keep a single health check even if the application closes both files.
// An existing script descriptor retains this exact authority.
struct Module {
    file: DesktopFile,
    owner: Arc<dyn FileSource>,
    #[cfg(feature = "source-origin-addon")]
    addon: Option<DesktopFile>,
}

type Installed<T> = core::result::Result<T, &'static str>;

fn open(store: &Store, input: &Input, layout: &Layout) -> Installed<DesktopFile> {
    let path = layout.guest;
    if input.guest != path
        || input.disk != layout.disk
        || !input.current()
        || input.len != layout.bytes
        || store.has_file(path)
        || store.dirs.contains(path)
        || store.links.contains_key(path)
        || store.hardlinks.contains_key(path)
        || store.command_images.contains_key(path)
    {
        return Err(BAD);
    }
    DesktopFile::open(input.source.clone()).map_err(|_| BAD)
}

fn publish(store: &mut Store, reader: Rc<dyn Reader>, layout: &Layout) {
    let path = layout.guest;
    let member = Member::new(path.into(), layout.bytes, reader);
    store.pending.files.insert(path.into(), Rc::new(member));
    store.modes.insert(path.into(), 0o444);
}

pub(super) fn install(
    store: &mut Store,
    main: &Input,
    input: &Input,
    #[cfg(feature = "source-origin-addon")] addon: Option<&Input>,
) -> Installed<Rc<dyn Reader>> {
    if store.pending.origin.is_some()
        || main.guest != MAIN
        || !main.current()
        || main.len != OWNER_BYTES
        || !store
            .pending
            .system
            .as_ref()
            .is_some_and(|s| s.authorized())
        || !store.pending.owner.as_ref().is_some_and(|s| s.authorized())
    {
        return Err(BAD);
    }
    let reader = Rc::new(Module {
        file: open(store, input, &MEDIA)?,
        owner: main.source.clone(),
        #[cfg(feature = "source-origin-addon")]
        addon: addon.map(|a| open(store, a, &addon::PROFILE)).transpose()?,
    });
    publish(store, reader.clone(), &MEDIA);
    #[cfg(feature = "source-origin-addon")]
    if reader.addon.is_some() {
        publish(
            store,
            Rc::new(addon::Extension(reader.clone())),
            &addon::PROFILE,
        );
    }
    Ok(reader)
}

impl Module {
    fn read_once(&self, file: &DesktopFile, layout: &Layout) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(layout.bytes).map_err(|_| 12)?;
        bytes.resize(layout.bytes, 0);
        file.read(0, &mut bytes)?;
        native(&mut bytes, layout)?;
        if !self.authorized() {
            return Err(IO);
        }
        Ok(bytes)
    }

    fn load_library(
        &self,
        file: &DesktopFile,
        layout: &Layout,
        name: &str,
        range: Range<usize>,
        rights: Option<u32>,
    ) -> Result<Option<Vec<u8>>> {
        if name != layout.guest || !self.authorized() {
            return Err(IO);
        }
        // Use the ordinary, complete-library mmap and W^X policy. A private
        // descriptor never supplies unauthenticated individual mappings.
        if rights.is_some() {
            return Ok(None);
        }
        if range != (0..layout.bytes) {
            return Err(DENIED);
        }
        let result = self.read_once(file, layout);
        if result.is_err() {
            file.failed.set(true);
        }
        result.map(Some)
    }
}

impl Reader for Module {
    fn whole_on_read(&self) -> bool {
        true
    }
    fn failed(&self) -> bool {
        #[cfg(feature = "source-origin-addon")]
        if self.addon.as_ref().is_some_and(Reader::failed) {
            return true;
        }
        self.file.failed()
            || self.owner.range_failed()
            || self.owner.range_len() != Some(OWNER_BYTES)
    }
    fn authorized(&self) -> bool {
        #[cfg(feature = "source-origin-addon")]
        if self.addon.as_ref().is_some_and(|file| !file.authorized()) {
            return false;
        }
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
        self.load_library(&self.file, &MEDIA, name, range, rights)
    }
}

#[cfg(test)]
mod tests;
