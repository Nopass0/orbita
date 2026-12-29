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
        }))
    }
}

impl From<DesktopArchive> for DesktopSystem {
    fn from(value: DesktopArchive) -> Self {
        value.0
    }
}

struct Indexed {
    index: Arc<Vec<u8>>,
    directory: Directory,
    prefixes: BTreeMap<usize, Range<usize>>,
    file: DesktopFile,
    failed: Cell<bool>,
}

impl Indexed {
    fn parse(index: Arc<Vec<u8>>, file: DesktopFile) -> Result<Self, &'static str> {
        // Consume every original USTAR header through the ordinary parser.
        // Cursor charges the complete body and padding to the same limits.
        let mut pos = TABLE_END;
        let mut prefixes = BTreeMap::new();
        let directory = Directory::scan(VOLUME_BYTES, |item| {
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
            || directory.files.len() != 680
            || prefixes.len() != 680
            || directory.links.len() != 76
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
        })
    }

    fn prefix(&self, extent: &Range<usize>) -> Result<&[u8], &'static str> {
        let span = self.prefixes.get(&extent.start).ok_or(BAD)?;
        self.index.get(span.clone()).ok_or(BAD)
    }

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
) -> Result<Store, &'static str> {
    let file = DesktopFile::open(source).map_err(|_| BAD)?;
    if file.len() != VOLUME_BYTES || !file.authorized() {
        return Err(BAD);
    }
    let reader = Rc::new(Indexed::parse(index, file)?);
    reader.verify()?;
    let linker = reader
        .copy(reader.directory.file(LOADER)?)
        .map_err(|_| BAD)?;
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
    for (name, extent) in &reader.directory.files {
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
        let member = Member::new(name.clone(), extent.len(), reader.clone());
        store.pending.files.insert(name.clone(), Rc::new(member));
    }
    finish_linker(&mut store, linker)?;
    if !reader.authorized() {
        return Err(BAD);
    }
    store.pending.system = Some(reader);
    Ok(store)
}
