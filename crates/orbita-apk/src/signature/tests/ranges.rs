use super::*;
use crate::Error;

fn report(bytes: &[u8]) -> core::result::Result<VerifiedSignature, SignatureError> {
    Signature::verify_at(bytes.len(), |at, out| {
        assert!(out.len() <= 64 * 1024);
        out.copy_from_slice(&bytes[at..at + out.len()]);
        Some(out.len())
    })
}

#[test]
fn both_digests_match_trusted_fixture_checks_for_all_supported_families() {
    for bytes in [
        LINKS,
        include_bytes!("../../../tests/links/Links-x509-v1.apk"),
        include_bytes!("../../../tests/transit/Transit-EC.apk"),
    ] {
        let layout = Archive::open_with_layout(bytes).unwrap().1;
        let verified = report(bytes).unwrap();
        assert_eq!(
            Signature::V2(verified.certificate_sha256),
            verify(bytes, layout)
        );
        assert_eq!(verified.file_sha256.as_slice(), &Sha256::digest(bytes)[..]);
    }
}

#[test]
fn every_short_failed_or_overlong_read_aborts_the_report() {
    let mut count = 0;
    Signature::verify_at(LINKS.len(), |at, out| {
        count += 1;
        out.copy_from_slice(&LINKS[at..at + out.len()]);
        Some(out.len())
    })
    .unwrap();
    for fail in 1..=count {
        for mode in 0..3 {
            let mut n = 0;
            let result = Signature::verify_at(LINKS.len(), |at, out| {
                n += 1;
                out.copy_from_slice(&LINKS[at..at + out.len()]);
                if n != fail {
                    return Some(out.len());
                }
                match mode {
                    0 => None,
                    1 => Some(out.len() - 1),
                    _ => Some(out.len() + 1),
                }
            });
            assert_eq!(result, Err(SignatureError::Input(Error::Storage)));
            assert_eq!(n, fail);
        }
    }
}

#[test]
fn header_directory_comment_and_block_failures_never_return_a_certificate() {
    let zip = layout();
    for at in [10, zip.central + 12, zip.central - 24, block().0] {
        let mut bytes = LINKS.to_vec();
        bytes[at] ^= 1;
        assert_eq!(report(&bytes), Err(SignatureError::Rejected(Invalid)));
    }
    let mut comment = LINKS.to_vec();
    comment[zip.eocd + 20] = 1;
    comment.push(b'.');
    assert_eq!(report(&comment), Err(SignatureError::Rejected(Invalid)));
    let mut missing = LINKS.to_vec();
    missing[zip.central - 1] ^= 1;
    assert_eq!(
        report(&missing),
        Err(SignatureError::Rejected(Signature::NoV2))
    );
    assert!(report(&LINKS[..zip.eocd]).is_err());
}

#[test]
fn file_and_signing_block_limits_precede_large_allocations_or_reads() {
    for size in [orbita_zip::MAX_MANIFEST_REPORT + 1, usize::MAX] {
        assert_eq!(
            Signature::verify_at(size, |_, _| unreachable!()),
            Err(SignatureError::Input(Error::Limit))
        );
    }
    // Add a virtual gap ahead of the central directory. The footer
    // describes a signing block beyond the independent host allocation cap.
    let zip = layout();
    let mut bytes = LINKS.to_vec();
    let extra = 1024 * 1024;
    let central = (zip.central + extra) as u32;
    bytes[zip.eocd + 16..zip.eocd + 20].copy_from_slice(&central.to_le_bytes());
    let extent = zip.central + extra - block().0 - 8;
    bytes[zip.central - 24..zip.central - 16].copy_from_slice(&(extent as u64).to_le_bytes());
    let result = Signature::verify_at(bytes.len() + extra, |at, out| {
        let offset = if at >= zip.central - 24 + extra {
            at - extra
        } else {
            assert!(at + out.len() <= zip.records_end);
            at
        };
        out.copy_from_slice(&bytes[offset..offset + out.len()]);
        Some(out.len())
    });
    assert_eq!(result, Err(SignatureError::Input(Error::Limit)));
}
