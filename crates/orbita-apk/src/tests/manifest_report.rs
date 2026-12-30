use super::*;

const MANIFEST: &str = "AndroidManifest.xml";

#[test]
fn report_requires_a_complete_manifest_consistent_headers_and_valid_abi_names() {
    let (raw, _) = parts();
    let inspect = |bytes: &[u8]| {
        Info::manifest_report_at(bytes.len(), |at, out| {
            out.copy_from_slice(&bytes[at..at + out.len()]);
            Some(out.len())
        })
    };
    assert_eq!(inspect(&zip(&[("classes.dex", &[])])), Err(Error::Manifest));
    assert!(inspect(&zip(&[(MANIFEST, b"not binary XML")])).is_err());
    assert_eq!(
        inspect(&zip(&[(MANIFEST, &raw), ("lib/bad abi/x.so", &[])])),
        Err(Error::Limit)
    );
    let mut bytes = zip(&[(MANIFEST, &raw), ("classes.dex", &[])]);
    let data = 30 + MANIFEST.len();
    bytes[data] ^= 1;
    assert!(inspect(&bytes).is_err());
    bytes[data] ^= 1;
    bytes[data + raw.len() + 30] ^= 1;
    assert!(inspect(&bytes).is_err());
    for count in [None, Some(0), Some(23)] {
        assert_eq!(
            Info::manifest_report_at(COUNTER.len(), |_, _| count),
            Err(Error::Storage)
        );
    }
}

#[cfg(unix)]
#[test]
fn sparse_apk_at_report_limit_skips_large_stored_member_and_preserves_manifest_limit() {
    extern crate std;
    use orbita_zip::MAX_MANIFEST_REPORT as SIZE;
    use std::io::{Read, Seek, SeekFrom, Write};

    let (raw, dex) = parts();
    const ASSET: &str = "assets/zeros";
    let mut bytes = zip(&[
        (MANIFEST, &raw),
        ("classes.dex", &dex),
        ("classes2.dex", &dex),
        ("assets/classes3.dex", &dex),
        ("lib/x86_64/b.so", b"opaque"),
        ("lib/arm64-v8a/a.so", b"opaque"),
        ("lib/x86_64/c.so", b"opaque"),
        (ASSET, &[]),
    ]);
    // Expand the final stored member into a hole. The headers stay put,
    // while the central directory starts immediately after the hole.
    let hole = SIZE - bytes.len();
    let end = bytes.len() - 22;
    let start = u32::from_le_bytes(bytes[end + 16..end + 20].try_into().unwrap()) as usize;
    let stop = start + hole;
    bytes[end + 16..end + 20].copy_from_slice(&(stop as u32).to_le_bytes());
    let mut crc = crc32fast::Hasher::new();
    let mut zeros = crc32fast::Hasher::new();
    zeros.update(&[0]);
    let mut n = hole;
    while n != 0 {
        if n & 1 != 0 {
            crc.combine(&zeros);
        }
        zeros.combine(&zeros.clone());
        n >>= 1;
    }
    let crc = crc.finalize();
    for at in [start - ASSET.len() - 30 + 14, end - ASSET.len() - 46 + 16] {
        bytes[at..at + 4].copy_from_slice(&crc.to_le_bytes());
        bytes[at + 4..at + 8].copy_from_slice(&(hole as u32).to_le_bytes());
        bytes[at + 8..at + 12].copy_from_slice(&(hole as u32).to_le_bytes());
    }

    let path = std::env::temp_dir().join(alloc::format!("orbita-apk-{}.zip", std::process::id()));
    let mut file = std::fs::File::create_new(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    file.write_all(&bytes[..start]).unwrap();
    file.seek(SeekFrom::Start(stop as u64)).unwrap();
    file.write_all(&bytes[start..]).unwrap();
    assert_eq!(file.metadata().unwrap().len(), SIZE as u64);
    let mut total = 0;
    let info = Info::manifest_report_at(SIZE, |at, out| {
        assert!(out.len() <= 64 * 1024);
        assert!(at >= stop || at + out.len() <= start);
        file.seek(SeekFrom::Start(at as u64)).ok()?;
        file.read_exact(out).ok()?;
        total += out.len();
        Some(out.len())
    })
    .unwrap();
    assert!(total < 4096);
    assert_eq!(info.id, "dev.orbita.counter");
    assert_eq!(info.version, "1.0");
    assert_eq!(info.dex_files, 2);
    assert_eq!(info.abis, ["arm64-v8a", "x86_64"]);
    assert!(info.diagnostics.is_empty() && info.preview_png.is_none());
    assert_eq!(
        Info::manifest_at(SIZE, |_, _| unreachable!()),
        Err(Error::Limit)
    );
    assert_eq!(
        Info::manifest_report_at(SIZE + 1, |_, _| unreachable!()),
        Err(Error::Limit)
    );

    #[cfg(feature = "storage")]
    {
        use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};
        use orbita_fs::{BlockSize, FileSource, FsCapabilities, FsError, MemoryVolume, VolumeId};
        use std::os::unix::fs::FileExt;
        struct Sparse(std::fs::File, AtomicUsize);
        impl FileSource for Sparse {
            fn load(&self) -> core::result::Result<Arc<Vec<u8>>, FsError> {
                panic!("oversized source must stay on disk")
            }
            fn range_len(&self) -> Option<usize> {
                Some(SIZE)
            }
            fn read_at(&self, at: usize, out: &mut [u8]) -> core::result::Result<usize, FsError> {
                assert!(out.len() <= 65536);
                self.1.fetch_add(out.len(), Relaxed);
                self.0.read_exact_at(out, at as u64).unwrap();
                Ok(out.len())
            }
        }
        let block_size = BlockSize(4096);
        let mut fs = MemoryVolume::new(
            VolumeId(1),
            block_size,
            262144,
            FsCapabilities {
                block_size,
                features: &[],
            },
        );
        let path = "/home/user/Hole.apk";
        let source = Arc::new(Sparse(file, AtomicUsize::new(0)));
        fs.create_dir_all("/home/user").unwrap();
        fs.install_source(path, SIZE, source.clone()).unwrap();
        fs.create_hard_link_path(path, "/home/user/Other.apk")
            .unwrap();
        assert_eq!(storage::preview(&fs, path).err(), Some(Error::Storage));
        assert_eq!(storage::metadata(&fs, path).err(), Some(Error::Storage));
        assert_eq!(source.1.load(Relaxed), 0);
        fs.remove_path("/home/user/Other.apk").unwrap();
        assert_eq!(storage::snapshot(&fs, path).err(), Some(Error::Limit));
        assert_eq!(storage::metadata(&fs, path).unwrap(), (info.clone(), SIZE));
        assert_eq!(source.1.load(Relaxed), total);
        let mut card = storage::preview(&fs, path).unwrap();
        assert_eq!(card.info, info);
        assert_eq!(card.signature(), Some(Signature::NoV2));
        assert!(source.1.load(Relaxed) < 512 * 1024);
        // Replacing the name does not redirect the pinned reader.
        fs.replace_file_path(path, COUNTER).unwrap();
        let initial = source.1.load(Relaxed);
        assert!(!card.advance());
        assert_eq!(source.1.load(Relaxed) - initial, 256 * 1024);
        assert_eq!(card.file_sha256(), None);
        assert_eq!(card.error(), None);
        drop(card);
        assert_eq!(Arc::strong_count(&source), 1);
    }
}
