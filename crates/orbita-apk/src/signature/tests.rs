use super::*;
use orbita_zip::Archive;

const LINKS: &[u8] = include_bytes!("../../tests/links/Links.apk");

fn layout() -> Layout {
    Archive::open_with_layout(LINKS).unwrap().1
}

fn changed(at: usize, replacement: &[u8]) -> Signature {
    let mut bytes = LINKS.to_vec();
    bytes[at..at + replacement.len()].copy_from_slice(replacement);
    verify(&bytes, layout())
}

fn index(part: &[u8]) -> usize {
    part.as_ptr() as usize - LINKS.as_ptr() as usize
}

fn block() -> (usize, &'static [u8]) {
    envelope(LINKS, layout())
}

fn envelope(bytes: &[u8], zip: Layout) -> (usize, &[u8]) {
    let footer = zip.central - 24;
    let start = footer + 16 - Input(&bytes[footer..]).size64().unwrap();
    let mut pairs = Input(&bytes[start + 8..footer]);
    let length = pairs.size64().unwrap();
    let mut first = Input(pairs.take(length).unwrap());
    assert_eq!(first.u32(), Ok(V2));
    (start, first.0)
}

#[test]
fn android_apksig_certificate_and_all_three_content_sections() {
    let Signature::V2(cert) = verify(LINKS, layout()) else {
        panic!()
    };
    let hex = fingerprint(cert);
    // Independently extracted with Google's ApkVerifier and X509Certificate.getEncoded().
    assert_eq!(
        hex,
        "b7da15abd08670fd43ebc6107c50c5a654a969378e61ac23303afe05cc3e593d"
    );
    let zip = layout();
    for offset in [10, zip.central + 12, zip.eocd + 20] {
        assert_eq!(changed(offset, &[LINKS[offset] ^ 1]), Invalid);
    }
    let mut comment = LINKS.to_vec();
    comment[zip.eocd + 20] = 1;
    comment.push(b'.');
    let (_, commented) = Archive::open_with_layout(&comment).unwrap();
    assert_eq!(verify(&comment, commented), Invalid);
}

#[test]
fn android_x509_v1_with_sha512_rsa4096_is_still_an_apk_v2_signer() {
    const LEGACY: &[u8] = include_bytes!("../../tests/links/Links-x509-v1.apk");
    let zip = Archive::open_with_layout(LEGACY).unwrap().1;
    assert_eq!(
        verify(LEGACY, zip),
        Signature::V2([
            0x1e, 0x41, 0x54, 0xda, 0xb0, 0x60, 0xe8, 0x4c, 0x3c, 0x98, 0x85, 0xce, 0x83, 0x67,
            0x56, 0xe2, 0x45, 0xc5, 0x91, 0x49, 0x4a, 0x33, 0xdc, 0xa6, 0xe6, 0x1a, 0x97, 0xaa,
            0x09, 0x74, 0xf8, 0xbf,
        ])
    );
    let mut altered = LEGACY.to_vec();
    altered[10] ^= 1;
    assert_eq!(verify(&altered, zip), Invalid);
    let pkg = crate::Package::inspect(LEGACY.to_vec()).unwrap();
    assert_eq!(pkg.installable(), Ok(()));
}

#[test]
fn mismatched_certificate_algorithms_spki_signature_or_digest_is_not_verified() {
    let (_, bytes) = block();
    let mut signer = Input(Input(bytes).single().unwrap());
    let mut signed = Input(signer.field().unwrap());
    let signature = signer.single().unwrap();
    let key = signer.field().unwrap();
    let digest = signed.single().unwrap();
    let certificate = signed.single().unwrap();
    for part in [signature, key, digest, certificate] {
        let offset = index(part) + part.len() - 1;
        assert_eq!(changed(offset, &[LINKS[offset] ^ 1]), Invalid);
    }
    assert_eq!(
        changed(index(signature), &RSA_PSS_SHA256.to_le_bytes()),
        Invalid
    );
    let mut unknown = LINKS.to_vec();
    for part in [signature, digest] {
        unknown[index(part)..index(part) + 4].copy_from_slice(&0xffff_u32.to_le_bytes());
    }
    assert_eq!(verify(&unknown, layout()), Unsupported);
}

#[test]
fn scheme_sets_record_boundaries_and_truncation_are_checked() {
    let zip = layout();
    let (start, bytes) = block();
    let id = index(bytes) - 4;
    assert_eq!(changed(id, &0u32.to_le_bytes()), Signature::NoV2);
    assert_eq!(changed(id, &V3.to_le_bytes()), Unsupported);
    assert_eq!(
        changed(index(bytes) + bytes.len() + 8, &V2.to_le_bytes()),
        Invalid
    );
    assert_eq!(changed(index(bytes) + 4, &0u32.to_le_bytes()), Unsupported);
    for offset in [start, start + 8, zip.central - 24] {
        assert_eq!(changed(offset, &u64::MAX.to_le_bytes()), Invalid);
    }
    for offset in [index(bytes), index(bytes) + 4, index(bytes) + 8] {
        assert_eq!(changed(offset, &u32::MAX.to_le_bytes()), Invalid);
    }
    assert_eq!(
        verify(
            LINKS,
            Layout {
                records_end: start + 1,
                ..zip
            }
        ),
        Invalid
    );
    for length in [0, 23, start, zip.central, zip.eocd, zip.eocd + 19] {
        assert_eq!(verify(&LINKS[..length], zip), Invalid);
    }
}

#[test]
fn signed_v3_protection_claim_requires_a_v3_block() {
    let mut attr = [0u8; 12];
    attr[..4].copy_from_slice(&8u32.to_le_bytes());
    attr[4..8].copy_from_slice(&STRIPPING_PROTECTION.to_le_bytes());
    attr[8..].copy_from_slice(&3u32.to_le_bytes());
    assert_eq!(attributes(&attr, true), Ok(()));
    assert_eq!(attributes(&attr, false), Err(Invalid));
    assert_eq!(attributes(&[attr, attr].concat(), true), Err(Invalid));
    assert_eq!(attributes(&attr[..11], true), Err(Invalid));
}

fn fingerprint(cert: [u8; 32]) -> alloc::string::String {
    let mut hex = alloc::string::String::new();
    for byte in cert {
        use core::fmt::Write;
        write!(hex, "{byte:02x}").unwrap();
    }
    hex
}

#[test]
fn android_apksig_ecdsa_p256_der_and_content_are_bound_to_the_same_file() {
    let bytes = include_bytes!("../../tests/transit/Transit-EC.apk").as_slice();
    let zip = Archive::open_with_layout(bytes).unwrap().1;
    let Signature::V2(signer) = verify(bytes, zip) else {
        panic!()
    };
    // Certificate independently obtained from Android ApkVerifier.
    assert_eq!(
        fingerprint(signer),
        "0376e466c493eba214aeec95088e865232db11b662f44d52fc924adebce65504"
    );
    let pkg = crate::Package::inspect(bytes.to_vec()).unwrap();
    assert_eq!(pkg.installable(), Ok(()));
    assert!(!pkg.launch().unwrap().views().is_empty());

    let (_, raw) = envelope(bytes, zip);
    let mut signer = Input(Input(raw).single().unwrap());
    let signed = signer.field().unwrap();
    let mut record = Input(signer.single().unwrap());
    assert_eq!(record.u32(), Ok(ECDSA_SHA256));
    let sig = record.field().unwrap();
    let key = signer.field().unwrap();
    assert_eq!(
        verify_p256(key, signed, &sig[..sig.len() - 1]),
        Err(Invalid)
    );
    assert_eq!(verify_p256(key, signed, &[]), Err(Invalid));
    let at = |part: &[u8]| part.as_ptr() as usize - bytes.as_ptr() as usize;
    for offset in [
        10,
        zip.central + 12,
        zip.eocd + 20,
        at(sig),
        at(sig) + sig.len() - 1,
        at(key) + key.len() - 1,
    ] {
        let mut other = bytes.to_vec();
        other[offset] ^= 1;
        assert_eq!(verify(&other, zip), Invalid);
    }
}

#[test]
#[ignore = "requires ORBITA_TELEGRAM_X_APK with the official 0.29.1.1817 release"]
fn telegram_x_review_reports_the_rejected_key_size_without_installing() {
    check_telegram_x(
        "ORBITA_TELEGRAM_X_APK",
        47_891_189,
        "28b0cf4008329355f271e4780cbabde30b41938d97df800f1cd0c62226c4f56c",
        1396,
        1_817_300,
        3,
        (47_790_480, 47_806_864, 47_891_167),
    );
}

#[test]
#[ignore = "requires ORBITA_TELEGRAM_X_1752_APK with the 0.27.10.1752 universal release"]
fn telegram_x_review_reads_4889_entries_without_admission() {
    check_telegram_x(
        "ORBITA_TELEGRAM_X_1752_APK",
        50_095_076,
        "d89c91f5b8f12e08848400f255b0c15b5543955d403f28b61487e3240d4e4c59",
        4889,
        1_752_000,
        4,
        (49_797_718, 49_810_006, 50_095_054),
    );
}

fn check_telegram_x(
    variable: &str,
    length: usize,
    hash: &str,
    entries: usize,
    version_code: u32,
    dex_files: usize,
    expected_offsets: (usize, usize, usize),
) {
    extern crate std;
    let path = std::env::var_os(variable).expect("path to the published APK");
    #[cfg(any(unix, windows))]
    {
        use std::io::{Read, Seek, SeekFrom};
        let mut file = std::fs::File::open(&path).unwrap();
        assert_eq!(file.metadata().unwrap().len(), length as u64);
        let mut read = 0;
        let result = Signature::verify_at(length, |at, out| {
            assert!(out.len() <= 64 * 1024);
            file.seek(SeekFrom::Start(at as u64)).ok()?;
            file.read_exact(out).ok()?;
            read += out.len();
            Some(out.len())
        });
        assert_eq!(
            result,
            Err(SignatureError::Rejected(Signature::RsaSize(1024)))
        );
        assert!(read < 2 * 1024 * 1024);
    }
    let bytes = std::fs::read(path).unwrap();
    assert_eq!(bytes.len(), length);
    assert_eq!(fingerprint(Sha256::digest(&bytes).into()), hash);
    let (index, layout) = orbita_zip::Index::open_with_layout(&bytes).unwrap();
    assert_eq!(index.names().count(), entries);
    assert_eq!(
        (layout.records_end, layout.central, layout.eocd),
        expected_offsets
    );
    assert!(matches!(
        index.android_resources().unwrap(),
        Some(alloc::borrow::Cow::Borrowed(_))
    ));
    drop(index);
    assert!(matches!(
        Archive::open(&bytes),
        Err(orbita_zip::Error::Limit)
    ));
    assert_eq!(verify(&bytes, layout), Signature::RsaSize(1024));
    let source = alloc::sync::Arc::new(bytes);
    let mut preview = Preview::new(source.clone()).unwrap();
    assert_eq!(preview.info.id, "org.thunderdog.challegram");
    assert_eq!(preview.info.version_code, version_code);
    assert_eq!(preview.info.dex_files, dex_files);
    assert_eq!(
        preview.info.launcher.as_deref(),
        Some("org.thunderdog.challegram.MainActivity")
    );
    assert_eq!(preview.info.abis, ["arm64-v8a", "armeabi-v7a"]);
    assert_eq!(preview.signature(), Some(Signature::RsaSize(1024)));
    for _ in 1..source.len().div_ceil(CHUNK / 4) {
        assert!(!preview.advance());
        assert_eq!(preview.file_sha256(), None);
    }
    assert!(preview.advance());
    assert_eq!(
        preview.file_sha256(),
        Some(Sha256::digest(&source[..]).into())
    );
    assert_eq!(alloc::sync::Arc::strong_count(&source), 1);
    assert_eq!(preview.signature(), Some(Signature::RsaSize(1024)));
    #[cfg(feature = "storage")]
    check_deferred_review(&source);
}

#[cfg(feature = "storage")]
fn check_deferred_review(source: &alloc::sync::Arc<Vec<u8>>) {
    use alloc::sync::Arc;
    use orbita_fs::{BlockSize, FileSource, FsCapabilities, FsError, MemoryVolume, VolumeId};

    struct Delivery(Arc<Vec<u8>>);
    impl FileSource for Delivery {
        fn load(&self) -> core::result::Result<Arc<Vec<u8>>, FsError> {
            Ok(Arc::clone(&self.0))
        }
    }

    let block_size = BlockSize(4096);
    let mut fs = MemoryVolume::new(
        VolumeId(1),
        block_size,
        24 * 1024,
        FsCapabilities {
            block_size,
            features: &[],
        },
    );
    let path = "/home/user/source.apk";
    fs.create_dir_all("/home/user").unwrap();
    fs.install_source(path, source.len(), Arc::new(Delivery(Arc::clone(source))))
        .unwrap();
    let owners = Arc::strong_count(source);
    assert_eq!(
        crate::storage::snapshot(&fs, path).err(),
        Some(crate::Error::Limit)
    );
    let mut card = crate::storage::preview(&fs, path).unwrap();
    assert_eq!(card.size(), source.len());
    assert!(!card.advance());
    assert_eq!(Arc::strong_count(source), owners + 1);
    drop(card);
    assert_eq!(Arc::strong_count(source), owners);
    assert_eq!(crate::storage::metadata(&fs, path).unwrap().1, source.len());
    assert_eq!(Arc::strong_count(source), owners);
}

#[test]
fn signed_chunks_match_the_single_pass_at_slice_and_section_edges() {
    fn check<D: Digest>(bytes: &[u8], zip: Layout, start: usize) {
        let expected = content::<D>(bytes, zip, start).unwrap();
        let mut reader = rolling::Check::new(bytes, zip, start, &expected, [0x33; 32]).unwrap();
        let steps = [start, zip.eocd - zip.central, bytes.len() - zip.eocd]
            .iter()
            .map(|&len| len.div_ceil(CHUNK / 4))
            .sum::<usize>();
        for _ in 0..steps {
            assert!(reader.step(bytes).is_none());
        }
        assert_eq!(reader.step(bytes), Some(Signature::V2([0x33; 32])));
        #[cfg(feature = "storage")]
        {
            let mut stream = rolling::Check::new(bytes, zip, start, &expected, [0x33; 32]).unwrap();
            for (index, chunk) in bytes.chunks(super::ranges::TRANSFER).enumerate() {
                stream.page(index * super::ranges::TRANSFER, chunk).unwrap();
            }
            assert_eq!(stream.finish_pages(), Ok(Signature::V2([0x33; 32])));
        }
        let mut wrong = expected.to_vec();
        wrong[0] ^= 1;
        let mut reader = rolling::Check::new(bytes, zip, start, &wrong, [0x33; 32]).unwrap();
        for _ in 0..steps {
            assert!(reader.step(bytes).is_none());
        }
        assert_eq!(reader.step(bytes), Some(Signature::Invalid));
    }

    for start in [0, CHUNK / 4 - 1, CHUNK / 4, CHUNK + 1] {
        let zip = Layout {
            records_end: start,
            central: start + 75,
            eocd: start + CHUNK + 75,
        };
        let mut bytes = alloc::vec![0x42; zip.eocd + 40];
        bytes[start] = 0x11;
        bytes[zip.central] = 0xb1;
        bytes[zip.eocd] = 0x7d;
        check::<Sha256>(&bytes, zip, start);
        check::<Sha512>(&bytes, zip, start);
    }
}

#[test]
fn preview_never_reports_an_unfinished_signer_and_releases_the_snapshot() {
    use alloc::sync::Arc;
    let bytes = Arc::new(LINKS.to_vec());
    let mut preview = Preview::new(Arc::clone(&bytes)).unwrap();
    assert_eq!(Arc::strong_count(&bytes), 2);
    assert_eq!(preview.size(), LINKS.len());
    assert_eq!(preview.percent(), 0);
    assert_eq!(preview.signature(), None);
    assert_eq!(preview.file_sha256(), None);
    let mut steps = 0;
    while !preview.advance() {
        assert!(preview.percent() < 100);
        assert!(preview.signature().is_none());
        assert!(preview.file_sha256().is_none());
        steps += 1;
        assert!(steps <= 10);
    }
    assert!(steps >= 3);
    assert_eq!(preview.signature(), Some(verify(LINKS, layout())));
    assert_eq!(preview.file_sha256(), Some(Sha256::digest(LINKS).into()));
    assert_eq!(preview.percent(), 100);
    assert_eq!(Arc::strong_count(&bytes), 1);
    assert!(preview.advance());
    let early = Preview::new(Arc::clone(&bytes)).unwrap();
    drop(early);
    assert_eq!(Arc::strong_count(&bytes), 1);
}

#[cfg(any(unix, windows))]
mod ranges;
