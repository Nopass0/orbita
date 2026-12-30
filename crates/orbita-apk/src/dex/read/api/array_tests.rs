extern crate std;
use super::*;
use std::io::{Read, Seek, SeekFrom};

const APK: &[u8] = include_bytes!("../../../../tests/classlinks/ClassLinks.apk");
const HELPER: &str = "dev.orbita.classlinks.Helper";
const BYTES: (&str, &str, &str) = (HELPER, "empty", "([B)Z");
const INTS: (&str, &str, &str) = (HELPER, "empty", "([I)Z");

fn read(at: usize, out: &mut [u8]) -> Option<usize> {
    out.copy_from_slice(APK.get(at..at + out.len())?);
    Some(out.len())
}

#[test]
fn signed_array_overloads_share_one_class_and_keep_their_own_ids() {
    let report = ArrayLinks::read_at(APK.len(), read, &[INTS, BYTES]).unwrap();
    assert_eq!(report.path.files, 2);
    assert_eq!(report.methods.len(), 2);
    assert!(report.native_bytes.is_some_and(|n| n > 0));
    let class = report.path.lookup(HELPER).unwrap().unwrap();
    assert_eq!(class.file, 2);
    for (method, id) in report.methods.iter().zip([2, 1]) {
        assert_eq!((method.file, method.type_id), (class.file, class.type_id));
        assert_eq!((method.id, method.operations), (id, 6));
        assert!(method.calls.is_empty());
    }
}

#[test]
fn array_selection_checks_the_whole_source_including_the_last_read() {
    let report = ArrayLinks::read_at(APK.len(), read, &[BYTES]).unwrap();
    let reads = &report.path.reads;
    let last = reads.verification_calls + reads.page_calls;
    for fault in [1, reads.verification_calls + 1, last] {
        let mut count = 0;
        let result = ArrayLinks::read_at(
            APK.len(),
            |at, out| {
                count += 1;
                if count == fault { None } else { read(at, out) }
            },
            &[BYTES],
        );
        assert_eq!(result.err(), Some(SignatureError::Input(Error::Storage)));
        assert_eq!(count, fault);
    }
    let mut count = 0;
    let changed = ArrayLinks::read_at(
        APK.len(),
        |at, out| {
            count += 1;
            let n = read(at, out)?;
            if count == last {
                out[0] ^= 1;
            }
            Some(n)
        },
        &[BYTES],
    );
    assert_eq!(changed.err(), Some(SignatureError::Input(Error::Changed)));
}

#[test]
fn array_selection_refuses_unbounded_ambiguous_and_missing_keys() {
    for keys in [
        &[][..],
        &[BYTES; REQUESTS + 1],
        &[BYTES, BYTES],
        &[(HELPER, "empty", "([J)Z")],
        &[(HELPER, "unknown", "([I)Z")],
        &[("java.lang.String", "empty", "([B)Z")],
        &[("Ldev/orbita/classlinks/Helper;", "empty", "([B)Z")],
    ] {
        assert!(ArrayLinks::read_at(APK.len(), read, keys).is_err());
    }
}

#[test]
#[ignore = "requires original ORBITA_TELEGRAM_FOSS_APK"]
fn verified_foss_array_links_both_original_chains_without_execution() {
    const ROOT: &str = "kotlin.collections.unsigned.UArraysKt___UArraysKt";
    let keys = [
        (ROOT, "none--ajY-9A", "([I)Z"),
        (ROOT, "none-GBYM_sE", "([B)Z"),
        (
            "kotlin.jvm.internal.Intrinsics",
            "checkNotNullParameter",
            GUARD,
        ),
        ("kotlin.UIntArray", "isEmpty-impl", "([I)Z"),
        ("kotlin.UByteArray", "isEmpty-impl", "([B)Z"),
    ];
    let mut file =
        std::fs::File::open(std::env::var_os("ORBITA_TELEGRAM_FOSS_APK").unwrap()).unwrap();
    let size = file.metadata().unwrap().len() as usize;
    let report = ArrayLinks::read_at(
        size,
        |at, out| {
            file.seek(SeekFrom::Start(at as u64)).ok()?;
            file.read_exact(out).ok()?;
            Some(out.len())
        },
        &keys,
    )
    .unwrap();
    let hex = |bytes: [u8; 32]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
    assert_eq!(
        hex(report.path.verified.file_sha256),
        "897c16a8dcadfbd20b2bc72a92096ecb61db1b26cadaa3c209315072bcbecbbd"
    );
    assert_eq!(
        hex(report.path.verified.certificate_sha256),
        "fb5b1608985fc70c1fc8ab24cf632701f770460c720bc18e3502ddff3065bd44"
    );
    assert_eq!(report.methods.len(), 5);
    for (i, (file, ty, id, ops)) in [
        (1, 1222, 5136, 5),
        (1, 1222, 5137, 5),
        (4, 1852, 10406, 3),
        (4, 1427, 7343, 6),
        (4, 1421, 7225, 6),
    ]
    .into_iter()
    .enumerate()
    {
        let owner = report.path.lookup(keys[i].0).unwrap().unwrap();
        let method = &report.methods[i];
        assert_eq!((owner.file, owner.type_id), (file, ty));
        assert_eq!(
            (method.file, method.type_id, method.id, method.operations),
            (file, ty, id, ops)
        );
    }
    for (n, (ref_id, target)) in [(1786, 3), (1776, 4)].into_iter().enumerate() {
        assert_eq!(
            report.methods[n].calls,
            [
                ArrayCall {
                    reference: 5701,
                    target: Some(2)
                },
                ArrayCall {
                    reference: ref_id,
                    target: Some(target)
                },
            ]
        );
    }
    assert_eq!(
        report.methods[2].calls,
        [ArrayCall {
            reference: 10431,
            target: None
        }]
    );
    assert!(report.methods[3..].iter().all(|m| m.calls.is_empty()));
    std::println!(
        "{} DEX, {} classes, {} native bytes without entry, {:?}",
        report.path.files,
        report.path.classes(),
        report.native_bytes.unwrap(),
        report.methods
    );
}
