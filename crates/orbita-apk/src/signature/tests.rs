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
