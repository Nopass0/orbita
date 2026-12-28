use super::*;
use alloc::vec;

const NAME: &str = "AndroidManifest.xml";

fn read(bytes: &[u8]) -> Result<Option<Vec<u8>>> {
    android_manifest_at(bytes.len(), |at, out| {
        assert!(out.len() <= 64 * 1024);
        out.copy_from_slice(&bytes[at..at + out.len()]);
        Some(out.len())
    })
}

fn compressed(bytes: &[u8]) -> Vec<u8> {
    member(
        NAME,
        &Entry {
            packed: &miniz_oxide::deflate::compress_to_vec(bytes, 4),
            deflated: true,
            ..stored(bytes)
        },
    )
}

#[test]
fn only_the_manifest_payload_is_requested_even_out_of_directory_order() {
    let mut f = Fixture::default();
    let offset = 30 + "classes.dex".len();
    f.push("classes.dex", &stored(&vec![0; 1024 * 1024]));
    let end = f.body.len();
    let first = f.directory.len();
    f.push(NAME, &stored(b"xml"));
    f.directory.rotate_left(first);
    let bytes = f.finish();
    let mut fetched = 0;
    let data = android_manifest_at(bytes.len(), |at, out| {
        assert!(at >= end || at + out.len() <= offset);
        fetched += out.len();
        out.copy_from_slice(&bytes[at..at + out.len()]);
        Some(out.len())
    });
    assert_eq!(data.unwrap().unwrap(), b"xml");
    assert!(fetched < 400);
}

#[test]
fn compressed_and_stored_members_reject_damage_and_trailing_deflate() {
    let xml = vec![0x42; METADATA];
    for mut bytes in [member(NAME, &stored(&xml)), compressed(&xml)] {
        assert_eq!(read(&bytes).unwrap().unwrap(), xml);
        bytes[30 + NAME.len()] ^= 1;
        assert_eq!(read(&bytes), Err(Error::Integrity));
    }
    let mut packed = miniz_oxide::deflate::compress_to_vec(&xml, 4);
    packed.push(0);
    let bad = Entry {
        packed: &packed,
        deflated: true,
        ..stored(&xml)
    };
    assert_eq!(read(&member(NAME, &bad)), Err(Error::Integrity));
    assert_eq!(read(&archive("AndroidManifest.xml.bak")), Ok(None));
}

#[test]
fn descriptor_signatures_and_full_comments_are_checked() {
    for signed in [false, true] {
        let mut f = Fixture::default();
        f.push(NAME, &stored(b"xml"));
        f.body[6] = 8;
        f.directory[8] = 8;
        f.body[14..26].fill(0);
        f.body[28] = 4;
        let at = 30 + NAME.len();
        f.body.splice(at..at, [0, 0, 0, 0]);
        if signed {
            f.body.extend_from_slice(b"PK\x07\x08");
        }
        f.body.extend_from_slice(&f.directory[16..28]);
        let end = f.body.len();
        let mut bytes = f.finish();
        let length = bytes.len();
        bytes[length - 2..].copy_from_slice(&u16::MAX.to_le_bytes());
        bytes.resize(length + usize::from(u16::MAX), 0);
        assert_eq!(read(&bytes).unwrap().unwrap(), b"xml");
        bytes[end - 1] ^= 1;
        assert_eq!(read(&bytes), Err(Bad));
    }
}

#[test]
fn every_transfer_must_be_exact_and_successful() {
    let bytes = member(NAME, &stored(&vec![0; METADATA]));
    let mut count = 0;
    android_manifest_at(bytes.len(), |at, out| {
        count += 1;
        out.copy_from_slice(&bytes[at..at + out.len()]);
        Some(out.len())
    })
    .unwrap();
    for fail in 1..=count {
        for offset in [-1, 0, 1] {
            let mut seen = 0;
            let result = android_manifest_at(bytes.len(), |at, out| {
                seen += 1;
                out.copy_from_slice(&bytes[at..at + out.len()]);
                match (seen == fail, offset) {
                    (true, -1) => Some(out.len() - 1),
                    (true, 0) => None,
                    (true, 1) => Some(out.len() + 1),
                    _ => Some(out.len()),
                }
            });
            assert_eq!(result, Err(Bad));
            assert_eq!(seen, fail);
        }
    }
}

#[test]
fn every_header_byte_has_the_same_checks_as_the_borrowed_index() {
    let mut f = Fixture::default();
    f.push(NAME, &stored(b"manifest"));
    f.push("classes.dex", &stored(b"dex"));
    f.push("lib/x86/a.so", &stored(b"lib"));
    let mut bytes = f.finish();
    for at in 0..bytes.len() {
        for bit in [1, 0x80] {
            bytes[at] ^= bit;
            let expected = Index::open(&bytes).and_then(|i| i.metadata(NAME));
            assert_eq!(read(&bytes), expected, "at {at} bit {bit}");
            bytes[at] ^= bit;
        }
    }
}

#[test]
fn no_partial_result_on_duplicate_member_overlap_or_a_traversal_name() {
    for name in [NAME, "../file", "classes.dex"] {
        let mut f = Fixture::default();
        f.push(NAME, &stored(b"xml"));
        let at = f.body.len();
        f.push(name, &stored(b"dex"));
        if name == "classes.dex" {
            for i in [0, 4] {
                f.body[18 + i] += 1;
                f.directory[20 + i] += 1;
            }
        }
        let bytes = f.finish();
        let result = android_manifest_at(bytes.len(), |start, out| {
            assert!(start >= at || start + out.len() <= 30 + NAME.len());
            out.copy_from_slice(&bytes[start..start + out.len()]);
            Some(out.len())
        });
        assert_eq!(result, Err(Bad));
    }
}

#[test]
fn archive_manifest_and_directory_limits_precede_payload_access() {
    for n in [MAX_INDEX + 1, usize::MAX] {
        assert_eq!(
            android_manifest_at(n, |_, _| unreachable!()),
            Err(Error::Limit)
        );
    }
    let too_big = vec![0; METADATA + 1];
    let excessive_compressed = Entry {
        packed: &vec![0; METADATA + 4097],
        deflated: true,
        ..stored(b"xml")
    };
    for bytes in [compressed(&too_big), member(NAME, &excessive_compressed)] {
        let result = android_manifest_at(bytes.len(), |start, out| {
            assert_ne!(start, 30 + NAME.len());
            out.copy_from_slice(&bytes[start..start + out.len()]);
            Some(out.len())
        });
        assert_eq!(result, Err(Error::Limit));
    }
    // A plausible directory length can still exceed the range reader's
    // working set. No allocation or read of that directory is allowed.
    let n = 3 * 1024 * 1024;
    let result = android_manifest_at(n + 22, |start, out| {
        assert_eq!(start, n);
        out[..4].copy_from_slice(b"PK\x05\x06");
        out[8] = 1;
        out[10] = 1;
        out[12..16].copy_from_slice(&(n as u32).to_le_bytes());
        Some(out.len())
    });
    assert_eq!(result, Err(Error::Limit));
}

#[cfg(any(unix, windows))]
#[test]
fn host_reports_allow_large_directories_without_granting_an_archive() {
    let mut f = Fixture::default();
    for i in 1..32_768 {
        f.push(&alloc::format!("assets/payload-{i:05}.bin"), &stored(&[]));
    }
    f.push(NAME, &stored(b"xml"));
    let bytes = f.finish();
    assert_eq!(read(&bytes), Err(Error::Limit));
    assert!(matches!(Index::open(&bytes), Err(Error::Limit)));
    assert!(matches!(Archive::open(&bytes), Err(Error::Limit)));
    let count = android_manifest_report_at(
        bytes.len(),
        |at, out| {
            assert!(out.len() <= 64 * 1024);
            out.copy_from_slice(&bytes[at..at + out.len()]);
            Some(out.len())
        },
        |xml, names| {
            assert_eq!(xml, b"xml");
            names.count()
        },
    );
    assert_eq!(count, Ok(Some(32_768)));
}

#[cfg(any(unix, windows))]
#[test]
fn host_reports_reject_oversize_directories_before_reading_them() {
    for (count, len) in [(32_769u16, 2 << 20), (100, (4 << 20) + 1)] {
        let report = android_manifest_report_at(
            len + 22,
            |at, out| {
                assert_eq!(at, len);
                out[..4].copy_from_slice(b"PK\x05\x06");
                out[8..10].copy_from_slice(&count.to_le_bytes());
                out[10..12].copy_from_slice(&count.to_le_bytes());
                out[12..16].copy_from_slice(&(len as u32).to_le_bytes());
                Some(out.len())
            },
            |_, _| unreachable!(),
        );
        assert_eq!(report, Err(Error::Limit));
    }
}

#[cfg(any(unix, windows))]
#[test]
fn host_report_callback_waits_for_validated_names_sizes_and_manifest_crc() {
    let check = |bytes: &[u8]| {
        android_manifest_report_at(
            bytes.len(),
            |at, out| {
                out.copy_from_slice(&bytes[at..at + out.len()]);
                Some(out.len())
            },
            |_, _| unreachable!(),
        )
    };
    assert_eq!(check(&archive("AndroidManifest.xml.bak")), Ok(None));
    for name in [NAME, "../member"] {
        let mut f = Fixture::default();
        f.push(NAME, &stored(b"xml"));
        f.push(name, &stored(b""));
        assert_eq!(check(&f.finish()), Err(Bad));
    }
    let mut f = Fixture::default();
    f.push(NAME, &stored(b"xml"));
    f.push(
        "asset",
        &Entry {
            size: 1 << 30,
            deflated: true,
            ..stored(b"")
        },
    );
    assert_eq!(check(&f.finish()), Err(Error::Limit));
    assert_eq!(
        check(&compressed(&vec![0; METADATA + 1])),
        Err(Error::Limit)
    );
    let mut invalid = compressed(b"xml");
    invalid[30 + NAME.len()] ^= 1;
    assert_eq!(check(&invalid), Err(Error::Integrity));
}
