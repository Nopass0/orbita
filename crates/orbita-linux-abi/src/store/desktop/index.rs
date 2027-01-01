//! Mount the system tar by authenticated byte ranges. Only the immutable
//! index crosses the queue as bytes. The executable is a separate source.
use super::{
    BAD, DesktopSystem, INTERPRETER, LIB, LOADER, REQUIRED, VOLUME_BYTES, VOLUME_SHA256, data_file,
    file::DesktopFile, finish_linker, library, pin,
};
use crate::{
    image::immutable_directory,
    store::{
        Directory, Record, Store, parent,
        pending::{Member, Reader},
    },
};
use alloc::{collections::BTreeMap, rc::Rc, sync::Arc, vec::Vec};
use core::{cell::Cell, ops::Range};
use orbita_fs::FileSource;
use sha2::{Digest, Sha256};

mod pages;
#[cfg(feature = "source-index-reads")]
pub(crate) mod reads;
#[cfg(feature = "source-desktop-extra")]
mod extra;
#[cfg(test)]
mod tests;

const PIN: (usize, [u8; 32]) = pin(include_bytes!(
    "../../../profiles/source-desktop-index.lock"
));
/// Exact length of the independently authenticated desktop.idx.
pub const ARCHIVE_INDEX_BYTES: usize = PIN.0;
/// Compiled digest of the system-only directory, prefixes and page digests.
pub const ARCHIVE_INDEX_SHA256: [u8; 32] = PIN.1;

const PAGE: usize = 4096;
const HEADER: usize = 48;
const TABLE_END: usize = HEADER + VOLUME_BYTES.div_ceil(PAGE) * 32;
const _: () = assert!(TABLE_END < ARCHIVE_INDEX_BYTES && ARCHIVE_INDEX_BYTES <= 1 << 20);

/// An indexed system volume. No authority over the user's program is
/// conferred by these system-only hashes. The caller must authorize both
/// immutable handles again at dispatch, including the active generation.
#[derive(Clone)]
pub struct DesktopArchive(DesktopSystem);

impl DesktopArchive {
    /// Bind the exact system tar handle and authenticate its separate index.
    /// No tar page is consumed here. Every payload read checks its own pages.
    pub fn new(source: Arc<dyn FileSource>, index: Arc<Vec<u8>>) -> Result<Self, &'static str> {
        if index.len() != ARCHIVE_INDEX_BYTES
            || source.range_len() != Some(VOLUME_BYTES)
            || source.range_failed()
            || Sha256::digest(&index[..])[..] != ARCHIVE_INDEX_SHA256
            || &index[..8] != b"ORBSDI01"
            || index[8..12] != (VOLUME_BYTES as u32).to_le_bytes()
            || index[12..16] != (PAGE as u32).to_le_bytes()
            || index[16..HEADER] != VOLUME_SHA256
            || source.range_len() != Some(VOLUME_BYTES)
            || source.range_failed()
        {
            return Err(BAD);
        }
        Ok(Self(DesktopSystem {
            volume: index,
            reused_transfer: false,
            archive: Some(source),
            #[cfg(feature = "source-desktop-extra")]
            supplement: None,
            #[cfg(feature = "source-origin")]
            origin: None,
            #[cfg(feature = "source-origin-addon")]
            addon: None,
        }))
    }
}

impl From<DesktopArchive> for DesktopSystem {
    fn from(value: DesktopArchive) -> Self {
        value.0
    }
}

struct Indexed<const BYTES: usize = VOLUME_BYTES> {
    index: Arc<Vec<u8>>,
    directory: Directory,
    prefixes: BTreeMap<usize, Range<usize>>,
    file: DesktopFile,
    failed: Cell<bool>,
    #[cfg(feature = "source-index-reads")]
    reads: reads::Probe,
}

impl<const BYTES: usize> Indexed<BYTES> {
    fn parse(
        index: Arc<Vec<u8>>, file: DesktopFile, files: usize, links: usize,
    ) -> Result<Self, &'static str> {
        if file.len() != BYTES || !file.authorized() {
            return Err(BAD);
        }
        // Consume every original USTAR header through the ordinary parser.
        // Cursor charges the complete body and padding to the same limits.
        let mut pos = HEADER + BYTES.div_ceil(PAGE) * 32;
        let mut prefixes = BTreeMap::new();
        let directory = Directory::scan(BYTES, |item| {
            match item {
                Record::Read(_, dst) => {
                    let next = pos.checked_add(dst.len()).ok_or(BAD)?;
                    dst.copy_from_slice(index.get(pos..next).ok_or(BAD)?);
                    pos = next;
                }
                Record::Extent(span) => {
                    let n = u16::from_le_bytes(
                        index
                            .get(pos..pos + 2)
                            .ok_or(BAD)?
                            .try_into()
                            .map_err(|_| BAD)?,
                    ) as usize;
                    pos += 2;
                    if n == 0
                        || n > span.len()
                        || n > 64 + 28 * 24
                        || pos + n > index.len()
                        || prefixes.insert(span.start, pos..pos + n).is_some()
                    {
                        return Err(BAD);
                    }
                    pos += n;
                }
            }
            Ok(())
        })
        .map_err(|_| BAD)?;
        if index.len() - pos >= 512
            || index[pos..].iter().any(|&b| b != 0)
            || directory.files.len() != files
            || prefixes.len() != files
            || directory.links.len() != links
            || !directory.dirs.is_empty()
        {
            return Err(BAD);
        }
        Ok(Self {
            index,
            directory,
            prefixes,
            file,
            failed: Cell::new(false),
            #[cfg(feature = "source-index-reads")]
            reads: reads::Probe::new(BYTES),
        })
    }

    fn prefix(&self, extent: &Range<usize>) -> Result<&[u8], &'static str> {
        let span = self.prefixes.get(&extent.start).ok_or(BAD)?;
        self.index.get(span.clone()).ok_or(BAD)
    }
}

impl Indexed {
    fn verify(&self) -> Result<(), &'static str> {
        let (mut modules, mut data) = (0, 0);
        for (path, extent) in &self.directory.files {
            let prefix = self.prefix(extent)?;
            if path == LOADER {
                if prefix != b"ORBIMG\x03\x01" {
                    return Err(BAD);
                }
            } else if library(path) {
                immutable_directory(prefix, extent.len(), |_, _, _, _, _| {})?;
                modules += 1;
            } else if data_file(path)
                && prefix.len() == extent.len().min(8)
                && !prefix.starts_with(b"ORBIMG")
                && !prefix.starts_with(b"\x7fELF")
                && !prefix.starts_with(b"#!")
                && !prefix.starts_with(b"MZ")
            {
                data += 1;
            } else {
                return Err(BAD);
            }
        }
        if (modules, data) != (369, 310) {
            return Err(BAD);
        }
        for path in self.directory.links.keys() {
            if !(library(path) || data_file(path) || path == "/usr/lib64/ld-linux-x86-64.so.2")
                || self.directory.file(path).is_err()
            {
                return Err(BAD);
            }
        }
        for name in REQUIRED {
            let extent = self.directory.file(&[LIB, name].concat())?;
            if !self.prefix(&extent)?.starts_with(b"ORBIMG\x04\x01") {
                return Err(BAD);
            }
        }
        Ok(())
    }
}

pub(super) fn mount(
    index: Arc<Vec<u8>>,
    source: Arc<dyn FileSource>,
    #[cfg(feature = "source-desktop-extra")] supplement: Option<super::DesktopSupplement>,
) -> Result<Store, &'static str> {
    let file = DesktopFile::open(source).map_err(|_| BAD)?;
    let reader = Rc::new(Indexed::parse(index, file, 680, 76)?);
    reader.verify()?;
    #[cfg(feature = "source-desktop-extra")]
    let extra = supplement.map(|pair| extra::open(&reader, pair)).transpose()?;
    let extent = reader.directory.file(LOADER)?;
    let linker = reader.copy(extent.clone()).map_err(|_| BAD)?;
    #[cfg(feature = "source-index-reads")]
    reader.reads.read(reads::Role::Linker, extent, || reader.file.io_usage());
    let mut store = Store::new();
    for (name, target) in &reader.directory.links {
        store.mkdir_all(parent(name));
        store.links.insert(name.clone(), target.clone());
    }
    store.links.insert("/lib64".into(), "/usr/lib64".into());
    store.links.insert("/lib".into(), "/usr/lib".into());
    if store.resolve(INTERPRETER).map_err(|_| BAD)? != LOADER {
        return Err(BAD);
    }
    let owner: Rc<dyn Reader> = reader.clone();
    #[cfg(feature = "source-desktop-extra")]
    let owner = match &extra {
        Some(more) => extra::both(reader.clone(), more.clone()),
        None => owner,
    };
    publish(&mut store, &reader.directory, &owner)?;
    #[cfg(feature = "source-desktop-extra")]
    if let Some(more) = &extra {
        publish(&mut store, &more.directory, &owner)?;
    }
    finish_linker(&mut store, linker)?;
    if !owner.authorized() {
        return Err(BAD);
    }
    store.pending.system = Some(owner);
    Ok(store)
}

fn publish(
    store: &mut Store, directory: &Directory, owner: &Rc<dyn Reader>,
) -> Result<(), &'static str> {
    for (name, extent) in &directory.files {
        if name == LOADER {
            continue;
        }
        if store.has_file(name) || store.links.contains_key(name) || store.dirs.contains(name) {
            return Err(BAD);
        }
        store.mkdir_all(parent(name));
        store
            .modes
            .insert(name.clone(), if library(name) { 0o555 } else { 0o444 });
        let member = Member::new(name.clone(), extent.len(), owner.clone());
        store.pending.files.insert(name.clone(), Rc::new(member));
    }
    Ok(())
}
