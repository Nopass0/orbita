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
fn sparse_apk_at_host_limit_skips_large_stored_member_and_preserves_guest_limit() {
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
}
