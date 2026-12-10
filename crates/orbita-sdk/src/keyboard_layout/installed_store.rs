//! Bounded read contract for the system's planned installed-layout store.

use alloc::vec::Vec;

use super::{
    InstalledIndex, InstalledIndexError, OwnedLayout, OwnedLayoutError, OwnedRegistry,
    ResolveIndexError, InstalledPackPath, INSTALLED_INDEX_PATH, resolve_installed, MAX_BYTES,
};

/// Failure to restore a complete installed-layout snapshot.
#[derive(Debug, Eq, PartialEq)]
pub enum InstalledStoreError<E> {
    /// Could not read the index from storage.
    IndexRead(E),
    /// A present index did not pass the complete v1 parser.
    IndexFormat(InstalledIndexError),
    /// Failed to load, validate, or resolve the ordered custom registry.
    Pack(ResolveIndexError<InstalledPackError<E>>),
}

/// Why one indexed custom layout was not usable.
#[derive(Debug, Eq, PartialEq)]
pub enum InstalledPackError<E> {
    /// ID could not form a path in the fixed layout directory.
    Path(InstalledIndexError),
    /// The caller reported an I/O or length-limit error.
    Read(E),
    /// An indexed pack is absent; the snapshot is incomplete.
    Missing,
    /// The bytes did not describe a usable layout.
    Invalid(OwnedLayoutError),
}

/// Resolve installed packs without changing input, preferences, or storage.
///
/// `read` receives an absolute path and its inclusive byte limit. It must
/// return the entire file, `Ok(None)` exclusively for a missing file, or
/// `Err` for failures, including any file longer than the limit. In particular,
/// it must not truncate to the limit. The parsers also reject oversize bytes.
/// Reads are restricted to the exact index and files named from validated
/// IDs, so index contents cannot introduce a path to another directory.
///
/// `Ok(None)` means no index exists. `Ok(Some(registry))` is a complete
/// candidate including the custom selection, if any. If an index is invalid,
/// or any pack is missing, invalid or has an unexpected ID, no registry is
/// returned. The caller can retain its previous registry and EN/RU settings.
/// This function grants no storage rights and performs no writes.
///
/// # Example
/// ```ignore
/// use orbita_sdk::keyboard_layout::{read_installed, INSTALLED_INDEX_PATH};
/// let registry = read_installed(|path, limit| {
///     assert_eq!(path, INSTALLED_INDEX_PATH);
///     assert!(limit > 0);
///     Ok::<_, ()>(None)
/// }).unwrap();
/// assert!(registry.is_none());
/// ```
pub fn read_installed<E>(
    mut read: impl FnMut(&str, usize) -> Result<Option<Vec<u8>>, E>,
) -> Result<Option<OwnedRegistry>, InstalledStoreError<E>> {
    let Some(bytes) = read(INSTALLED_INDEX_PATH, InstalledIndex::MAX_BYTES)
        .map_err(InstalledStoreError::IndexRead)?
    else {
        return Ok(None);
    };
    let index = InstalledIndex::decode(&bytes).map_err(InstalledStoreError::IndexFormat)?;
    resolve_installed(&index, |id| {
            let path = InstalledPackPath::for_id(id).map_err(InstalledPackError::Path)?;
            let bytes = read(path.as_str(), MAX_BYTES)
                .map_err(InstalledPackError::Read)?
                .ok_or(InstalledPackError::Missing)?;
            OwnedLayout::parse(&bytes).map_err(InstalledPackError::Invalid)
        })
        .map(Some)
        .map_err(InstalledStoreError::Pack)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::{format, vec};

    fn pack(id: &str) -> Vec<u8> {
        format!("orbita-keyboard-layout-v1\n{id}\nTest\n1E\t0031\t0021\n").into_bytes()
    }

    #[test]
    fn only_reads_the_index_and_ordered_paths_with_exact_limits() {
        let mut reads = [
            (INSTALLED_INDEX_PATH, InstalledIndex::MAX_BYTES,
             b"OKI\x01\x02\x02\x02es\x02fr".to_vec()),
            ("/etc/orbita-keyboards/es.orblayout", MAX_BYTES, pack("es")),
            ("/etc/orbita-keyboards/fr.orblayout", MAX_BYTES, pack("fr")),
        ].into_iter();
        let registry = read_installed(|path, max| {
            let (expected, limit, bytes) = reads.next().unwrap();
            assert_eq!((path, max), (expected, limit));
            Ok::<_, ()>(Some(bytes))
        }).unwrap().unwrap();
        assert!(reads.next().is_none());
        assert_eq!(registry.active().unwrap().id(), "fr");
    }

    #[test]
    fn absence_differs_from_a_bad_or_unreadable_index() {
        assert!(read_installed(|_, _| Ok::<_, ()>(None)).unwrap().is_none());
        assert!(matches!(read_installed(|_, _| Err::<Option<Vec<u8>>, _>("io")),
            Err(InstalledStoreError::IndexRead("io"))));
        for bad in [
            b"OKI\x01\x01\x00\x04../a".to_vec(),
            b"OKI\x01\x01\x00\x02ru".to_vec(),
            vec![0; InstalledIndex::MAX_BYTES + 1],
        ] {
            let mut calls = 0;
            let result = read_installed(|_, _| { calls += 1; Ok::<_, ()>(Some(bad.clone())) });
            assert!(matches!(result, Err(InstalledStoreError::IndexFormat(_))));
            assert_eq!(calls, 1);
        }
    }

    #[test]
    fn no_partial_registry_on_missing_wrong_or_oversized_second_pack() {
        let mut oversized = pack("fr");
        oversized.resize(MAX_BYTES + 1, b' ');
        for (last, expected) in [
            (None, "missing"),
            (Some(pack("de")), "identity"),
            (Some(oversized), "invalid"),
        ] {
            let result = read_installed(|path, _| Ok::<_, ()>(match path {
                INSTALLED_INDEX_PATH => Some(b"OKI\x01\x02\x02\x02es\x02fr".to_vec()),
                "/etc/orbita-keyboards/es.orblayout" => Some(pack("es")),
                "/etc/orbita-keyboards/fr.orblayout" => last.clone(),
                _ => panic!("unexpected read"),
            }));
            let actual = match result {
                Err(InstalledStoreError::Pack(ResolveIndexError::Load {
                    position: 1, source: InstalledPackError::Missing,
                })) => "missing",
                Err(InstalledStoreError::Pack(ResolveIndexError::Identity { position: 1 })) => "identity",
                Err(InstalledStoreError::Pack(ResolveIndexError::Load {
                    position: 1, source: InstalledPackError::Invalid(_),
                })) => "invalid",
                _ => panic!("expected precise second-item failure"),
            };
            assert_eq!(actual, expected);
        }
    }
}
