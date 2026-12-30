use super::*;
use alloc::{format, vec, vec::Vec};

const APK: &str = "AndroidManifest.xml";

fn collect(f: &mut Fixture, name: &str, size: usize, wanted: &mut Vec<usize>) {
    let at = f.body.len();
    let end = at + 30 + name.len();
    wanted.extend(at / 512..end.div_ceil(512));
    f.push(name, &stored(&vec![0; size]));
}

fn check_grouping(f: Fixture, mut wanted: Vec<usize>, groups: usize) {
    let central = f.body.len();
    let bytes = f.finish();
    wanted.dedup();
    let mut seen = Vec::new();
    let mut calls = 0;
    let result = android_manifest_sector_layout_at(
        bytes.len(),
        |at, out| {
            if at < central {
                assert!(at.is_multiple_of(512));
                assert!(out.len() <= 16 * 1024 && at + out.len() <= central);
                seen.extend(at / 512..(at + out.len()).div_ceil(512));
                calls += 1;
            }
            out.copy_from_slice(bytes.get(at..at + out.len())?);
            Some(out.len())
        },
        |raw, names| {
            assert!(raw.is_empty());
            names.count()
        },
    )
    .unwrap()
    .unwrap();
    assert_eq!(seen, wanted);
    assert_eq!(calls, groups);
    let direct = android_manifest_layout_at(
        bytes.len(),
        |at, out| {
            out.copy_from_slice(bytes.get(at..at + out.len())?);
            Some(out.len())
        },
        |_, names| names.count(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(result, direct);
}

#[test]
fn shared_and_split_headers_skip_every_unneeded_sector() {
    let mut f = Fixture::default();
    let mut wanted = Vec::new();
    collect(&mut f, "a", 469, &mut wanted);
    assert_eq!(f.body.len(), 500);
    collect(&mut f, "second", 4, &mut wanted);
    collect(&mut f, "third", 8192, &mut wanted);
    collect(&mut f, APK, 0, &mut wanted);
    check_grouping(f, wanted, 2);
}

#[test]
fn crossing_a_full_window_keeps_the_last_required_sector_once() {
    let mut f = Fixture::default();
    let mut wanted = Vec::new();
    for n in 0..700 {
        collect(&mut f, &format!("r{n:03}"), 0, &mut wanted);
    }
    collect(&mut f, APK, 0, &mut wanted);
    check_grouping(f, wanted, 2);
}

fn checked(bytes: &[u8]) -> Result<Option<(usize, Layout)>> {
    android_manifest_sector_layout_at(
        bytes.len(),
        |at, out| {
            out.copy_from_slice(bytes.get(at..at + out.len())?);
            Some(out.len())
        },
        |raw, names| {
            assert_eq!(raw, b"xml");
            names.count()
        },
    )
}

#[test]
fn backward_hints_do_not_hide_bad_local_headers_or_descriptors() {
    let mut f = Fixture::default();
    f.push("a", &stored(&vec![3; 4096]));
    let mark = f.directory.len();
    let header = f.body.len();
    f.push(APK, &stored(b"xml"));
    f.body[header + 6] = 8;
    f.directory[mark + 8] = 8;
    let descriptor = f.body.len();
    f.body.extend_from_slice(&f.directory[mark + 16..mark + 28]);
    f.directory.rotate_left(mark);
    let bytes = f.finish();
    assert_eq!(checked(&bytes).unwrap().unwrap().0, 2);
    for at in [0, header, header + 30, descriptor] {
        let mut damaged = bytes.clone();
        damaged[at] ^= 1;
        assert!(checked(&damaged).is_err());
    }
}

#[test]
fn a_hint_never_replaces_complete_directory_and_header_checks() {
    let mut f = Fixture::default();
    f.push("a", &stored(&[9]));
    let header = f.body.len();
    let next = f.directory.len();
    f.push(APK, &stored(b"xml"));
    let entry = f.body.len() + next;
    let bytes = f.finish();
    assert_eq!(checked(&bytes).unwrap().unwrap().0, 2);
    for at in [
        header,
        header + 26,
        header + 30,
        entry,
        entry + 28,
        entry + 30,
        entry + 32,
        entry + 42,
    ] {
        let mut damaged = bytes.clone();
        damaged[at] ^= 1;
        assert!(checked(&damaged).is_err());
    }
}

#[test]
fn a_short_or_failed_group_is_never_partially_published_or_retried() {
    let mut f = Fixture::default();
    f.push("a", &stored(&[9]));
    f.push("b", &stored(&vec![2; 8192]));
    f.push(APK, &stored(b"xml"));
    let bytes = f.finish();
    for fault in [None, Some(511), Some(513)] {
        let mut failures = 0;
        let result = android_manifest_sector_layout_at(
            bytes.len(),
            |at, out| {
                if at == 0 {
                    assert_eq!(out.len(), 512);
                    failures += 1;
                    return fault;
                }
                out.copy_from_slice(bytes.get(at..at + out.len())?);
                Some(out.len())
            },
            |_, _| panic!("corrupt metadata reached the report"),
        );
        assert!(result.is_err());
        assert_eq!(failures, 1);
    }
}
